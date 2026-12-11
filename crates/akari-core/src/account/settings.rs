use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;

use super::Account;
use super::deadlines::until;
use crate::emoji::SkinTone;
use crate::rest::{AccountRest, RequestError};
use crate::state::{Store, StoreEvent, Subscription};

const PRELOADED: u32 = 1;

/// Answered once no pick waits for its save.
pub(crate) type ToneFlush = oneshot::Sender<()>;

// A pick waits `wait` before it's saved, as the official client's does, and later picks join it.
// The write takes text_and_images as the store has it then, one write at a time, only after this
// session's READY.
pub(crate) async fn run_skin_tone_writes(
    store: Store,
    rest: Arc<AccountRest>,
    changes: Subscription,
    mut flushes: mpsc::UnboundedReceiver<ToneFlush>,
    wait: Duration,
    unauthorized: impl Fn() + Send + 'static,
) {
    // When the oldest pick that isn't on its way was made.
    let mut since: Option<Instant> = None;
    let mut flushing = Vec::new();
    loop {
        if flushing.is_empty() {
            tokio::select! {
                flush = flushes.recv() => match flush {
                    Some(flush) => flushing.push(flush),
                    None => return,
                },
                event = changes.next() => {
                    let Some(event) = event else {
                        return;
                    };
                    note_pick(&store, &event, &mut since);
                    continue;
                },
                () = until(since.map(|since| since + wait)) => {}
            }
        }
        // A pick before READY has nothing to be written over yet; READY starts its wait again.
        since = None;
        while let Some(ask) = store.skin_tone_ask() {
            let write = rest.patch_settings_proto(PRELOADED, &ask.settings);
            tokio::pin!(write);
            // Unread events would pile up while a rate limit holds the write.
            let written = loop {
                tokio::select! {
                    written = &mut write => break written,
                    event = changes.next() => {
                        let Some(event) = event else {
                            return;
                        };
                        note_pick(&store, &event, &mut since);
                    },
                    Some(flush) = flushes.recv() => flushing.push(flush),
                }
            };
            if let Err(err) = &written {
                if matches!(err, RequestError::Unauthorized) {
                    unauthorized();
                }
                tracing::warn!(outcome = err.kind(), "skin tone not saved");
            }
            store.skin_tone_answered(ask.tone, written.is_ok());
            if flushing.is_empty() {
                break;
            }
        }
        for flush in flushing.drain(..) {
            let _ = flush.send(());
        }
    }
}

fn note_pick(store: &Store, event: &StoreEvent, since: &mut Option<Instant>) {
    if matches!(event, StoreEvent::SkinToneChanged | StoreEvent::Ready) {
        *since = pick_since(*since, store.skin_tone_waits(), Instant::now());
    }
}

// A pick taken back ends the wait, so the next one waits its own.
fn pick_since(since: Option<Instant>, waits: bool, now: Instant) -> Option<Instant> {
    waits.then(|| since.unwrap_or(now))
}

impl Account {
    /// The skin tone for emoji of one person, which Discord keeps with the user's settings.
    /// [`Store::skin_tone`] has it at once (`SkinToneChanged`); it is saved 10 s later, as the
    /// official client saves it, with any later pick in that time, once this session's READY
    /// came, one write at a time. A refusal shows Discord's tone again.
    pub fn set_skin_tone(&self, tone: SkinTone) {
        self.shared.store.wish_skin_tone(tone);
    }

    /// Saves a pick still waiting for its save now, e.g. before the app quits, as the official
    /// client does when its window goes. Resolves once Discord answered, or at once with nothing
    /// to save.
    pub async fn flush_settings(&self) {
        let (flush, answered) = oneshot::channel();
        if self.shared.tone_flushes.send(flush).is_ok() {
            let _ = answered.await;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::time::Instant;

    use super::*;

    #[test]
    fn the_wait_counts_from_the_oldest_pick_that_still_waits() {
        let first = Instant::now();
        let later = first + Duration::from_secs(9);

        assert_eq!(pick_since(None, true, first), Some(first));
        assert_eq!(pick_since(Some(first), true, later), Some(first));
    }

    // Discord's Medium: Light, back to Medium, then Dark nine seconds later waits its own 10 s.
    #[test]
    fn a_pick_taken_back_ends_its_wait() {
        let first = Instant::now();
        let later = first + Duration::from_secs(9);

        let taken_back = pick_since(Some(first), false, first + Duration::from_secs(1));

        assert_eq!(taken_back, None);
        assert_eq!(pick_since(taken_back, true, later), Some(later));
    }
}
