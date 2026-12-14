import AkariKit
import AppKit

final class MessageCell: NSTableCellView, MessageMenuRow, FlashableRow {
    static let identifier = NSUserInterfaceItemIdentifier("message")

    /// The session's reveals of a message's media and the alt-text setting.
    struct MediaState: Equatable {
        var revealed: Set<MediaKey.Item> = []
        var shownSensitive: Set<MediaKey.Item> = []
        var showsAltText = false
    }

    private(set) var showsHeader = false
    // Above a group start's box.
    private var spacing: CGFloat = 0
    // Set by the table's controller, which knows the one row under the pointer.
    var isHovered = false {
        didSet {
            guard isHovered != oldValue else {
                return
            }
            needsDisplay = true
            hoverTime.isHidden = !isHovered || showsHeader
            updateJump()
        }
    }
    private let avatar = ImageLayerView()
    /// Where the avatar comes from; the controller sets it with the state.
    var images: ImageCache? {
        get { avatar.images }
        set {
            avatar.images = newValue
            builtReply?.line.images = newValue
            content.images = newValue
            attachments?.images = newValue
            embeds?.images = newValue
            stickers?.images = newValue
            reactions?.images = newValue
            threadBox?.images = newValue
        }
    }
    /// The list's say: the group is hovered and the policy lets the avatar play.
    var animatesAvatar: Bool {
        get { avatar.animates }
        set { avatar.animates = newValue }
    }
    /// The list's say: this message's custom emoji play (the setting, visibility, hover).
    var animatesEmoji: Bool {
        get { content.animatesEmoji }
        set {
            content.animatesEmoji = newValue
            builtReply?.line.animatesEmoji = newValue
            embeds?.animatesEmoji = newValue
            reactions?.animatesEmoji = newValue
            threadBox?.animatesEmoji = newValue
        }
    }
    /// The list's say: this message's stickers play (`animate_stickers`, visibility, hover).
    var animatesStickers = false {
        didSet { stickers?.animates = animatesStickers }
    }
    // Built for the first message that answers one, as the thread box is: buttons cost.
    private var builtReply: (line: ReplyLineView, spine: ReplySpineView)?
    /// Hidden unless the row shows a reply; a read builds it and the spine.
    var replyLine: ReplyLineView { replyViews().line }
    var spine: ReplySpineView { replyViews().spine }
    /// A click on the reply line's text or the spine.
    var onReplyJump: () -> Void = {}
    /// The list's say: the pointer is over the reply line's text or the spine.
    var replyHovered = false {
        didSet {
            builtReply?.line.hovered = replyHovered
            builtReply?.spine.hovered = replyHovered
        }
    }
    /// The message is edited in its row: the hover tint stays, as the official client's
    /// selected row.
    var isEditing = false {
        didSet {
            if isEditing != oldValue {
                needsDisplay = true
            }
        }
    }
    // The list's one editor while this row hosts it.
    private(set) weak var editor: MessageEditorView?
    // The sizing cell's stand-in for the editor.
    private var editorHeight: CGFloat?
    /// The pending reply answers this message: the official client's tint and bar.
    var isReplyTarget = false {
        didSet {
            if isReplyTarget != oldValue {
                needsDisplay = true
            }
        }
    }
    /// A thread's starter row with its original loaded: Jump shows while the row is hovered.
    var offersJump = false {
        didSet {
            if offersJump != oldValue {
                updateJump()
            }
        }
    }
    var onJump: () -> Void = {}
    // Built for the first starter row that shows it, as the reply line.
    private(set) var jump: StarterJumpButton?
    private let header = HeaderRow()
    private let hoverTime = CellText.label()
    private let content = MessageTextView()
    private let extras = MessageTextView()
    // Built for the first message with attachments, as the stickers.
    private(set) var attachments: AttachmentsView?
    // Built for the first message with embeds.
    private(set) var embeds: EmbedsView?
    var placeholders: PlaceholderCache? {
        didSet {
            attachments?.placeholders = placeholders
            embeds?.placeholders = placeholders
        }
    }
    /// An embed's click or button.
    var onEmbed: (Embed, EmbedView.Action) -> Void = { _, _ in }
    /// Where a GIFV's video comes from.
    var loopSource: (ImageKey) async -> URL? = { _ in nil }
    /// A media tile's click or button, with the tile.
    var onMedia: (Attachment, MediaTileView.Action, MediaTileView) -> Void = { _, _, _ in }
    var onOpenFile: (Attachment) -> Void = { _ in }
    var onDownloadFile: (Attachment) -> Void = { _ in }
    /// What offers Download, set by the list before `configure`; nothing elsewhere.
    var downloads = AttachmentsView.Downloads.none
    // Built for the first message with stickers; most messages have none.
    private var stickers: StickerRow?
    // Built for the first message with reactions.
    private(set) var reactions: ReactionRowView?
    /// A click on a reaction, and on the add button at the row's end.
    var onReaction: (ReactionPill) -> Void = { _ in }
    var onAddReaction: (NSView) -> Void = { _ in }
    /// A pill's tooltip, asked when its row shows.
    var reactionTooltip: (ReactionPill) -> String? = { _ in nil }
    /// Whether a count that changed in place may roll.
    var reactionsRoll: () -> Bool = { false }
    // Built for the first message with a thread, as the failed line is: buttons cost.
    private var threadBox: ThreadBoxView?
    var onOpenThread: () -> Void = {}
    /// The message's menu, asked when it opens.
    var menuItems: () -> [NSMenuItem] = { [] }
    // Built for the first failed message: its buttons cost a layout pass each.
    private(set) var failed: FailedLine?
    var onRetry: () -> Void = {}
    var onDelete: () -> Void = {}
    var onLink: (URL) -> Void = { _ in }
    /// A click on an emoji or a sticker, with its box in window coordinates.
    var onExpression: (ExpressionTarget, NSRect) -> Void = { _, _ in }
    /// The text's emoji offer hover cards and popouts; not in the New Thread form's preview.
    var expressionsEnabled = true {
        didSet {
            content.detectsExpressions = expressionsEnabled
            embeds?.detectsExpressions = expressionsEnabled
        }
    }
    private(set) var message: Message?
    private var mentioned = false {
        didSet {
            if mentioned != oldValue {
                needsDisplay = true
            }
        }
    }
    private let stack = RowStack()
    private let rowFlash = RowFlash()
    var flashLayer: CALayer { rowFlash.layer }
    var flashOverlay: CALayer { rowFlash.overlay }
    var flashBar: CALayer { rowFlash.bar }
    static let flashHold: TimeInterval = RowFlash.hold
    static let flashFadeIn: TimeInterval = RowFlash.fadeIn
    static let flashFadeOut: TimeInterval = RowFlash.fadeOut
    static let flashBlink: TimeInterval = RowFlash.blink
    private var top: NSLayoutConstraint?
    private var bottom: NSLayoutConstraint?
    private var avatarBottom: NSLayoutConstraint?

    // The official client keeps the space before a group outside the message's box, so two
    // highlighted groups in a row show a gap; its scrollbar's gutter stays clear too.
    private static let groupSpacing: CGFloat = 16
    // A day's first message: the divider's row brings the rest, its box starts 17.5 below the line.
    private static let daySpacing: CGFloat = 6
    // Measured there too: a group start's avatar and name 4 into its box, a follow-up's text 3.
    // What's below them is what's left of the box, so rows keep their heights.
    private static let groupInset: CGFloat = 4
    private static let groupBottom: CGFloat = 0
    private static let continuationTop: CGFloat = 3
    private static let continuationBottom: CGFloat = 1
    private static let avatarBottomInset: CGFloat = 3
    private static let scrollbarGutter: CGFloat = 16
    private static let textLeading: CGFloat = 72
    private static let textTrailing: CGFloat = 16
    private static let spacing: CGFloat = 2
    private static let accessoryGap: CGFloat = 4
    private static let avatarSize: CGFloat = 40
    // Discord's box border sits 15.5 below the text's baseline; the stack's spacing gives 2 of it.
    private static let boxGap: CGFloat = 9.5
    static let deletingAlpha: CGFloat = 0.5
    private static let sizing = MessageCell()

    init() {
        super.init(frame: .zero)
        identifier = Self.identifier
        build()
    }

    required init?(coder: NSCoder) {
        nil
    }

    /// `authorName` is the header's name, as the list resolves it; the author's display name
    /// without it. `threadBox` comes with the newest message's text and the box's time.
    func configure(
        _ message: Message, body: NSAttributedString, authorName: String? = nil,
        startsGroup: Bool, followsDay: Bool = false, followsLine: Bool = false,
        groupTime: String, shortTime: String, fullDate: String, editedDate: String? = nil,
        threadBox: (box: ThreadBox, content: NSAttributedString?, time: String?)? = nil,
        media: MediaState = MediaState(), embeds: [EmbedView.Shown] = [],
        reply: (line: ReplyLine, text: NSAttributedString)? = nil, replyJumps: Bool = true,
        replyRefused: Bool = false, reactions: ReactionRow? = nil, editor: MessageEditorView? = nil,
        highlightsMention: Bool = true
    ) {
        configureAllButTheBody(
            message, authorName: authorName, startsGroup: startsGroup, followsDay: followsDay,
            followsLine: followsLine, groupTime: groupTime, shortTime: shortTime,
            fullDate: fullDate, hasBox: threadBox != nil, media: media, embeds: embeds,
            hasReply: reply != nil, reactions: reactions, editing: editor != nil,
            editedTip: editedDate)
        host(editor)
        if let reply {
            replyLine.configure(reply.line, text: reply.text, jumps: replyJumps)
            spine.isEnabled = replyJumps && reply.line.jumps
        } else {
            builtReply?.line.clear()
        }
        failed?.show(replyDeleted: replyRefused)
        if let threadBox {
            boxView().configure(threadBox.box, content: threadBox.content, time: threadBox.time)
        }
        let same = self.message?.id == message.id
        self.message = message
        mentioned = highlightsMention && message.mentionsMe
        content.show(body, keepingSelection: same)
    }

    override func menu(for event: NSEvent) -> NSMenu? {
        messageMenu(for: event)
    }

    func messageMenu(for event: NSEvent) -> NSMenu? {
        guard message != nil, box.contains(convert(event.locationInWindow, from: nil)) else {
            return nil
        }
        return MessageMenu.menu(menuItems())
    }

    // The sizing cell measures the body instead of laying it out in its text view.
    private func configureAllButTheBody(
        _ message: Message, authorName: String? = nil, startsGroup: Bool, followsDay: Bool,
        followsLine: Bool, groupTime: String, shortTime: String, fullDate: String,
        hasBox: Bool = false, media: MediaState = MediaState(), embeds shown: [EmbedView.Shown] = [],
        hasReply: Bool = false, reactions: ReactionRow? = nil, editing: Bool = false,
        editorHeight: CGFloat? = nil, editedTip: String? = nil
    ) {
        self.editorHeight = editorHeight
        isEditing = editing
        // The official client's delete changes nothing until Discord answers; Akari dims it (D162).
        stack.alphaValue = message.deleting ? Self.deletingAlpha : 1
        avatar.alphaValue = stack.alphaValue
        hoverTime.alphaValue = stack.alphaValue
        builtReply?.spine.alphaValue = stack.alphaValue
        if hasBox {
            boxView().isHidden = false
        } else {
            threadBox?.isHidden = true
            threadBox?.clear()
        }
        needsDisplay = true
        let name = authorName ?? message.author.displayName
        showsHeader = startsGroup
        spacing = Self.spacing(
            startsGroup: startsGroup, followsDay: followsDay, followsLine: followsLine)
        header.isHidden = !startsGroup
        avatar.isHidden = !startsGroup
        avatarBottom?.isActive = startsGroup
        top?.constant = startsGroup ? spacing + Self.groupInset : Self.continuationTop
        bottom?.constant = -(startsGroup ? Self.groupBottom : Self.continuationBottom)
        avatar.show(startsGroup ? ImageLayerView.Content(key: message.author.avatar) : nil)
        header.show(
            name: name, tagged: message.author.bot || message.fromWebhook,
            time: groupTime, fullDate: fullDate)
        hoverTime.stringValue = shortTime
        hoverTime.toolTip = fullDate
        hoverTime.isHidden = !isHovered || startsGroup
        if startsGroup && hasReply {
            replyLine.isHidden = false
            spine.isHidden = false
        } else {
            builtReply?.line.isHidden = true
            builtReply?.spine.isHidden = true
        }
        replyHovered = false
        let lines = NSMutableAttributedString(attributedString: Self.extras(message))
        if message.editedTimestamp != nil, message.content.isEmpty || (!editing && message.hidesContent) {
            let mark = CellText.editedMark(tooltip: editedTip)
            // The official tag stands alone among the accessories: its space goes.
            lines.append(lines.length == 0 ? mark.attributedSubstring(from: NSRange(location: 1, length: mark.length - 1)) : mark)
        }
        // The link the one embed shows alone (Discord's hideSimpleEmbedContent).
        content.isHidden = editing || message.content.isEmpty || message.hidesContent
        extras.show(lines)
        extras.isHidden = lines.length == 0
        if message.attachments.isEmpty {
            // A reused cell lets its media go: no ask, no pin, no player.
            attachments?.configure([], covers: { _ in nil }, showsAltText: false)
            attachments?.isHidden = true
        } else {
            let view = attachmentsView()
            view.isHidden = false
            view.configure(
                message.attachments, covers: { Self.cover($0, media) },
                showsAltText: media.showsAltText, downloads: downloads)
        }
        if shown.isEmpty {
            embeds?.configure([])
            embeds?.isHidden = true
        } else {
            let view = embedsView()
            view.isHidden = false
            view.configure(
                shown, keepingSelection: self.message?.id == message.id, measuring: self === Self.sizing)
        }
        // Discord's accessories are 4 apart; the stack's spacing is 2.
        if let attachments {
            stack.setCustomSpacing(
                attachments.isHidden || embeds?.isHidden != false ? Self.spacing : Self.accessoryGap,
                after: attachments)
        }
        if message.stickers.isEmpty {
            // A reused cell lets its stickers go: no ask, no pin, no player.
            stickers?.configure([])
            stickers?.isHidden = true
        } else {
            let row = stickerRow()
            row.isHidden = false
            row.configure(message.stickers)
        }
        showReactions(reactions)
        let isFailed = message.delivery == .failed
        if isFailed && failed == nil {
            let line = FailedLine()
            line.retry.target = self
            line.retry.action = #selector(retryClicked)
            line.delete.target = self
            line.delete.action = #selector(deleteClicked)
            stack.addView(line, in: .top)
            failed = line
        }
        failed?.isHidden = !isFailed
    }

    private func host(_ editor: MessageEditorView?) {
        if let editor {
            if editor.superview !== stack {
                let after = stack.views(in: .top).firstIndex(of: content).map { $0 + 1 } ?? 0
                stack.insertView(editor, at: after, in: .top)
                editor.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true
            }
            self.editor = editor
        } else if let shown = self.editor {
            if shown.superview === stack {
                stack.removeView(shown)
            }
            self.editor = nil
        }
    }

    /// The reactions under the message; `animated` for a change in place, whose counts roll.
    /// The row's height changes with it: the list notes it.
    func showReactions(_ row: ReactionRow?, animated: Bool = false) {
        guard let row else {
            if reactions?.row != nil {
                reactions?.configure(nil)
            }
            reactions?.isHidden = true
            return
        }
        let view = reactionsView()
        view.isHidden = false
        view.topInset = reactionsInset
        if self === Self.sizing {
            view.measure(row)
        } else {
            view.configure(row, animated: animated)
        }
    }

    // Discord's accessories are 4 apart and start 2 under the text; the stack's spacing is 2.
    private var reactionsInset: CGFloat {
        let accessories = [attachments, embeds, extras, stickers] as [NSView?]
        return accessories.contains { $0?.isHidden == false } ? Self.accessoryGap - Self.spacing : 0
    }

    /// A media item's cover with the session's reveals: a revealed spoiler shows, a sensitive
    /// item the user showed keeps its eye to hide it again.
    static func cover(_ attachment: Attachment, _ media: MediaState) -> MediaTileView.Cover? {
        switch attachment.cover {
        case .spoiler: media.revealed.contains(.attachment(attachment.id)) ? nil : .spoiler
        case .pending: .pending
        case .sensitive: .sensitive(shown: media.shownSensitive.contains(.attachment(attachment.id)))
        case nil: nil
        }
    }

    /// An embed's cover with the session's reveals, as an attachment's.
    static func cover(_ embed: Embed, _ media: MediaState) -> MediaTileView.Cover? {
        switch embed.cover {
        case .spoiler: media.revealed.contains(.embed(embed.index, url: embed.url)) ? nil : .spoiler
        case .pending: .pending
        case .sensitive:
            .sensitive(shown: media.shownSensitive.contains(.embed(embed.index, url: embed.url)))
        case nil: nil
        }
    }

    /// The space above the box: before a group, less under a day divider, none under the new
    /// messages line, whose row is that space.
    static func spacing(startsGroup: Bool, followsDay: Bool, followsLine: Bool) -> CGFloat {
        guard startsGroup, !followsLine else {
            return 0
        }
        return followsDay ? daySpacing : groupSpacing
    }

    /// The row height for `message` showing `body` at `width`, as Auto Layout would size the
    /// cell.
    /// `editor` is the height of the editor in the text's place.
    static func height(
        _ message: Message, body: NSAttributedString, startsGroup: Bool, followsDay: Bool = false,
        followsLine: Bool = false, hasBox: Bool = false, embeds: [EmbedView.Shown] = [],
        hasReply: Bool = false, reactions: ReactionRow? = nil, editor: CGFloat? = nil,
        width: CGFloat
    ) -> CGFloat {
        sizing.configureAllButTheBody(
            message, startsGroup: startsGroup, followsDay: followsDay, followsLine: followsLine,
            groupTime: "", shortTime: "", fullDate: "", hasBox: hasBox, embeds: embeds,
            hasReply: hasReply, reactions: reactions, editing: editor != nil, editorHeight: editor)
        let textWidth = width - textLeading - textTrailing
        let shown = editor == nil && !message.content.isEmpty && !message.hidesContent
        let body = shown ? TextMeasurer.shared.height(body, width: textWidth) : 0
        return sizing.height(width: width, body: body)
    }

    /// The text column's width in a cell `width` wide: what attachments are laid out in.
    static func textWidth(cell width: CGFloat) -> CGFloat {
        max(0, width - textLeading - textTrailing)
    }

    // The constraints of build() in arithmetic; the stack leaves hidden views out.
    private func height(width: CGFloat, body: CGFloat) -> CGFloat {
        let textWidth = width - Self.textLeading - Self.textTrailing
        let shown = ([replyLine, header, content] + [attachments, embeds].compactMap { $0 } + [extras]
            + [stickers, reactions, threadBox, failed].compactMap { $0 })
            .filter { !$0.isHidden }
        let stacked =
            shown.map { view in
                view === header
                    ? self.header.height
                    : view === content
                        ? body
                        : view === attachments
                            ? attachments?.height(width: textWidth) ?? 0
                        : view === embeds
                            ? embeds?.height(width: textWidth) ?? 0
                        : view === extras
                            ? extrasHeight(width: textWidth)
                        : view === reactions
                            ? reactions?.row.map {
                                ReactionRowView.height($0, width: textWidth, topInset: reactionsInset)
                            } ?? 0
                            : view === threadBox
                                ? view.intrinsicContentSize.height
                            : view === failed
                                ? FailedLine.height : view.intrinsicContentSize.height
            }
            .reduce(0, +) + (editorHeight ?? 0)
            + Self.spacing * CGFloat(max(shown.count + (editorHeight == nil ? 0 : 1) - 1, 0))
            + (shown.contains { $0 === attachments } && shown.contains { $0 === embeds }
                ? Self.accessoryGap - Self.spacing : 0)
            + (replyLine.isHidden ? 0 : ReplyLineView.gapBelow - Self.spacing)
        let top = showsHeader ? spacing + Self.groupInset : Self.continuationTop
        let height = top + stacked + (showsHeader ? Self.groupBottom : Self.continuationBottom)
        guard showsHeader else {
            return height
        }
        let replyHeight = replyLine.isHidden ? 0 : ReplyLineView.height + ReplyLineView.gapBelow
        return max(height, top + replyHeight + Self.avatarSize + Self.avatarBottomInset)
    }

    // As the files' text view lays them out; string drawing breaks their lines differently.
    private func extrasHeight(width: CGFloat) -> CGFloat {
        extras.setFrameSize(NSSize(width: width, height: extras.frame.height))
        return extras.intrinsicContentSize.height
    }

    /// Highlights the message as Discord does when a jump lands on it, `elapsed` seconds into
    /// the highlight; `nil` clears it.
    func flash(elapsed: TimeInterval?, reducesMotion: Bool) {
        rowFlash.flash(
            elapsed: elapsed, reducesMotion: reducesMotion, in: box, appearance: effectiveAppearance)
    }

    private func placeFlash() {
        rowFlash.place(in: box)
    }

    /// The upper layer's blink.
    var flashOverlayAnimation: CAAnimation? {
        rowFlash.overlayAnimation
    }

    var flashAnimation: CAAnimation? {
        rowFlash.animation
    }

    var flashFrame: NSRect {
        rowFlash.frame
    }

    override func layout() {
        attachments?.preferredWidth = max(0, bounds.width - Self.textLeading - Self.textTrailing)
        embeds?.preferredWidth = max(0, bounds.width - Self.textLeading - Self.textTrailing)
        reactions?.preferredWidth = max(0, bounds.width - Self.textLeading - Self.textTrailing)
        super.layout()
        placeFlash()
        placeJump()
    }

    /// The message's own area, which hover, the mention highlight and its menu cover.
    var box: NSRect {
        Self.box(of: self, spacing: spacing)
    }

    /// A row's message area: below the space before it, beside the scrollbar's gutter.
    static func box(of cell: NSView, spacing: CGFloat) -> NSRect {
        // A legacy scroller sits in a gutter of its own beside the list, while it shows.
        let legacy = cell.enclosingScrollView.map {
            $0.scrollerStyle == .legacy && $0.verticalScroller?.isHidden == false
        }
        let gutter = legacy == true ? 0 : scrollbarGutter
        return NSRect(
            x: 0, y: cell.isFlipped ? spacing : 0, width: max(0, cell.bounds.width - gutter),
            height: max(0, cell.bounds.height - spacing))
    }

    /// The avatar's frame from the cell's top left; `nil` while a follow-up hides it.
    var avatarFrame: NSRect? {
        guard !avatar.isHidden else {
            return nil
        }
        let frame = avatar.frame
        return isFlipped
            ? frame
            : NSRect(
                x: frame.minX, y: bounds.height - frame.maxY, width: frame.width,
                height: frame.height)
    }

    override func draw(_ dirtyRect: NSRect) {
        let box = box
        defer { drawConnector() }
        let lit = isHovered || isEditing
        // The official client's sheet: the reply's tint takes the mention's place, and its
        // hovered color the hover tint's.
        if isReplyTarget {
            (lit ? Palette.replyingBackgroundHover : Palette.replyingBackground).setFill()
            box.fill(using: .sourceOver)
            Palette.brand.setFill()
            NSRect(x: box.minX, y: box.minY, width: 2, height: box.height).fill()
            return
        }
        if mentioned {
            Palette.mentionedBackground.setFill()
            box.fill(using: .sourceOver)
            Palette.mentionedBar.setFill()
            NSRect(x: box.minX, y: box.minY, width: 2, height: box.height).fill()
        }
        if lit {
            Palette.hoverBackground.setFill()
            box.fill(using: .sourceOver)
        }
    }

    private func drawConnector() {
        guard let threadBox, !threadBox.isHidden, !avatar.isHidden else {
            return
        }
        ThreadBoxView.drawConnector(
            under: avatar.frame, to: threadBox.convert(threadBox.boxFrame, to: self),
            flipped: isFlipped)
    }

    @objc private func threadBoxClicked() {
        onOpenThread()
    }

    private func boxView() -> ThreadBoxView {
        if let threadBox {
            return threadBox
        }
        let box = ThreadBoxView()
        box.images = images
        box.animatesEmoji = content.animatesEmoji
        box.topInset = Self.boxGap - Self.spacing
        box.target = self
        box.action = #selector(threadBoxClicked)
        let anchor: NSView = reactions ?? extras
        let after = stack.views(in: .top).firstIndex(of: anchor).map { $0 + 1 } ?? 0
        stack.insertView(box, at: after, in: .top)
        box.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true
        threadBox = box
        return box
    }

    private func reactionsView() -> ReactionRowView {
        if let reactions {
            return reactions
        }
        let row = ReactionRowView()
        row.images = images
        row.animatesEmoji = content.animatesEmoji
        row.preferredWidth = max(0, bounds.width - Self.textLeading - Self.textTrailing)
        row.onPill = { [weak self] pill in self?.onReaction(pill) }
        row.onAdd = { [weak self] button in self?.onAddReaction(button) }
        row.tooltip = { [weak self] pill in self?.reactionTooltip(pill) }
        row.rolls = { [weak self] in self?.reactionsRoll() ?? false }
        let after = stack.views(in: .top).firstIndex(of: extras).map { $0 + 1 } ?? 0
        stack.insertView(row, at: after, in: .top)
        row.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true
        reactions = row
        return row
    }

    private func attachmentsView() -> AttachmentsView {
        if let attachments {
            return attachments
        }
        let view = AttachmentsView()
        view.images = images
        view.placeholders = placeholders
        view.onMedia = { [weak self] attachment, action, tile in self?.onMedia(attachment, action, tile) }
        view.onOpenFile = { [weak self] attachment in self?.onOpenFile(attachment) }
        view.onDownloadFile = { [weak self] attachment in self?.onDownloadFile(attachment) }
        let anchor: NSView = (editor?.superview === stack ? editor : nil) ?? content
        let after = stack.views(in: .top).firstIndex(of: anchor).map { $0 + 1 } ?? 0
        stack.insertView(view, at: after, in: .top)
        view.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true
        attachments = view
        return view
    }

    private func embedsView() -> EmbedsView {
        if let embeds {
            return embeds
        }
        let view = EmbedsView()
        view.images = images
        view.placeholders = placeholders
        view.onAction = { [weak self] embed, action in self?.onEmbed(embed, action) }
        view.onLink = { [weak self] url in self?.onLink(url) }
        view.onExpression = { [weak self] target, rect in self?.onExpression(target, rect) }
        view.messageMenu = content.messageMenu
        view.animatesEmoji = content.animatesEmoji
        view.detectsExpressions = expressionsEnabled
        view.loopSource = { [weak self] key in await self?.loopSource(key) }
        let anchor: NSView = attachments ?? (editor?.superview === stack ? editor : nil) ?? content
        let after = stack.views(in: .top).firstIndex(of: anchor).map { $0 + 1 } ?? 0
        stack.insertView(view, at: after, in: .top)
        view.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true
        embeds = view
        return view
    }

    private func stickerRow() -> StickerRow {
        if let stickers {
            return stickers
        }
        let row = StickerRow()
        row.images = images
        row.animates = animatesStickers
        row.onSticker = { [weak self] sticker, rect in self?.onExpression(.sticker(sticker), rect) }
        // Discord's accessories: the media, the embeds, the stickers, then what follows them.
        let before = stack.views(in: .top).firstIndex(of: extras) ?? 0
        stack.insertView(row, at: before, in: .top)
        row.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true
        stickers = row
        return row
    }

    private func replyViews() -> (line: ReplyLineView, spine: ReplySpineView) {
        if let builtReply {
            return builtReply
        }
        let line = ReplyLineView()
        let spine = ReplySpineView()
        line.images = images
        line.animatesEmoji = content.animatesEmoji
        line.hovered = replyHovered
        spine.hovered = replyHovered
        spine.alphaValue = stack.alphaValue
        line.content.target = self
        line.content.action = #selector(replyClicked)
        spine.target = self
        spine.action = #selector(replyClicked)
        stack.insertView(line, at: 0, in: .top)
        stack.setCustomSpacing(ReplyLineView.gapBelow, after: line)
        addSubview(spine, positioned: .above, relativeTo: avatar)
        NSLayoutConstraint.activate([
            line.widthAnchor.constraint(equalTo: stack.widthAnchor),
            spine.leadingAnchor.constraint(equalTo: leadingAnchor, constant: ReplySpineView.leading),
            spine.topAnchor.constraint(equalTo: line.topAnchor),
            spine.widthAnchor.constraint(equalToConstant: ReplySpineView.size.width),
            spine.heightAnchor.constraint(equalToConstant: ReplySpineView.size.height),
        ])
        // Hidden only now: a stack may keep a hidden view out of its tree, and the spine's top
        // constraint needs the line in it.
        line.isHidden = true
        spine.isHidden = true
        builtReply = (line, spine)
        return (line, spine)
    }

    private func build() {
        content.onLink = { [weak self] url in self?.onLink(url) }
        content.onExpression = { [weak self] target, rect in self?.onExpression(target, rect) }
        content.detectsExpressions = expressionsEnabled
        content.messageMenu = { [weak self] in self?.menuItems() ?? [] }
        avatar.translatesAutoresizingMaskIntoConstraints = false
        avatar.placeholder = .disc
        avatar.cornerRadius = Self.avatarSize / 2
        hoverTime.font = TypeScale.hoverTime.nsFont
        hoverTime.textColor = Palette.chatTextMuted
        hoverTime.alignment = .right
        extras.messageMenu = content.messageMenu

        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = Self.spacing
        stack.translatesAutoresizingMaskIntoConstraints = false
        stack.setViews([header, content, extras], in: .top)
        for view in rowFlash.views + [avatar, stack, hoverTime] {
            addSubview(view)
        }

        let top = stack.topAnchor.constraint(equalTo: topAnchor, constant: Self.continuationTop)
        let bottom = stack.bottomAnchor.constraint(
            equalTo: bottomAnchor, constant: -Self.continuationBottom)
        let avatarBottom = bottomAnchor.constraint(
            greaterThanOrEqualTo: avatar.bottomAnchor, constant: Self.avatarBottomInset)
        // While the table moves row views in an update, a group start can sit in a shorter row
        // for a moment; required, this would conflict with it and log at length.
        avatarBottom.priority = .init(999)
        self.top = top
        self.bottom = bottom
        self.avatarBottom = avatarBottom
        NSLayoutConstraint.activate([
            top, bottom,
            stack.leadingAnchor.constraint(equalTo: leadingAnchor, constant: Self.textLeading),
            stack.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -Self.textTrailing),
            header.widthAnchor.constraint(equalTo: stack.widthAnchor),
            content.widthAnchor.constraint(equalTo: stack.widthAnchor),
            extras.widthAnchor.constraint(equalTo: stack.widthAnchor),
            avatar.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 16),
            avatar.topAnchor.constraint(equalTo: header.topAnchor),
            avatar.widthAnchor.constraint(equalToConstant: Self.avatarSize),
            avatar.heightAnchor.constraint(equalToConstant: Self.avatarSize),
            hoverTime.trailingAnchor.constraint(equalTo: leadingAnchor, constant: 56),
            // Its digits centered on a plain first line's capitals: a jumbo line or a sticker doesn't move it.
            hoverTime.firstBaselineAnchor.constraint(
                equalTo: stack.topAnchor,
                constant: MessageText.firstLineMiddle + TypeScale.hoverTime.nsFont.capHeight / 2),
        ])
    }

    @objc private func replyClicked() {
        onReplyJump()
    }

    @objc private func retryClicked() {
        onRetry()
    }

    @objc private func deleteClicked() {
        onDelete()
    }

    @objc private func jumpClicked() {
        onJump()
    }

    private func updateJump() {
        let shows = offersJump && isHovered
        if shows, jump == nil {
            let button = StarterJumpButton()
            button.target = self
            button.action = #selector(jumpClicked)
            addSubview(button)
            jump = button
        }
        jump?.isHidden = !shows
        if shows {
            placeJump()
        }
    }

    // On the name's line, its right edge where the hover bar's is on other rows.
    private func placeJump() {
        guard let jump, !jump.isHidden else {
            return
        }
        let box = box
        let height = StarterJumpButton.height
        let line = header.isHidden ? nil : header.convert(header.bounds, to: self)
        let middle =
            line?.midY
            ?? (isFlipped
                ? box.minY + Self.groupInset + height / 2 : box.maxY - Self.groupInset - height / 2)
        let width = jump.fittingWidth
        jump.frame = backingAlignedRect(
            NSRect(
                x: box.maxX - MessageHoverBar.trailing - width, y: middle - height / 2, width: width,
                height: height),
            options: .alignAllEdgesNearest)
    }

    private static func extras(_ message: Message) -> NSAttributedString {
        var lines: [NSAttributedString] = []
        if message.componentsV2 {
            lines.append(
                CellText.symbolLine(
                    "square.grid.2x2", "This message uses a layout Akari can't show yet"))
        }
        let joined = NSMutableAttributedString()
        for (index, line) in lines.enumerated() {
            if index > 0 {
                joined.append(NSAttributedString(string: "\n"))
            }
            joined.append(line)
        }
        return joined
    }
}

// The tag is centered on the name's line, and the time shares the name's baseline, so a stack
// view with one alignment can't hold all three.
private final class HeaderRow: NSView {
    private let name = CellText.label()
    private let appTag = TagLabel()
    private let time = CellText.label()
    private var timeAfterName: NSLayoutConstraint?
    private var timeAfterTag: NSLayoutConstraint?

    init() {
        super.init(frame: .zero)
        translatesAutoresizingMaskIntoConstraints = false
        name.font = TypeScale.username.nsFont
        name.textColor = Palette.textStrong
        name.lineBreakMode = .byTruncatingTail
        name.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        time.font = TypeScale.messageTime.nsFont
        time.textColor = Palette.chatTextMuted
        appTag.translatesAutoresizingMaskIntoConstraints = false
        for view in [name, appTag, time] as [NSView] {
            addSubview(view)
        }
        let timeAfterName = time.leadingAnchor.constraint(equalTo: name.trailingAnchor, constant: 4)
        let timeAfterTag = time.leadingAnchor.constraint(
            equalTo: appTag.trailingAnchor, constant: 4)
        self.timeAfterName = timeAfterName
        self.timeAfterTag = timeAfterTag
        NSLayoutConstraint.activate([
            name.leadingAnchor.constraint(equalTo: leadingAnchor),
            name.topAnchor.constraint(equalTo: topAnchor),
            name.bottomAnchor.constraint(equalTo: bottomAnchor),
            appTag.leadingAnchor.constraint(equalTo: name.trailingAnchor, constant: 4),
            appTag.centerYAnchor.constraint(equalTo: name.centerYAnchor),
            time.firstBaselineAnchor.constraint(equalTo: name.firstBaselineAnchor),
            time.trailingAnchor.constraint(lessThanOrEqualTo: trailingAnchor),
            timeAfterName,
        ])
    }

    required init?(coder: NSCoder) {
        nil
    }

    // The name sets the row's height; the tag and the time hang off it.
    var height: CGFloat {
        name.intrinsicContentSize.height
    }

    func show(name: String, tagged: Bool, time: String, fullDate: String) {
        self.name.stringValue = name
        appTag.isHidden = !tagged
        // Off before on: both at once can't be satisfied.
        let (off, on) = tagged ? (timeAfterName, timeAfterTag) : (timeAfterTag, timeAfterName)
        off?.isActive = false
        on?.isActive = true
        self.time.stringValue = time
        self.time.toolTip = fullDate
    }

    override func menu(for event: NSEvent) -> NSMenu? {
        rowMessageMenu(for: event)
    }
}

private final class TagLabel: NSTextField {
    init() {
        super.init(frame: .zero)
        stringValue = "APP"
        isEditable = false
        isBordered = false
        drawsBackground = false
        font = TypeScale.appTag.nsFont
        textColor = .white
        alignment = .center
        wantsLayer = true
        layer?.backgroundColor = Palette.brand.cgColor
        layer?.cornerRadius = 3
    }

    required init?(coder: NSCoder) {
        nil
    }

    override var intrinsicContentSize: NSSize {
        let size = super.intrinsicContentSize
        return NSSize(width: size.width + 8, height: size.height + 2)
    }

    override func menu(for event: NSEvent) -> NSMenu? {
        rowMessageMenu(for: event)
    }

    override class var cellClass: AnyClass? {
        get { TagCell.self }
        set {}
    }

    // The pill is the whole frame, so layout gaps measure from its edge.
    override var alignmentRectInsets: NSEdgeInsets {
        NSEdgeInsetsZero
    }
}

// Centers the capitals by their height; the line's ascender and descender would push them up.
private final class TagCell: NSTextFieldCell {
    override func drawInterior(withFrame cellFrame: NSRect, in controlView: NSView) {
        guard let font, let context = NSGraphicsContext.current?.cgContext else {
            return
        }
        let text = NSAttributedString(
            string: stringValue, attributes: [.font: font, .foregroundColor: textColor ?? .white])
        let line = CTLineCreateWithAttributedString(text)
        let width = CTLineGetTypographicBounds(line, nil, nil, nil)
        let flipped = controlView.isFlipped
        context.saveGState()
        context.textMatrix = flipped ? CGAffineTransform(scaleX: 1, y: -1) : .identity
        context.textPosition = CGPoint(
            x: cellFrame.midX - width / 2,
            y: cellFrame.midY + (flipped ? 1 : -1) * font.capHeight / 2)
        CTLineDraw(line, context)
        context.restoreGState()
    }
}

final class FailedLine: NSView {
    static let height: CGFloat = 20
    static let notSent = "Not sent."
    static let replyDeleted = "Not sent: the message it replies to was deleted."
    let retry = FailedLine.button("Retry")
    let delete = FailedLine.button("Delete")
    private let label = CellText.label()

    func show(replyDeleted: Bool) {
        label.stringValue = replyDeleted ? Self.replyDeleted : Self.notSent
    }

    var text: String { label.stringValue }

    init() {
        super.init(frame: .zero)
        translatesAutoresizingMaskIntoConstraints = false
        label.stringValue = Self.notSent
        label.font = TypeScale.detail.nsFont
        label.textColor = Palette.danger
        let row = RowStack(views: [label, retry, delete])
        row.orientation = .horizontal
        row.spacing = 8
        row.translatesAutoresizingMaskIntoConstraints = false
        addSubview(row)
        NSLayoutConstraint.activate([
            heightAnchor.constraint(equalToConstant: Self.height),
            row.leadingAnchor.constraint(equalTo: leadingAnchor),
            row.centerYAnchor.constraint(equalTo: centerYAnchor),
        ])
    }

    required init?(coder: NSCoder) {
        nil
    }

    override func menu(for event: NSEvent) -> NSMenu? {
        rowMessageMenu(for: event)
    }

    private static func button(_ title: String) -> NSButton {
        let button = RowButton(title: title, target: nil, action: nil)
        button.isBordered = false
        button.attributedTitle = NSAttributedString(
            string: title,
            attributes: [.font: TypeScale.detail.nsFont, .foregroundColor: Palette.textLink])
        return button
    }
}

@MainActor
protocol FlashableRow: NSView {
    func flash(elapsed: TimeInterval?, reducesMotion: Bool)
}

// Discord's flash: two layers, 0.2 s in, held to 2 s, 0.6 s out; the upper one has the bar
// and blinks twice in its first 0.6 s.
@MainActor
final class RowFlash {
    private static let flashKey = "flash"
    static let hold: TimeInterval = 2
    static let fadeIn: TimeInterval = 0.2
    static let fadeOut: TimeInterval = 0.6
    static let blink: TimeInterval = 0.6

    private let baseView = FlashView()
    private let overlayView = FlashView()
    let layer = CALayer()
    let overlay = CALayer()
    let bar = CALayer()

    init() {
        baseView.layer = layer
        baseView.wantsLayer = true
        layer.cornerRadius = 4
        layer.maskedCorners = [.layerMaxXMinYCorner, .layerMaxXMaxYCorner]
        layer.opacity = 0
        overlay.cornerRadius = 4
        overlay.maskedCorners = layer.maskedCorners
        overlay.opacity = 0
        overlay.addSublayer(bar)
        overlayView.layer = overlay
        overlayView.wantsLayer = true
    }

    var views: [NSView] { [baseView, overlayView] }
    var animation: CAAnimation? { layer.animation(forKey: Self.flashKey) }
    var overlayAnimation: CAAnimation? { overlay.animation(forKey: Self.flashKey) }
    var frame: NSRect { baseView.frame }

    func place(in box: NSRect) {
        baseView.frame = box
        overlayView.frame = box
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        bar.frame = NSRect(x: 0, y: 0, width: 2, height: box.height)
        CATransaction.commit()
    }

    func flash(
        elapsed: TimeInterval?, reducesMotion: Bool, in box: NSRect, appearance: NSAppearance
    ) {
        layer.removeAnimation(forKey: Self.flashKey)
        overlay.removeAnimation(forKey: Self.flashKey)
        let length = reducesMotion ? Self.hold : Self.hold + Self.fadeOut
        guard let elapsed, elapsed < length else {
            return
        }
        let times = { (seconds: [TimeInterval]) in seconds.map { NSNumber(value: $0 / length) } }
        let base: CAAnimation
        let upper: CAAnimation
        if reducesMotion {
            let hold = CABasicAnimation(keyPath: "opacity")
            hold.fromValue = 1.0
            hold.toValue = 1.0
            base = hold
            upper = hold
        } else {
            // CSS's ease and ease-in-out.
            let ease = CAMediaTimingFunction(controlPoints: 0.25, 0.1, 0.25, 1)
            let easeInOut = CAMediaTimingFunction(controlPoints: 0.42, 0, 0.58, 1)
            let linear = CAMediaTimingFunction(name: .linear)
            let fade = CAKeyframeAnimation(keyPath: "opacity")
            fade.values = [0.0, 1.0, 1.0, 0.0]
            fade.keyTimes = times([0, Self.fadeIn, Self.hold, length])
            fade.timingFunctions = [ease, linear, ease]
            base = fade
            // The official client's pulse: out and in twice, at fifths of 0.6 s.
            let blink = CAKeyframeAnimation(keyPath: "opacity")
            let fifth = Self.blink / 5
            blink.values = [1.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0]
            blink.keyTimes = times([0, fifth, 2 * fifth, 3 * fifth, 4 * fifth, Self.hold, length])
            blink.timingFunctions = [easeInOut, easeInOut, easeInOut, easeInOut, linear, ease]
            upper = blink
        }
        // A legacy scroller's gutter can change without a layout of the cell.
        place(in: box)
        appearance.performAsCurrentDrawingAppearance {
            layer.backgroundColor = Palette.messageHighlight.cgColor
            overlay.backgroundColor = Palette.messageHighlight.cgColor
            bar.backgroundColor = Palette.textBrand.cgColor
        }
        for (target, animation) in [(layer, base), (overlay, upper)] {
            animation.duration = length
            animation.beginTime = target.convertTime(CACurrentMediaTime(), from: nil) - elapsed
            target.add(animation, forKey: Self.flashKey)
        }
    }
}

// Under the message's text; clicks and hover go to the cell.
private final class FlashView: NSView {
    override func hitTest(_ point: NSPoint) -> NSView? {
        nil
    }
}
