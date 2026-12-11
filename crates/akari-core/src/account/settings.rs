use std::sync::Arc;

use super::Account;
use crate::emoji::SkinTone;
use crate::rest::{AccountRest, RequestError};
use crate::state::{Store, StoreEvent, Subscription};

const PRELOADED: u32 = 1;

// The skin tone goes to Discord's settings at once (the official client waits 10 s), one write
// at a time, the newest pick next; only after this session's READY.
pub(crate) async fn run_skin_tone_writes(
    store: Store,
    rest: Arc<AccountRest>,
    changes: Subscription,
    unauthorized: impl Fn() + Send + 'static,
) {
    loop {
        match changes.next().await {
            None => return,
            Some(event) if wakes(&event) => {}
            Some(_) => continue,
        }
        while let Some(ask) = store.skin_tone_ask() {
            let write = rest.patch_settings_proto(PRELOADED, &ask.settings);
            tokio::pin!(write);
            // Unread events would pile up while a rate limit holds the write.
            let written = loop {
                tokio::select! {
                    written = &mut write => break written,
                    event = changes.next() => if event.is_none() {
                        return;
                    },
                }
            };
            if let Err(err) = &written {
                if matches!(err, RequestError::Unauthorized) {
                    unauthorized();
                }
                tracing::warn!(outcome = err.kind(), "skin tone not saved");
            }
            store.skin_tone_answered(ask.tone, written.is_ok());
        }
    }
}

fn wakes(event: &StoreEvent) -> bool {
    matches!(event, StoreEvent::SkinToneChanged | StoreEvent::Ready)
}

impl Account {
    /// The skin tone for emoji of one person, which Discord keeps with the user's settings.
    /// [`Store::skin_tone`] has it at once (`SkinToneChanged`); it is saved once this session's
    /// READY came, one write at a time, the newest pick last. A refusal shows Discord's tone
    /// again.
    pub fn set_skin_tone(&self, tone: SkinTone) {
        self.shared.store.wish_skin_tone(tone);
    }
}
