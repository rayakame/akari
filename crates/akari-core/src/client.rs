use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use reqwest::Url;
use reqwest::header::HeaderValue;
use serde::Deserialize;
use tokio::sync::OnceCell;

use crate::auth::{LoginError, LogoutError, PasswordLogin, QrLogin};
use crate::cache::Caches;
use crate::error::TransportError;
use crate::gateway::session::Timing;
use crate::gateway::{Gateway, GatewayError};
use crate::media::url::Hosts;
use crate::media::{ImageDirs, MediaClient};
use crate::model::{Snowflake, UserId, UserMarker};
use crate::properties::{ClientProperties, app_state};
use crate::rest::{BuildError, RequestExtras, RestClient};
use crate::state::DEFAULT_LIMITS;
use crate::token_store::{TokenStore, TokenStoreError};
use crate::{Account, Token, tls};

/// The shared context for talking to Discord, one per app. Logins and connections are
/// created from it, so all of them present the same client. Cheap to clone; the async
/// methods need a Tokio runtime.
#[derive(Clone)]
pub struct DiscordClient {
    inner: Arc<Inner>,
}

struct Inner {
    tls: Arc<rustls::ClientConfig>,
    endpoints: Endpoints,
    gateway_url: Url,
    properties: ClientProperties,
    rest: RestClient,
    fingerprint: OnceCell<String>,
    store: Arc<dyn TokenStore>,
    caches: Arc<Caches>,
    media: Arc<MediaClient>,
    images: ImageDirs,
}

// A cache write at most this often while the state changes, plus on disconnect, close and
// `Account::flush_cache`.
const CACHE_FLUSH_EVERY: Duration = Duration::from_secs(10);

/// Where Discord lives. The default is Discord's production service; tests and canary
/// builds point elsewhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoints {
    /// REST base including the API version.
    pub api: String,
    pub gateway: String,
    pub remote_auth: String,
    /// The `Origin` header the remote auth gateway requires.
    pub origin: String,
    /// Discord's CDN, for avatars, icons, emoji and attachments' originals.
    pub cdn: String,
    /// Discord's media proxy, for sized attachments and stickers.
    pub media: String,
    /// Allows `http://` and `ws://` endpoints for local test servers. Only exists with the
    /// `insecure-test-endpoints` feature; otherwise every endpoint must use TLS.
    #[cfg(any(test, feature = "insecure-test-endpoints"))]
    pub allow_plaintext: bool,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            api: "https://discord.com/api/v9/".to_owned(),
            gateway: "wss://gateway.discord.gg/".to_owned(),
            remote_auth: "wss://remote-auth-gateway.discord.gg/?v=2".to_owned(),
            origin: "https://discord.com".to_owned(),
            cdn: "https://cdn.discordapp.com/".to_owned(),
            media: "https://media.discordapp.net/".to_owned(),
            #[cfg(any(test, feature = "insecure-test-endpoints"))]
            allow_plaintext: false,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("couldn't set up TLS")]
    Tls(#[source] TransportError),
    #[error("couldn't set up the HTTP client")]
    Http(#[source] TransportError),
    #[error("invalid {0} endpoint")]
    InvalidEndpoint(&'static str),
    #[error("a client property can't be sent as the {0} header")]
    InvalidProperties(&'static str),
}

impl DiscordClient {
    /// A client for Discord's production service.
    pub fn new(
        properties: ClientProperties,
        token_store: Arc<dyn TokenStore>,
    ) -> Result<Self, ClientError> {
        Self::with_endpoints(properties, token_store, Endpoints::default())
    }

    pub fn with_endpoints(
        properties: ClientProperties,
        token_store: Arc<dyn TokenStore>,
        endpoints: Endpoints,
    ) -> Result<Self, ClientError> {
        let mut api = endpoints.api.clone();
        // Url::join replaces the last path segment unless the base ends with a slash.
        if !api.ends_with('/') {
            api.push('/');
        }
        let plaintext = allows_plaintext(&endpoints);
        let api = parse_endpoint(&api, "api", "https", plaintext.then_some("http"))?;
        let gateway_url = parse_endpoint(
            &endpoints.gateway,
            "gateway",
            "wss",
            plaintext.then_some("ws"),
        )?;
        parse_endpoint(
            &endpoints.remote_auth,
            "remote auth",
            "wss",
            plaintext.then_some("ws"),
        )?;
        HeaderValue::from_str(&endpoints.origin)
            .map_err(|_| ClientError::InvalidEndpoint("origin"))?;
        let with_slash = |url: &str| {
            let mut url = url.to_owned();
            if !url.ends_with('/') {
                url.push('/');
            }
            url
        };
        let cdn = parse_endpoint(
            &with_slash(&endpoints.cdn),
            "cdn",
            "https",
            plaintext.then_some("http"),
        )?;
        let media = parse_endpoint(
            &with_slash(&endpoints.media),
            "media",
            "https",
            plaintext.then_some("http"),
        )?;

        let tls = tls::client_config().map_err(ClientError::Tls)?;
        let rest =
            RestClient::new(&tls, api, &properties, !plaintext).map_err(|err| match err {
                BuildError::InvalidHeader(name) => ClientError::InvalidProperties(name),
                BuildError::Transport(err) => ClientError::Http(err),
            })?;
        let media = MediaClient::new(&tls, &properties, Hosts::new(cdn, media), !plaintext)
            .map_err(|err| match err {
                BuildError::InvalidHeader(name) => ClientError::InvalidProperties(name),
                BuildError::Transport(err) => ClientError::Http(err),
            })?;
        Ok(Self {
            inner: Arc::new(Inner {
                tls: Arc::new(tls),
                endpoints,
                gateway_url,
                properties,
                rest,
                fingerprint: OnceCell::new(),
                store: token_store,
                caches: Arc::default(),
                media: Arc::new(media),
                images: ImageDirs::default(),
            }),
        })
    }

    /// Keeps each account's images in `directory/<user id>/`; without it accounts have no
    /// images. Set it before the first account.
    #[must_use]
    pub fn with_image_cache(self, directory: PathBuf) -> Self {
        self.inner.images.set(directory);
        self
    }

    /// Keeps each account's disk cache in `directory`, one SQLite file per account. Without
    /// it nothing is written. Set it before the first account.
    #[must_use]
    pub fn with_cache(self, directory: PathBuf) -> Self {
        self.inner.caches.set(directory, CACHE_FLUSH_EVERY);
        self
    }

    #[cfg(test)]
    pub(crate) fn with_cache_every(self, directory: PathBuf, every: Duration) -> Self {
        self.inner.caches.set(directory, every);
        self
    }

    #[cfg(test)]
    pub(crate) fn cache_thread(&self, user: UserId) -> Option<crate::cache::CacheThread> {
        self.inner.caches.running(user)
    }

    /// Starts reading `user`'s cache in the background, so [`DiscordClient::account`] finds
    /// it ready. Never blocks; a missing or unreadable file reads as empty.
    pub fn preload(&self, user: UserId) {
        self.inner.caches.preload(user);
    }

    pub fn properties(&self) -> &ClientProperties {
        &self.inner.properties
    }

    /// Starts an email/password login. Several logins can run at the same time.
    pub fn password_login(&self) -> PasswordLogin {
        PasswordLogin::new(self.clone())
    }

    /// Starts a QR code login in the background. It can run next to a password login.
    /// Fails with [`LoginError::NoRuntime`] outside a Tokio runtime.
    pub fn qr_login(&self) -> Result<QrLogin, LoginError> {
        QrLogin::start(self.clone())
    }

    /// A gateway connection for `token`, idle until [`Gateway::connect`]. Fails with
    /// [`GatewayError::NoRuntime`] outside a Tokio runtime.
    pub fn gateway(&self, token: Token) -> Result<Gateway, GatewayError> {
        Gateway::start(self.clone(), token, Timing::default())
    }

    /// The account `token` belongs to: a gateway connection and the [`Store`] it keeps
    /// current. Idle until [`Account::connect`]. With a cache, `user`'s cached state fills
    /// the store as soon as it's read, never holding this call up; READY's account wins if
    /// it isn't `user`. Fails with [`GatewayError::NoRuntime`] outside a Tokio runtime.
    ///
    /// [`Store`]: crate::state::Store
    pub fn account(&self, token: Token, user: UserId) -> Result<Account, GatewayError> {
        let cache = self.inner.caches.account(user);
        Account::start_with_cache(
            self.clone(),
            token,
            Timing::default(),
            DEFAULT_LIMITS,
            cache,
            Some(user),
        )
    }

    pub async fn save_token(
        &self,
        account: Snowflake<UserMarker>,
        token: &Token,
    ) -> Result<(), TokenStoreError> {
        let store = self.inner.store.clone();
        let token = token.clone();
        blocking(move || store.save(account, &token)).await
    }

    pub async fn load_token(
        &self,
        account: Snowflake<UserMarker>,
    ) -> Result<Option<Token>, TokenStoreError> {
        let store = self.inner.store.clone();
        blocking(move || store.load(account)).await
    }

    /// Ends the session on Discord, then deletes the stored token, the account's cache and its
    /// images.
    ///
    /// The token is deleted even when Discord can't be reached; a token Discord no longer
    /// accepts counts as logged out.
    pub async fn logout(&self, account: Snowflake<UserMarker>) -> Result<(), LogoutError> {
        let token = self
            .load_token(account)
            .await
            .map_err(LogoutError::Storage)?
            .ok_or(LogoutError::NotLoggedIn)?;
        let remote = self.end_session(&token).await;

        let store = self.inner.store.clone();
        blocking(move || store.delete(account))
            .await
            .map_err(LogoutError::Storage)?;
        self.inner.caches.forget(account).await;
        self.inner.images.forget(account).await;
        remote
    }

    /// Deletes the stored token without a request to Discord, e.g. for a token Discord
    /// already rejected, then the account's cache and images, also while the account is open.
    pub async fn forget_account(
        &self,
        account: Snowflake<UserMarker>,
    ) -> Result<(), TokenStoreError> {
        let store = self.inner.store.clone();
        blocking(move || store.delete(account)).await?;
        self.inner.caches.forget(account).await;
        self.inner.images.forget(account).await;
        Ok(())
    }

    /// Deletes the caches and images of all accounts that aren't open, e.g. at a login screen.
    pub async fn clear_caches(&self) {
        self.inner.caches.clear().await;
        self.inner.images.clear().await;
    }

    /// Ends the session `token` belongs to, without touching the token store; for a token
    /// that was already replaced there. A token Discord no longer accepts counts as done.
    pub async fn end_session(&self, token: &Token) -> Result<(), LogoutError> {
        let extras = RequestExtras {
            authorization: Some(token),
            ..RequestExtras::default()
        };
        match self
            .inner
            .rest
            .post("auth/logout", &serde_json::Map::new(), &extras)
            .await
        {
            Ok(()) => Ok(()),
            Err(err) => LogoutError::from_rest(err).map_or(Ok(()), Err),
        }
    }

    /// Opens a REST connection ahead of the first request, e.g. while the host reads the
    /// token. Sends no token; never fails, and returns once the request ended either way.
    /// Account requests made meanwhile wait for it to end, at most 500 ms, so they reuse its
    /// connection.
    pub async fn warm_up(&self) {
        self.inner.rest.warm_up().await;
    }

    pub(crate) fn rest(&self) -> &RestClient {
        &self.inner.rest
    }

    // Later requests and the next Identify say whether the app has focus.
    pub(crate) fn set_app_focused(&self, focused: bool) {
        self.inner.rest.set_app_focused(focused);
    }

    pub(crate) fn identify_properties(&self) -> ClientProperties {
        let mut properties = self.inner.properties.clone();
        properties.client_app_state = app_state(self.inner.rest.app_focused()).to_owned();
        properties
    }

    pub(crate) fn media(&self) -> Arc<MediaClient> {
        self.inner.media.clone()
    }

    pub(crate) async fn image_tier(&self, user: UserId) -> Option<Arc<crate::media::DiskTier>> {
        self.inner.images.tier(user).await
    }

    pub(crate) fn open_images(&self, user: UserId) {
        self.inner.images.open(user);
    }

    pub(crate) fn release_images(&self, user: UserId) {
        self.inner.images.release(user);
    }

    pub(crate) fn tls(&self) -> Arc<rustls::ClientConfig> {
        self.inner.tls.clone()
    }

    pub(crate) fn endpoints(&self) -> &Endpoints {
        &self.inner.endpoints
    }

    pub(crate) fn gateway_url(&self) -> &Url {
        &self.inner.gateway_url
    }

    pub(crate) fn allows_plaintext(&self) -> bool {
        allows_plaintext(&self.inner.endpoints)
    }

    pub(crate) async fn fingerprint(&self) -> Option<&str> {
        #[derive(Deserialize)]
        struct Experiments {
            fingerprint: Option<String>,
        }

        let fetched = self
            .inner
            .fingerprint
            .get_or_try_init(|| async {
                let experiments: Experiments = self
                    .inner
                    .rest
                    .get_json("experiments", &RequestExtras::default())
                    .await
                    .map_err(|err| err.summary())?;
                experiments
                    .fingerprint
                    .ok_or_else(|| "no fingerprint in the response".to_owned())
            })
            .await;
        match fetched {
            Ok(fingerprint) => Some(fingerprint),
            Err(err) => {
                tracing::warn!(error = %err, "couldn't get a login fingerprint");
                None
            }
        }
    }
}

impl fmt::Debug for DiscordClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DiscordClient")
            .field("properties", &self.inner.properties)
            .finish_non_exhaustive()
    }
}

#[cfg(any(test, feature = "insecure-test-endpoints"))]
fn allows_plaintext(endpoints: &Endpoints) -> bool {
    endpoints.allow_plaintext
}

#[cfg(not(any(test, feature = "insecure-test-endpoints")))]
fn allows_plaintext(_: &Endpoints) -> bool {
    false
}

fn parse_endpoint(
    url: &str,
    name: &'static str,
    scheme: &str,
    plaintext_scheme: Option<&str>,
) -> Result<Url, ClientError> {
    let url = Url::parse(url).map_err(|_| ClientError::InvalidEndpoint(name))?;
    if url.scheme() == scheme || Some(url.scheme()) == plaintext_scheme {
        Ok(url)
    } else {
        Err(ClientError::InvalidEndpoint(name))
    }
}

async fn blocking<T: Send + 'static>(
    job: impl FnOnce() -> Result<T, TokenStoreError> + Send + 'static,
) -> Result<T, TokenStoreError> {
    tokio::task::spawn_blocking(job).await.unwrap_or_else(|_| {
        Err(TokenStoreError::Backend(
            "the storage call panicked".to_owned(),
        ))
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Arc;

    use serde_json::json;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::model::{Snowflake, UserMarker};
    use crate::properties::{Arch, ClientBuild, DesktopOs, HostInfo};
    use crate::{Token, TokenStoreError};

    pub(crate) struct NoStore;

    impl TokenStore for NoStore {
        fn load(&self, _: Snowflake<UserMarker>) -> Result<Option<Token>, TokenStoreError> {
            Ok(None)
        }
        fn save(&self, _: Snowflake<UserMarker>, _: &Token) -> Result<(), TokenStoreError> {
            Ok(())
        }
        fn delete(&self, _: Snowflake<UserMarker>) -> Result<(), TokenStoreError> {
            Ok(())
        }
    }

    pub(crate) fn properties() -> ClientProperties {
        let host = HostInfo {
            os: DesktopOs::Linux,
            os_version: "6.8.0".to_owned(),
            kernel_release: "6.8.0".to_owned(),
            arch: Arch::X64,
            system_locale: "en-US".to_owned(),
        };
        ClientProperties::desktop(&host, &ClientBuild::current(DesktopOs::Linux))
    }

    fn client(server: &MockServer) -> DiscordClient {
        let endpoints = Endpoints {
            api: format!("{}/api/v9", server.uri()),
            allow_plaintext: true,
            ..Endpoints::default()
        };
        DiscordClient::with_endpoints(properties(), Arc::new(NoStore), endpoints).unwrap()
    }

    #[tokio::test]
    async fn fingerprint_is_fetched_once() {
        let server = MockServer::builder().start().await;
        Mock::given(method("GET"))
            .and(path("/api/v9/experiments"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"fingerprint": "1.abc", "assignments": []})),
            )
            .expect(1)
            .mount(&server)
            .await;
        let client = client(&server);

        assert_eq!(client.fingerprint().await, Some("1.abc"));
        assert_eq!(client.clone().fingerprint().await, Some("1.abc"));
    }

    #[tokio::test]
    async fn failed_fingerprint_is_retried_next_time() {
        let server = MockServer::builder().start().await;
        Mock::given(path("/api/v9/experiments"))
            .respond_with(ResponseTemplate::new(503))
            .up_to_n_times(1)
            .mount(&server)
            .await;
        Mock::given(path("/api/v9/experiments"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"fingerprint": "2.def"})))
            .mount(&server)
            .await;
        let client = client(&server);

        assert_eq!(client.fingerprint().await, None);
        assert_eq!(client.fingerprint().await, Some("2.def"));
    }

    #[test]
    fn default_endpoints_are_discords() {
        let endpoints = Endpoints::default();

        assert_eq!(endpoints.api, "https://discord.com/api/v9/");
        assert_eq!(endpoints.gateway, "wss://gateway.discord.gg/");
        assert_eq!(
            endpoints.remote_auth,
            "wss://remote-auth-gateway.discord.gg/?v=2"
        );
        assert_eq!(endpoints.origin, "https://discord.com");
        assert_eq!(endpoints.cdn, "https://cdn.discordapp.com/");
        assert_eq!(endpoints.media, "https://media.discordapp.net/");
    }

    #[test]
    fn malformed_endpoints_are_rejected() {
        let endpoints = Endpoints {
            gateway: "not a url".to_owned(),
            allow_plaintext: true,
            ..Endpoints::default()
        };

        let err =
            DiscordClient::with_endpoints(properties(), Arc::new(NoStore), endpoints).unwrap_err();

        assert!(matches!(err, ClientError::InvalidEndpoint("gateway")));
    }

    #[test]
    fn plaintext_endpoints_need_an_explicit_opt_in() {
        let plain_api = Endpoints {
            api: "http://127.0.0.1:1/api/v9/".to_owned(),
            ..Endpoints::default()
        };
        let plain_remote_auth = Endpoints {
            remote_auth: "ws://127.0.0.1:1/?v=2".to_owned(),
            ..Endpoints::default()
        };

        for (endpoints, name) in [
            (plain_api.clone(), "api"),
            (plain_remote_auth.clone(), "remote auth"),
        ] {
            let err = DiscordClient::with_endpoints(properties(), Arc::new(NoStore), endpoints)
                .unwrap_err();
            assert!(
                matches!(err, ClientError::InvalidEndpoint(n) if n == name),
                "{err:?}"
            );
        }
        for endpoints in [plain_api, plain_remote_auth] {
            let allowed = Endpoints {
                allow_plaintext: true,
                ..endpoints
            };
            assert!(
                DiscordClient::with_endpoints(properties(), Arc::new(NoStore), allowed).is_ok()
            );
        }
    }

    #[test]
    fn properties_that_cant_be_headers_are_rejected() {
        let mut properties = properties();
        properties.system_locale = "en-US\n".to_owned();

        let err = DiscordClient::new(properties, Arc::new(NoStore)).unwrap_err();

        assert!(matches!(
            err,
            ClientError::InvalidProperties("x-discord-locale")
        ));
    }
}
