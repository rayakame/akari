use serde::Deserialize;

use super::channel::Channel;
use super::double_option;
use super::guild::GuildMember;
use super::int_enum::int_enum;
use super::snowflake::{
    AttachmentMarker, ChannelMarker, EmojiMarker, GuildMarker, MessageMarker, RoleMarker,
    Snowflake, StickerMarker, UserMarker, WebhookMarker,
};
use super::timestamp::Timestamp;
use super::user::User;
use crate::lenient::{default_on_error, skip_invalid};

/// A message from REST or from MESSAGE_CREATE / MESSAGE_UPDATE.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Message {
    pub id: Snowflake<MessageMarker>,
    pub channel_id: Snowflake<ChannelMarker>,
    /// Only in gateway events, and only for guild messages.
    pub guild_id: Option<Snowflake<GuildMarker>>,
    /// Not a real user when `webhook_id` is set.
    pub author: User,
    /// The author's membership without `user`; only in gateway events for guild messages.
    pub member: Option<GuildMember>,
    #[serde(default)]
    pub content: String,
    pub timestamp: Timestamp,
    pub edited_timestamp: Option<Timestamp>,
    #[serde(default)]
    pub tts: bool,
    #[serde(default)]
    pub mention_everyone: bool,
    #[serde(default, deserialize_with = "skip_invalid")]
    pub mentions: Vec<User>,
    #[serde(default, deserialize_with = "skip_invalid")]
    pub mention_roles: Vec<Snowflake<RoleMarker>>,
    #[serde(default, deserialize_with = "skip_invalid")]
    pub attachments: Vec<Attachment>,
    #[serde(default, deserialize_with = "skip_invalid")]
    pub embeds: Vec<Embed>,
    #[serde(default, deserialize_with = "skip_invalid")]
    pub reactions: Vec<Reaction>,
    #[serde(default, deserialize_with = "skip_invalid")]
    pub sticker_items: Vec<StickerItem>,
    #[serde(default)]
    pub pinned: bool,
    pub webhook_id: Option<Snowflake<WebhookMarker>>,
    #[serde(rename = "type")]
    pub kind: MessageType,
    #[serde(default)]
    pub flags: u64,
    pub message_reference: Option<MessageReference>,
    /// `None` if Discord didn't include the referenced message, `Some(None)` if it was deleted.
    #[serde(default, deserialize_with = "double_option")]
    pub referenced_message: Option<Option<Box<Message>>>,
    /// The sender's deduplication value; Discord echoes it to the sender's sessions.
    #[serde(default, deserialize_with = "lenient_nonce")]
    pub nonce: Option<Nonce>,
    /// On a CALL message.
    #[serde(default, deserialize_with = "default_on_error")]
    pub call: Option<MessageCall>,
    /// On a ROLE_SUBSCRIPTION_PURCHASE message.
    #[serde(default, deserialize_with = "default_on_error")]
    pub role_subscription_data: Option<RoleSubscriptionData>,
    /// On a PURCHASE_NOTIFICATION message.
    #[serde(default, deserialize_with = "default_on_error")]
    pub purchase_notification: Option<PurchaseNotification>,
    /// Who added a bot, on the bot's USER_JOIN; undocumented, read by the official client.
    #[serde(default, deserialize_with = "default_on_error")]
    pub actor: Option<User>,
    /// The app of a rich presence activity, or the one a GUILD_APPLICATION_PREMIUM_SUBSCRIPTION
    /// upgraded.
    #[serde(default, deserialize_with = "default_on_error")]
    pub application: Option<MessageApplication>,
    /// The thread started from this message, with the user's thread member when joined.
    #[serde(default, deserialize_with = "default_on_error")]
    pub thread: Option<Box<Channel>>,
    #[serde(default, deserialize_with = "default_on_error")]
    pub poll: Option<MessagePoll>,
    /// On an app's message made by a command or a component.
    #[serde(default, deserialize_with = "default_on_error")]
    pub interaction_metadata: Option<InteractionMetadata>,
}

/// The interaction an app's message answers; Akari reads only who ran it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct InteractionMetadata {
    pub user: User,
}

/// A poll on a message; Akari reads only its question.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MessagePoll {
    pub question: PollMedia,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct PollMedia {
    #[serde(default)]
    pub text: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MessageApplication {
    pub name: String,
}

/// The call a CALL message records.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MessageCall {
    /// The recipients who joined it.
    #[serde(default, deserialize_with = "skip_invalid")]
    pub participants: Vec<Snowflake<UserMarker>>,
    /// `None` while the call runs.
    pub ended_timestamp: Option<Timestamp>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RoleSubscriptionData {
    pub tier_name: String,
    pub total_months_subscribed: u32,
    pub is_renewal: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PurchaseNotification {
    pub guild_product_purchase: Option<GuildProductPurchase>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct GuildProductPurchase {
    pub product_name: String,
}

/// A message nonce. Clients send a snowflake as a string; Discord also accepts integers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Nonce {
    Integer(u64),
    Text(String),
}

impl Nonce {
    /// The nonce as a snowflake, if it is one.
    pub fn as_u64(&self) -> Option<u64> {
        match self {
            Self::Integer(value) => Some(*value),
            Self::Text(text) => text.parse().ok(),
        }
    }
}

impl<'de> Deserialize<'de> for Nonce {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(NonceVisitor)
    }
}

// Other clients choose their own nonces; one Akari can't read mustn't drop the message.
fn lenient_nonce<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Nonce>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Shape {
        Nonce(Nonce),
        Other(serde::de::IgnoredAny),
    }
    Ok(match Option::<Shape>::deserialize(deserializer)? {
        Some(Shape::Nonce(nonce)) => Some(nonce),
        Some(Shape::Other(_)) | None => None,
    })
}

struct NonceVisitor;

impl serde::de::Visitor<'_> for NonceVisitor {
    type Value = Nonce;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("an integer or a string")
    }

    fn visit_u64<E: serde::de::Error>(self, value: u64) -> Result<Nonce, E> {
        Ok(Nonce::Integer(value))
    }

    fn visit_i64<E: serde::de::Error>(self, value: i64) -> Result<Nonce, E> {
        u64::try_from(value)
            .map(Nonce::Integer)
            .map_err(|_| E::invalid_value(serde::de::Unexpected::Signed(value), &self))
    }

    fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Nonce, E> {
        Ok(Nonce::Text(value.to_owned()))
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Attachment {
    pub id: Snowflake<AttachmentMarker>,
    pub filename: String,
    pub title: Option<String>,
    /// Alt text.
    pub description: Option<String>,
    pub content_type: Option<String>,
    /// Bytes.
    pub size: u64,
    pub url: String,
    pub proxy_url: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// A thumbhash to show while the file loads.
    pub placeholder: Option<String>,
    /// 1 for a thumbhash; later versions may be something else.
    pub placeholder_version: Option<u32>,
    /// Missing until Discord's explicit content scan looked at it.
    pub content_scan_version: Option<u32>,
    /// Voice messages only.
    pub duration_secs: Option<f64>,
    /// Voice messages only: base64-encoded samples.
    pub waveform: Option<String>,
    #[serde(default)]
    pub flags: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Embed {
    /// `rich`, `image`, `video`, `gifv`, `article`, `link` and others.
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub url: Option<String>,
    pub timestamp: Option<Timestamp>,
    pub color: Option<u32>,
    pub footer: Option<EmbedFooter>,
    pub image: Option<EmbedMedia>,
    pub thumbnail: Option<EmbedMedia>,
    pub video: Option<EmbedMedia>,
    pub provider: Option<EmbedProvider>,
    pub author: Option<EmbedAuthor>,
    #[serde(default)]
    pub fields: Vec<EmbedField>,
    #[serde(default)]
    pub flags: u64,
    /// Missing until Discord's explicit content scan looked at it.
    pub content_scan_version: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct EmbedMedia {
    pub url: String,
    pub proxy_url: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub content_type: Option<String>,
    pub placeholder: Option<String>,
    /// 1 for a thumbhash.
    pub placeholder_version: Option<u32>,
    /// Alt text.
    pub description: Option<String>,
    #[serde(default)]
    pub flags: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct EmbedProvider {
    pub name: Option<String>,
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct EmbedAuthor {
    pub name: String,
    pub url: Option<String>,
    pub icon_url: Option<String>,
    pub proxy_icon_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct EmbedFooter {
    pub text: String,
    pub icon_url: Option<String>,
    pub proxy_icon_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct EmbedField {
    pub name: String,
    pub value: String,
    #[serde(default)]
    pub inline: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Reaction {
    pub emoji: PartialEmoji,
    /// Normal and burst reactions together.
    #[serde(default, deserialize_with = "default_on_error")]
    pub count: u32,
    #[serde(default, deserialize_with = "default_on_error")]
    pub count_details: Option<ReactionCountDetails>,
    /// Whether the current user reacted normally.
    #[serde(default, deserialize_with = "default_on_error")]
    pub me: bool,
    /// Whether the current user burst-reacted.
    #[serde(default, deserialize_with = "default_on_error")]
    pub me_burst: bool,
    /// Hex colors such as `#f0ca59` for the burst animation.
    #[serde(default, deserialize_with = "default_on_error")]
    pub burst_colors: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct ReactionCountDetails {
    #[serde(default)]
    pub normal: u32,
    #[serde(default)]
    pub burst: u32,
}

int_enum! {
    /// Which of an emoji's two counts a reaction is in.
    #[derive(Default)]
    pub enum ReactionType {
        #[default]
        Normal = 0,
        /// A super reaction.
        Burst = 1,
    }
}

/// A Unicode emoji (no `id`) or a custom emoji. A deleted custom emoji has no `name`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PartialEmoji {
    pub id: Option<Snowflake<EmojiMarker>>,
    pub name: Option<String>,
    #[serde(default, deserialize_with = "default_on_error")]
    pub animated: bool,
}

/// The source of a reply, pin, crosspost, thread starter or forward.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MessageReference {
    #[serde(rename = "type", default)]
    pub kind: MessageReferenceType,
    pub message_id: Option<Snowflake<MessageMarker>>,
    pub channel_id: Option<Snowflake<ChannelMarker>>,
    pub guild_id: Option<Snowflake<GuildMarker>>,
}

/// A page of a channel's pins (`GET /channels/{id}/messages/pins`), the newest pin first. From
/// the code read of Discord's client, not observed.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct MessagePins {
    #[serde(deserialize_with = "skip_invalid")]
    pub items: Vec<MessagePin>,
    #[serde(default, deserialize_with = "default_on_error")]
    pub has_more: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct MessagePin {
    /// When the message was pinned; the page after asks for pins before the last one's.
    #[serde(default, deserialize_with = "default_on_error")]
    pub pinned_at: Option<Timestamp>,
    pub message: Message,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct StickerItem {
    pub id: Snowflake<StickerMarker>,
    pub name: String,
    pub format_type: StickerFormatType,
}

int_enum! {
    /// The kind of message. Everything but `Default` and `Reply` is rendered as a system
    /// message or a special layout.
    pub enum MessageType {
        Default = 0,
        RecipientAdd = 1,
        RecipientRemove = 2,
        Call = 3,
        ChannelNameChange = 4,
        ChannelIconChange = 5,
        ChannelPinnedMessage = 6,
        UserJoin = 7,
        PremiumGuildSubscription = 8,
        PremiumGuildSubscriptionTier1 = 9,
        PremiumGuildSubscriptionTier2 = 10,
        PremiumGuildSubscriptionTier3 = 11,
        ChannelFollowAdd = 12,
        GuildDiscoveryDisqualified = 14,
        GuildDiscoveryRequalified = 15,
        GuildDiscoveryGracePeriodInitialWarning = 16,
        GuildDiscoveryGracePeriodFinalWarning = 17,
        ThreadCreated = 18,
        Reply = 19,
        ChatInputCommand = 20,
        ThreadStarterMessage = 21,
        GuildInviteReminder = 22,
        ContextMenuCommand = 23,
        AutoModerationAction = 24,
        RoleSubscriptionPurchase = 25,
        InteractionPremiumUpsell = 26,
        StageStart = 27,
        StageEnd = 28,
        StageSpeaker = 29,
        StageRaiseHand = 30,
        StageTopic = 31,
        GuildApplicationPremiumSubscription = 32,
        PremiumReferral = 35,
        GuildIncidentAlertModeEnabled = 36,
        GuildIncidentAlertModeDisabled = 37,
        GuildIncidentReportRaid = 38,
        GuildIncidentReportFalseAlarm = 39,
        GuildDeadchatRevivePrompt = 40,
        CustomGift = 41,
        GuildGamingStatsPrompt = 42,
        PurchaseNotification = 44,
        PollResult = 46,
        Changelog = 47,
        NitroNotification = 48,
        ChannelLinkedToLobby = 49,
        GiftingPrompt = 50,
        InGameMessageNux = 51,
        GuildJoinRequestAcceptNotification = 52,
        GuildJoinRequestRejectNotification = 53,
        GuildJoinRequestWithdrawnNotification = 54,
        HdStreamingUpgraded = 55,
        ReportToModDeletedMessage = 58,
        ReportToModTimeoutUser = 59,
        ReportToModKickUser = 60,
        ReportToModBanUser = 61,
        ReportToModClosedReport = 62,
        PremiumGroupInvite = 64,
        VoiceSession = 65,
        GuildBoostUpsell = 66,
        FriendRequestAccepted = 67,
        MediaMentionMessage = 68,
    }
}

impl MessageType {
    // A person's message, every other type a system line: the official client's USER_MESSAGE
    // (module 448761, 0.0.427).
    pub(crate) fn is_user_message(self) -> bool {
        matches!(u16::from(self), 0 | 19 | 20 | 23 | 26 | 41 | 45 | 47 | 68)
    }
}

int_enum! {
    /// Whether a message reference is a reply-like link or a forward.
    #[derive(Default)]
    pub enum MessageReferenceType {
        #[default]
        Default = 0,
        Forward = 1,
    }
}

int_enum! {
    pub enum StickerFormatType {
        Png = 1,
        Apng = 2,
        Lottie = 3,
        Gif = 4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_users_message_is_one_of_the_official_clients_types() {
        let users: Vec<u16> = (0..=100)
            .filter(|kind| MessageType::from(*kind).is_user_message())
            .collect();

        assert_eq!(users, [0, 19, 20, 23, 26, 41, 45, 47, 68]);
    }
}
