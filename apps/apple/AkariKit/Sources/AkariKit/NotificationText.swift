import Foundation

/// A notification's body in the official client's words (`docs/protocol/notifications.md`).
public enum NotificationText {
    /// The banner's body; `nil` posts nothing, as for a system message without words. Its
    /// timestamps follow `context.calendar`.
    public static func body(of record: NotificationRecord, context: Message.NoticeContext) -> String? {
        switch record.body {
        case .forwarded:
            "Forwarded a message"
        case .sticker(let name):
            "Sent a sticker: \(name)"
        case .poll(let question):
            "[poll] \(question)"
        case .pollResult(let question):
            "The poll \(question) has closed"
        case .system:
            line(of: record.message, in: context)
        case .content(let text):
            flatten(text, times: times(context.calendar))
        case .embed(let text):
            text
        case .voiceMessage:
            "Sent a voice message"
        case .upload(let fileName):
            "Uploaded \(fileName)"
        case .empty:
            ""
        case .forumPost(let postName, let authorName):
            "\(postName) \u{2013} Posted by \(authorName)"
        }
    }

    /// The content's spans joined as the client's unparse writes a notification (module
    /// 451909): markdown as typed, names spelled out, each spoiler as "<spoiler>".
    static func flatten(_ text: RichText, times: TimestampText) -> String {
        let content = text.text as NSString
        var written = ""
        var spoiler: UInt16?
        for block in text.formatted.blocks {
            for span in block.spans {
                let hidden = span.spoiler ?? block.spoiler
                if let hidden {
                    if hidden != spoiler {
                        written += "<spoiler>"
                    }
                } else {
                    written += piece(span, of: content, times: times)
                }
                spoiler = hidden
            }
        }
        return written
    }

    private static func piece(_ span: TextSpan, of content: NSString, times: TimestampText)
        -> String
    {
        let source = text(of: content, span.start, span.end)
        switch span.kind {
        case .text(let start, let end):
            return text(of: content, start, end)
        case .code:
            return isolated(source)
        case .user(_, .known(let name)), .role(_, .known(let name), _):
            return isolated("@\(name)")
        case .channel(_, .known(let name), let kind):
            return isolated(channel(name, kind: kind))
        case .channel(_, .noAccess, _):
            return isolated("No Access")
        case .user, .role, .channel:
            return isolated(source)
        case .emoji(let name, _, _, _):
            return ":\(name):"
        case .timestamp(let seconds, let style):
            return times.text(seconds, style: style, now: Date())
        case .navigation:
            // The client keeps `<id:…>` by its name: a linked role's ID goes.
            let name = source.dropFirst("<id:".count).prefix { $0 != ":" && $0 != ">" }
            return "<id:\(name)>"
        case .break, .everyone, .here, .command:
            return source
        }
    }

    // Module 47167's names as a notification writes a channel mention.
    private static func channel(_ name: String, kind: ChannelType?) -> String {
        switch kind {
        case .guildText?, .guildNews?, .guildForum?, .guildMedia?:
            return "#\(name)"
        case .guildCategory?, .guildVoice?, .guildStageVoice?, .newsThread?, .publicThread?,
            .privateThread?:
            let escaped = name.replacingOccurrences(of: "\\", with: "\\\\")
                .replacingOccurrences(of: "\"", with: "\\\"")
            return "#\"\(escaped)\""
        case .dm?:
            return "@\(name)"
        default:
            return name
        }
    }

    // A call's line is the client's plain text: no words, so no banner, when the reader is in it
    // (module 779014).
    private static func line(of message: Message, in context: Message.NoticeContext) -> String? {
        if message.kind == .call {
            guard let call = message.call,
                !call.participants.contains(where: { $0 == context.currentUserId })
            else {
                return nil
            }
            return "\(context.name(of: message.author)) started a call."
        }
        guard let line = message.notice(in: context), !line.isEmpty else {
            return nil
        }
        return line
    }

    private static func times(_ calendar: Calendar?) -> TimestampText {
        let calendar = calendar ?? .current
        return TimestampText(
            locale: calendar.locale ?? .current, timeZone: calendar.timeZone, calendar: calendar)
    }

    private static func text(of content: NSString, _ start: UInt32, _ end: UInt32) -> String {
        let start = min(Int(start), content.length)
        let end = min(max(Int(end), start), content.length)
        return content.substring(with: NSRange(location: start, length: end - start))
    }

    // As the client's `az` (module 551639): first-strong isolates around a name.
    private static func isolated(_ text: String) -> String {
        "\u{2068}\(text)\u{2069}"
    }
}
