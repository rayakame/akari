use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use akari_core::gateway::GatewayError;
use akari_core::model::UserId;
use akari_core::state::{ConnectionState, StoreEvent, Subscription};
use akari_core::{Account, DiscordClient, Token};
use tokio::signal::unix::Signal;

use crate::keychain::{Accounts, off_runtime};
use crate::report;

// Long enough for the close frame, so Discord ends the session instead of timing it out.
pub const CLOSE_WAIT: Duration = Duration::from_secs(5);
pub const LOG_IN: &str = "Run `akari-cli login --qr` or `akari-cli login --password`";

/// An online account and its change events, for one command.
pub struct Session {
    pub account: Account,
    pub events: Subscription,
}

/// The current account and its token, or the reason there is none, already printed.
pub async fn stored_token<S: Accounts>(
    client: &DiscordClient,
    store: &Arc<S>,
) -> Result<(UserId, Token), ExitCode> {
    let id = match off_runtime(store, |store| store.current_account()).await {
        Ok(Some(id)) => id,
        Ok(None) => return Err(fail(&format!("Not logged in. {LOG_IN} first."))),
        Err(err) => {
            return Err(fail(&format!(
                "Couldn't read the keychain: {}",
                report(&err)
            )));
        }
    };
    match client.load_token(id).await {
        Ok(Some(token)) => Ok((id, token)),
        Ok(None) => Err(fail(&format!(
            "No token is stored for this account. {LOG_IN}."
        ))),
        Err(err) => Err(fail(&format!("Couldn't read the token: {}", report(&err)))),
    }
}

/// `flags_only` leaves member lists out of op 37, for testing.
pub async fn open<S: Accounts>(
    client: &DiscordClient,
    store: &Arc<S>,
    flags_only: bool,
) -> Result<Session, ExitCode> {
    let prepare = |account: &Account| {
        if flags_only {
            account.subscribe_flags_only();
        }
    };
    open_with(client, store, prepare, std::future::pending()).await
}

/// `open`, telling the account what it needs to know before it connects; `stop` (Ctrl+C) ends
/// the wait for the session with success.
pub async fn open_with<S: Accounts>(
    client: &DiscordClient,
    store: &Arc<S>,
    prepare: impl FnOnce(&Account),
    stop: impl Future<Output = ()>,
) -> Result<Session, ExitCode> {
    let (id, token) = stored_token(client, store).await?;
    let account = client
        .account(token, id)
        .map_err(|err| fail(&closed_message(Some(&err))))?;
    prepare(&account);
    let events = account.store().subscribe();
    account
        .connect()
        .map_err(|err| fail(&closed_message(Some(&err))))?;
    let mut stop = std::pin::pin!(stop);
    loop {
        let event = tokio::select! {
            () = &mut stop => return Err(ExitCode::SUCCESS),
            event = events.next() => event,
        };
        match event {
            Some(StoreEvent::Connection(ConnectionState::Online)) => {
                return Ok(Session { account, events });
            }
            Some(StoreEvent::Connection(ConnectionState::Closed { error })) => {
                return Err(fail(&closed_message(error.as_deref())));
            }
            Some(_) => {}
            None => return Err(fail("The connection closed.")),
        }
    }
}

impl Session {
    /// Closes the session and waits for the close frame, or for Ctrl+C on `interrupts`.
    pub async fn close(self, interrupts: Option<&mut Signal>) {
        self.account.close();
        let drained = tokio::time::timeout(CLOSE_WAIT, async {
            while self.events.next().await.is_some() {}
        });
        match interrupts {
            Some(interrupts) => {
                tokio::select! {
                    _ = drained => {}
                    _ = interrupts.recv() => {}
                }
            }
            None => {
                let _ = drained.await;
            }
        }
    }
}

pub fn closed_message(error: Option<&GatewayError>) -> String {
    match error {
        Some(GatewayError::AuthenticationFailed) => {
            format!("Discord no longer accepts the stored token. {LOG_IN} to log in again.")
        }
        Some(err) => format!("The connection failed: {}", report(err)),
        None => "The connection closed.".to_owned(),
    }
}

fn fail(message: &str) -> ExitCode {
    eprintln!("{message}");
    ExitCode::FAILURE
}
