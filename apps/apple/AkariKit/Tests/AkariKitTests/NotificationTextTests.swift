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

    func body(_ rule: NotificationBody, of shown: Message = message(500, by: user(2, name: "Ray")))
        -> String?
    {
        NotificationText.body(of: notification(500, body: rule, of: shown), context: context)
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

    @Test
    func bodiesUseTheClientsWords() {
        #expect(body(.forwarded) == "Forwarded a message")
        #expect(body(.sticker(name: "wave")) == "Sent a sticker: wave")
        #expect(body(.poll(question: "Lunch?")) == "[poll] Lunch?")
        #expect(body(.pollResult(question: "Lunch?")) == "The poll Lunch? has closed")
        #expect(body(.voiceMessage) == "Sent a voice message")
        #expect(body(.upload(fileName: "cat.png")) == "Uploaded cat.png")
        #expect(body(.embed(text: "**Title** text")) == "**Title** text")
        #expect(body(.forumPost(postName: "Ideas", authorName: "ray")) == "Ideas \u{2013} Posted by ray")
        #expect(body(.empty) == "", "a banner with its title alone")
    }

    @Test
    func aSystemLineIsWordedAsTheListWordsItAndOneWithoutWordsPostsNothing() {
        let ray = user(2, name: "Ray")
        let pin = message(500, by: ray, kind: .channelPinnedMessage)
        #expect(body(.system, of: pin) == pin.notice(in: context))
        #expect(body(.system, of: pin) == "Ray pinned a message to this channel. See all pinned messages.")

        // The client words a call as its plain text does: none for one the reader is in.
        let running = MessageCall(participants: [id(2)], endedTimestamp: nil)
        #expect(body(.system, of: message(500, by: ray, kind: .call, call: running)) == "Ray started a call.")
        let joined = MessageCall(participants: [id(2), id(1)], endedTimestamp: nil)
        #expect(body(.system, of: message(500, by: ray, kind: .call, call: joined)) == nil)
        #expect(body(.system, of: message(500, by: ray, kind: .call)) == nil)

        #expect(body(.system, of: message(500, by: ray, kind: .guildInviteReminder)) == nil)
        #expect(body(.system, of: message(500, by: ray)) == nil, "not a system message")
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
