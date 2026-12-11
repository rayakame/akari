use super::State;
use crate::model::{self, ChannelId, Timestamp};
use crate::state::events::StoreEvent;
use crate::state::windows::{PinsAsk, PinsLoad, PinsPage};

impl State {
    pub(crate) fn pins(&self, channel: ChannelId) -> PinsPage {
        self.windows.pins(channel, self.last_pin(channel))
    }

    pub(crate) fn wants_pins(&self, channel: ChannelId, load: PinsLoad) -> bool {
        self.entities.channels.get(&channel).is_some_and(|stored| {
            self.windows
                .wants_pins(channel, load, stored.last_pin_timestamp)
        })
    }

    pub(crate) fn begin_pins(
        &mut self,
        channel: ChannelId,
        load: PinsLoad,
        events: &mut Vec<StoreEvent>,
    ) -> Option<PinsAsk> {
        let last_pin = self.entities.channels.get(&channel)?.last_pin_timestamp;
        self.windows.begin_pins(channel, load, last_pin, events)
    }

    pub(crate) fn finish_pins(
        &mut self,
        ask: PinsAsk,
        page: model::MessagePins,
        events: &mut Vec<StoreEvent>,
    ) {
        if !self.windows.pins_asked(&ask) {
            return;
        }
        if self.windows.pins_missed_overflow(&ask) {
            self.windows.fail_pins(ask, events);
            return;
        }
        // As a history page does: a pinned message that started a thread brings it.
        let threads: Vec<model::Channel> = page
            .items
            .iter()
            .filter(|pin| pin.message.channel_id == ask.channel)
            .filter_map(|pin| pin.message.thread.as_deref().cloned())
            .collect();
        for thread in threads {
            self.put_thread(thread, events);
        }
        let channel = ask.channel;
        let wire_reactions = self.snapshot_wire_reactions(
            channel,
            page.items
                .iter()
                .filter(|pin| pin.message.channel_id == channel)
                .map(|pin| (pin.message.id, pin.message.reactions.as_slice())),
        );
        let items = page
            .items
            .into_iter()
            .map(|mut pin| {
                pin.message.pinned = true;
                (self.edits.admit(pin.message), pin.pinned_at)
            })
            .collect();
        let kept =
            self.windows
                .finish_pins(ask, items, page.has_more, &self.entities.users, events);
        if !wire_reactions.is_empty() {
            self.reconcile_reacting_after_pins(channel, &wire_reactions, &kept, events);
        }
        self.settle(self.now_millis(), events);
    }

    pub(crate) fn fail_pins(&mut self, ask: PinsAsk, events: &mut Vec<StoreEvent>) {
        self.windows.fail_pins(ask, events);
    }

    pub(crate) fn abandon_pins(&mut self, ask: PinsAsk, events: &mut Vec<StoreEvent>) {
        self.windows.abandon_pins(ask, events);
    }

    // The official client's popout acks only while the dot shows, up to the newest pin.
    pub(crate) fn ack_pins(&mut self, channel: ChannelId, events: &mut Vec<StoreEvent>) -> bool {
        let now = Timestamp::from_unix_millis(self.now_millis());
        let newest = self
            .entities
            .channels
            .get(&channel)
            .and_then(|stored| stored.last_pin_timestamp);
        let Some(newest) = newest.filter(|_| self.entities.pins_unread(channel, now)) else {
            return false;
        };
        self.changing_pins(channel, events, |state| {
            state.entities.read_states.ack_pins(channel, newest);
        });
        true
    }

    pub(super) fn name_pin(&mut self, channel: ChannelId, events: &mut Vec<StoreEvent>) {
        let last_pin = self.last_pin(channel);
        self.windows.name_pin(channel, last_pin, events);
    }

    // Which loaded lists read `NotLoaded` for a pin they lack.
    pub(super) fn lists_behind(&self) -> Vec<(ChannelId, bool)> {
        self.windows
            .pins_channels()
            .map(|channel| (channel, self.list_behind(channel)))
            .collect()
    }

    pub(super) fn list_behind(&self, channel: ChannelId) -> bool {
        self.windows.reads_behind(channel, self.last_pin(channel))
    }

    // Whatever brought a newer pin time (a pins update, a channel or passive update, a thread
    // object in a request's answer), the open list asks again only when told.
    pub(super) fn tell_lists_behind(
        &self,
        before: impl IntoIterator<Item = (ChannelId, bool)>,
        events: &mut Vec<StoreEvent>,
    ) {
        for (channel, was) in before {
            if self.list_behind(channel) == was {
                continue;
            }
            let told = events.iter().any(
                |event| matches!(event, StoreEvent::PinsChanged { channel_id } if *channel_id == channel),
            );
            if !told {
                events.push(StoreEvent::PinsChanged {
                    channel_id: channel,
                });
            }
        }
    }

    pub(super) fn last_pin(&self, channel: ChannelId) -> Option<Timestamp> {
        self.entities
            .channels
            .get(&channel)
            .and_then(|stored| stored.last_pin_timestamp)
    }
}
