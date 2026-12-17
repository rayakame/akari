import Foundation
import Testing

@testable import AkariKit

// The banner's body in the official client's words (module 411238) and its notification text
// (module 451909's unparse), from the record the core keeps.
@MainActor
struct NotificationTextTests {
    let utc: Calendar = {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(identifier: "UTC")!
        calendar.locale = Locale(identifier: "en_US")
        return calendar
    }()

    var context: Message.NoticeContext {
        var context = Message.NoticeContext(currentUserId: id(1), place: .channel)
        context.calendar = utc
        return context
    }

    @Test
    func contentBecomesTheClientsPlainText() {
        let ray = SpanKind.user(id: id(2), name: .known(name: "Ray"))
        let wave = SpanKind.emoji(
            name: "wave", id: 8, animated: false, key: .emoji(emojiId: id(8), animated: false))
        let content = spanned([
            .text("**b** "), .span("<@2>", ray), .text(" "),
            .span("<@3>", .user(id: id(3), name: .missing)), .text(" "),
            .span("<@&4>", .role(id: id(4), name: .known(name: "Mods"), color: 0)), .text(" "),
            .span("<@&5>", .role(id: id(5), name: .missing, color: 0)), .text(" in "),
            .span("<#5>", .channel(id: id(5), name: .known(name: "general"), kind: .guildText)),
            .text(", "),
            .span(
                "<#6>",
                .channel(id: id(6), name: .known(name: #"say "hi" \o/"#), kind: .publicThread)),
            .text(", "),
            .span("<#7>", .channel(id: id(7), name: .known(name: "Lounge"), kind: .guildVoice)),
            .text(", "),
            .span("<#8>", .channel(id: id(8), name: .known(name: "Ray"), kind: .dm)), .text(", "),
            .span("<#9>", .channel(id: id(9), name: .known(name: "Pals"), kind: .groupDm)),
            .text(", "),
            .span("<#10>", .channel(id: id(10), name: .noAccess, kind: .guildText)), .text(", "),
            .span("<#11>", .channel(id: id(11), name: .missing, kind: nil)), .text(" "),
            .span("<:wave:8>", wave), .text(" at "),
            .span("<t:1700000000>", .timestamp(seconds: 1_700_000_000, style: .longDateShortTime)),
            .text(" "), .bare("||"), .text("a ", spoiler: 0), .span("<@2>", ray, spoiler: 0),
            .bare("||"), .text(" "), .bare("||"), .text("b", spoiler: 1), .bare("||"), .text(" "),
            .code("`<@1>`"), .text(" "),
            .span("<id:linked-roles:12>", .navigation(target: .linkedRoles(roleId: id(12)))),
            .text(" "), .span("<id:customize>", .navigation(target: .customize)),
            .span("\n", .break), .span("@everyone", .everyone),
        ])
        let at = TimestampText(locale: Locale(identifier: "en_US"), timeZone: utc.timeZone, calendar: utc)
            .text(1_700_000_000, style: .longDateShortTime, now: Date())

        #expect(
            NotificationText.flatten(content, times: times)
                == "**b** \(i("@Ray")) \(i("<@3>")) \(i("@Mods")) \(i("<@&5>")) in \(i("#general")), "
                + i(#"#"say \"hi\" \\o/""#) + ", \(i(#"#"Lounge""#)), \(i("@Ray")), \(i("Pals")), "
                + "\(i("No Access")), \(i("<#11>")) :wave: at \(at) <spoiler> <spoiler> "
                + "\(i("`<@1>`")) <id:linked-roles> <id:customize>\n@everyone")
        #expect(body(.content(text: content)) == NotificationText.flatten(content, times: times))
    }

    // A block wholly inside one spoiler carries it on the block, not on its spans.
    @Test
    func aSpoileredBlockIsOneSpoiler() {
        var content = spanned([.text("all of "), .text("it")])
        content.formatted.blocks[0].spoiler = 0

        #expect(NotificationText.flatten(content, times: times) == "<spoiler>")
    }

    // Module 551639 leaves an empty string bare instead of emitting an empty isolate pair.
    @Test
    func anEmptyChannelNameLeavesOutItsIsolates() {
        let content = spanned([
            .text("in "),
            .span("<#9>", .channel(id: id(9), name: .known(name: ""), kind: .groupDm)),
            .text("!"),
        ])

        #expect(NotificationText.flatten(content, times: times) == "in !")
    }

    // Module 451909 -> module 47167 renders a DM channel mention without a known recipient as "???".
    @Test
    func aDmMentionWithoutAKnownRecipientReadsQuestionMarks() {
        let content = spanned([
            .text("see "),
            .span("<#8>", .channel(id: id(8), name: .missing, kind: .dm)),
        ])

        #expect(NotificationText.flatten(content, times: times) == "see \(i("???"))")
    }

    @Test
    func bodiesUseTheClientsWords() {
        #expect(body(.forwarded) == "Forwarded a message")
        #expect(body(.sticker(name: "wave")) == "Sent a sticker: wave")
        #expect(body(.poll(question: "Lunch?")) == "[poll] Lunch?")
        #expect(body(.pollResult(question: "Lunch?")) == "The poll Lunch? has closed")
        #expect(body(.voiceMessage) == "Sent a voice message")
        #expect(body(.upload(fileName: "cat.png")) == "Uploaded cat.png")
        #expect(body(.embed(text: "**Title** text")) == "**Title** text")
        #expect(body(.forumPost(postName: "Ideas", authorName: "ray")) == "Ideas - Posted by ray", "en-US")
        #expect(body(.empty) == "", "a banner with its title alone")
    }

    // SystemMessageUtils.stringify (module 779014), not the list's lines.
    @Test
    func aSystemMessageReadsAsTheClientsBanner() {
        let mira = user(3, name: "Mira")
        #expect(system(.channelPinnedMessage) == "Ray pinned a message to this channel.")
        #expect(system(.channelNameChange, content: "Fun", in: .groupDM) == "Ray changed the channel name: Fun")
        #expect(system(.channelNameChange, content: "X", in: .thread) == "Ray changed the thread name: X")
        #expect(system(.channelNameChange, content: "Q3", in: .forumPost) == "Ray changed the post title: Q3")
        #expect(system(.channelNameChange, content: "lab", in: .channel) == "Ray changed the channel name: lab")
        #expect(system(.channelIconChange, in: .groupDM) == "Ray changed the group icon.")
        #expect(system(.premiumGuildSubscription, content: "3") == "Ray just boosted the server!")
        for tier in [MessageType.premiumGuildSubscriptionTier1, .premiumGuildSubscriptionTier2, .premiumGuildSubscriptionTier3] {
            #expect(system(tier, guildName: "Lab") == "Ray just boosted the server!")
        }
        #expect(system(.recipientAdd, mentions: [mira], in: .thread) == "Ray added Mira to the group.")
        #expect(system(.recipientRemove, mentions: [mira], in: .thread) == "Ray removed Mira from the group.")
        #expect(system(.recipientRemove, mentions: [user(2, name: "Ray")], in: .groupDM) == "Ray left the group.")
        #expect(
            system(.guildInviteReminder)
                == "Wondering who to invite? Start by inviting anyone who can help you build the server!")
        #expect(system(.threadStarterMessage, threadName: "plans") == #"Ray started a thread, "plans""#)
        #expect(system(.premiumReferral) == "Ray shared a Nitro trial with you!")
        #expect(system(.userJoin) == "Ray just slid into the server.", "the mobile welcomes, as the list's")
        #expect(system(.threadCreated, content: "plans", threadName: "renamed") == "plans", "its content")
        #expect(system(.stageStart, content: "Q&A") == "Q&A")
        #expect(system(.unknown(69), content: "now playing") == "now playing")
    }

    @Test
    func aSystemMessageWithoutTheClientsTextPostsNothing() {
        #expect(system(.recipientAdd, in: .thread) == nil, "no one added")
        #expect(system(.recipientRemove, in: .groupDM) == nil)
        // A call's line is none for one the reader is in.
        let running = MessageCall(participants: [id(2)], endedTimestamp: nil)
        #expect(system(.call, call: running) == "Ray started a call.")
        #expect(system(.call, call: MessageCall(participants: [id(2), id(1)], endedTimestamp: nil)) == nil)
        #expect(system(.call) == nil)
        #expect(system(.purchaseNotification) == nil, "without its product")
        #expect(system(.guildIncidentAlertModeDisabled) == nil, "without its server")
    }

    @Test
    func aServersPurchasesAndAppsReadAsTheClientsBanner() {
        var purchase = message(500, by: user(2, name: "Ray"), kind: .purchaseNotification)
        purchase.purchasedProduct = "Hat"
        #expect(body(.system, of: purchase) == "Ray has purchased Hat!")

        func subscription(months: UInt32, renewal: Bool) -> String? {
            var bought = message(500, by: user(2, name: "Ray"), kind: .roleSubscriptionPurchase)
            bought.roleSubscription = RoleSubscription(
                tierName: "Gold", totalMonthsSubscribed: months, isRenewal: renewal)
            return body(.system, of: bought, guildName: "Lab")
        }
        #expect(subscription(months: 0, renewal: false) == "Ray joined Gold as a subscriber of Lab!")
        #expect(subscription(months: 0, renewal: true) == "Ray renewed Gold in their Lab subscription!")
        #expect(
            subscription(months: 1, renewal: false)
                == "Ray joined Gold and has been a subscriber of Lab for 1 month!")
        #expect(
            subscription(months: 3, renewal: true)
                == "Ray renewed Gold and has been a subscriber of Lab for 3 months!")

        func app(_ kind: MessageType, _ name: String?) -> String? {
            var added = message(500, by: user(2, name: "Ray"), kind: kind)
            added.applicationName = name
            return body(.system, of: added)
        }
        #expect(
            app(.guildApplicationPremiumSubscription, "Bot")
                == "Ray upgraded Bot to premium for this server! 🎉")
        #expect(
            app(.guildApplicationPremiumSubscription, nil)
                == "Ray upgraded a deleted application to premium for this server! 🎉")
        #expect(app(.unknown(33), "Bot") == "Ray added the Bot app. See our help center for more info.")
        #expect(
            app(.unknown(33), nil) == "Ray added a deleted application. See our help center for more info.")
        #expect(app(.unknown(34), "Bot") == "Ray removed the Bot app. See our help center for more info.")
        #expect(
            app(.unknown(34), nil)
                == "Ray removed a deleted application. See our help center for more info.")
    }

    @Test
    func securityActionsNameTheServerAndTheirEndsHourAndMinute() {
        let end = "2026-12-14T15:00:00.000000+00:00"
        var german = utc
        // Akari's English on a German Mac: the platform's format, as for every time.
        german.locale = Locale(identifier: "en_DE")
        var context = context
        context.calendar = german
        context.guildName = "Lab"
        let enabled = message(500, by: user(2, name: "Ray"), content: end, kind: .guildIncidentAlertModeEnabled)
        #expect(
            NotificationText.body(of: notification(500, body: .system, of: enabled), context: context)
                == "Ray enabled security actions for Lab until 15:00")
        #expect(
            system(.guildIncidentAlertModeEnabled, content: "", guildName: "Lab")
                == "Ray enabled security actions for Lab until ")
        #expect(
            system(.guildIncidentAlertModeEnabled, content: "soon", guildName: "Lab")
                == "Ray enabled security actions for Lab until Invalid Date")
        #expect(system(.guildIncidentAlertModeEnabled, content: end) == nil, "without its server")
        #expect(
            system(.guildIncidentAlertModeDisabled, guildName: "Lab")
                == "Ray disabled security actions for Lab")
    }

    @Test
    func anAutoModAlertReadsAsItsNotification() {
        func alert(_ type: String?, guildName: String? = "Lab") -> String? {
            let fields = type.map { [EmbedField(name: "notification_type", value: $0)] } ?? []
            let shown = message(500, by: user(2, name: "Ray"), content: "", kind: .autoModerationAction, fields: fields)
            return body(.system, of: shown, guildName: guildName)
        }
        #expect(alert("activity_alerts_enabled") == "Activity alerts are now enabled in Lab")
        #expect(alert("interaction_blocked") == "App interaction blocked in Lab")
        #expect(alert("raid") == "Unusual activity detected in Lab")
        #expect(alert("raid", guildName: nil) == nil)

        // The client shows the flagged message's text from an embed the core doesn't hand over.
        var flagged = message(500, by: user(2, name: "Ray"), content: "", kind: .autoModerationAction,
            fields: [EmbedField(name: "decision_outcome", value: "blocked")])
        #expect(body(.system, of: flagged) == "AutoMod has blocked a message in unknown-channel")
        flagged.content = "said so"
        #expect(body(.system, of: flagged) == "said so")
    }

    // Module 411238: an empty text gives way to the first embed's, then the first upload, then
    // the title alone.
    @Test
    func aSystemMessageWithoutTextFallsBackAsTheClients() {
        var shown = message(500, by: user(2, name: "Ray"), content: "", kind: .guildDiscoveryRequalified)
        #expect(body(.system, of: shown) == "", "a banner with its title alone")

        shown.attachments = [upload("notes.txt", title: "Notes")]
        #expect(body(.system, of: shown) == "Uploaded Notes.txt")
        shown.attachments = [upload(".env", title: "Settings")]
        #expect(body(.system, of: shown) == "Uploaded Settings", "a leading dot starts no extension")
        shown.attachments = [upload("notes.txt", title: nil)]
        #expect(body(.system, of: shown) == "Uploaded notes.txt")

        shown.embeds = [embed(fields: [("Status", "listed")])]
        #expect(body(.system, of: shown) == "Status listed")
        shown.embeds = [embed(title: "Listed", fields: [("Status", "listed")])]
        #expect(body(.system, of: shown) == "Listed")
        shown.embeds = [embed(description: "again", fields: [("Status", "listed")])]
        #expect(body(.system, of: shown) == "again")
        shown.embeds = [embed(title: "Listed", description: "again")]
        #expect(body(.system, of: shown) == "Listed again")
    }

    func system(
        _ kind: MessageType, content: String = "", mentions: [User] = [], call: MessageCall? = nil,
        in place: Message.NoticeContext.Place = .channel, guildName: String? = nil,
        threadName: String? = nil
    ) -> String? {
        let shown = message(
            500, by: user(2, name: "Ray"), content: content, kind: kind, mentions: mentions, call: call)
        return body(.system, of: shown, in: place, guildName: guildName, threadName: threadName)
    }

    func body(
        _ rule: NotificationBody, of shown: Message = message(500, by: user(2, name: "Ray")),
        in place: Message.NoticeContext.Place = .channel,
        guildName: String? = nil, threadName: String? = nil
    ) -> String? {
        var context = context
        context.place = place
        context.guildName = guildName
        context.threadName = threadName
        return NotificationText.body(of: notification(500, body: rule, of: shown), context: context)
    }

    func upload(_ filename: String, title: String?) -> AkariFFI.Attachment {
        AkariFFI.Attachment(
            id: id(1), filename: filename, title: title, description: nil, contentType: nil, size: 1,
            kind: .file, width: 0, height: 0, placeholder: nil, spoiler: false, animated: false,
            key: .attachment(channelId: id(10), messageId: id(500), attachmentId: id(1)), display: .file,
            cover: nil)
    }

    func embed(title: String? = nil, description: String? = nil, fields: [(String, String)] = []) -> Embed {
        let text = { (raw: String) in RichText(text: raw, formatted: formattedText(content: raw)) }
        return Embed(
            index: 0, kind: .rich, inline: false, color: nil, url: nil, provider: nil, author: nil,
            title: title.map(text), description: description.map(text),
            fields: fields.map { EmbedFieldText(name: text($0.0), value: text($0.1), inline: false) },
            media: [], video: nil, thumbnail: nil, footer: nil, tall: false, cover: nil)
    }

    var times: TimestampText {
        TimestampText(locale: Locale(identifier: "en_US"), timeZone: utc.timeZone, calendar: utc)
    }

    func i(_ text: String) -> String {
        "\u{2068}\(text)\u{2069}"
    }
}

// A piece of content and how the notification rules parse it.
enum ContentPiece {
    case text(String, spoiler: UInt16? = nil)
    // With its backticks; the kind's range is the code alone.
    case code(String)
    case span(String, SpanKind, spoiler: UInt16? = nil)
    // In the content but in no span, like a spoiler's bars.
    case bare(String)
}

// The content as `Store.notification` gives it: the pieces' text, their spans at UTF-16 offsets.
func spanned(_ pieces: [ContentPiece]) -> RichText {
    var text = ""
    var spans: [TextSpan] = []
    func add(_ source: String, spoiler: UInt16?, kind: (UInt32, UInt32) -> SpanKind) {
        let start = UInt32(text.utf16.count)
        text += source
        let end = UInt32(text.utf16.count)
        spans.append(
            TextSpan(
                kind: kind(start, end), bold: false, italic: false, underline: false, strike: false,
                spoiler: spoiler, link: nil, start: start, end: end))
    }
    for piece in pieces {
        switch piece {
        case .text(let source, let spoiler):
            add(source, spoiler: spoiler) { .text(start: $0, end: $1) }
        case .code(let source):
            add(source, spoiler: nil) { .code(start: $0 + 1, end: $1 - 1) }
        case .span(let source, let kind, let spoiler):
            add(source, spoiler: spoiler) { _, _ in kind }
        case .bare(let source):
            text += source
        }
    }
    let block = TextBlock(
        kind: .paragraph, containers: [], spoiler: nil, spans: spans, start: 0,
        end: UInt32(text.utf16.count))
    return RichText(text: text, formatted: FormattedText(blocks: [block], links: [], jumbo: false))
}
