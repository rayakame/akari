import Foundation

// A system message's banner: the official client's SystemMessageUtils.stringify (module 779014)
// with its en-US strings, then module 411238's fallbacks; not always what the list says.
extension NotificationText {
    /// `nil` where the client has no text, so nothing posts.
    static func system(_ message: Message, in context: Message.NoticeContext) -> String? {
        guard let text = stringified(message, in: context) else {
            return nil
        }
        return text.isEmpty ? fallback(of: message, in: context) : text
    }

    private static func stringified(_ message: Message, in context: Message.NoticeContext) -> String? {
        let name = context.name(of: message.author)
        switch message.kind {
        case .recipientAdd:
            return message.mentions.first.map { "\(name) added \(context.name(of: $0)) to the group." }
        case .recipientRemove:
            guard let other = message.mentions.first else {
                return nil
            }
            return other.id == message.author.id
                ? "\(name) left the group." : "\(name) removed \(context.name(of: other)) from the group."
        case .call:
            guard let call = message.call, !call.participants.contains(where: { $0 == context.currentUserId })
            else {
                return nil
            }
            return "\(name) started a call."
        case .channelNameChange:
            let what =
                switch context.place {
                case .forumPost: "post title"
                case .thread: "thread name"
                default: "channel name"
                }
            return "\(name) changed the \(what): \(message.content)"
        case .channelIconChange:
            return "\(name) changed the group icon."
        case .channelPinnedMessage:
            return "\(name) pinned a message to this channel."
        // The client's mobile welcomes and a bot's join: the list's words.
        case .userJoin:
            return message.notice(in: context)
        case .premiumGuildSubscription, .premiumGuildSubscriptionTier1, .premiumGuildSubscriptionTier2,
            .premiumGuildSubscriptionTier3:
            return "\(name) just boosted the server!"
        case .guildInviteReminder:
            return "Wondering who to invite? Start by inviting anyone who can help you build the server!"
        case .threadStarterMessage:
            return "\(name) started a thread, \"\(context.threadName ?? "")\""
        // Not stringify's: module 411238 words it before the content.
        case .premiumReferral:
            return "\(name) shared a Nitro trial with you!"
        case .roleSubscriptionPurchase:
            return subscription(name, message.roleSubscription, guild: context.guildName ?? "")
        case .purchaseNotification:
            return message.purchasedProduct.map { "\(name) has purchased \($0)!" }
        case .guildApplicationPremiumSubscription:
            let app = message.applicationName ?? "a deleted application"
            return "\(name) upgraded \(app) to premium for this server! 🎉"
        case .unknown(33), .unknown(34):
            let did = message.kind == .unknown(33) ? "added" : "removed"
            let app = message.applicationName.map { "the \($0) app" } ?? "a deleted application"
            return "\(name) \(did) \(app). See our help center for more info."
        case .autoModerationAction:
            guard let type = message.embedFields.first(where: { $0.name == "notification_type" })?.value
            else {
                return message.content
            }
            return context.guildName.map { guild in
                switch type {
                case "activity_alerts_enabled": "Activity alerts are now enabled in \(guild)"
                case "interaction_blocked": "App interaction blocked in \(guild)"
                default: "Unusual activity detected in \(guild)"
                }
            }
        case .guildIncidentAlertModeEnabled:
            return context.guildName.map {
                "\(name) enabled security actions for \($0) until \(hourAndMinute(message.content, in: context))"
            }
        case .guildIncidentAlertModeDisabled:
            return context.guildName.map { "\(name) disabled security actions for \($0)" }
        default:
            return message.content
        }
    }

    private static func subscription(_ name: String, _ data: RoleSubscription?, guild: String) -> String {
        let tier = data?.tierName ?? ""
        let months = Int(data?.totalMonthsSubscribed ?? 0)
        let renewal = data?.isRenewal == true
        guard months > 0 else {
            return renewal
                ? "\(name) renewed \(tier) in their \(guild) subscription!"
                : "\(name) joined \(tier) as a subscriber of \(guild)!"
        }
        return "\(name) \(renewal ? "renewed" : "joined") \(tier) and has been a subscriber of \(guild)"
            + " for \(months) \(months == 1 ? "month" : "months")!"
    }

    // JavaScript's toLocaleString with an hour and two-digit minutes.
    private static func hourAndMinute(_ content: String, in context: Message.NoticeContext) -> String {
        guard !content.isEmpty else {
            return ""
        }
        guard let end = Message.isoDate(content) else {
            return "Invalid Date"
        }
        let calendar = context.calendar ?? .current
        let style = Date.FormatStyle(
            locale: calendar.locale ?? .current, calendar: calendar, timeZone: calendar.timeZone)
        return end.formatted(style.hour().minute(.twoDigits))
    }

    private static func fallback(of message: Message, in context: Message.NoticeContext) -> String {
        if let embed = message.embeds.first {
            let title = embed.title?.text
            if let description = embed.description?.text {
                return title.map { "\($0) \(description)" } ?? description
            }
            if let title {
                return title
            }
            if let field = embed.fields.first {
                return "\(field.name.text) \(field.value.text)"
            }
        }
        if let attachment = message.attachments.first {
            return "Uploaded \(uploadName(attachment))"
        }
        // The client's text, the flagged message, is in an embed the core keeps to itself.
        if message.kind == .autoModerationAction {
            return message.notice(in: context) ?? ""
        }
        return ""
    }

    // Module 465856: the title keeps the file's extension; a leading dot starts none.
    private static func uploadName(_ attachment: Attachment) -> String {
        guard let title = attachment.title else {
            return attachment.filename
        }
        let dot = attachment.filename.lastIndex(of: ".").flatMap {
            $0 > attachment.filename.startIndex ? $0 : nil
        }
        return title + (dot.map { String(attachment.filename[$0...]) } ?? "")
    }
}
