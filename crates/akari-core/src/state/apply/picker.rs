use std::sync::Arc;

use super::State;
use crate::emoji::{EmojiVersion, Query, SkinTone, UnicodeEmoji};
use crate::gateway::settings_proto::skin_tone_settings;
use crate::model::{ChannelId, EmojiId, GuildId, Permissions, PremiumType};
use crate::state::StoreEvent;
use crate::state::picker::{
    CustomEmoji, EmojiAccess, EmojiSection, Found, PickerEmoji, Source, ToneAsk,
};
#[cfg(test)]
use crate::state::picker::{ranked, unicode_matches};
use crate::state::reactions::ReactionEmoji;
use crate::state::settings::ServerListItem;
use crate::state::types::{GuildEmoji, TagEmoji};

// The official client's fill when fewer than three frequently used reactions may be used here.
const QUICK_DEFAULTS: [&str; 3] = ["💯", "😆", "💖"];
const QUICK: usize = 3;
// What the official client ranks as frequently used before the user's first reaction, in its
// order (desktop 0.0.425); kept in memory only, as there.
const STARTERS: [&str; 10] = ["💯", "👍", "👎", "❤️", "☝️", "👀", "😩", "😆", "✅", "❌"];

// What Discord's emoji filter for reactions asks (canary 671549).
pub(crate) struct Here {
    // `None` in a DM or group DM, where every server's emoji is another's.
    guild: Option<GuildId>,
    external: bool,
    nitro: bool,
}

impl State {
    pub(crate) fn emoji_here(&self, channel: ChannelId, now_millis: i64) -> Option<Here> {
        let place = self.entities.channels.get(&channel)?;
        let guild = place.guild_id;
        let external = guild.is_none()
            || self
                .permissions(channel, now_millis)
                .is_some_and(|permissions| permissions.contains(Permissions::USE_EXTERNAL_EMOJIS));
        // Any tier counts for emoji.
        let nitro = self
            .entities
            .current_user
            .as_ref()
            .is_some_and(|me| me.premium_type != PremiumType::None);
        Some(Here {
            guild,
            external,
            nitro,
        })
    }

    pub(crate) fn access_of(&self, here: &Here, guild: GuildId, emoji: &GuildEmoji) -> EmojiAccess {
        // What the picker hides goes first: an unavailable emoji there would only be noise.
        let other = here.guild != Some(guild);
        if other && here.guild.is_some() && !here.external {
            return EmojiAccess::External;
        }
        if !emoji.roles.is_empty()
            && !self
                .entities
                .members
                .get(&guild)
                .is_some_and(|member| member.roles.iter().any(|role| emoji.roles.contains(role)))
        {
            return EmojiAccess::RoleLocked;
        }
        if !emoji.available {
            return EmojiAccess::Unavailable;
        }
        if !here.nitro && (emoji.animated || (other && !emoji.managed)) {
            return EmojiAccess::NitroLocked;
        }
        EmojiAccess::Usable
    }

    pub(crate) fn emoji_access(
        &self,
        channel: ChannelId,
        emoji: EmojiId,
        now_millis: i64,
    ) -> Option<EmojiAccess> {
        let here = self.emoji_here(channel, now_millis)?;
        let (guild, found) = self.guild_emoji_ref(emoji)?;
        Some(self.access_of(&here, guild, found))
    }

    // A forum's default reaction names its custom emoji by ID alone; the request's path wants the
    // name, and the optimistic reaction wants whether it animates.
    pub(crate) fn name_custom_emoji(&self, emoji: &mut ReactionEmoji) {
        if let Some(id) = emoji.id
            && let Some((_, found)) = self.guild_emoji_ref(id)
        {
            if emoji.name.is_none() {
                emoji.name = Some(found.name.clone());
            }
            if !emoji.animated {
                emoji.animated = found.animated;
            }
        }
    }

    pub(crate) fn guild_emoji_ref(&self, emoji: EmojiId) -> Option<(GuildId, &GuildEmoji)> {
        self.entities.guilds.values().find_map(|guild| {
            let index = guild
                .emojis
                .binary_search_by_key(&emoji, |known| known.id)
                .ok()?;
            Some((guild.id, &guild.emojis[index]))
        })
    }

    // Matches the official client's `getUsableCustomEmojiById`: present in a joined guild and
    // either unrestricted or allowed by one of the current member's roles in that guild.
    pub(crate) fn usable_custom_emoji(&self, emoji: EmojiId) -> Option<&GuildEmoji> {
        let (guild, found) = self.guild_emoji_ref(emoji)?;
        if !found.roles.is_empty()
            && !self
                .entities
                .members
                .get(&guild)
                .is_some_and(|member| member.roles.iter().any(|role| found.roles.contains(role)))
        {
            return None;
        }
        Some(found)
    }

    pub(crate) fn forum_default_reaction(&self, forum: ChannelId) -> Option<ReactionEmoji> {
        let settings = self.entities.channels.get(&forum)?.forum.as_deref()?;
        match settings.default_reaction.as_ref()? {
            TagEmoji::Custom(id) => {
                let found = self.usable_custom_emoji(*id)?;
                Some(ReactionEmoji::custom(
                    *id,
                    Some(&found.name),
                    found.animated,
                ))
            }
            TagEmoji::Unicode(emoji) => Some(ReactionEmoji::unicode(emoji)),
        }
    }

    pub(crate) fn emoji_guilds(&self, here: &Here) -> Vec<GuildId> {
        if let Some(guild) = here.guild
            && !here.external
        {
            return self
                .entities
                .guilds
                .contains_key(&guild)
                .then_some(guild)
                .into_iter()
                .collect();
        }
        let rail = self
            .entities
            .server_list()
            .into_iter()
            .flat_map(|item| match item {
                ServerListItem::Guild(id) => vec![id],
                ServerListItem::Folder(folder) => folder.guilds.to_vec(),
            })
            .filter(|id| Some(*id) != here.guild);
        here.guild
            .into_iter()
            .chain(rail)
            .filter(|id| self.entities.guilds.contains_key(id))
            .collect()
    }

    pub(crate) fn custom_emoji_sections(
        &self,
        channel: ChannelId,
        now_millis: i64,
    ) -> Vec<EmojiSection> {
        let Some(here) = self.emoji_here(channel, now_millis) else {
            return Vec::new();
        };
        self.emoji_guilds(&here)
            .into_iter()
            .filter_map(|guild_id| {
                let guild = self.entities.guilds.get(&guild_id)?;
                let mut emojis: Vec<CustomEmoji> = guild
                    .emojis
                    .iter()
                    .filter_map(|emoji| {
                        let access = self.access_of(&here, guild_id, emoji);
                        access.listed().then(|| CustomEmoji {
                            guild_id,
                            emoji: emoji.clone(),
                            access,
                        })
                    })
                    .collect();
                // The official client's order: what the user may use first, each part by name,
                // capitals first.
                emojis.sort_by(|a, b| {
                    (!a.access.usable(), &a.emoji.name).cmp(&(!b.access.usable(), &b.emoji.name))
                });
                (!emojis.is_empty()).then_some(EmojiSection { guild_id, emojis })
            })
            .collect()
    }

    pub(crate) fn note_reaction(&mut self, emoji: &ReactionEmoji, now_millis: i64) {
        Arc::make_mut(&mut self.entities.settings.reaction_uses).note(emoji, now_millis);
    }

    // `None`: the picker doesn't offer it here, the store doesn't know it, or the host can't draw
    // it.
    fn picker_emoji(
        &self,
        here: Option<&Here>,
        emoji: &ReactionEmoji,
        newest: EmojiVersion,
        allow: impl Fn(EmojiAccess) -> bool,
    ) -> Option<PickerEmoji> {
        match emoji.id {
            Some(id) => {
                let (guild_id, found) = self.guild_emoji_ref(id)?;
                let access = self.access_of(here?, guild_id, found);
                allow(access).then(|| {
                    PickerEmoji::Custom(CustomEmoji {
                        guild_id,
                        emoji: found.clone(),
                        access,
                    })
                })
            }
            None => UnicodeEmoji::get(emoji.name.as_deref()?)
                .map(UnicodeEmoji::default_tone)
                .filter(|found| found.version() <= newest)
                .map(PickerEmoji::Unicode),
        }
    }

    pub(crate) fn recent_reactions(
        &self,
        channel: ChannelId,
        newest: EmojiVersion,
        now_millis: i64,
    ) -> Vec<PickerEmoji> {
        let here = self.emoji_here(channel, now_millis);
        let uses = &self.entities.settings.reaction_uses;
        if uses.uses().is_empty() {
            return STARTERS
                .iter()
                .filter_map(|emoji| {
                    self.picker_emoji(
                        here.as_ref(),
                        &ReactionEmoji::unicode(emoji),
                        newest,
                        EmojiAccess::offered,
                    )
                })
                .collect();
        }
        // Unlike a server's section, the official client's Frequently Used leaves out what nobody
        // can use.
        let mut recent: Vec<PickerEmoji> = uses
            .ranked(now_millis)
            .into_iter()
            .filter_map(|used| {
                self.picker_emoji(here.as_ref(), &used.emoji, newest, EmojiAccess::offered)
            })
            .collect();
        recent.sort_by_key(|emoji| !emoji.access().usable());
        recent
    }

    pub(crate) fn quick_reactions(
        &self,
        channel: ChannelId,
        newest: EmojiVersion,
        now_millis: i64,
    ) -> Vec<PickerEmoji> {
        let here = self.emoji_here(channel, now_millis);
        let uses = &self.entities.settings.reaction_uses;
        let mut quick = Vec::with_capacity(QUICK);
        if uses.uses().is_empty() {
            quick.extend(
                STARTERS
                    .iter()
                    .filter_map(|emoji| {
                        self.picker_emoji(
                            here.as_ref(),
                            &ReactionEmoji::unicode(emoji),
                            newest,
                            EmojiAccess::usable,
                        )
                    })
                    .take(QUICK),
            );
        } else {
            quick.extend(
                uses.ranked(now_millis)
                    .into_iter()
                    .filter_map(|used| {
                        self.picker_emoji(here.as_ref(), &used.emoji, newest, EmojiAccess::usable)
                    })
                    .take(QUICK),
            );
        }
        for emoji in QUICK_DEFAULTS
            .iter()
            .filter_map(|emoji| UnicodeEmoji::get(emoji))
            .filter(|emoji| emoji.version() <= newest)
        {
            let emoji = PickerEmoji::Unicode(emoji);
            if quick.len() < QUICK && !quick.contains(&emoji) {
                quick.push(emoji);
            }
        }
        quick
    }
}

impl State {
    pub(crate) fn skin_tone(&self) -> SkinTone {
        self.tone.wanted.unwrap_or(self.entities.settings.skin_tone)
    }

    pub(crate) fn tone_moved(&self, shown: SkinTone, events: &mut Vec<StoreEvent>) {
        if self.skin_tone() != shown {
            events.push(StoreEvent::SkinToneChanged);
        }
    }

    pub(crate) fn wish_skin_tone(&mut self, tone: SkinTone, events: &mut Vec<StoreEvent>) {
        let shown = self.skin_tone();
        // With a write on its way, Discord's tone may be about to change.
        self.tone.wanted = (self.tone.sending.is_some()
            || tone != self.entities.settings.skin_tone)
            .then_some(tone);
        self.tone_moved(shown, events);
    }

    // A pick that isn't Discord's tone, or that came while a write was on its way.
    pub(crate) fn skin_tone_waits(&self) -> bool {
        self.tone.wanted.is_some()
    }

    // `None` while a write is on its way, without a pick to send, and before this session's
    // settings are known.
    pub(crate) fn skin_tone_ask(&mut self, events: &mut Vec<StoreEvent>) -> Option<ToneAsk> {
        if self.tone.sending.is_some() {
            return None;
        }
        let tone = self.tone.wanted?;
        if tone == self.entities.settings.skin_tone {
            self.tone.wanted = None;
            return None;
        }
        let sent = self.entities.settings.text_and_images.as_deref()?;
        match skin_tone_settings(sent, tone.modifier()) {
            Ok(settings) => {
                self.tone.sending = Some(tone);
                Some(ToneAsk { tone, settings })
            }
            Err(err) => {
                tracing::warn!(error = %err, "skin tone not written");
                let shown = self.skin_tone();
                self.tone.wanted = None;
                self.tone_moved(shown, events);
                None
            }
        }
    }

    // A refusal shows Discord's tone again, unless the user picked another meanwhile.
    pub(crate) fn skin_tone_answered(
        &mut self,
        tone: SkinTone,
        saved: bool,
        events: &mut Vec<StoreEvent>,
    ) {
        let shown = self.skin_tone();
        self.tone.sending = None;
        if saved {
            self.entities.settings.skin_tone = tone;
        }
        if self.tone.wanted == Some(tone) {
            self.tone.wanted = None;
        }
        self.tone_moved(shown, events);
    }
}

impl State {
    // Apart from the Unicode matches so that the store's lock covers only the custom emoji.
    pub(crate) fn custom_matches(
        &self,
        channel: ChannelId,
        query: &Query,
        now_millis: i64,
    ) -> Vec<Found> {
        let Some(here) = self.emoji_here(channel, now_millis) else {
            return Vec::new();
        };
        let mut found = Vec::new();
        let mut bare = String::new();
        for (place, guild_id) in self.emoji_guilds(&here).into_iter().enumerate() {
            let Some(guild) = self.entities.guilds.get(&guild_id) else {
                continue;
            };
            let source = if here.guild == Some(guild_id) {
                Source::Here
            } else {
                Source::Elsewhere
            };
            for emoji in guild.emojis.iter() {
                let Some(rank) = query.rank_into(&emoji.name.to_lowercase(), &mut bare) else {
                    continue;
                };
                let access = self.access_of(&here, guild_id, emoji);
                if access.offered() {
                    found.push(Found {
                        emoji: PickerEmoji::Custom(CustomEmoji {
                            guild_id,
                            emoji: emoji.clone(),
                            access,
                        }),
                        rank,
                        source,
                        place,
                    });
                }
            }
        }
        found
    }

    #[cfg(test)]
    pub(crate) fn search_emoji(
        &self,
        channel: ChannelId,
        query: &str,
        newest: EmojiVersion,
        limit: usize,
        now_millis: i64,
    ) -> Vec<PickerEmoji> {
        let Some(query) = Query::new(query) else {
            return Vec::new();
        };
        let mut found = self.custom_matches(channel, &query, now_millis);
        found.extend(unicode_matches(&query, newest));
        ranked(found, limit)
    }
}
