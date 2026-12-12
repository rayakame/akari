use std::sync::Arc;

use akari_core::model::UserId;
use akari_core::properties::{Arch, ClientBuild, ClientProperties, DesktopOs};
use tokio::runtime::Runtime;

use crate::account::Account;
use crate::errors::{ClientError, GatewayError, LoginError, LogoutError, TokenStoreError};
use crate::login::{PasswordLogin, QrLogin};
use crate::runtime::{run, runtime};
use crate::token_store::{HostStore, TokenStore};

/// What the host tells Akari about the machine; the rest comes from the build.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct HostInfo {
    /// The macOS version, e.g. `26.1.0`; on Linux the kernel release.
    pub os_version: String,
    /// Kernel release as `uname -r` prints it, e.g. `25.1.0`.
    pub kernel_release: String,
    /// BCP 47 tag such as `en-US`.
    pub system_locale: String,
}

impl HostInfo {
    pub(crate) fn into_core(self, os: DesktopOs, arch: Arch) -> akari_core::properties::HostInfo {
        akari_core::properties::HostInfo {
            os,
            os_version: self.os_version,
            kernel_release: self.kernel_release,
            arch,
            system_locale: self.system_locale,
        }
    }
}

/// Where Discord lives.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Endpoints {
    /// REST base including the API version.
    pub api: String,
    pub gateway: String,
    pub remote_auth: String,
    /// The `Origin` header the remote auth gateway requires.
    pub origin: String,
    /// Discord's CDN.
    #[uniffi(default = "https://cdn.discordapp.com/")]
    pub cdn: String,
    /// Discord's media proxy.
    #[uniffi(default = "https://media.discordapp.net/")]
    pub media: String,
}

/// Discord's production endpoints.
#[uniffi::export]
pub fn discord_endpoints() -> Endpoints {
    let endpoints = akari_core::Endpoints::default();
    Endpoints {
        api: endpoints.api,
        gateway: endpoints.gateway,
        remote_auth: endpoints.remote_auth,
        origin: endpoints.origin,
        cdn: endpoints.cdn,
        media: endpoints.media,
    }
}

/// A Discord token. The host can't read it; it hands it back to the client.
#[derive(uniffi::Object)]
pub struct Token(akari_core::Token);

impl Token {
    pub(crate) fn new(token: akari_core::Token) -> Arc<Self> {
        Arc::new(Self(token))
    }

    pub(crate) fn core(&self) -> &akari_core::Token {
        &self.0
    }
}

/// The shared context for talking to Discord, one per app.
#[derive(uniffi::Object)]
pub struct DiscordClient {
    core: akari_core::DiscordClient,
    runtime: &'static Runtime,
}

#[uniffi::export]
impl DiscordClient {
    /// A client for Discord's production service. The first client starts Akari's
    /// background runtime. Fails on platforms Discord has no desktop client for. With
    /// `cache_directory`, each account's state is kept there in a file of its own, the
    /// directory and files readable by the user only; without it nothing is written. With `image_directory`, each account's images are kept in a
    /// directory of its own there (a caches directory the system may purge); without it
    /// accounts have no images.
    #[uniffi::constructor(default(image_directory = None))]
    pub fn new(
        host: HostInfo,
        token_store: Arc<dyn TokenStore>,
        cache_directory: Option<String>,
        image_directory: Option<String>,
    ) -> Result<Arc<Self>, ClientError> {
        Self::with_endpoints(
            host,
            token_store,
            discord_endpoints(),
            cache_directory,
            image_directory,
        )
    }

    /// For canary builds and tests; every endpoint must use TLS.
    #[uniffi::constructor(default(image_directory = None))]
    pub fn with_endpoints(
        host: HostInfo,
        token_store: Arc<dyn TokenStore>,
        endpoints: Endpoints,
        cache_directory: Option<String>,
        image_directory: Option<String>,
    ) -> Result<Arc<Self>, ClientError> {
        let runtime = runtime()?;
        let os = desktop_os().ok_or(ClientError::UnsupportedPlatform)?;
        let arch = Arch::current().ok_or(ClientError::UnsupportedPlatform)?;
        let host = host.into_core(os, arch);
        let properties = ClientProperties::desktop(&host, &ClientBuild::current(os));
        let endpoints = akari_core::Endpoints {
            api: endpoints.api,
            gateway: endpoints.gateway,
            remote_auth: endpoints.remote_auth,
            origin: endpoints.origin,
            cdn: endpoints.cdn,
            media: endpoints.media,
            ..akari_core::Endpoints::default()
        };
        let mut core = akari_core::DiscordClient::with_endpoints(
            properties,
            Arc::new(HostStore(token_store)),
            endpoints,
        )?;
        if let Some(directory) = cache_directory {
            core = core.with_cache(directory.into());
        }
        if let Some(directory) = image_directory {
            core = core.with_image_cache(directory.into());
        }
        Ok(Arc::new(Self { core, runtime }))
    }

    /// Starts an email/password login. Several logins can run at the same time.
    pub fn password_login(&self) -> Arc<PasswordLogin> {
        PasswordLogin::new(self.core.password_login(), self.runtime)
    }

    /// Starts a QR code login in the background.
    pub fn qr_login(&self) -> Result<Arc<QrLogin>, LoginError> {
        let _entered = self.runtime.enter();
        Ok(QrLogin::new(self.core.qr_login()?))
    }

    /// Starts reading `user_id`'s cache in the background, e.g. while the token loads, so
    /// `account` finds it ready. Returns at once.
    pub fn preload(&self, user_id: UserId) {
        self.core.preload(user_id);
    }

    /// The account `token` belongs to, idle until `connect()`. `user_id`'s cached state
    /// fills its store as soon as it's read (`Restored`); this never waits for it.
    pub fn account(
        &self,
        token: Arc<Token>,
        user_id: UserId,
    ) -> Result<Arc<Account>, GatewayError> {
        let _entered = self.runtime.enter();
        Ok(Account::new(
            self.core.account(token.core().clone(), user_id)?,
            self.runtime,
        ))
    }

    pub async fn save_token(
        &self,
        account: UserId,
        token: Arc<Token>,
    ) -> Result<(), TokenStoreError> {
        let core = self.core.clone();
        run(self.runtime, async move {
            core.save_token(account, token.core()).await
        })
        .await
        .map_err(Into::into)
    }

    pub async fn load_token(&self, account: UserId) -> Result<Option<Arc<Token>>, TokenStoreError> {
        let core = self.core.clone();
        let token = run(self.runtime, async move { core.load_token(account).await }).await?;
        Ok(token.map(Token::new))
    }

    /// Ends the session on Discord, then deletes the stored token and the account's cache,
    /// even when Discord can't be reached.
    pub async fn logout(&self, account: UserId) -> Result<(), LogoutError> {
        let core = self.core.clone();
        run(self.runtime, async move { core.logout(account).await })
            .await
            .map_err(Into::into)
    }

    /// Opens a REST connection ahead of the first request, e.g. while the token loads. Sends
    /// no token, never fails, and returns at once. Account requests made meanwhile wait for it
    /// to end, at most 500 ms, so they reuse its connection.
    pub fn warm_up(&self) {
        let core = self.core.clone();
        self.runtime.spawn(async move { core.warm_up().await });
    }

    /// Ends the session `token` belongs to on Discord, without touching the token store. A
    /// token Discord no longer accepts counts as done.
    pub async fn end_session(&self, token: Arc<Token>) -> Result<(), LogoutError> {
        let core = self.core.clone();
        run(
            self.runtime,
            async move { core.end_session(token.core()).await },
        )
        .await
        .map_err(Into::into)
    }

    /// Deletes the stored token without a request, for a token Discord already rejected,
    /// then the account's cache, also while the account is open.
    pub async fn forget_account(&self, account: UserId) -> Result<(), TokenStoreError> {
        let core = self.core.clone();
        run(
            self.runtime,
            async move { core.forget_account(account).await },
        )
        .await
        .map_err(Into::into)
    }

    /// Deletes the caches of all accounts that aren't open, e.g. at a login screen.
    pub async fn clear_caches(&self) {
        let core = self.core.clone();
        run(self.runtime, async move { core.clear_caches().await }).await;
    }
}

impl DiscordClient {
    #[cfg(test)]
    pub(crate) fn from_core(core: akari_core::DiscordClient) -> Result<Arc<Self>, ClientError> {
        Ok(Arc::new(Self {
            core,
            runtime: runtime()?,
        }))
    }

    #[cfg(test)]
    pub(crate) fn runtime(&self) -> &'static Runtime {
        self.runtime
    }
}

fn desktop_os() -> Option<DesktopOs> {
    if cfg!(target_os = "macos") {
        Some(DesktopOs::MacOs)
    } else if cfg!(target_os = "linux") {
        Some(DesktopOs::Linux)
    } else {
        None
    }
}
