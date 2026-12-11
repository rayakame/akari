import AkariKit
import AppKit
import SwiftUI

struct MessagePreview: NSViewRepresentable {
    let message: Message
    /// The line over it when it answers a message; shown, not clickable.
    var reply: ReplyLine?
    var now: Date?
    @Environment(\.imageCache) private var images

    final class Coordinator {
        var shown: Message?
        var reply: ReplyLine?
        weak var images: ImageCache?
        var now: Date?
    }

    func makeCoordinator() -> Coordinator {
        Coordinator()
    }

    func makeNSView(context: Context) -> MessagePreviewView {
        MessagePreviewView()
    }

    func updateNSView(_ view: MessagePreviewView, context: Context) {
        let coordinator = context.coordinator
        if coordinator.shown == message, coordinator.reply == reply, coordinator.images === images,
            now == nil || coordinator.now == now
        {
            return
        }
        coordinator.shown = message
        coordinator.reply = reply
        coordinator.images = images
        coordinator.now = now
        view.cell.images = images
        Self.configure(view.cell, with: message, reply: reply, now: now ?? Date())
    }

    /// `authorName` is the header's name, as the list resolves it; without `spaced` the row
    /// leaves out the space a list keeps before a group.
    static func configure(
        _ cell: MessageCell, with message: Message, reply: ReplyLine? = nil, authorName: String? = nil,
        menu: Bool = true, spaced: Bool = true, now: Date
    ) {
        cell.menuItems = { menu ? MessageMenu.copyText(message) : [] }
        let calendar = Calendar.current
        let locale = Locale.current
        cell.configure(
            message, body: Self.text(message, now: now), authorName: authorName, startsGroup: true,
            followsLine: !spaced,
            groupTime: MessageFormat.groupTime(
                message.timestamp, now: now, calendar: calendar, locale: locale),
            shortTime: MessageFormat.shortTime(message.timestamp, calendar: calendar, locale: locale),
            fullDate: MessageFormat.fullDate(message.timestamp, calendar: calendar, locale: locale),
            embeds: embeds(message, now: now),
            reply: reply.map { line in
                let times = TimestampText(
                    locale: locale, timeZone: calendar.timeZone, calendar: calendar)
                return (line, ReplyLineView.text(of: line, now: now, times: times))
            }, replyJumps: false)
    }

    // As the list shows them, nothing revealed.
    private static func embeds(_ message: Message, now: Date) -> [EmbedView.Shown] {
        let calendar = Calendar.current
        let locale = Locale.current
        let times = TimestampText(locale: locale, timeZone: calendar.timeZone, calendar: calendar)
        return message.embeds.map { embed in
            EmbedView.shown(
                embed, cover: MessageCell.cover(embed, MessageCell.MediaState()),
                spoilersShown: message.spoilersShown, revealed: [], now: now, times: times,
                footerTime: embed.footer?.timestamp.map {
                    MessageFormat.footerTime($0, now: now, calendar: calendar, locale: locale)
                })
        }
    }

    func sizeThatFits(_ proposal: ProposedViewSize, nsView: MessagePreviewView, context: Context)
        -> CGSize?
    {
        let width = proposal.width ?? SplitWidth.standard
        return CGSize(width: width, height: Self.height(of: message, reply: reply, width: width))
    }

    static func height(
        of message: Message, reply: ReplyLine? = nil, spaced: Bool = true, width: CGFloat
    ) -> CGFloat {
        let now = Date()
        return MessageCell.height(
            message, body: text(message, now: now), startsGroup: true, followsLine: !spaced,
            embeds: embeds(message, now: now), hasReply: reply != nil, width: width)
    }

    private static func text(_ message: Message, now: Date) -> NSAttributedString {
        MessageText.build(
            message, revealed: [], now: now,
            times: TimestampText(locale: .current, timeZone: .current, calendar: .current)
        ).text
    }
}

// No list tracks its pointer, so it sets its own cursors.
final class MessagePreviewView: NSView, CursorAuthority {
    let cell = MessageCell()
    let interactive: Bool
    private var tracking: NSTrackingArea?

    init(interactive: Bool = true) {
        self.interactive = interactive
        super.init(frame: .zero)
        cell.expressionsEnabled = false
    }

    override func hitTest(_ point: NSPoint) -> NSView? {
        interactive ? super.hitTest(point) : nil
    }

    required init?(coder: NSCoder) {
        nil
    }

    override func setFrameSize(_ newSize: NSSize) {
        super.setFrameSize(newSize)
        place()
    }

    override func layout() {
        super.layout()
        place()
    }

    // SwiftUI lays the view out before it has a size, where the cell's margins can't hold.
    private func place() {
        guard bounds.width > 0, bounds.height > 0 else {
            return
        }
        cell.frame = bounds
        if cell.superview == nil {
            addSubview(cell)
        }
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let tracking {
            removeTrackingArea(tracking)
        }
        guard interactive else {
            return
        }
        let tracking = NSTrackingArea(
            rect: .zero,
            options: [.mouseEnteredAndExited, .mouseMoved, .activeInActiveApp, .inVisibleRect],
            owner: self)
        addTrackingArea(tracking)
        self.tracking = tracking
    }

    override func mouseEntered(with event: NSEvent) {
        cursor(at: event.locationInWindow)?.set()
    }

    override func mouseMoved(with event: NSEvent) {
        cursor(at: event.locationInWindow)?.set()
    }

    override func mouseExited(with event: NSEvent) {
        if let window {
            CursorArea.cursor(at: event.locationInWindow, in: window).set()
        }
    }

    func cursor(at point: NSPoint) -> NSCursor? {
        guard interactive, let superview, bounds.contains(convert(point, from: nil)),
            let hit = hitTest(superview.convert(point, from: nil))
        else {
            return nil
        }
        var view: NSView? = hit
        while let current = view, current !== self {
            if let text = current as? MessageTextView {
                return text.cursor(at: text.convert(point, from: nil))
            }
            view = current.superview
        }
        return .arrow
    }
}

private final class NoticePreviewView: NSView {
    let cell = NoticeCell()

    override init(frame: NSRect) {
        super.init(frame: frame)
    }

    required init?(coder: NSCoder) {
        nil
    }

    override func hitTest(_ point: NSPoint) -> NSView? {
        nil
    }

    override func setFrameSize(_ newSize: NSSize) {
        super.setFrameSize(newSize)
        place()
    }

    override func layout() {
        super.layout()
        place()
    }

    private func place() {
        guard bounds.width > 0, bounds.height > 0 else {
            return
        }
        cell.frame = bounds
        if cell.superview == nil {
            addSubview(cell)
        }
    }
}

final class MessagePreviewBox: NSView {
    static let padding: CGFloat = 10
    static let radius: CGFloat = 3

    let preview = MessagePreviewView(interactive: false)
    private var noticePreview: NoticePreviewView?
    private let scroll = NSScrollView()
    private let document = FlippedView()
    private var shown: MessageListModel.Row?
    private weak var shownImages: ImageCache?
    private var measuredRow: (row: MessageListModel.Row, width: CGFloat, height: CGFloat)?

    override var isFlipped: Bool { true }
    override var wantsUpdateLayer: Bool { true }

    init() {
        super.init(frame: .zero)
        wantsLayer = true
        layer?.cornerRadius = Self.radius
        layer?.borderWidth = 1
        layer?.shadowOffset = NSSize(width: 0, height: -2)
        layer?.shadowRadius = 5
        layer?.shadowOpacity = 1
        scroll.drawsBackground = false
        scroll.hasVerticalScroller = true
        scroll.autohidesScrollers = true
        scroll.horizontalScrollElasticity = .none
        scroll.documentView = document
        scroll.wantsLayer = true
        scroll.layer?.cornerRadius = Self.radius
        scroll.layer?.masksToBounds = true
        document.addSubview(preview)
        addSubview(scroll)
        setAccessibilityElement(false)
    }

    required init?(coder: NSCoder) {
        nil
    }

    func show(_ row: MessageListModel.Row, images: ImageCache?, now: Date? = nil) {
        if now == nil, shown == row, shownImages === images {
            return
        }
        let now = now ?? Date()
        shown = row
        shownImages = images
        measuredRow = nil
        if let notice = row.noticeParts {
            preview.isHidden = true
            let noticeView = noticePreviewView()
            noticeView.isHidden = false
            noticeView.cell.images = images
            noticeView.cell.menuItems = { [] }
            let calendar = Calendar.current
            let locale = Locale.current
            noticeView.cell.configure(
                row.shown, notice: notice,
                time: MessageFormat.groupTime(
                    row.shown.timestamp, now: now, calendar: calendar, locale: locale),
                followsLine: true,
                fullDate: MessageFormat.fullDate(
                    row.shown.timestamp, calendar: calendar, locale: locale),
                reader: row.noticeContext.currentUserId)
        } else {
            noticePreview?.isHidden = true
            preview.isHidden = false
            preview.cell.images = images
            MessagePreview.configure(
                preview.cell, with: row.shown, reply: row.reply, authorName: row.authorName, menu: false,
                spaced: false, now: now)
        }
        needsLayout = true
    }

    private func noticePreviewView() -> NoticePreviewView {
        if let noticePreview {
            return noticePreview
        }
        let view = NoticePreviewView()
        document.addSubview(view)
        noticePreview = view
        return view
    }

    private static func rowHeight(
        of row: MessageListModel.Row, width: CGFloat, now: Date = Date()
    ) -> CGFloat {
        if let notice = row.noticeParts {
            let time = MessageFormat.groupTime(
                row.shown.timestamp, now: now, calendar: .current, locale: .current)
            return NoticeCell.height(
                row.shown, notice: notice, time: time, followsLine: true, width: width)
        }
        return MessagePreview.height(of: row.shown, reply: row.reply, spaced: false, width: width)
    }

    static func height(of row: MessageListModel.Row, width: CGFloat) -> CGFloat {
        2 * padding + rowHeight(of: row, width: width)
    }

    override func layout() {
        super.layout()
        scroll.frame = bounds
        guard let shown else {
            return
        }
        fitDocument(of: shown, width: scroll.contentSize.width)
        scroll.tile()
        let settled = scroll.contentSize.width
        if settled != document.frame.width {
            fitDocument(of: shown, width: settled)
            scroll.tile()
        }
    }

    private func fitDocument(of shown: MessageListModel.Row, width: CGFloat) {
        let row: CGFloat
        if let cached = measuredRow, cached.row == shown, cached.width == width {
            row = cached.height
        } else {
            let measured = Self.rowHeight(of: shown, width: width)
            measuredRow = (shown, width, measured)
            row = measured
        }
        document.frame = NSRect(x: 0, y: 0, width: width, height: row + 2 * Self.padding)
        let frame = NSRect(x: 0, y: Self.padding, width: width, height: row)
        if shown.noticeParts != nil {
            noticePreview?.frame = frame
        } else {
            preview.frame = frame
        }
    }

    override func updateLayer() {
        layer?.backgroundColor = Palette.panel.cgColor
        layer?.borderColor = Palette.previewRing.cgColor
        layer?.shadowColor = Palette.previewShadow.cgColor
    }
}
