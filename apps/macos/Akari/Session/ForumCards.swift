import AkariKit
import AppKit
import SwiftUI

/// The forum page's measures, from Discord's CSS (canary 653948) and, for the list, as Chris's
/// comparison measured it (2026-10-31).
enum ForumMeasures {
    static let inset: CGFloat = 16
    static let galleryInset: CGFloat = 24
    static let top: CGFloat = 20
    static let radius: CGFloat = 12
    static let control: CGFloat = 32
    static let cardGap: CGFloat = 16
    /// From Sort & View to the first card.
    static let barBottom: CGFloat = 19
    /// A list card's padding above its title and below its footer, its 1 pt border included.
    static let cardPadding: CGFloat = 13
    static let bottom: CGFloat = 24
    static let thumbnail: CGFloat = 72
    static let placeholderHeight: CGFloat = 102
    static let olderHeight: CGFloat = 40
    static let galleryGap: CGFloat = 16
    static let columnMin: CGFloat = 320
    static let columnMax: CGFloat = 450
    // Discord loads the next page within 200 of the list's bottom.
    static let loadDistance: CGFloat = 200

    /// Discord's masonry columns for the gallery's width: one of 320 up to 320, else as many as
    /// lie between 450- and 320-wide ones, sharing the width with 16 between them.
    static func columns(width: CGFloat) -> (count: Int, width: CGFloat) {
        guard width > columnMin else {
            return (1, columnMin)
        }
        let wide = width / columnMax
        let count = max(Int((wide + (width / columnMin - wide) / 2).rounded(.down)), 1)
        return (count, (width - galleryGap * CGFloat(count - 1)) / CGFloat(count))
    }

    /// A gallery card: its 60 header, the media at 2:3 (16:9 in a media channel) inside its 12
    /// margins and border, 24, and the 36 footer.
    static func galleryCardHeight(width: CGFloat, media: Bool = false) -> CGFloat {
        60 + ((width - 24 - 2) * (media ? 9 / 16 : 2 / 3)).rounded(.up) + 24 + 36
    }

    /// As many placeholder cards as fill the window below Discord's 200 of header, 118 each.
    static func placeholderCards(height: CGFloat) -> Int {
        max(Int(((height - 200) / 118).rounded()), 1)
    }

    /// What the page's content gets of `size`: legacy scrollers take their width from it.
    static func content(_ size: CGSize) -> CGSize {
        guard NSScroller.preferredScrollerStyle == .legacy else {
            return size
        }
        let scroller = NSScroller.scrollerWidth(for: .regular, scrollerStyle: .legacy)
        return CGSize(width: size.width - scroller, height: size.height)
    }
}

/// A post's card in the list: its tags, title, first message and count, the first media at the
/// right. A button, opened with the hand, as Discord's cards.
struct ForumListCard: View {
    let card: ForumModel.Card
    let filter: Set<TagId>
    var opened = false
    var now: Date?
    var react: (ForumModel.Card.Reaction) -> Void = { _ in }
    let open: () -> Void
    @State private var hovered = false
    @Environment(\.placeholders) private var placeholders

    var body: some View {
        Button(action: open) {
            HStack(alignment: .top, spacing: 0) {
                VStack(alignment: .leading, spacing: 0) {
                    if card.pinned || !card.tags.isEmpty {
                        ForumCardTags(card: card, filter: filter)
                            .padding(.bottom, 8)
                    }
                    title
                        .font(TypeScale.forumTitle.font)
                        .foregroundStyle(Color(nsColor: card.unread ? Palette.textStrong : Palette.textMuted))
                        .multilineTextAlignment(.leading)
                        .padding(.bottom, 6)
                    ForumCardMessage(preview: card.preview, unread: card.unread)
                        .frame(height: TypeScale.forumMessage.line)
                        .padding(.bottom, 8)
                    ForumCardFooter(card: card, now: now)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                if let media = card.media.first {
                    ForumThumbnail(media: media, placeholders: placeholders)
                        .frame(width: ForumMeasures.thumbnail, height: ForumMeasures.thumbnail)
                        .padding(.leading, 12)
                }
            }
            .padding(.vertical, ForumMeasures.cardPadding)
            .padding(.horizontal, 10)
        }
        .buttonStyle(ForumCardStyle(hovered: hovered, opened: opened))
        .onHover { hovered = $0 }
        .environment(\.rowHovered, hovered)
        .background(CursorArea(.pointingHand))
        .accessibilityLabel(ForumListCard.label(card))
        // Over the card, not in its label: a button inside a button gets no clicks.
        .overlay(alignment: .bottomLeading) {
            if let reaction = card.reaction {
                ForumCardReaction(reaction: reaction) { react(reaction) }
                    .padding(.leading, 10)
                    .padding(.bottom, ForumMeasures.cardPadding)
            }
        }
    }

    // Discord's title: the pill in the text after it, and at its right once the two lines are
    // full (its "taller than 60").
    @ViewBuilder private var title: some View {
        if card.isNew {
            UpTo(height: 2.5 * TypeScale.forumTitle.line) {
                ViewThatFits(in: .vertical) {
                    inlineTitle
                    HStack(alignment: .top, spacing: ForumNewBadge.gap) {
                        Text(card.title)
                            .lineLimit(2)
                            .frame(maxWidth: .infinity, alignment: .leading)
                        ForumNewBadge()
                            .padding(.top, TypeScale.size(4))
                    }
                }
            }
        } else {
            Text(card.title)
                .lineLimit(2)
        }
    }

    private var inlineTitle: Text {
        let space = (" " as NSString).size(withAttributes: [.font: TypeScale.forumTitle.nsFont]).width
        // The pill in the badge's own font: under the title's, its offset would deepen the line.
        let pill = Text(Image(nsImage: ForumNewBadge.pill))
            .font(TypeScale.forumBadge.font)
            .baselineOffset(ForumNewBadge.inlineOffset)
        // A word joiner in the title's font: a line holding only the pill is a title line.
        return Text("\(Text(card.title))\(Text(" ").kerning(ForumNewBadge.gap - space))\(pill)\u{2060}")
    }

    /// "Post {title}, {count} message(s)", as Discord's, and whether it's unread or new.
    static func label(_ card: ForumModel.Card) -> String {
        "Post \(card.title), \(card.count) \(card.count == "1" ? "message" : "messages")"
            + (card.unread ? ", unread" : "") + (card.isNew ? ", new" : "")
            + (card.newCount.map { ", \($0) new messages" } ?? "")
    }
}

/// The card's look: base-low under a subtle border, raised with the stronger border and a
/// shadow while hovered, darker while pressed.
struct ForumCardStyle: ButtonStyle {
    let hovered: Bool
    var opened = false
    var radius = ForumMeasures.radius
    var border = Palette.borderSubtle

    func makeBody(configuration: Configuration) -> some View {
        let shape = RoundedRectangle(cornerRadius: radius)
        let fill =
            configuration.isPressed || opened
            ? Palette.surfaceHigher : hovered ? Palette.surfaceHigh : Palette.panel
        return configuration.label
            .background(Color(nsColor: fill), in: shape)
            .overlay {
                shape.strokeBorder(
                    Color(nsColor: hovered ? Palette.borderNormal : border),
                    lineWidth: 1)
            }
            .shadow(color: .black.opacity(hovered ? 0.16 : 0), radius: 2, y: 1)
            .contentShape(shape)
    }
}

// Offers its content at most `height` and takes the size the content then has.
private struct UpTo: Layout {
    let height: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        subviews.first?.sizeThatFits(ProposedViewSize(width: proposal.width, height: height)) ?? .zero
    }

    func placeSubviews(
        in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()
    ) {
        subviews.first?.place(
            at: bounds.origin, proposal: ProposedViewSize(width: bounds.width, height: height))
    }
}

/// Discord's NEW badge on a post made since the forum was last read: a round pill 16 tall with 8
/// inside, white 12 semibold capitals on its blurple, the same in both themes.
struct ForumNewBadge: View {
    static let fill = NSColor(hex: "#5966f2")
    static let text = "NEW"
    /// From the title to the pill.
    static let gap = TypeScale.size(8)
    private static let height = TypeScale.size(16)
    private static let padding = TypeScale.size(8)

    var body: some View {
        Image(nsImage: Self.pill)
            .accessibilityHidden(true)
    }

    // Where the pill's text lies above its bottom: centered by the font's own line.
    private static var baseline: CGFloat {
        let font = TypeScale.forumBadge.nsFont
        return (height - (font.ascender - font.descender)) / 2 - font.descender
    }

    /// The pill as a picture, for a line of text and beside one.
    static let pill: NSImage = {
        let label = NSAttributedString(
            string: text, attributes: [.font: TypeScale.forumBadge.nsFont, .foregroundColor: NSColor.white])
        let width = label.size().width
        let size = NSSize(width: width.rounded(.up) + 2 * padding, height: height)
        return NSImage(size: size, flipped: false) { rect in
            fill.setFill()
            NSBezierPath(roundedRect: rect, xRadius: height / 2, yRadius: height / 2).fill()
            label.draw(with: NSRect(x: rect.midX - width / 2, y: baseline, width: width, height: 0))
            return true
        }
    }()

    /// Discord's `top: -2px`: the pill's text sits 2 above the line's baseline.
    static let inlineOffset = TypeScale.size(2) - baseline
}

/// The pinned badge, then the first three tags and "+N" for the rest (named in its tooltip).
struct ForumCardTags: View {
    let card: ForumModel.Card
    let filter: Set<TagId>
    /// Over the gallery's media: opaque pills.
    var onMedia = false

    static let shown = 3

    var body: some View {
        HStack(spacing: 8) {
            if card.pinned {
                Circle()
                    .fill(Color(nsColor: Palette.brand))
                    .frame(width: 22, height: 22)
                    .overlay {
                        Image(systemName: "pin.fill")
                            .font(.system(size: 11, weight: .semibold))
                            .foregroundStyle(.white)
                    }
                    .help("Pinned")
                    .accessibilityLabel("Pinned")
            }
            ForEach(card.tags.prefix(Self.shown), id: \.id) { tag in
                ForumTagPill(
                    tag: tag, size: .small,
                    look: filter.contains(tag.id) ? .inFilter : onMedia ? .onMedia : .onCard)
            }
            if card.tags.count > Self.shown {
                let rest = card.tags.dropFirst(Self.shown)
                Text("+\(rest.count)")
                    .font(TypeScale.forumTagSmall.font)
                    .foregroundStyle(Color(nsColor: Palette.interactiveText))
                    .padding(.horizontal, 8)
                    .frame(height: 24)
                    .background(Color(nsColor: Palette.backgroundModNormal), in: Capsule())
                    .help(rest.map(\.name).joined(separator: ", "))
            }
        }
        .frame(height: 24)
    }
}

/// A tag's pill: 32 in the bar (12 inside), 24 on a card (8 inside), its emoji before its name.
struct ForumTagPill: View {
    enum Size {
        case medium, small

        var height: CGFloat { self == .medium ? 32 : 24 }
        var padding: CGFloat { self == .medium ? 12 : 8 }
        var emoji: CGFloat { self == .medium ? 14 : 12 }
        var style: TextStyle { self == .medium ? TypeScale.forumTag : TypeScale.forumTagSmall }
    }

    enum Look {
        /// In the bar, out of the filter.
        case idle
        /// In the bar and the filter: the brand's tint and border.
        case selected
        /// On a card.
        case onCard
        /// On a card, in the filter: the lowest background.
        case inFilter
        /// Over a gallery card's media: `surface-high`, opaque.
        case onMedia
    }

    let tag: ForumTag
    var size = Size.medium
    var look = Look.idle
    var hovered = false

    /// The pill's width for `tag`, as it lays out.
    static func width(_ tag: ForumTag, size: Size = .medium) -> CGFloat {
        let name = (tag.name as NSString).size(withAttributes: [.font: size.style.nsFont]).width
        let emoji: CGFloat =
            switch tag.emoji {
            case .unicode(let text)?:
                (text as NSString).size(withAttributes: [.font: NSFont.systemFont(ofSize: size.emoji)])
                    .width + 6
            case .custom?: size.emoji + 6
            case nil: 0
            }
        return (name + emoji).rounded(.up) + 2 * size.padding
    }

    var body: some View {
        HStack(spacing: 0) {
            if let emoji = tag.emoji {
                TagEmojiView(emoji: emoji, size: size.emoji)
                    .padding(.trailing, 6)
            }
            Text(tag.name)
                .font(size.style.font)
                .lineLimit(1)
        }
        .foregroundStyle(Color(nsColor: look == .selected ? Palette.mentionText : text))
        .padding(.horizontal, size.padding)
        .frame(height: size.height)
        .background(fill, in: Capsule())
        .overlay {
            Capsule().strokeBorder(
                Color(nsColor: look == .selected ? Palette.brand : Palette.borderSubtle),
                lineWidth: 1)
        }
    }

    private var text: NSColor {
        hovered ? Palette.interactiveTextActive : Palette.interactiveText
    }

    private var fill: Color {
        switch look {
        case .selected: Color(nsColor: Palette.brand).opacity(0.15)
        case .inFilter: Color(nsColor: Palette.baseLowest)
        case .onMedia: Color(nsColor: Palette.surfaceHigh)
        case .idle, .onCard:
            Color(nsColor: hovered ? Palette.backgroundModStrong : Palette.backgroundModNormal)
        }
    }
}

/// A tag's emoji: Unicode as text, a custom one from the image tier.
struct TagEmojiView: View {
    let emoji: TagEmoji
    let size: CGFloat

    var body: some View {
        switch emoji {
        case .unicode(let text):
            Text(text)
                .font(.system(size: size))
        case .custom(_, _, _, let key):
            RemoteImage(key: key, place: .emoji, fit: .contain)
                .frame(width: size, height: size)
        }
    }
}

/// "Ray: hello", the first message on one line; Discord's words without one. An unread post's
/// author is strong and its message the default text, a read one's both muted.
struct ForumCardMessage: View {
    let preview: ForumModel.Card.Preview
    var unread = false

    static let deleted = "Original message was deleted"
    /// The message's text size, as the author's beside it.
    static let size = TypeScale.forumMessage.size
    /// Discord's emoji in the line: 18 high.
    static let emojiSide = TypeScale.size(18)

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 0) {
            switch preview {
            case .message(let message, let author):
                Text(author + ":")
                    .font(TypeScale.forumAuthor.font)
                    .foregroundStyle(Color(nsColor: unread ? Palette.textStrong : Palette.textMuted))
                    .fixedSize()
                Group {
                    if let placeholder = ThreadBox.placeholder(for: message) {
                        Text(placeholder).italic()
                    } else {
                        PreviewLine(
                            text: Self.line(of: message, unread: unread),
                            font: .systemFont(ofSize: Self.size),
                            lineHeight: TypeScale.forumMessage.line)
                    }
                }
                .font(TypeScale.forumMessage.font)
                .padding(.leading, 4)
            case .deleted:
                Text(Self.deleted)
                    .font(TypeScale.forumMessage.font)
            case .loading:
                Color.clear
            }
        }
        .foregroundStyle(Color(nsColor: unread ? Palette.textDefault : Palette.textMuted))
        .lineLimit(1)
        .truncationMode(.tail)
    }

    /// The first message as the card's line shows it, in the card's color.
    static func line(of message: Message, unread: Bool = false) -> NSAttributedString {
        let times = TimestampText(locale: .current, timeZone: .current, calendar: .current)
        let built = NSMutableAttributedString(
            attributedString: ThreadBoxView.content(
                MessageText.build(message, revealed: [], now: Date(), times: times).text, size: size,
                emojiSide: emojiSide))
        // The text takes the card's color; mentions and links keep theirs.
        let text = unread ? Palette.textDefault : Palette.textMuted
        let whole = NSRange(location: 0, length: built.length)
        built.enumerateAttribute(.foregroundColor, in: whole) { value, range, _ in
            if let color = value as? NSColor,
                color == Palette.textDefault || color == Palette.textStrong
            {
                built.addAttribute(.foregroundColor, value: text, range: range)
            }
        }
        return built
    }

    /// The gallery card's fading text, of several lines: no image layers, emoji by name.
    static func content(of message: Message, unread: Bool = false) -> Text {
        if let placeholder = ThreadBox.placeholder(for: message) {
            return Text(placeholder).italic()
        }
        let named = fading(of: message, unread: unread)
        let attributed =
            (try? AttributedString(named, including: \.appKit)) ?? AttributedString(named.string)
        return Text(attributed)
    }

    static func fading(of message: Message, unread: Bool = false) -> NSAttributedString {
        ThreadBoxView.named(line(of: message, unread: unread))
    }
}

/// A card's one reaction: the first message's most used, or the forum's default without a
/// number. A click reacts or takes the user's reaction back, where the user may.
struct ForumCardReaction: View {
    static let height: CGFloat = 20

    let reaction: ForumModel.Card.Reaction
    var react: () -> Void = {}
    @State private var hovered = false

    var body: some View {
        Button(action: react) {
            HStack(spacing: 4) {
                ReactionEmojiView(emoji: reaction.emoji, side: 14, hovered: hovered)
                if reaction.count > 0 {
                    Text(reaction.count.formatted())
                        .font(TypeScale.forumFooter.font)
                        .monospacedDigit()
                        .foregroundStyle(
                            Color(nsColor: reaction.mine ? Palette.reactionMineText : Palette.textDefault))
                }
            }
            .padding(.horizontal, 6)
            .frame(height: Self.height)
            .background(
                Color(nsColor: reaction.mine ? Palette.reactionMine : fill),
                in: RoundedRectangle(cornerRadius: 6)
            )
            .overlay {
                if reaction.mine {
                    RoundedRectangle(cornerRadius: 6).strokeBorder(Color(nsColor: Palette.brand), lineWidth: 1)
                }
            }
            .contentShape(RoundedRectangle(cornerRadius: 6))
        }
        .buttonStyle(.plain)
        .disabled(!reaction.toggles)
        .overlay {
            if !reaction.toggles {
                ReadOnlyClickAbsorber(help: reaction.name)
                    .accessibilityHidden(true)
            }
        }
        .onHover { hovered = $0 }
        .background(CursorArea(reaction.toggles ? .pointingHand : .operationNotAllowed))
        .help(reaction.name)
        .accessibilityLabel(Self.label(of: reaction))
    }

    private var fill: NSColor {
        hovered && reaction.toggles ? Palette.interactiveBackgroundActive : Palette.hoverBackground
    }

    static func label(of reaction: ForumModel.Card.Reaction) -> String {
        let spoken = ReactionPill.spokenName(of: reaction.emoji)
        if reaction.count == 0 {
            return "\(spoken), press to react"
        }
        let reactions = reaction.count == 1 ? "1 reaction" : "\(reaction.count) reactions"
        return "\(spoken), \(reactions)"
    }

    // Pure-SwiftUI sizing spacer matching the chip's layout without mounting live AppKit views.
    static func placeholder(count: UInt32) -> some View {
        HStack(spacing: 4) {
            Color.clear.frame(width: 14, height: 14)
            if count > 0 {
                Text(count.formatted())
                    .font(TypeScale.forumFooter.font)
                    .monospacedDigit()
            }
        }
        .padding(.horizontal, 6)
        .frame(height: Self.height)
        .hidden()
        .accessibilityHidden(true)
    }
}

// Discord stops a read-only chip's click before the card under it opens the post.
private struct ReadOnlyClickAbsorber: NSViewRepresentable {
    let help: String

    final class View: NSView {
        override func isAccessibilityElement() -> Bool { false }
        override func mouseDown(with event: NSEvent) {}
        override func mouseUp(with event: NSEvent) {}
    }

    func makeNSView(context: Context) -> View {
        let view = View()
        view.toolTip = help
        return view
    }

    func updateNSView(_ view: View, context: Context) {
        view.toolTip = help
    }
}

/// The message count, "•" and the time; its tooltip says when the post was made.
struct ForumCardFooter: View {
    let card: ForumModel.Card
    var now: Date?

    var body: some View {
        HStack(spacing: 8) {
            // Its place; the chip that takes clicks lies over the card.
            if let reaction = card.reaction {
                ForumCardReaction.placeholder(count: reaction.count)
            }
            ForumCardCount(count: card.count, size: 14, newCount: card.newCount)
            Text("\u{2022}")
                .foregroundStyle(Color(nsColor: Palette.borderSubtle))
            ForumTime(date: card.time, now: now)
                .font(TypeScale.forumTime.font)
                .foregroundStyle(Color(nsColor: Palette.textDefault))
                .help("Posted \(card.created.formatted(date: .complete, time: .shortened))")
        }
        .frame(height: 20)
    }
}

struct ForumCardCount: View {
    static let symbol = "bubble.left.fill"

    let count: String
    let size: CGFloat
    var muted = false
    /// "3" for "(3 New)" after the count, in the brand's text color.
    var newCount: String?

    /// "(3 New)", "(1+ New)", "(25+ New)", as Discord words them.
    static func new(_ count: String) -> String {
        "(\(count) New)"
    }

    var body: some View {
        // With new messages the gallery's count is as bright as the list's.
        let dim = muted && newCount == nil
        HStack(spacing: 4) {
            Image(systemName: Self.symbol)
                .font(.system(size: size - 2))
                .foregroundStyle(Color(nsColor: dim ? Palette.textMuted : Palette.textDefault))
            Text(count)
                .font(TypeScale.forumFooter.font)
                .foregroundStyle(Color(nsColor: dim ? Palette.interactiveText : Palette.textDefault))
            if let newCount {
                Text(Self.new(newCount))
                    .font(TypeScale.forumNewCount.font)
                    .foregroundStyle(Color(nsColor: Palette.textBrand))
            }
        }
        .accessibilityElement(children: .combine)
    }
}

/// "5m ago", "3h ago", "2d ago", ">30d ago", then the date; `prefix` for the gallery's "Posted".
struct ForumTime: View {
    let date: Date
    var now: Date?
    var prefix = ""

    var body: some View {
        if let now {
            Text(prefix + ThreadBox.relativeTime(since: date, now: now, locale: .current).text)
        } else {
            TimelineView(.periodic(from: .now, by: 60)) { context in
                Text(
                    prefix
                        + ThreadBox.relativeTime(since: date, now: context.date, locale: .current)
                        .text)
            }
        }
    }
}

/// A card's media, filling the box it's given: covered media shows only its placeholder and the
/// eye, where Discord blurs it.
struct ForumThumbnail: View {
    let media: Attachment
    let placeholders: PlaceholderCache?
    var radius: CGFloat = 8

    var body: some View {
        Color(nsColor: Palette.backgroundModMuted)
            .overlay {
                if let blurred = media.placeholder.flatMap({ placeholders?.image($0) }) {
                    Image(decorative: blurred, scale: 1)
                        .resizable()
                        .scaledToFill()
                }
            }
            .overlay {
                if media.cover == nil {
                    RemoteImage(key: media.key, place: .gif, fit: .cover)
                } else {
                    Image(systemName: "eye.slash.fill")
                        .font(.system(size: 18))
                        .foregroundStyle(.white)
                        .shadow(radius: 2)
                }
            }
            .overlay {
                if media.kind == .video {
                    Image(systemName: "play.fill")
                        .font(.system(size: 14))
                        .foregroundStyle(.white)
                        .padding(6)
                        .background(.black.opacity(0.6), in: Circle())
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: radius))
            .accessibilityHidden(true)
    }
}

/// A media channel's tile: the image whole, with Discord's high shadow, over a veiled blurred
/// cover of itself, for which Akari takes the image's placeholder.
struct ForumMediaTile: View {
    let media: Attachment
    let placeholders: PlaceholderCache?

    static let veil = Color(red: 28 / 255, green: 27 / 255, blue: 37 / 255)

    var body: some View {
        Self.veil
            .overlay {
                if let blurred = media.placeholder.flatMap({ placeholders?.image($0) }) {
                    Image(decorative: blurred, scale: 1)
                        .resizable()
                        .scaledToFill()
                        .scaleEffect(1.5)
                }
            }
            .overlay(Self.veil.opacity(0.9))
            .overlay {
                if media.cover == nil {
                    image
                        .shadow(color: .black.opacity(0.24), radius: 12, y: 12)
                } else {
                    Image(systemName: "eye.slash.fill")
                        .font(.system(size: 18))
                        .foregroundStyle(.white)
                        .shadow(radius: 2)
                }
            }
            .overlay {
                if media.kind == .video {
                    Image(systemName: "play.fill")
                        .font(.system(size: 14))
                        .foregroundStyle(.white)
                        .padding(6)
                        .background(.black.opacity(0.6), in: Circle())
                }
            }
            .clipped()
            .accessibilityHidden(true)
    }

    @ViewBuilder private var image: some View {
        if media.width > 0, media.height > 0 {
            RemoteImage(key: media.key, place: .gif, fit: .cover)
                .aspectRatio(CGFloat(media.width) / CGFloat(media.height), contentMode: .fit)
        } else {
            RemoteImage(key: media.key, place: .gif, fit: .contain)
        }
    }
}

/// A post's card in the gallery: author and age, the title, the media (at most 4, "+N") or the
/// message's start, the tags over the media's bottom, and the count.
struct ForumGalleryCard: View {
    let card: ForumModel.Card
    let filter: Set<TagId>
    let size: CGSize
    var opened = false
    /// A media channel's card: each image whole over its own blurred cover.
    var contained = false
    var now: Date?
    var react: (ForumModel.Card.Reaction) -> Void = { _ in }
    let open: () -> Void
    @State private var hovered = false
    @Environment(\.placeholders) private var placeholders

    private static let header: CGFloat = 60
    private static let gap: CGFloat = 24
    private static let footer: CGFloat = 36

    var body: some View {
        Button(action: open) {
            VStack(alignment: .leading, spacing: 0) {
                header
                    .padding(EdgeInsets(top: 12, leading: 12, bottom: 10, trailing: 12))
                    .frame(height: Self.header, alignment: .topLeading)
                content
                    .frame(height: size.height - Self.header - Self.gap - Self.footer)
                    .padding(.horizontal, 12)
                    .overlay(alignment: .bottomLeading) {
                        if card.pinned || !card.tags.isEmpty {
                            ForumCardTags(card: card, filter: filter, onMedia: true)
                                .padding(.leading, 18)
                                .offset(y: 12 - 2)
                        }
                    }
                    .padding(.bottom, Self.gap)
                ForumCardCount(count: card.count, size: 16, muted: true, newCount: card.newCount)
                    .padding(.horizontal, 12)
                    .frame(height: Self.footer)
            }
            .frame(width: size.width, height: size.height, alignment: .topLeading)
        }
        .buttonStyle(ForumCardStyle(hovered: hovered, opened: opened, border: Palette.borderMuted))
        .onHover { hovered = $0 }
        .background(CursorArea(.pointingHand))
        .accessibilityLabel(ForumListCard.label(card))
        // After the count, at the footer's right; over the card, as the list's.
        .overlay(alignment: .bottomTrailing) {
            if let reaction = card.reaction {
                ForumCardReaction(reaction: reaction) { react(reaction) }
                    .padding(.trailing, 12)
                    .padding(.bottom, (Self.footer - ForumCardReaction.height) / 2)
            }
        }
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 6) {
                if case .message(_, let author) = card.preview {
                    Text(author)
                        .font(TypeScale.forumGalleryAuthor.font)
                        .foregroundStyle(Color(nsColor: Palette.textMuted))
                        .lineLimit(1)
                }
                ForumTime(date: card.created, now: now, prefix: "Posted ")
                    .font(TypeScale.forumGalleryTime.font)
                    .foregroundStyle(Color(nsColor: Palette.textDefault))
                    .lineLimit(1)
                    .layoutPriority(1)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            // The pill ends the row at its top and adds nothing to its height.
            .padding(.trailing, card.isNew ? ForumNewBadge.pill.size.width + ForumNewBadge.gap : 0)
            .overlay(alignment: .topTrailing) {
                if card.isNew {
                    ForumNewBadge()
                }
            }
            Text(card.title)
                .font(TypeScale.forumGalleryTitle.font)
                .foregroundStyle(Color(nsColor: card.unread ? Palette.textStrong : Palette.textMuted))
                .lineLimit(1)
        }
    }

    @ViewBuilder private var content: some View {
        if card.media.isEmpty {
            preview
        } else {
            ForumMosaic(media: card.media, placeholders: placeholders, contained: contained)
        }
    }

    private var preview: some View {
        Group {
            switch card.preview {
            case .message(let message, _):
                ForumCardMessage.content(of: message, unread: card.unread)
                    .font(TypeScale.forumMessage.font)
                    .foregroundStyle(Color(nsColor: card.unread ? Palette.textDefault : Palette.textMuted))
            case .deleted:
                Text(ForumCardMessage.deleted)
                    .font(TypeScale.forumMessage.font)
                    .foregroundStyle(Color(nsColor: card.unread ? Palette.textDefault : Palette.textMuted))
            case .loading:
                Color.clear
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .padding(EdgeInsets(top: 12, leading: 12, bottom: 0, trailing: 12))
        .mask {
            LinearGradient(
                stops: [.init(color: .black, location: 0.6), .init(color: .clear, location: 1)],
                startPoint: .top, endPoint: .bottom)
        }
        .background(Color(nsColor: Palette.panel), in: RoundedRectangle(cornerRadius: 8))
        .overlay {
            RoundedRectangle(cornerRadius: 8)
                .strokeBorder(Color(nsColor: Palette.borderSubtle), lineWidth: 1)
        }
    }
}

/// Up to four media: one fills, two side by side, three as one beside two, four in a square;
/// "+N" for the rest.
struct ForumMosaic: View {
    let media: [Attachment]
    let placeholders: PlaceholderCache?
    var contained = false

    private static let gap: CGFloat = 4

    var body: some View {
        let shown = Array(media.prefix(4))
        GeometryReader { proxy in
            let size = proxy.size
            let half = (size.width - Self.gap) / 2
            let halfHeight = (size.height - Self.gap) / 2
            Group {
                switch shown.count {
                case 1:
                    tile(shown[0])
                case 2:
                    HStack(spacing: Self.gap) {
                        tile(shown[0])
                        tile(shown[1])
                    }
                case 3:
                    HStack(spacing: Self.gap) {
                        tile(shown[0]).frame(width: half)
                        VStack(spacing: Self.gap) {
                            tile(shown[1])
                            tile(shown[2])
                        }
                    }
                default:
                    VStack(spacing: Self.gap) {
                        HStack(spacing: Self.gap) {
                            tile(shown[0])
                            tile(shown[1])
                        }
                        .frame(height: halfHeight)
                        HStack(spacing: Self.gap) {
                            tile(shown[2])
                            tile(shown[3])
                        }
                    }
                }
            }
            .frame(width: size.width, height: size.height)
        }
        .clipShape(RoundedRectangle(cornerRadius: 8))
        .overlay(alignment: .bottomTrailing) {
            if media.count > 4 {
                Text("+\(media.count - 4)")
                    .font(TypeScale.forumTagSmall.font)
                    .foregroundStyle(Color(nsColor: Palette.textDefault))
                    .padding(.horizontal, 4)
                    .frame(height: 24)
                    .background(Color(nsColor: Palette.surfaceHigh), in: RoundedRectangle(cornerRadius: 4))
                    .padding(8)
            }
        }
    }

    @ViewBuilder private func tile(_ attachment: Attachment) -> some View {
        if contained {
            ForumMediaTile(media: attachment, placeholders: placeholders)
        } else {
            ForumThumbnail(media: attachment, placeholders: placeholders, radius: 0)
        }
    }
}

extension EnvironmentValues {
    /// The session's placeholder images, for the forum's cards.
    @Entry var placeholders: PlaceholderCache?
}
