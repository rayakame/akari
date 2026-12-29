use std::sync::Arc;
use std::time::Duration;

use super::{Account, Shared};
use crate::RequestError;
use crate::model::MessageId;
use crate::state::{MENTIONS_PAGE, MentionsAsk, MentionsFilter, MentionsLoad, Store};

// A page dropped before its answer, e.g. by a cancelled task, can be asked for again.
struct PendingMentions<'a> {
    store: &'a Store,
    ask: Option<MentionsAsk>,
}

impl Drop for PendingMentions<'_> {
    fn drop(&mut self) {
        if let Some(ask) = self.ask.take() {
            self.store.abandon_mentions(ask);
        }
    }
}

impl Shared {
    async fn load_mentions(&self, load: MentionsLoad) -> Result<(), RequestError> {
        self.rest.usable()?;
        let Some(ask) = self.store.begin_mentions(load) else {
            return Ok(());
        };
        let mut pending = PendingMentions {
            store: &self.store,
            ask: Some(ask),
        };
        let page = self
            .rest
            .list_mentions(ask.before, MENTIONS_PAGE, &ask.filter)
            .await;
        let page = match page {
            Ok(page) => page,
            Err(err) => {
                tracing::debug!(
                    target: "akari_core::load",
                    first = ask.before.is_none(),
                    outcome = err.kind(),
                    "mentions failed"
                );
                if matches!(err, RequestError::Closed) {
                    return Err(err);
                }
                self.failed(&err);
                pending.ask = None;
                self.store.fail_mentions(ask);
                return Err(err);
            }
        };
        self.prepare_page(&page.messages, &mut (Duration::ZERO, 0))
            .await;
        tracing::debug!(
            target: "akari_core::load",
            first = ask.before.is_none(),
            mentions = page.received,
            with_guild = page
                .messages
                .iter()
                .filter(|message| message.guild_id.is_some())
                .count(),
            "mentions loaded"
        );
        pending.ask = None;
        self.store
            .finish_mentions(ask, page.messages, page.received);
        Ok(())
    }
}

impl Account {
    /// Asks for the first page of the user's recent mentions ([`Store::mentions`]) when the list
    /// reads `NotLoaded` or its first page failed; otherwise returns at once. Call it whenever the
    /// inbox shows the list `NotLoaded`. A failure is returned; Discord's or the network's leaves
    /// the list `Failed`, a closed account's (`Closed`) leaves it as it was, and one of a request
    /// a new filter or session made stale leaves it as they set it.
    pub async fn load_mentions(&self) -> Result<(), RequestError> {
        self.shared.load_mentions(MentionsLoad::First).await
    }

    /// Asks for the next page while the inbox is open ([`Account::set_inbox_open`]) and
    /// [`MentionsPage::has_more`](crate::state::MentionsPage) says so, also after a failed one:
    /// before the oldest message the pages listed, or the first page when no page of this
    /// connection is listed.
    /// Returns at once otherwise: closed, the list would cut the page away.
    pub async fn load_more_mentions(&self) -> Result<(), RequestError> {
        self.shared.load_mentions(MentionsLoad::More).await
    }

    /// The inbox's ✓: the row goes at once and Discord's answer is returned; a refusal brings
    /// nothing back, as in the official client. The request goes on if the caller stops waiting.
    pub async fn remove_mention(&self, message: MessageId) -> Result<(), RequestError> {
        self.shared.store.remove_mention(message);
        self.shared.rest.usable()?;
        let shared = Arc::clone(&self.shared);
        let removal = self.shared.runtime.spawn(async move {
            let removed = shared.rest.delete_mention(message).await;
            if let Err(err) = &removed {
                tracing::debug!(outcome = err.kind(), "mention not removed");
                shared.failed(err);
            }
            removed
        });
        removal.await.unwrap_or(Err(RequestError::Closed))
    }

    /// The inbox's filter, which the host keeps on the device. Narrowing takes out the rows it
    /// excludes, widening keeps them; either way the list reads `NotLoaded` until the next first
    /// page.
    pub fn set_mentions_filter(&self, filter: MentionsFilter) {
        self.shared.store.set_mentions_filter(filter);
    }

    /// Whether the inbox shows: closed, the list keeps a page's worth, its newest rows.
    pub fn set_inbox_open(&self, open: bool) {
        self.shared.store.set_inbox_open(open);
    }
}
