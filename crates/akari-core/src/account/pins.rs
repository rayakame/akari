use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use super::{ACK_RETRY, Account, Shared};
use crate::RequestError;
use crate::model::{ChannelId, MessageId};
use crate::rest::Failure;
use crate::state::{PINS_PAGE, PinsAsk, PinsLoad, Store};

const TOO_MANY_PINS: u32 = 30003;
const UNKNOWN_MESSAGE: u32 = 10008;
const MISSING_ACCESS: u32 = 50001;
const MISSING_PERMISSIONS: u32 = 50013;
const NOT_PINNABLE_HERE: u32 = 50019;
const SYSTEM_MESSAGE: u32 = 50021;
const ARCHIVED_THREAD: u32 = 50083;
// The official client's read state retries: three tries, 2 s and then 4 s apart.
const ACK_TRIES: u32 = 3;

/// The most pins a channel has: the number the official client's alert names.
pub const PIN_LIMIT: u32 = 250;

/// Why a pin or an unpin didn't happen. The official client has an alert for each when pinning,
/// and one for every failure of an unpin.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PinError {
    /// The channel has as many pins as it may (30003): "The Pin Broke".
    #[error("the channel has {limit} pins already")]
    TooMany { limit: u32 },
    /// The thread is archived and couldn't be opened first (50083).
    #[error("the thread is archived")]
    Archived,
    /// System messages can't be pinned (50021).
    #[error("system messages can't be pinned")]
    SystemMessage,
    /// Messages can't be pinned in this channel (50019).
    #[error("messages can't be pinned in this channel")]
    WrongChannel,
    /// A missing permission or access (50001, 50013, any other 403).
    #[error("pinning isn't allowed here")]
    Forbidden,
    /// The message is gone (10008).
    #[error("the message is gone")]
    Gone,
    /// Anything else, also a refusal before asking (`InvalidRequest`); a `Discord` error has the
    /// message the official client's alert shows.
    #[error(transparent)]
    Request(RequestError),
}

impl From<RequestError> for PinError {
    fn from(err: RequestError) -> Self {
        match err {
            RequestError::Discord {
                code: TOO_MANY_PINS,
                ..
            } => Self::TooMany { limit: PIN_LIMIT },
            RequestError::Discord {
                code: ARCHIVED_THREAD,
                ..
            } => Self::Archived,
            RequestError::Discord {
                code: SYSTEM_MESSAGE,
                ..
            } => Self::SystemMessage,
            RequestError::Discord {
                code: NOT_PINNABLE_HERE,
                ..
            } => Self::WrongChannel,
            RequestError::Discord {
                code: UNKNOWN_MESSAGE,
                ..
            } => Self::Gone,
            RequestError::Discord {
                code: MISSING_ACCESS | MISSING_PERMISSIONS,
                ..
            }
            | RequestError::Discord { status: 403, .. } => Self::Forbidden,
            err => Self::Request(err),
        }
    }
}

// A page dropped before its answer, e.g. by a cancelled task, can be asked for again.
struct PendingPins<'a> {
    store: &'a Store,
    ask: Option<PinsAsk>,
}

impl Drop for PendingPins<'_> {
    fn drop(&mut self) {
        if let Some(ask) = self.ask.take() {
            self.store.abandon_pins(ask);
        }
    }
}

#[derive(Default)]
pub(super) struct PinAcks {
    active: Mutex<HashMap<ChannelId, bool>>,
    cancel: CancellationToken,
    #[cfg(test)]
    idle: tokio::sync::Notify,
}

impl PinAcks {
    pub(super) fn close(&self) {
        self.cancel.cancel();
        self.active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        #[cfg(test)]
        self.idle.notify_waiters();
    }

    fn claim(&self, channel: ChannelId) -> bool {
        if self.cancel.is_cancelled() {
            return false;
        }
        let mut active = self.active.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(again) = active.get_mut(&channel) {
            *again = true;
            false
        } else {
            active.insert(channel, false);
            true
        }
    }

    fn begin_attempt(&self, channel: ChannelId) {
        if let Some(again) = self
            .active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_mut(&channel)
        {
            *again = false;
        }
    }

    fn finish_or_repeat(&self, channel: ChannelId) -> bool {
        let mut active = self.active.lock().unwrap_or_else(PoisonError::into_inner);
        if self.cancel.is_cancelled() {
            active.remove(&channel);
            #[cfg(test)]
            if active.is_empty() {
                self.idle.notify_waiters();
            }
            return false;
        }
        if active.get(&channel).copied() == Some(true) {
            active.insert(channel, false);
            true
        } else {
            active.remove(&channel);
            #[cfg(test)]
            if active.is_empty() {
                self.idle.notify_waiters();
            }
            false
        }
    }

    fn release(&self, channel: ChannelId) {
        let mut active = self.active.lock().unwrap_or_else(PoisonError::into_inner);
        active.remove(&channel);
        #[cfg(test)]
        if active.is_empty() {
            self.idle.notify_waiters();
        }
    }

    #[cfg(test)]
    pub(super) async fn wait_idle(&self) {
        loop {
            let notified = self.idle.notified();
            if self
                .active
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_empty()
            {
                return;
            }
            notified.await;
        }
    }
}

struct PinAckGuard<'a> {
    acks: &'a PinAcks,
    channel: ChannelId,
    held: bool,
}

impl PinAckGuard<'_> {
    fn finish_or_repeat(&mut self) -> bool {
        self.held = self.acks.finish_or_repeat(self.channel);
        self.held
    }
}

impl Drop for PinAckGuard<'_> {
    fn drop(&mut self) {
        if self.held {
            self.acks.release(self.channel);
        }
    }
}

impl Shared {
    async fn load_pins(&self, channel: ChannelId, load: PinsLoad) -> Result<(), RequestError> {
        self.rest.usable()?;
        let Some(ask) = self.store.begin_pins(channel, load) else {
            return Ok(());
        };
        let mut pending = PendingPins {
            store: &self.store,
            ask: Some(ask),
        };
        let page = self.rest.list_pins(channel, ask.before, PINS_PAGE).await;
        let page = match page {
            Ok(page) => page,
            Err(err) => {
                tracing::debug!(
                    target: "akari_core::load",
                    channel_id = channel.get(),
                    first = ask.before.is_none(),
                    outcome = err.kind(),
                    "pins failed"
                );
                self.failed(&err);
                pending.ask = None;
                self.store.fail_pins(ask);
                return Err(err);
            }
        };
        let messages: Vec<_> = page.items.iter().map(|pin| pin.message.clone()).collect();
        self.prepare_page(&messages, &mut (Duration::ZERO, 0)).await;
        tracing::debug!(
            target: "akari_core::load",
            channel_id = channel.get(),
            first = ask.before.is_none(),
            pins = page.items.len(),
            more = page.has_more,
            "pins loaded"
        );
        pending.ask = None;
        self.store.finish_pins(ask, page);
        Ok(())
    }

    async fn change_pin(
        &self,
        channel: ChannelId,
        row: MessageId,
        pin: bool,
    ) -> Result<(), PinError> {
        self.rest.usable()?;
        let actions = self.store.message_actions(channel, row);
        let allowed = if pin { actions.pin } else { actions.unpin };
        let shown = self.store.shown_message(channel, row).filter(|_| allowed);
        let Some((channel, message)) = shown else {
            return Err(RequestError::InvalidRequest.into());
        };
        let changed = async {
            self.open_archived(channel).await?;
            if pin {
                self.rest.pin_message(channel, message).await
            } else {
                self.rest.unpin_message(channel, message).await
            }
        }
        .await;
        let changed = match changed {
            // Gone already: drop every stale copy from the store.
            Err(RequestError::Discord {
                code: UNKNOWN_MESSAGE,
                ..
            }) => {
                self.store.message_gone(channel, message);
                if pin { changed } else { Ok(()) }
            }
            changed => changed,
        };
        tracing::debug!(
            channel_id = channel.get(),
            message_id = message.get(),
            pin,
            outcome = changed
                .as_ref()
                .map_or_else(RequestError::kind, |()| "done"),
            "pin"
        );
        if let Err(err) = &changed {
            self.failed(err);
        }
        Ok(changed?)
    }

    async fn send_pins_ack(&self, channel: ChannelId) {
        let mut guard = PinAckGuard {
            acks: &self.pin_acks,
            channel,
            held: true,
        };
        loop {
            let mut wait = ACK_RETRY;
            let mut finished = false;
            for attempt in 1..=ACK_TRIES {
                if self.pin_acks.cancel.is_cancelled() {
                    return;
                }
                self.pin_acks.begin_attempt(channel);
                let result = tokio::select! {
                    biased;
                    () = self.pin_acks.cancel.cancelled() => return,
                    result = self.rest.ack_pins(channel) => result,
                };
                let retry_after = match result {
                    Ok(()) => {
                        tracing::debug!(target: "akari_core::acks", channel_id = channel.get(), "pins acked");
                        finished = true;
                        break;
                    }
                    Err(Failure::Held(held)) => Some(held),
                    Err(failure) => {
                        let err = RequestError::from(failure);
                        self.failed(&err);
                        match err {
                            RequestError::RateLimited { retry_after } => retry_after,
                            err if err.is_transient() => None,
                            err => {
                                tracing::debug!(
                                    target: "akari_core::acks",
                                    channel_id = channel.get(),
                                    outcome = err.kind(),
                                    "pins ack refused"
                                );
                                finished = true;
                                break;
                            }
                        }
                    }
                };
                if attempt == ACK_TRIES {
                    break;
                }
                let delay = wait.max(retry_after.unwrap_or_default());
                tokio::select! {
                    biased;
                    () = self.pin_acks.cancel.cancelled() => return,
                    () = tokio::time::sleep(delay) => {}
                }
                wait *= 2;
            }
            if !finished {
                tracing::warn!(
                    target: "akari_core::acks",
                    channel_id = channel.get(),
                    "pins ack given up"
                );
            }
            if !guard.finish_or_repeat() {
                return;
            }
        }
    }
}

impl Account {
    /// Asks for the first page of the channel's pins ([`Store::pins`]) where the list needs one;
    /// a failure leaves it `Failed` and is returned. Call it whenever the list shows `NotLoaded`.
    pub async fn load_pins(&self, channel: ChannelId) -> Result<(), RequestError> {
        self.shared.load_pins(channel, PinsLoad::First).await
    }

    /// Asks for the next page while [`PinsPage::has_more`](crate::state::PinsPage) says so, also
    /// after a failed one: after this connection's last pin, or the first page when none is left.
    pub async fn load_more_pins(&self, channel: ChannelId) -> Result<(), RequestError> {
        self.shared.load_pins(channel, PinsLoad::More).await
    }

    /// Pins the message the row shows, opening an archived thread first; the store changes with
    /// the gateway. Without `MessageActions::pin`: `Request(InvalidRequest)`, nothing asked.
    pub async fn pin(&self, channel: ChannelId, message: MessageId) -> Result<(), PinError> {
        self.shared.change_pin(channel, message, true).await
    }

    /// Unpins the message, as [`Account::pin`] pins it; also one only the pins list has.
    /// A message that is gone counts as unpinned. Needs `MessageActions::unpin`.
    pub async fn unpin(&self, channel: ChannelId, message: MessageId) -> Result<(), PinError> {
        self.shared.change_pin(channel, message, false).await
    }

    /// Acks the channel's pins while [`Store::pins_unread`] says so: the dot goes at once. Call it
    /// when the pins show, and again on `PinsUnreadChanged` while they do.
    pub fn ack_pins(&self, channel: ChannelId) {
        if self.shared.rest.usable().is_err() {
            return;
        }
        if !self.shared.store.ack_pins(channel) {
            return;
        }
        if !self.shared.pin_acks.claim(channel) {
            return;
        }
        let shared = Arc::clone(&self.shared);
        self.shared.runtime.spawn(async move {
            shared.send_pins_ack(channel).await;
        });
    }

    #[cfg(test)]
    pub(crate) async fn wait_pin_acks(&self) {
        self.shared.pin_acks.wait_idle().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ended_ack_task_leaves_the_next_ones_claim() {
        let acks = PinAcks::default();
        let channel = ChannelId::new(5);
        assert!(acks.claim(channel));
        let mut ending = PinAckGuard {
            acks: &acks,
            channel,
            held: true,
        };
        assert!(!ending.finish_or_repeat());
        assert!(acks.claim(channel));
        drop(ending);
        assert!(
            !acks.claim(channel),
            "a second ack task would run beside the one claimed last"
        );
    }
}
