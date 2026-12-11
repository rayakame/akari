import AkariKit
import AppKit

struct MessageTableState: Equatable {
    var rows: [MessageListModel.Row]
    var atPresent = true
    var reachedOldest = false
    var loading: MessageListModel.Load?
    var failedLoads: [MessageListModel.Load: RequestError] = [:]
    var start: ChannelStart?
    var postBar: PostBar?
    var channelId: ChannelId?
    var lastLoad: LoadTrace?
    var openedAt: ContinuousClock.Instant?
    var openedFrom = MessageListModel.Origin.network
    var revealedSpoilers: Set<SpoilerKey> = []
    var revealedMedia: Set<MediaKey> = []
    var shownSensitive: Set<MediaKey> = []
    var showsAltText = false
    // "Show emoji reactions": the hover bar follows it, a row without pills stays the same.
    var showsReactions = true
    /// The rows' channels whose videos and audio offer no Download (Discord's channel option).
    var hiddenDownloads: Set<ChannelId> = []
    var newMessages: MessageId?
    var unreadJumps = 0
    var messageJump: MessageListModel.MessageJump?
    var actionsVersion = 0
    /// The message the pending reply answers: its row is tinted.
    var replyingTo: MessageId?
    var editing: EditModel.Editing?
    /// The account's message length limit, which the editor's counter counts down from.
    var editLimit = 2000
    // Kept clear above the start's icon for what covers the list's top.
    var startRoom: CGFloat = 0
    /// Where the rows' images come from; `nil` shows placeholders only.
    var images = ImageCacheRef(nil)
    var motion = MotionPolicy.default
    /// The window is key and the app active: what every animation needs.
    var focused = false
}

/// The session's caches by identity, so the state stays `Equatable`.
struct ImageCacheRef: Equatable {
    let cache: ImageCache?
    let placeholders: PlaceholderCache?

    init(_ cache: ImageCache?, placeholders: PlaceholderCache? = nil) {
        self.cache = cache
        self.placeholders = placeholders
    }

    static func == (lhs: ImageCacheRef, rhs: ImageCacheRef) -> Bool {
        lhs.cache === rhs.cache && lhs.placeholders === rhs.placeholders
    }
}

// Row updates only: a full reloadData() would lose the scroll position.
final class MessageTableController: NSObject, NSTableViewDataSource, NSTableViewDelegate {
    typealias Schedule = @MainActor (Date, @escaping @MainActor () -> Void) -> () -> Void
    typealias Build =
        @MainActor (Message, Set<UInt16>, Date, TimestampText) -> MessageText.Built

    let tableView: MessageTableView
    let scrollView = NSScrollView()
    // Strong: the bridge that implements it holds nothing that leads back here.
    var actions: MessageListActions?
    /// The card over a hovered emoji or sticker, and a clicked one's popout.
    let hoverCard = ExpressionHoverCard()
    let expressionPopout = ExpressionPopoutPresenter()
    let emojiPicker = EmojiPickerPresenter()
    private let clipView = BottomClipView()
    private static var created = 0
    // Tells tables apart in the scroll log, so a replaced scroll view shows.
    private let number: Int
    private(set) var timeline: MessageTimeline {
        didSet {
            lineRow = timeline.items.firstIndex {
                if case .newMessages = $0 { true } else { false }
            }
        }
    }
    // Kept with the timeline: every scroll asks for it.
    private(set) var lineRow: Int?
    // Measured inside SwiftUI's update or the table's layout, so it reaches the model on the next
    // turn; the last measure of a turn wins.
    private var measuredLine: (onScreen: Bool, line: MessageId)?
    private(set) var lineReport: Task<Void, Never>?
    var reducesMotion: () -> Bool = { NSWorkspace.shared.accessibilityDisplayShouldReduceMotion }
    // The row a jump landed on, and when: Discord flashes it.
    private var flash: (row: MessageTimeline.ItemId, since: Date)?
    private let calendarSource: () -> Calendar
    private let localeSource: () -> Locale
    private var calendar: Calendar
    private var locale: Locale
    private var times: TimestampText
    private let now: () -> Date
    private let notifications: NotificationCenter
    nonisolated(unsafe) private var timeObservers: [NSObjectProtocol] = []
    // Where the pointer is, in window coordinates; nil when hover shouldn't show.
    private let pointer: () -> NSPoint?
    private var filled = false
    private var sticksToBottom = true {
        didSet {
            if !sticksToBottom {
                heldPinBottom = nil
            }
            if sticksToBottom != oldValue {
                actions?.atBottomChanged(sticksToBottom)
            }
        }
    }
    // Where the rows ended when pinning began waiting for a gesture to end: measured from it,
    // rows arriving below don't unpin the list, only the user's own scroll to older ones does.
    private var heldPinBottom: CGFloat?
    private var atPresent = true
    private(set) var state = MessageTableState(rows: [])
    private var revealed: [MessageId: Set<UInt16>] = [:]
    private var relativeTimes: [MessageId: Date] = [:]
    private let schedule: Schedule
    private let onScreen: @MainActor (NSWindow) -> Bool
    private let build: Build
    // Shared by the height pass and the cell, so a row's text is built once per change (D71).
    // A row's embeds with their texts built, for its cell and its height.
    private var embedTexts:
        [MessageId: (message: Message, revealed: Set<UInt16>, media: MessageCell.MediaState, shown: [EmbedView.Shown])] =
            [:]
    private var texts: [MessageId: (message: Message, revealed: Set<UInt16>, built: MessageText.Built)] =
        [:]
    // A thread box's newest message as the box shows it, and when the box's time changes.
    private var boxContents: [MessageId: (message: Message, text: NSAttributedString)] = [:]
    private var boxTimes: [MessageId: Date] = [:]
    // A reply line's text, built once per change of the line, and when a time in it changes.
    private var replyTexts: [MessageId: (line: ReplyLine, text: NSAttributedString)] = [:]
    private var replyTimes: [MessageId: Date] = [:]
    nonisolated(unsafe) private var relativeTimer: (date: Date, cancel: () -> Void)?
    private var lastRelativeFire = Date.distantPast
    // A page that lands while the list is bounced past its top waits for the bounce to end:
    // moving the clip under AppKit's rubber band would fight it.
    private var heldState: MessageTableState?
    // An opening whose row wasn't there yet: it is revealed and focused once the row comes.
    private var revealOwed: Int?
    // A request since the last state, so scrolling doesn't ask twice before the model answers.
    private var requested = false
    private var anchor: (id: MessageTimeline.ItemId, offset: CGFloat)?
    // Clip moves from the controller's own updates and scrolls aren't the user's.
    private var ownChanges = 0
    private var lastClipOrigin = NSPoint.zero
    private var hovered: MessageTimeline.ItemId?
    // Where `hovered` was in the timeline when it was set: a hint, checked before every use.
    private var hoveredIndex = -1
    // The group whose header plays: the hovered row's first message.
    private var hoveredGroup: MessageTimeline.ItemId?
    private weak var underlinedText: MessageTextView?
    private weak var hoveredBox: ThreadBoxView?
    private weak var hoveredTile: MediaTileView?
    private weak var hoveredOverlay: OverlayButton?
    private weak var hoveredFileName: FileNameButton?
    private weak var hoveredFile: FileRowView?
    private weak var hoveredAction: HoverActionButton?
    private weak var hoveredJump: StarterJumpButton?
    private weak var hoveredReply: MessageCell?
    /// The hovered message's buttons: one bar for the list, over the rows.
    let hoverBar = MessageHoverBar()
    let editor = MessageEditorView()
    private weak var hoveredEditorLink: EditorLink?
    private weak var hoveredBarButton: HoverBarButton?
    private weak var hoveredQuick: QuickReactionButton?
    private weak var hoveredPill: ReactionPillButton?
    private weak var hoveredAdd: ReactionAddButton?
    private weak var hoveredMore: ReactionMoreButton?
    // The row and Shift state the bar's buttons were read for.
    private var barShown: (row: MessageTimeline.ItemId, shift: Bool)?
    // A row's content changed: its bar is read again.
    private var barStale = false
    // A bar button is held down: until its release the bar is its row's or nobody's.
    private var barPressed = false
    // The row whose menu is open keeps its tint and bar, whatever the pointer does.
    private var selected: MessageTimeline.ItemId?
    private weak var moreMenu: NSMenu?
    // A post's bar lights no row. By ID: the cell of a row's add button may show another message
    // by the time the picker closes.
    private var shownPicker: (item: MessageTimeline.ItemId, location: ReactionLocation)?
    private var pickerRow: MessageTimeline.ItemId? {
        shownPicker.flatMap { $0.location == .forumToolbar ? nil : $0.item }
    }
    private var pickerBar: MessageTimeline.ItemId? {
        shownPicker.flatMap { $0.location == .picker ? $0.item : nil }
    }
    private var pickerAdd: MessageTimeline.ItemId? {
        shownPicker.flatMap { $0.location == .inlineButton ? $0.item : nil }
    }
    private var moreSelected = false
    // The press of an Option-click was taken: its drag and release are too.
    private var optionClickTaken = false
    // The cell under a left press. A row's buttons act through their cell's closures, so while
    // the button is down `reuse` hands it to no other row.
    private var pressedCell: NSView?
    /// The modifier keys held now, and at a click.
    var modifiers: () -> NSEvent.ModifierFlags = { NSEvent.modifierFlags }
    /// Whether the left mouse button is down now.
    var leftButtonDown: () -> Bool = { NSEvent.pressedMouseButtons & 1 != 0 }
    /// Shows the More button's menu at a point of a view; tests record it instead.
    var popUp: (NSMenu, NSPoint, NSView) -> Void = { menu, point, view in
        menu.popUp(positioning: nil, at: point, in: view)
    }
    nonisolated(unsafe) private var eventMonitor: Any?
    /// The save panel's answer for a suggested name, for tests; `nil` shows the panel.
    var chooseSaveURL: ((String) async -> URL?)?
    /// What a failed save says, for tests; `nil` shows an alert on the window.
    var onSaveFailure: ((String) -> Void)?
    /// An ALT button's description, open beside it.
    private(set) var altText: NSPopover?
    let viewer = MediaViewer()
    // The media of the rows a screen above and below what shows, asked before it scrolls in.
    private(set) var prefetching: [ImageSpec: Task<Void, Never>] = [:]
    private var prefetchFailed: Set<ImageSpec> = []
    // Paging posts willStart and didLive but no didEnd, so a live scroll also ends when its
    // notifications stop.
    private var liveScrollEnded = true
    private var lastLiveScroll = Date.distantPast
    private var liveScrollGeneration = 0
    /// How long after its last notification a live scroll counts as over; tests set it.
    var liveScrollQuiet: TimeInterval = 0.5
    // The status strip above the composer lies over the list's bottom; the official client
    // leaves just that below its newest message.
    private static let restingInset = ComposerStatus.height
    // Exact heights before a row shows: automatic heights start as estimates and change when a
    // fling first reaches a row, which moves the bottom under it.
    private var rowHeights: [MessageTimeline.ItemId: CGFloat] = [:]
    private var rowHeightsWidth: CGFloat = 0
    private(set) var measuredRowCount = 0
    private var placeholderHeight = PlaceholderCell.height(forViewHeight: 0)
    private struct Applied {
        let started: ContinuousClock.Instant
        let render: Duration
        let inserted: Set<MessageId>
        let held: Duration?
        var shown: ContinuousClock.Instant?
    }
    // The last few updates, so a page's line finds the one that brought its rows.
    private var applied: [Applied] = []
    private var heldSince: ContinuousClock.Instant?
    private var loggedLoad = 0
    // Pages waiting for their rows to be shown; one whose rows never show drops out after a few.
    private var pendingLoads: [LoadTrace] = []
    private var openLogged = false
    // A channel opened from disk logs its line once the page that refreshed it is shown.
    private var diskOpen: (channel: ChannelId, at: ContinuousClock.Instant, after: Duration)?
    private var latestShown: ContinuousClock.Instant?
    private var freshShown = false
    var milestone: (String) -> Void = { LaunchLog.mark($0) }
    private var pendingOpen:
        (
            channel: ChannelId, from: MessageListModel.Origin, at: ContinuousClock.Instant,
            update: ContinuousClock.Instant?
        )?

    init(
        tableView: MessageTableView = MessageTableView(),
        calendar: @escaping () -> Calendar = { .autoupdatingCurrent },
        locale: @escaping () -> Locale = { .autoupdatingCurrent },
        now: @escaping () -> Date = Date.init, pointer: (() -> NSPoint?)? = nil,
        notifications: NotificationCenter = .default,
        schedule: @escaping Schedule = MessageTableController.timer,
        onScreen: @escaping @MainActor (NSWindow) -> Bool = MessageTableController.isOnScreen,
        build: @escaping Build = MessageText.build
    ) {
        self.schedule = schedule
        self.onScreen = onScreen
        self.build = build
        self.tableView = tableView
        calendarSource = calendar
        localeSource = locale
        self.calendar = calendar()
        self.locale = locale()
        times = TimestampText(
            locale: self.locale, timeZone: self.calendar.timeZone, calendar: self.calendar)
        self.now = now
        self.notifications = notifications
        self.pointer =
            pointer ?? { [weak tableView] in
                // Not under a window above it: the browser's shield, More Active Threads.
                guard let window = tableView?.window, window.isKeyWindow,
                    NSWindow.windowNumber(at: NSEvent.mouseLocation, belowWindowWithWindowNumber: 0)
                        == window.windowNumber
                else {
                    return nil
                }
                return window.mouseLocationOutsideOfEventStream
            }
        timeline = MessageTimeline(rows: [], calendar: self.calendar)
        Self.created += 1
        number = Self.created
        super.init()
        viewer.onOpenChange = { [weak self] open in
            self?.actions?.mediaViewerOpen(open)
        }
        configure()
        ScrollLog.log(
            "table \(number) created, elasticity "
                + ScrollLog.name(scrollView.verticalScrollElasticity))
    }

    func show(_ state: MessageTableState) {
        // Before SwiftUI sizes the list its column has AppKit's default width, where formatted
        // rows cost several times as much to build and measure; settling after the size shows it.
        guard scrollView.frame.width > 0 else {
            heldState = state
            return
        }
        if isLiveScrolling && isPastTheTop {
            heldState = state
            heldSince = heldSince ?? .now
            return
        }
        heldState = nil
        let wasFilled = filled
        let held = heldSince.map { $0.duration(to: .now) }
        heldSince = nil
        let started = ContinuousClock.now
        let previous = self.state
        self.state = state
        requested = false
        // Before the early return: leaving the present ends pinning even without new rows.
        atPresent = state.atPresent
        // The jump bar covers the bottom while older messages are shown.
        scrollView.contentInsets.bottom =
            Self.restingInset + (atPresent ? 0 : JumpBar.height + JumpBar.margin)
        let revealedNow = revealed(previous.revealedSpoilers, state.revealedSpoilers)
            .union(previous.revealedMedia.symmetricDifference(state.revealedMedia).map(\.messageId))
            .union(previous.shownSensitive.symmetricDifference(state.shownSensitive).map(\.messageId))
            .union(previous.showsAltText != state.showsAltText ? messageIds() : [])
            .union(rows(from: previous.hiddenDownloads.symmetricDifference(state.hiddenDownloads)))
        let next = timeline(of: state)
        let changes = TimelineChanges(from: timeline.items, to: next.items)
        if !changes.isEmpty {
            Signposts.interval("page lands") { apply(next, changes) }
            noteApply(started, inserting: changes.inserted, of: next, held: held)
        }
        reload(revealedNow)
        if previous.editing != state.editing {
            editingChanged(from: previous.editing)
        }
        // Also when the same update asked the editor's focus, which leaves its counter as it was.
        if previous.editLimit != state.editLimit, state.editing != nil {
            editor.limitChanged()
            editorResized()
        }
        // Whatever else the update changed of the edit, its row may have come with it.
        if let owed = revealOwed, state.editing?.opening == owed, let index = editedIndex {
            revealOwed = nil
            revealRow(index)
            editor.takeFocus()
        }
        if previous.showsReactions != state.showsReactions {
            barStale = true
            // The bar takes its new width first: the pointer's row is decided from the bar's frame.
            updateBar()
            updatePointer()
        } else if state.actionsVersion != previous.actionsVersion {
            barStale = true
            if changes.isEmpty {
                updateBar()
                updatePointer()
            }
        }
        if let item = pickerRow, !timeline.items.contains(where: { $0.id == item }) {
            emojiPicker.close()
        }
        // A new table for a model that jumped before doesn't jump again.
        if wasFilled, state.unreadJumps != previous.unreadJumps {
            scroll(toRow: lineRow, below: state.startRoom)
        }
        if previous.replyingTo != state.replyingTo {
            markReplyTarget()
        }
        // A table made for a list that jumped before scrolls only to a jump no table showed.
        if let jump = state.messageJump,
            wasFilled ? jump != previous.messageJump : jump.number > (actions?.lastShownJump() ?? .max)
        {
            actions?.jumpShown(jump.number)
            // Unless the line has been seen, the unread bar shows once it's out of sight.
            let bar = state.newMessages == nil ? 0 : UnreadBar.margin + UnreadBar.height
            let target = row(atOrAfter: jump.messageId)
            scroll(toRow: target, below: state.startRoom + bar, centered: true)
            startFlash(at: target, of: jump.messageId)
        }
        reportLine()
        updateRelativeTimer()
        prefetchMedia()
        hoverBar.images = state.images.cache
        if previous.focused != state.focused || previous.motion != state.motion
            || previous.images != state.images
        {
            updateAvatarAnimation()
            updateMediaAnimation()
            updateQuickAnimation()
            emojiPicker.view?.motion = state.motion
        }
        let startChanged = previous.start != state.start || previous.startRoom != state.startRoom
        if startChanged {
            remeasureStart()
        }
        if previous.loading != state.loading || previous.failedLoads != state.failedLoads
            || previous.reachedOldest != state.reachedOldest || startChanged
        {
            configureEdges()
        }
        askForMore()
        if !freshShown, let load = state.lastLoad, load.report != nil {
            freshShown = true
            milestone("first fresh page rendered")
        }
        noteLoad(state)
    }

    private func noteApply(
        _ started: ContinuousClock.Instant, inserting rows: IndexSet, of next: MessageTimeline,
        held: Duration?
    ) {
        guard LoadLog.enabled else {
            return
        }
        let inserted = rows.compactMap { index -> MessageId? in
            if case .message(let row, _) = next.items[index] { row.id } else { nil }
        }
        applied.append(
            Applied(
                started: started, render: started.duration(to: .now), inserted: Set(inserted),
                held: held))
        applied.removeFirst(max(0, applied.count - 8))
        // A nested transaction's completion runs once the outermost one is committed.
        CATransaction.begin()
        CATransaction.setCompletionBlock { [weak self] in
            self?.applyShown(started)
        }
        CATransaction.commit()
    }

    private func applyShown(_ started: ContinuousClock.Instant) {
        if let index = applied.lastIndex(where: { $0.started == started }) {
            applied[index].shown = .now
        }
        writeLoadLines()
    }

    private func noteLoad(_ state: MessageTableState) {
        guard LoadLog.enabled else {
            return
        }
        if !openLogged, filled, let channel = state.channelId, let openedAt = state.openedAt {
            openLogged = true
            pendingOpen = (channel, state.openedFrom, openedAt, applied.last?.started)
        }
        if let load = state.lastLoad, load.sequence > loggedLoad {
            loggedLoad = load.sequence
            if load.failure != nil {
                LoadLog.log(LoadLog.failure(load))
            } else if load.report != nil {
                pendingLoads.append(load)
                pendingLoads.removeFirst(max(0, pendingLoads.count - 8))
            }
        }
        writeLoadLines()
    }

    // A page's rows may have come in an earlier update than its trace, with the store's batch,
    // or in a later one, after a live scroll held them back.
    private func writeLoadLines() {
        if let open = pendingOpen,
            let shown = applied.last(where: { $0.started == open.update })?.shown
        {
            pendingOpen = nil
            let after = open.at.duration(to: shown)
            if open.from == .disk {
                diskOpen = (open.channel, open.at, after)
            } else {
                LoadLog.log(LoadLog.opened(open.channel, from: open.from, after: after))
            }
        }
        var waiting: [LoadTrace] = []
        for load in pendingLoads {
            guard let (line, shown) = pageLine(load) else {
                waiting.append(load)
                continue
            }
            LoadLog.log(line)
            if load.kind == .latest, latestShown == nil {
                latestShown = shown
            }
        }
        pendingLoads = waiting
        // An empty fresh page can be shown before the rows from disk are.
        if let open = diskOpen, let latestShown {
            diskOpen = nil
            LoadLog.log(
                LoadLog.opened(
                    open.channel, from: .disk, after: open.after,
                    fresh: open.at.duration(to: latestShown)))
        }
    }

    private func pageLine(_ load: LoadTrace) -> (String, ContinuousClock.Instant)? {
        if load.page.isEmpty {
            let now = ContinuousClock.now
            let line = LoadLog.page(
                load, render: nil, rows: 0, held: nil, shown: load.started.duration(to: now))
            return (line, now)
        }
        guard let update = applied.last(where: { !$0.inserted.isDisjoint(with: load.page) }),
            let shown = update.shown
        else {
            return nil
        }
        let line = LoadLog.page(
            load, render: update.render, rows: update.inserted.intersection(load.page).count,
            held: update.held, shown: load.started.duration(to: shown))
        return (line, shown)
    }

    deinit {
        notifications.removeObserver(self)
        for observer in timeObservers {
            notifications.removeObserver(observer)
        }
        relativeTimer?.cancel()
        if let eventMonitor {
            NSEvent.removeMonitor(eventMonitor)
        }
    }

    // Every height is measured again: system rows carry the time in their wrapped text.
    func refreshTimes() {
        MessageFormat.forgetFormats()
        calendar = calendarSource()
        locale = localeSource()
        times = TimestampText(locale: locale, timeZone: calendar.timeZone, calendar: calendar)
        texts.removeAll()
        embedTexts.removeAll()
        boxContents.removeAll()
        replyTexts.removeAll()
        rowHeights.removeAll()
        let next = timeline(of: state)
        let changes = TimelineChanges(from: timeline.items, to: next.items)
        if !changes.isEmpty {
            apply(next, changes)
        }
        keepingPlace {
            // Not only the visible rows: AppKit prepares row views beyond them, and a slight scroll
            // shows those as they are.
            var held = IndexSet()
            tableView.enumerateAvailableRowViews { _, row in
                if row >= 0 {
                    held.insert(row)
                }
            }
            if !held.isEmpty {
                reloadRows(held)
            }
            noteHeights(of: IndexSet(integersIn: 0..<tableView.numberOfRows))
        }
        updateRelativeTimer()
        updatePointer()
    }

    private func revealed(_ old: Set<SpoilerKey>, _ new: Set<SpoilerKey>) -> Set<MessageId> {
        guard old != new else {
            return []
        }
        revealed = Dictionary(grouping: new, by: \.messageId).mapValues { Set($0.map(\.index)) }
        return Set(old.symmetricDifference(new).map(\.messageId))
    }

    // The rows showing a message from one of `channels`.
    private func rows(from channels: Set<ChannelId>) -> Set<MessageId> {
        channels.isEmpty ? [] : Set(state.rows.filter { channels.contains($0.shown.channelId) }.map(\.id))
    }

    private func messageIds() -> Set<MessageId> {
        Set(timeline.items.compactMap { if case .message(let row, _) = $0 { row.id } else { nil } })
    }

    // A revealed spoiler keeps the height, but a relative time in the same row may not.
    private func reload(_ messages: Set<MessageId>) {
        guard !messages.isEmpty else {
            return
        }
        var rows = IndexSet()
        for (index, item) in timeline.items.enumerated() {
            if case .message(let row, _) = item, messages.contains(row.id) {
                rows.insert(index)
            }
        }
        guard !rows.isEmpty else {
            return
        }
        for index in rows {
            rowHeights[timeline.items[index].id] = nil
        }
        altText?.close()
        altText = nil
        barStale = true
        keepingPlace {
            reloadRows(rows)
            noteHeights(of: rows)
        }
        // The reloaded rows' views are new: the hover goes to them.
        updatePointer()
    }

    private func follow(_ url: URL, in row: MessageListModel.Row) {
        guard url.scheme == "akari" else {
            actions?.openLink(url, masked: false)
            return
        }
        if url.host() == "threads" {
            actions?.openThreads(of: row.message.channelId)
            return
        }
        if url.host() == "pins" {
            actions?.togglePins(of: row.message.channelId)
            return
        }
        if url.host() == "masked" {
            let value = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems?
                .first { $0.name == "url" }?.value
            if let target = value.flatMap(URL.init(string:)) {
                actions?.openLink(target, masked: true)
            }
            return
        }
        guard let value = url.pathComponents.last.flatMap({ UInt64($0) }) else {
            return
        }
        switch url.host() {
        case "spoiler":
            actions?.reveal(SpoilerKey(messageId: row.id, index: UInt16(clamping: value)))
        case "channel":
            actions?.openChannel(ChannelId(rawValue: value))
        case "thread":
            actions?.openThread(ChannelId(rawValue: value), from: row.message.channelId)
        case "message":
            actions?.jump(to: MessageId(rawValue: value))
        case "guild":
            actions?.openGuild(GuildId(rawValue: value))
        case "link":
            let links = row.shown.formatted.links
            if value < links.count, let target = URL(string: links[Int(value)].url) {
                actions?.openLink(target, masked: true)
            }
        default:
            break
        }
    }

    private func timeline(of state: MessageTableState) -> MessageTimeline {
        var edges: Set<MessageTimeline.Edge> = [state.reachedOldest ? .beginning : .older]
        if !state.atPresent {
            edges.insert(.newer)
        }
        return MessageTimeline(
            rows: state.rows, calendar: calendar, edges: edges, newMessages: state.newMessages,
            postBar: state.postBar)
    }

    // A scroll before the newest page lands cancels following the bottom.
    func jumpToPresent(load: Bool) {
        sticksToBottom = true
        anchor = nil
        if atPresent {
            ownChanges += 1
            defer { ownChanges -= 1 }
            scrollToBottom()
        } else if load {
            actions?.jumpToLatest()
        }
    }

    // Keeps the reader's place as clipMoved does after a user's scroll; it skips our own.
    // `centered`: the row's middle between `cover`, the top's overlays, and the bottom inset.
    private func scroll(toRow row: Int?, below cover: CGFloat, centered: Bool = false) {
        guard let row else {
            return
        }
        let rect = tableView.rect(ofRow: row)
        let shown = clipView.bounds.height - cover - scrollView.contentInsets.bottom
        let wanted = centered ? rect.midY - cover - shown / 2 : rect.minY - cover
        let range = clipView.originRange
        let y = min(max(wanted, range.lowerBound), range.upperBound)
        ownChanges += 1
        defer { ownChanges -= 1 }
        clipView.scroll(to: NSPoint(x: clipView.bounds.minX, y: y))
        scrollView.reflectScrolledClipView(clipView)
        sticksToBottom = isPinnedToBottom
        anchor = sticksToBottom ? nil : visibleAnchor(skipping: [])
        askForMore()
    }

    // Discord flashes the message itself only, not the one after a deleted target, and one at
    // a time.
    private func startFlash(at row: Int?, of message: MessageId) {
        if let old = flash.flatMap({ flash in timeline.items.firstIndex { $0.id == flash.row } }) {
            (tableView.view(atColumn: 0, row: old, makeIfNecessary: false) as? FlashableRow)?
                .flash(elapsed: nil, reducesMotion: false)
        }
        guard let row, case .message(let shown, _) = timeline.items[row],
            shown.message.id == message
        else {
            flash = nil
            return
        }
        flash = (timeline.items[row].id, now())
        (tableView.view(atColumn: 0, row: row, makeIfNecessary: true) as? FlashableRow)?
            .flash(elapsed: 0, reducesMotion: reducesMotion())
    }

    private func flashElapsed(_ id: MessageTimeline.ItemId) -> TimeInterval? {
        guard let flash, flash.row == id else {
            return nil
        }
        return now().timeIntervalSince(flash.since)
    }

    // A message deleted since leaves the one after it.
    private func row(atOrAfter message: MessageId) -> Int? {
        timeline.items.firstIndex { item in
            if case .message(let row, _) = item { row.message.id >= message } else { false }
        }
    }

    // Where it's drawn, mid-row, and not under the strip over the list's bottom. Only where rows
    // have their final places: a line passing by mid-update would count as seen for good.
    private func reportLine() {
        guard let row = lineRow, case .newMessages(let line) = timeline.items[row],
            timeline.items.count == tableView.numberOfRows, let window = tableView.window,
            onScreen(window)
        else {
            return
        }
        let y = tableView.rect(ofRow: row).midY
        let bounds = clipView.bounds
        let shown = y >= bounds.minY && y <= bounds.maxY - scrollView.contentInsets.bottom
        measuredLine = (shown, line)
        guard lineReport == nil else {
            return
        }
        lineReport = Task { [weak self] in
            guard let self else {
                return
            }
            lineReport = nil
            if let measured = measuredLine {
                measuredLine = nil
                actions?.newMessagesLineOnScreen(measured.onScreen, line: measured.line)
            }
        }
    }

    private var isPastTheTop: Bool {
        clipView.bounds.minY < clipView.originRange.lowerBound - 0.5
    }

    private func apply(_ next: MessageTimeline, _ changes: TimelineChanges) {
        let firstFill = !filled && !state.rows.isEmpty
        let width = tableView.tableColumns.first?.width ?? 0
        var reactionHeightChanged = IndexSet()
        for index in changes.reacted {
            let old = timeline.items.indices.contains(index) ? timeline.items[index] : nil
            let same =
                changes.removed.isEmpty && changes.inserted.isEmpty
                && old.map { sameReactionHeight(old: $0, new: next.items[index], width: width) }
                    == true
            if !same {
                reactionHeightChanged.insert(index)
            }
        }
        if !firstFill, changes.removed.isEmpty, changes.inserted.isEmpty, changes.reloaded.isEmpty,
            !changes.reacted.isEmpty, reactionHeightChanged.isEmpty
        {
            timeline = next
            barStale = true
            CATransaction.begin()
            CATransaction.setDisableActions(true)
            defer { CATransaction.commit() }
            showReactions(of: changes.reacted, notingHeights: IndexSet(), layOutVisible: true)
            updatePointer()
            return
        }
        let pin = firstFill || pinsToBottom
        let bottomBefore = tableView.contentHeight
        // Taken right before the update, live scroll or not: compensating for it moves nothing
        // the user sees, so it never fights a gesture.
        let place = pin ? nil : visibleAnchor(skipping: changes.removed)
        if let place {
            anchor = place
        }
        let before = place.flatMap { place in
            timeline.items.firstIndex { $0.id == place.id }.map { tableView.rect(ofRow: $0).minY }
        }
        let y = clipView.bounds.minY
        let fills = placeholderPlaces()
        let typing = editorFocused
        defer { refocusEditor(if: typing) }
        ownChanges += 1
        defer { ownChanges -= 1 }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        defer { CATransaction.commit() }
        for index in changes.removed {
            rowHeights[timeline.items[index].id] = nil
            if case .message(let row, _) = timeline.items[index] {
                relativeTimes[row.id] = nil
                texts[row.id] = nil
                embedTexts[row.id] = nil
                boxContents[row.id] = nil
                boxTimes[row.id] = nil
                replyTexts[row.id] = nil
                replyTimes[row.id] = nil
            }
        }
        for index in changes.reloaded {
            rowHeights[next.items[index].id] = nil
        }
        for index in reactionHeightChanged {
            rowHeights[next.items[index].id] = nil
        }
        timeline = next
        barStale = true
        Signposts.interval("row heights") {
            tableView.beginUpdates()
            if !changes.removed.isEmpty {
                tableView.removeRows(at: changes.removed, withAnimation: [])
            }
            if !changes.inserted.isEmpty {
                tableView.insertRows(at: changes.inserted, withAnimation: [])
            }
            tableView.endUpdates()
            if !changes.reloaded.isEmpty {
                reloadRows(changes.reloaded)
                noteHeights(of: changes.reloaded)
            }
            showReactions(of: changes.reacted, notingHeights: reactionHeightChanged)
        }
        if firstFill {
            filled = true
            sticksToBottom = true
            milestone("first channel rendered")
        }
        measureRows()
        if pin {
            // Pinning moves the content, so it waits until the user lets go.
            if !isLiveScrolling {
                scrollToBottom()
            } else if heldPinBottom == nil {
                heldPinBottom = bottomBefore
            }
        } else if let place, let before {
            restoreAnchor()
            logCompensation(place, before: before, y: y, changes: changes)
        }
        // Row views reach their rows only in the table's layout, which inside a SwiftUI update
        // can come a frame later: that frame showed them out of place.
        tableView.layoutSubtreeIfNeeded()
        logFills(fills, changes: changes)
        updatePointer()
    }

    // Whether a reaction-only change on a message row keeps its exact cached height.
    private func sameReactionHeight(
        old: MessageTimeline.Item, new: MessageTimeline.Item, width: CGFloat
    ) -> Bool {
        guard width > 0, width == rowHeightsWidth, rowHeights[new.id] != nil,
            case .message(let oldRow, let oldStarts) = old,
            case .message(let newRow, let newStarts) = new,
            oldRow.id == newRow.id, oldStarts == newStarts
        else {
            return false
        }
        switch (oldRow.reactions, newRow.reactions) {
        case (nil, nil):
            return true
        case (let before?, let after?):
            let column =
                newRow.noticeParts != nil
                ? NoticeCell.textWidth(cell: width)
                : MessageCell.textWidth(cell: width)
            return ReactionRowView.height(before, width: column)
                == ReactionRowView.height(after, width: column)
        case (nil, .some), (.some, nil):
            return false
        }
    }

    // Rows whose reactions alone changed keep their cells: the pills change in place, a count
    // rolls, and the row's height follows its lines of pills when those change.
    private func showReactions(
        of rows: IndexSet, notingHeights heightChanged: IndexSet, layOutVisible: Bool = false
    ) {
        guard !rows.isEmpty else {
            return
        }
        for index in rows {
            guard case .message(let row, _) = timeline.items[index] else {
                continue
            }
            let cell = tableView.view(atColumn: 0, row: index, makeIfNecessary: false)
            (cell as? MessageCell)?.showReactions(row.reactions, animated: true)
            (cell as? NoticeCell)?.showReactions(row.reactions, animated: true)
            if layOutVisible, let cell {
                cell.layoutSubtreeIfNeeded()
            }
        }
        noteHeights(of: heightChanged)
    }

    // A count rolls only where it can be seen moving: in the key window, with motion allowed.
    private func reactionsRoll() -> Bool {
        tableView.window?.isKeyWindow == true && !reducesMotion()
    }

    /// The names of a message's reactions arrived: its pills' tooltips read them.
    func reactionNamesArrived(for message: MessageId) {
        tableView.enumerateAvailableRowViews { rowView, index in
            guard timeline.items.indices.contains(index) else {
                return
            }
            let cell = rowView.view(atColumn: 0)
            switch timeline.items[index] {
            case .message(let row, _) where row.message.id == message:
                (cell as? MessageCell)?.reactions?.refreshTooltips()
                (cell as? NoticeCell)?.reactions?.refreshTooltips()
            case .postBar(let bar, _) where bar.post == message:
                (cell as? PostBarCell)?.reactions.refreshTooltips()
            default:
                break
            }
        }
    }

    // For height changes outside a timeline update: the reader's place stays, or the bottom.
    private func keepingPlace(_ change: () -> Void) {
        let place = pinsToBottom ? nil : visibleAnchor(skipping: [])
        if let place {
            anchor = place
        }
        let bottomBefore = tableView.contentHeight
        ownChanges += 1
        defer { ownChanges -= 1 }
        change()
        measureRows()
        if pinsToBottom {
            // As in apply: pinning moves the content, so it waits until the user lets go.
            if !isLiveScrolling {
                scrollToBottom()
            } else if heldPinBottom == nil {
                heldPinBottom = bottomBefore
            }
        } else {
            restoreAnchor()
        }
    }

    // At its default duration AppKit leaves the row views at their old places.
    private func noteHeights(of rows: IndexSet) {
        guard !rows.isEmpty else {
            return
        }
        NSAnimationContext.beginGrouping()
        NSAnimationContext.current.duration = 0
        tableView.noteHeightOfRows(withIndexesChanged: rows)
        NSAnimationContext.endGrouping()
    }

    // The table measures new rows only when asked for spans from the top and answers estimates
    // meanwhile; pinning or keeping the reader's place on estimates moves the text.
    private func measureRows() {
        for row in 0..<tableView.numberOfRows {
            _ = tableView.rect(ofRow: row)
        }
    }

    // Before an update: each placeholder block with the message next to it, where that message
    // sits on screen, and whether the block shows.
    private func placeholderPlaces() -> [(
        edge: MessageTimeline.Edge, message: MessageTimeline.ItemId, y: CGFloat, visible: Bool
    )] {
        guard ScrollLog.enabled, let rows = messageRows else {
            return []
        }
        var places: [(MessageTimeline.Edge, MessageTimeline.ItemId, CGFloat, Bool)] = []
        for (index, item) in timeline.items.enumerated() {
            guard case .edge(let edge) = item, edge != .beginning else {
                continue
            }
            let row = edge == .older ? rows.first : rows.last
            places.append(
                (
                    edge, timeline.items[row].id,
                    tableView.rect(ofRow: row).minY - clipView.bounds.minY,
                    tableView.rect(ofRow: index).intersects(clipView.bounds)
                ))
        }
        return places
    }

    private func logFills(
        _ places: [(
            edge: MessageTimeline.Edge, message: MessageTimeline.ItemId, y: CGFloat, visible: Bool
        )], changes: TimelineChanges
    ) {
        for place in places {
            guard let index = timeline.items.firstIndex(where: { $0.id == place.message }) else {
                continue
            }
            let inserted =
                place.edge == .older
                ? changes.inserted.count(in: 1..<index)
                : changes.inserted.count(in: (index + 1)..<timeline.items.count)
            guard inserted > 0 else {
                continue
            }
            ScrollLog.log(
                "table \(number) fills the \(place.edge == .older ? "older" : "newer") "
                    + "placeholders: inserted \(inserted), visible \(place.visible), next message "
                    + "y \(place.y) to \(tableView.rect(ofRow: index).minY - clipView.bounds.minY)")
        }
    }

    // The first and last message rows, between the edges.
    private var messageRows: (first: Int, last: Int)? {
        let isMessage = { (item: MessageTimeline.Item) -> Bool in
            if case .message = item { true } else { false }
        }
        guard let first = timeline.items.firstIndex(where: isMessage),
            let last = timeline.items.lastIndex(where: isMessage)
        else {
            return nil
        }
        return (first, last)
    }

    private func logCompensation(
        _ place: (id: MessageTimeline.ItemId, offset: CGFloat), before: CGFloat, y: CGFloat,
        changes: TimelineChanges
    ) {
        guard ScrollLog.enabled,
            let index = timeline.items.firstIndex(where: { $0.id == place.id })
        else {
            return
        }
        let delta = tableView.rect(ofRow: index).minY - before
        let removed = changes.removed.count(in: 0..<max(0, index))
        ScrollLog.log(
            "table \(number) compensates: removed \(removed) inserted "
                + "\(changes.inserted.count(in: 0..<index)) reloaded "
                + "\(changes.reloaded.count(in: 0..<index)) above, delta \(delta), y \(y) to "
                + "\(clipView.bounds.minY), live \(isLiveScrolling)")
    }

    private func askForMore() {
        guard filled, !requested, state.loading == nil, !state.rows.isEmpty else {
            return
        }
        guard let rows = messageRows else {
            return
        }
        let bounds = clipView.bounds
        // Well before the reader reaches the placeholders, as in the official client.
        let distance = 3 * max(bounds.height, 200)
        if !state.reachedOldest, state.failedLoads[.older] == nil,
            bounds.minY - tableView.rect(ofRow: rows.first).minY < distance
        {
            requested = true
            Signposts.event("page requested")
            ScrollLog.log("table \(number) asks for older messages at y \(bounds.minY)")
            actions?.loadMore(.older)
        } else if !state.atPresent, state.failedLoads[.newer] == nil,
            tableView.rect(ofRow: rows.last).maxY - bounds.maxY < distance
        {
            requested = true
            Signposts.event("page requested")
            ScrollLog.log("table \(number) asks for newer messages at y \(bounds.minY)")
            actions?.loadMore(.newer)
        }
    }

    private func configureEdges() {
        for (index, item) in timeline.items.enumerated() {
            guard case .edge(let edge) = item,
                let cell = tableView.view(atColumn: 0, row: index, makeIfNecessary: false)
            else {
                continue
            }
            configure(cell, edge)
        }
    }

    private func configure(_ cell: NSView, _ edge: MessageTimeline.Edge) {
        if let cell = cell as? ChannelStartCell {
            cell.images = state.images.cache
            cell.show(state.start, room: state.startRoom)
        } else if let cell = cell as? PlaceholderCell {
            let failure: String? =
                if state.rows.isEmpty {
                    state.failedLoads[.latest] == nil ? nil : "Couldn't load messages."
                } else if edge == .older {
                    state.failedLoads[.older] == nil ? nil : "Couldn't load older messages."
                } else {
                    state.failedLoads[.newer] == nil ? nil : "Couldn't load newer messages."
                }
            cell.show(edge, height: placeholderHeight, failure: failure)
        }
    }

    // The channel's name arrives after READY or changes with a rename, and the header's height
    // with it; the reader's place stays.
    private func remeasureStart() {
        guard
            let index = timeline.items.firstIndex(where: {
                if case .edge(.beginning) = $0 { true } else { false }
            })
        else {
            updatePointer()
            return
        }
        keepingPlace {
            rowHeights[timeline.items[index].id] = nil
            noteHeights(of: [index])
        }
        // As in apply: inside a SwiftUI update the table's own layout can come a frame later.
        tableView.layoutSubtreeIfNeeded()
        updatePointer()
    }

    // Without rows the placeholders stand in for the latest page.
    private func retry(_ edge: MessageTimeline.Edge) {
        if state.rows.isEmpty {
            actions?.jumpToLatest()
        } else {
            actions?.loadMore(edge)
        }
    }

    // The placeholders cover one and a half views of whatever height the list has.
    private func updatePlaceholderHeight() {
        let height = PlaceholderCell.height(forViewHeight: clipView.bounds.height)
        guard height != placeholderHeight else {
            return
        }
        placeholderHeight = height
        var rows = IndexSet()
        for (index, item) in timeline.items.enumerated() {
            if case .edge(let edge) = item, edge != .beginning {
                rowHeights[item.id] = nil
                rows.insert(index)
            }
        }
        if !rows.isEmpty {
            noteHeights(of: rows)
            configureEdges()
        }
    }

    // Away from the present, rows below the reader are an older page's continuation, not news.
    private var pinsToBottom: Bool {
        sticksToBottom && atPresent
    }

    func pointerMoved() {
        updatePointer()
    }

    // Fingers resting past an edge post nothing, yet the gesture still holds the list.
    private var isLiveScrolling: Bool {
        !liveScrollEnded
            && (Date().timeIntervalSince(lastLiveScroll) < liveScrollQuiet || isPastAnEdge)
    }

    private var isPastAnEdge: Bool {
        let range = clipView.originRange
        let y = clipView.bounds.minY
        return y < range.lowerBound - 0.5 || y > range.upperBound + 0.5
    }

    var isPinnedToBottom: Bool {
        isPinned(to: tableView.contentHeight)
    }

    private func isPinned(to bottom: CGFloat) -> Bool {
        scrollView.contentView.bounds.maxY >= bottom - 2
    }

    func numberOfRows(in tableView: NSTableView) -> Int {
        timeline.items.count
    }

    func tableView(_ tableView: NSTableView, heightOfRow row: Int) -> CGFloat {
        let width = tableView.tableColumns.first?.width ?? 0
        guard width > 0 else {
            return 1
        }
        if width != rowHeightsWidth {
            rowHeights.removeAll()
            rowHeightsWidth = width
        }
        let item = timeline.items[row]
        if let height = rowHeights[item.id] {
            return height
        }
        let height = height(
            of: item, followsDay: followsDay(row), followsLine: followsLine(row), width: width)
        measuredRowCount += 1
        rowHeights[item.id] = height
        return height
    }

    // A day's first message sits closer to its divider; TimelineChanges reloads it when that
    // changes.
    private func followsDay(_ row: Int) -> Bool {
        guard row > 0, case .day = timeline.items[row - 1] else {
            return false
        }
        return true
    }

    private func followsLine(_ row: Int) -> Bool {
        guard row > 0, case .newMessages = timeline.items[row - 1] else {
            return false
        }
        return true
    }

    private func height(
        of item: MessageTimeline.Item, followsDay: Bool, followsLine: Bool, width: CGFloat
    ) -> CGFloat {
        switch item {
        case .edge(.beginning):
            return ChannelStartCell.height(state.start, width: width, room: state.startRoom)
        case .edge:
            return placeholderHeight
        case .day:
            return DayDividerCell.height
        case .newMessages:
            return NewMessagesDivider.height
        case .postBar(let bar, let hasReplies):
            return PostBarCell.height(bar, hasReplies: hasReplies)
        case .message(let row, let startsGroup):
            let message = row.shown
            let hasBox = row.threadBox != nil
            if let notice = row.noticeParts {
                let time = MessageFormat.groupTime(
                    message.timestamp, now: now(), calendar: calendar, locale: locale)
                return NoticeCell.height(
                    message, notice: notice, time: time, followsDay: followsDay,
                    followsLine: followsLine, hasBox: hasBox, reactions: row.reactions, width: width)
            }
            return MessageCell.height(
                message, body: body(row), startsGroup: startsGroup, followsDay: followsDay,
                followsLine: followsLine, hasBox: hasBox, embeds: embeds(row),
                hasReply: row.reply != nil, reactions: row.reactions,
                editor: edits(row) ? editorHeight(cell: width) : nil, width: width)
        }
    }

    func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int)
        -> NSView?
    {
        let cell = cell(forRow: row)
        cell.objectValue = timeline.items[row].id
        return cell
    }

    func cell(forRow index: Int) -> NSTableCellView {
        let item = timeline.items[index]
        let followsDay = followsDay(index)
        let followsLine = followsLine(index)
        switch item {
        case .edge(.beginning):
            let cell = reuse(ChannelStartCell.identifier) as? ChannelStartCell ?? ChannelStartCell()
            configure(cell, .beginning)
            return cell
        case .edge(let edge):
            let cell = reuse(PlaceholderCell.identifier) as? PlaceholderCell ?? PlaceholderCell()
            cell.onRetry = { [weak self] in self?.retry(edge) }
            configure(cell, edge)
            return cell
        case .day(let day):
            let cell = reuse(DayDividerCell.identifier) as? DayDividerCell ?? DayDividerCell()
            cell.configure(MessageFormat.dayDivider(day, calendar: calendar, locale: locale))
            return cell
        case .newMessages:
            return reuse(NewMessagesDivider.identifier) as? NewMessagesDivider
                ?? NewMessagesDivider()
        case .postBar(let bar, let hasReplies):
            let cell = reuse(PostBarCell.identifier) as? PostBarCell ?? PostBarCell()
            cell.onFollow = { [weak self] in self?.actions?.followPost($0) }
            cell.onCopy = { [weak self] in self?.actions?.copyPostLink() }
            let post = MessageTimeline.ItemId.message(bar.post)
            cell.images = state.images.cache
            cell.onReaction = { [weak self] emoji in
                if let self, let row = self.row(post) {
                    actions?.toggleReaction(emoji, of: row, from: .forumToolbar)
                }
            }
            cell.onAddReaction = { [weak self] button in
                if let self, let row = self.row(post) {
                    openPicker(for: row, from: .forumToolbar, beside: button)
                }
            }
            cell.onMoreReactions = { [weak self] in
                if let self, let row = self.row(post) {
                    actions?.viewReactions(of: row)
                }
            }
            cell.reactionTooltip = { [weak self] pill in
                guard let self, let row = self.row(post) else {
                    return nil
                }
                return actions?.reactionTooltip(of: pill, on: row)
            }
            cell.reactionsRoll = { [weak self] in self?.reactionsRoll() ?? false }
            cell.show(bar, hasReplies: hasReplies)
            cell.animatesEmoji = emojiPlays(
                at: index, visible: tableView.visibleRect, nearBottom: nearBottomStart())
            return cell
        case .message(let row, let startsGroup):
            let message = row.shown
            let groupTime = MessageFormat.groupTime(
                message.timestamp, now: now(), calendar: calendar, locale: locale)
            let fullDate = MessageFormat.fullDate(
                message.timestamp, calendar: calendar, locale: locale)
            let openThread = { [weak self] in
                if let box = row.threadBox {
                    self?.actions?.openThread(box.threadId, from: row.message.channelId)
                }
            }
            if let notice = row.noticeParts {
                let cell = reuse(NoticeCell.identifier) as? NoticeCell ?? NoticeCell()
                cell.images = state.images.cache
                cell.isHovered = item.id == hovered
                cell.isReplyTarget = state.replyingTo.map { $0 == row.message.id } ?? false
                cell.onLink = { [weak self] url in self?.follow(url, in: row) }
                cell.onOpenThread = openThread
                cell.menuItems = { [weak self] in self?.menuItems(for: row) ?? [] }
                cell.animatesEmoji = emojiPlays(
                    at: index, visible: tableView.visibleRect, nearBottom: nearBottomStart())
                cell.onReaction = { [weak self] pill in self?.toggle(pill, in: item.id, else: row) }
                cell.onAddReaction = { [weak self] button in
                    self?.openPicker(for: self?.row(item.id) ?? row, from: .inlineButton, beside: button)
                }
                cell.reactionTooltip = { [weak self] pill in
                    self?.actions?.reactionTooltip(of: pill, on: self?.row(item.id) ?? row)
                }
                cell.reactionsRoll = { [weak self] in self?.reactionsRoll() ?? false }
                cell.configure(
                    message, notice: notice, time: groupTime, followsDay: followsDay,
                    followsLine: followsLine, fullDate: fullDate,
                    reader: row.noticeContext.currentUserId, threadBox: boxParts(row),
                    reactions: row.reactions)
                cell.reactions?.add.isSelected = item.id == pickerAdd
                cell.flash(elapsed: flashElapsed(item.id), reducesMotion: reducesMotion())
                return cell
            }
            let cell =
                reuse(MessageCell.identifier) as? MessageCell
                ?? Signposts.interval("message cell made") { MessageCell() }
            cell.images = state.images.cache
            cell.isHovered = item.id == hovered
            cell.animatesAvatar = startsGroup && avatarPlays(groupStartOf: index)
            let visible = tableView.visibleRect
            cell.animatesEmoji = emojiPlays(at: index, visible: visible, nearBottom: nearBottomStart())
            cell.animatesStickers = stickersPlay(at: index, visible: visible)
            cell.onRetry = { [weak self] in self?.actions?.retry(row.message.id) }
            cell.onDelete = { [weak self] in self?.actions?.delete(row.message.id) }
            cell.onLink = { [weak self] url in self?.follow(url, in: row) }
            cell.onExpression = { [weak self] target, rect in self?.openExpression(target, at: rect) }
            cell.placeholders = state.images.placeholders
            cell.onMedia = { [weak self] attachment, action, tile in
                self?.media(action, attachment, of: row, tile: tile)
            }
            cell.onOpenFile = { [weak self] attachment in self?.actions?.openMedia(attachment.key) }
            cell.onDownloadFile = { [weak self] attachment in self?.download(attachment) }
            // The channel's option only touches videos and audio: other rows don't ask the store.
            let hidden =
                row.shown.attachments.contains { $0.kind == .video || $0.kind == .audio }
                && actions?.hidesDownloads(of: row) == true
            cell.downloads = hidden ? .filesOnly : .all
            cell.onEmbed = { [weak self] embed, action in self?.embed(action, embed, of: row) }
            cell.loopSource = { [weak self] key in await self?.actions?.mediaURL(key) }
            cell.onOpenThread = openThread
            cell.menuItems = { [weak self] in self?.menuItems(for: row) ?? [] }
            cell.offersJump = if case .loaded? = row.starter { true } else { false }
            cell.onJump = { [weak self] in
                guard let self else {
                    return
                }
                actions?.jumpToOriginal(of: self.row(item.id) ?? row)
            }
            cell.onReplyJump = { [weak self] in
                guard let self else {
                    return
                }
                actions?.jumpToTarget(of: self.row(item.id) ?? row)
            }
            cell.isReplyTarget = state.replyingTo.map { $0 == row.message.id } ?? false
            cell.onReaction = { [weak self] pill in self?.toggle(pill, in: item.id, else: row) }
            cell.onAddReaction = { [weak self] button in
                self?.openPicker(for: self?.row(item.id) ?? row, from: .inlineButton, beside: button)
            }
            cell.reactionTooltip = { [weak self] pill in
                self?.actions?.reactionTooltip(of: pill, on: self?.row(item.id) ?? row)
            }
            cell.reactionsRoll = { [weak self] in self?.reactionsRoll() ?? false }
            cell.configure(
                message, body: body(row), authorName: row.authorName, startsGroup: startsGroup,
                followsDay: followsDay, followsLine: followsLine, groupTime: groupTime,
                shortTime: MessageFormat.shortTime(
                    message.timestamp, calendar: calendar, locale: locale),
                fullDate: fullDate,
                editedDate: message.editedTimestamp.map {
                    MessageFormat.fullDate($0, calendar: calendar, locale: locale)
                },
                threadBox: boxParts(row), media: mediaState(of: row.id),
                embeds: embeds(row), reply: replyParts(row), replyRefused: row.replyRefused,
                reactions: row.reactions, editor: edits(row) ? editor : nil)
            cell.reactions?.add.isSelected = item.id == pickerAdd
            cell.flash(elapsed: flashElapsed(item.id), reducesMotion: reducesMotion())
            updateMedia(of: cell, at: index, visible: visible)
            return cell
        }
    }

    private func embeds(_ row: MessageListModel.Row) -> [EmbedView.Shown] {
        let message = row.shown
        guard !message.embeds.isEmpty else {
            return []
        }
        let revealed = revealed[row.id] ?? []
        let media = mediaState(of: row.id)
        if let cached = embedTexts[row.id], cached.message == message, cached.revealed == revealed,
            cached.media == media
        {
            return cached.shown
        }
        let now = now()
        let shown = message.embeds.map { embed in
            EmbedView.shown(
                embed, cover: MessageCell.cover(embed, media), spoilersShown: message.spoilersShown,
                revealed: revealed, now: now, times: times,
                footerTime: embed.footer?.timestamp.map {
                    MessageFormat.footerTime($0, now: now, calendar: calendar, locale: locale)
                })
        }
        embedTexts[row.id] = (message, revealed, media, shown)
        noteRelativeTime(of: row.id)
        return shown
    }

    // A row's next relative time change, in its text or its embeds'.
    private func noteRelativeTime(of row: MessageId) {
        let body = texts[row]?.built.nextChange
        let embeds = embedTexts[row]?.shown.compactMap(\.nextChange).min()
        relativeTimes[row] = [body, embeds].compactMap { $0 }.min()
    }

    private func embed(_ action: EmbedView.Action, _ embed: Embed, of row: MessageListModel.Row) {
        let key = MediaKey(messageId: row.id, embed: embed.index, url: embed.url)
        switch action {
        case .open(let image):
            if let opened = ViewerModel.embed(embed, from: image), view(opened, of: row) {
                return
            }
            actions?.openMedia(image)
        case .openLink(let url):
            actions?.openLink(url, masked: false)
        case .reveal:
            actions?.revealMedia(key)
        case .toggleSensitive:
            actions?.toggleSensitive(key)
        }
    }

    private func mediaState(of message: MessageId) -> MessageCell.MediaState {
        MessageCell.MediaState(
            revealed: Set(state.revealedMedia.filter { $0.messageId == message }.map(\.item)),
            shownSensitive: Set(state.shownSensitive.filter { $0.messageId == message }.map(\.item)),
            showsAltText: state.showsAltText)
    }

    private func media(
        _ action: MediaTileView.Action, _ attachment: Attachment, of row: MessageListModel.Row,
        tile: MediaTileView
    ) {
        let key = MediaKey(messageId: row.id, attachmentId: attachment.id)
        switch action {
        case .open:
            let media = mediaState(of: row.id)
            let opened = ViewerModel.attachments(of: row.shown, from: attachment.id) {
                !MediaTileView.hides(MessageCell.cover($0, media))
            }
            if let opened, view(opened, of: row) {
                return
            }
            actions?.openMedia(attachment.key)
        case .reveal:
            actions?.revealMedia(key)
        case .toggleSensitive:
            actions?.toggleSensitive(key)
        case .altText:
            showAltText(attachment.description ?? "", from: tile.alt)
        case .download:
            download(attachment)
        }
    }

    // Discord's Download: saved where the save panel says, through the core, as the viewer saves.
    private func download(_ attachment: Attachment) {
        guard let window = tableView.window else {
            return
        }
        Task { [weak self] in
            guard let self, let destination = await self.saveURL(for: attachment.filename, in: window)
            else {
                return
            }
            do {
                try await self.actions?.saveOriginal(attachment.key, to: destination)
            } catch is CancellationError {
            } catch {
                self.saveFailed(in: window)
            }
        }
    }

    private func saveURL(for name: String, in window: NSWindow) async -> URL? {
        if let chooseSaveURL {
            return await chooseSaveURL(name)
        }
        let panel = NSSavePanel()
        panel.nameFieldStringValue = name
        panel.canCreateDirectories = true
        return await panel.beginSheetModal(for: window) == .OK ? panel.url : nil
    }

    private func saveFailed(in window: NSWindow) {
        if let onSaveFailure {
            onSaveFailure(ViewerActions.saveFailed)
            return
        }
        guard window.isVisible else {
            return
        }
        let alert = NSAlert()
        alert.messageText = ViewerActions.saveFailed
        alert.alertStyle = .warning
        alert.beginSheetModal(for: window)
    }

    // Over the list's window; false when there's no viewer to open.
    private func view(_ opened: (items: [ViewerModel.Item], index: Int), of row: MessageListModel.Row) -> Bool {
        guard let window = tableView.window,
            let model = actions?.viewer(opened.items, at: opened.index, of: row)
        else {
            return false
        }
        viewer.open(model, in: window, images: state.images.cache, placeholders: state.images.placeholders)
        return true
    }

    // Discord's popout: to the right of the button, its title over the description.
    private func showAltText(_ text: String, from button: NSView) {
        altText?.close()
        let popover = NSPopover()
        popover.behavior = .transient
        popover.animates = false
        popover.contentViewController = AltTextController(text: text)
        popover.show(relativeTo: button.bounds, of: button, preferredEdge: .maxX)
        altText = popover
    }

    private func body(_ row: MessageListModel.Row) -> NSAttributedString {
        let revealed = revealed[row.id] ?? []
        let now = now()
        // A relative time that changed waits for the timer, which re-measures its row too.
        if let cached = texts[row.id], cached.revealed == revealed, cached.message == row.shown {
            return cached.built.text
        }
        let built = build(row.shown, revealed, now, times)
        texts[row.id] = (row.shown, revealed, built)
        noteRelativeTime(of: row.id)
        return built.text
    }

    // Asked when the menu opens; a click reaches the actions and the row of that moment.
    private func menuItems(for row: MessageListModel.Row) -> [NSMenuItem] {
        // The official client opens no menu on a thread's starter row or on the row being edited.
        guard row.starter == nil, let actions, !edits(row) else {
            return []
        }
        let id = MessageTimeline.ItemId.message(row.id)
        let choices = { [weak self] (action: MessageAction) -> [NSMenuItem]? in
            switch action {
            case .addReaction:
                self?.reactionItems(for: row)
            case .removeReactions:
                MessageMenu.removals(
                    actions.removableReactions(for: row), images: self?.state.images.cache
                ) { pill in
                    guard let self else {
                        return
                    }
                    actions.removeReactions(
                        of: pill, on: self.row(id) ?? row, shift: self.modifiers().contains(.shift))
                }
            default:
                nil
            }
        }
        let items = MessageMenu.items(actions.messageMenu(for: row), choices: choices) {
            [weak self] action in
            self?.perform(action, on: id, else: row)
        }
        for item in items {
            (item.representedObject as? MenuAction)?.row = RowMenu(list: self, row: id)
        }
        return items
    }

    private func perform(
        _ action: MessageAction, on id: MessageTimeline.ItemId, else row: MessageListModel.Row? = nil,
        from button: HoverBarButton? = nil
    ) {
        guard let row = self.row(id) ?? row else {
            return
        }
        if action == .more {
            if let button {
                openMenu(of: row, under: button)
            }
            return
        }
        if action == .addReaction {
            openPicker(for: row, from: .picker, beside: button)
            return
        }
        actions?.perform(
            action, on: row, shift: modifiers().contains(.shift), from: button == nil ? .menu : .bar)
    }

    // A click on a pill: the row as it is now says whether the reaction is the user's.
    private func toggle(
        _ pill: ReactionPill, in id: MessageTimeline.ItemId, else row: MessageListModel.Row
    ) {
        actions?.toggleReaction(pill.emoji, of: self.row(id) ?? row, from: .inlineButton)
    }

    private func reactionItems(for row: MessageListModel.Row) -> [NSMenuItem] {
        guard let actions else {
            return []
        }
        let id = MessageTimeline.ItemId.message(row.id)
        let emoji = MessageMenu.reactions(actions.menuReactions(for: row), images: state.images.cache) {
            [weak self] quick in
            actions.react(quick, on: self?.row(id) ?? row, from: .contextMenu)
        }
        let more = MessageMenu.item(ReactionWords.viewMore) { [weak self] in
            guard let self else {
                return
            }
            openPicker(for: self.row(id) ?? row, from: .picker)
        }
        return emoji + [.separator(), more]
    }

    // The row stays selected with its bar while its picker is open, as for its menu; a post's
    // bar isn't a row.
    private func openPicker(
        for row: MessageListModel.Row, from location: ReactionLocation, beside opener: NSView? = nil
    ) {
        guard let window = tableView.window, let model = actions?.emojiPicker(for: row, from: location)
        else {
            return
        }
        barPressed = false
        pickerClosed()
        hoverCard.hide()
        let id = MessageTimeline.ItemId.message(row.id)
        shownPicker = (id, location)
        if location != .forumToolbar {
            selected = id
            updatePointer()
        }
        let (anchor, side) = pickerAnchor(for: id, beside: opener)
        emojiPicker.show(
            model, beside: anchor, on: side, in: window, images: state.images.cache, motion: state.motion)
        hoverBar.button(.addReaction)?.isSelected = pickerBar != nil && barShown?.row == pickerBar
        addButton(of: pickerAdd)?.isSelected = true
    }

    private func addButton(of id: MessageTimeline.ItemId?) -> ReactionAddButton? {
        guard let id, let index = timeline.items.firstIndex(where: { $0.id == id }) else {
            return nil
        }
        let cell = tableView.view(atColumn: 0, row: index, makeIfNecessary: false)
        return ((cell as? MessageCell)?.reactions ?? (cell as? NoticeCell)?.reactions)?.add
    }

    private func pickerAnchor(
        for id: MessageTimeline.ItemId, beside opener: NSView?
    ) -> (NSRect, EmojiPickerPresenter.Side) {
        if let opener, !(opener is HoverBarButton) {
            return (opener.convert(opener.bounds, to: nil), .right)
        }
        if !hoverBar.isHidden, barShown?.row == id {
            return (hoverBar.convert(hoverBar.bounds, to: nil), .left)
        }
        // From a menu without a bar: where the bar's Add Reaction would be.
        if let index = timeline.items.firstIndex(where: { $0.id == id }),
            let cell = tableView.view(atColumn: 0, row: index, makeIfNecessary: false) as? MessageMenuRow
        {
            let box = cell.convert(cell.box, to: nil)
            return (NSRect(x: box.maxX - MessageHoverBar.trailing, y: box.maxY, width: 0, height: 0), .left)
        }
        let shown = tableView.convert(tableView.visibleRect, to: nil)
        return (NSRect(x: shown.maxX - MessageHoverBar.trailing, y: shown.maxY, width: 0, height: 0), .left)
    }

    private func pickerClosed() {
        hoverBar.button(.addReaction)?.isSelected = false
        addButton(of: pickerAdd)?.isSelected = false
        let row = pickerRow
        shownPicker = nil
        guard let row else {
            return
        }
        if selected == row {
            selected = nil
        }
        updatePointer()
    }

    private func row(_ id: MessageTimeline.ItemId) -> MessageListModel.Row? {
        for item in timeline.items where item.id == id {
            if case .message(let row, _) = item {
                return row
            }
        }
        return nil
    }

    // The hovered row's and its bar's place in the timeline, asked on every pointer event and
    // scroll: where the row was last, else a search.
    private func timelineIndex(of id: MessageTimeline.ItemId) -> Int? {
        if timeline.items.indices.contains(hoveredIndex), timeline.items[hoveredIndex].id == id {
            return hoveredIndex
        }
        return timeline.items.firstIndex { $0.id == id }
    }

    // The More button's menu is the row's own, under the button.
    private func openMenu(of row: MessageListModel.Row, under button: HoverBarButton) {
        guard let menu = MessageMenu.menu(menuItems(for: row)) else {
            return
        }
        barPressed = false
        moreMenu = menu
        popUp(menu, NSPoint(x: 0, y: button.bounds.maxY + 4), button)
        moreMenu = nil
    }

    @objc private func menuOpened(_ notification: Notification) {
        guard let menu = notification.object as? NSMenu,
            let row = menu.items.lazy.compactMap({ ($0.representedObject as? MenuAction)?.row })
                .first(where: { $0.list === self })
        else {
            return
        }
        hoverCard.hide()
        selected = row.row
        updatePointer()
        moreSelected = menu === moreMenu
        hoverBar.button(.more)?.isSelected = moreSelected
    }

    @objc private func menuClosed(_ notification: Notification) {
        // Also when its row went meanwhile and let go of `selected`.
        moreSelected = false
        hoverBar.button(.more)?.isSelected = false
        // "View More" may have opened the picker before the menu says it closed.
        guard selected != nil, selected != pickerRow else {
            return
        }
        selected = nil
        updatePointer()
    }

    private func edits(_ row: MessageListModel.Row) -> Bool {
        state.editing?.messageId == row.message.id
    }

    private func editorHeight(cell width: CGFloat) -> CGFloat {
        editor.columnWidth = MessageCell.textWidth(cell: width)
        return editor.height(width: editor.columnWidth)
    }

    private var editedIndex: Int? {
        guard let editing = state.editing else {
            return nil
        }
        return timeline.items.firstIndex { item in
            if case .message(let row, _) = item { row.message.id == editing.messageId } else { false }
        }
    }

    private var editorFocused: Bool {
        editor.window != nil && editor.window?.firstResponder === editor.textView
    }

    // Moving the editor to another cell takes its focus away.
    private func refocusEditor(if typing: Bool) {
        guard typing, !editorFocused, let window = editor.window else {
            return
        }
        window.makeFirstResponder(editor.textView)
    }

    // Rows reload only through here: a reload moves the editor into the edited row's new cell.
    private func reloadRows(_ rows: IndexSet) {
        let typing = editorFocused
        tableView.reloadData(forRowIndexes: rows, columnIndexes: [0])
        refocusEditor(if: typing)
    }

    private func editingChanged(from old: EditModel.Editing?) {
        let new = state.editing
        let opened = new != nil && (old?.messageId != new?.messageId || old?.opening != new?.opening)
        if opened || new == nil {
            revealOwed = nil
        }
        if new == nil {
            editor.forgetFocus()
        }
        if opened, let actions {
            editor.load(actions.editText())
        }
        editor.show(problem: new?.problem?.text)
        if !opened, let new, new.messageId == old?.messageId, new.focus != old?.focus, let index = editedIndex {
            if new.problem != old?.problem {
                editorResized()
            }
            revealRow(index)
            editor.takeFocus()
            return
        }
        guard old?.messageId != new?.messageId || opened else {
            editorResized()
            return
        }
        let messages = Set([old?.messageId, new?.messageId].compactMap { $0 })
        let rows = Set(
            timeline.items.compactMap { item -> MessageId? in
                if case .message(let row, _) = item, messages.contains(row.message.id) { row.id } else { nil }
            })
        reload(rows)
        if opened, let index = editedIndex {
            revealRow(index)
            editor.takeFocus()
        } else if opened {
            revealOwed = new?.opening
        }
    }

    private func editorResized() {
        guard let index = editedIndex, case .message(let row, let startsGroup) = timeline.items[index],
            let width = tableView.tableColumns.first?.width, width > 0
        else {
            return
        }
        let id = timeline.items[index].id
        let height = height(
            of: .message(row, startsGroup: startsGroup), followsDay: followsDay(index),
            followsLine: followsLine(index), width: width)
        if rowHeights[id] != height {
            rowHeights[id] = height
            keepingPlace { noteHeights(of: [index]) }
            tableView.layoutSubtreeIfNeeded()
        }
        revealCaret()
    }

    // The official client scrolls the edited row into view with 64 around it.
    private func revealRow(_ index: Int) {
        let rect = tableView.rect(ofRow: index)
        let top = clipView.bounds.minY + state.startRoom
        let shown = clipView.bounds.height - state.startRoom - scrollView.contentInsets.bottom
        // The whole row before the room around it; a row taller than the list shows its top.
        let padding = min(MessageEditorView.revealPadding, max(0, (shown - rect.height) / 2))
        var y = clipView.bounds.minY
        if rect.minY - padding < top {
            y = rect.minY - padding - state.startRoom
        } else if rect.maxY + padding > top + shown {
            y = min(rect.maxY + padding - shown, rect.minY - padding) - state.startRoom
        }
        scrollClip(to: y)
    }

    private func revealCaret() {
        guard editorFocused else {
            return
        }
        let caret = editor.convert(editor.caretRect, to: tableView)
            .insetBy(dx: 0, dy: -MessageEditorView.caretMargin)
        let top = clipView.bounds.minY + state.startRoom
        let bottom = clipView.bounds.maxY - scrollView.contentInsets.bottom
        if caret.minY < top {
            scrollClip(to: clipView.bounds.minY - (top - caret.minY))
        } else if caret.maxY > bottom {
            scrollClip(to: clipView.bounds.minY + (caret.maxY - bottom))
        }
    }

    private func scrollClip(to wanted: CGFloat) {
        let range = clipView.originRange
        let y = min(max(wanted, range.lowerBound), range.upperBound)
        guard abs(y - clipView.bounds.minY) > 0.5 else {
            return
        }
        ownChanges += 1
        defer { ownChanges -= 1 }
        clipView.scroll(to: NSPoint(x: clipView.bounds.minX, y: y))
        scrollView.reflectScrolledClipView(clipView)
        sticksToBottom = isPinnedToBottom
        anchor = sticksToBottom ? nil : visibleAnchor(skipping: [])
        askForMore()
    }

    // The box's newest message is built once per change, like the body; its time each time.
    private func boxParts(
        _ row: MessageListModel.Row
    ) -> (box: ThreadBox, content: NSAttributedString?, time: String?)? {
        guard let box = row.threadBox else {
            boxTimes[row.id] = nil
            return nil
        }
        var content: NSAttributedString?
        if case .latest(let latest, _) = box.bottom {
            if let cached = boxContents[row.id], cached.message == latest {
                content = cached.text
            } else {
                let text =
                    ThreadBox.placeholder(for: latest).map(ThreadBoxView.placeholder)
                    ?? ThreadBoxView.content(build(latest, [], now(), times).text)
                boxContents[row.id] = (latest, text)
                content = text
            }
        }
        let time = box.time.map {
            ThreadBox.relativeTime(
                since: $0, now: now(), locale: locale, timeZone: calendar.timeZone)
        }
        boxTimes[row.id] = time?.nextChange
        return (box, content, time?.text)
    }

    private func replyParts(_ row: MessageListModel.Row) -> (line: ReplyLine, text: NSAttributedString)? {
        guard let line = row.reply else {
            replyTexts[row.id] = nil
            replyTimes[row.id] = nil
            return nil
        }
        if let cached = replyTexts[row.id], cached.line == line {
            return cached
        }
        let built = ReplyLineView.build(line, now: now(), times: times)
        let parts = (line, built.text)
        replyTexts[row.id] = parts
        replyTimes[row.id] = built.nextChange
        return parts
    }

    // The row the pending reply answers has the official client's tint while the bar is up.
    private func markReplyTarget() {
        tableView.enumerateAvailableRowViews { rowView, index in
            guard timeline.items.indices.contains(index),
                case .message(let row, _) = timeline.items[index]
            else {
                return
            }
            let target = state.replyingTo.map { $0 == row.message.id } ?? false
            let cell = rowView.view(atColumn: 0)
            if let message = cell as? MessageCell {
                message.isReplyTarget = target
            } else if let notice = cell as? NoticeCell {
                notice.isReplyTarget = target
            }
        }
    }

    private func nextChange(of row: MessageListModel.Row) -> Date? {
        [relativeTimes[row.id], boxTimes[row.id], replyTimes[row.id]].compactMap { $0 }.min()
    }

    static func isOnScreen(_ window: NSWindow) -> Bool {
        window.occlusionState.contains(.visible) && !window.isMiniaturized
    }

    static func timer(_ date: Date, _ fire: @escaping @MainActor () -> Void) -> () -> Void {
        let timer = Timer(fire: date, interval: 0, repeats: false) { _ in
            MainActor.assumeIsolated { fire() }
        }
        RunLoop.main.add(timer, forMode: .common)
        return { timer.invalidate() }
    }

    // One timer for the list, at the earliest change on screen, at least a second apart (D68),
    // and none while the window is hidden.
    private func updateRelativeTimer() {
        let shown = tableView.window.map(onScreen) ?? false
        let visible = shown ? tableView.rows(in: tableView.visibleRect) : NSRange()
        var earliest: Date?
        for index in visible.location..<min(NSMaxRange(visible), timeline.items.count) {
            if case .message(let row, _) = timeline.items[index], let next = nextChange(of: row) {
                earliest = min(earliest ?? next, next)
            }
        }
        guard let earliest else {
            relativeTimer?.cancel()
            relativeTimer = nil
            return
        }
        let date = max(earliest, lastRelativeFire + 1)
        guard relativeTimer?.date != date else {
            return
        }
        relativeTimer?.cancel()
        relativeTimer = (
            date,
            schedule(date) { [weak self] in
                self?.relativeTimeChanged()
            }
        )
    }

    // A message's box keeps a gutter unless a legacy scroller shows.
    @objc private func scrollerStyleChanged() {
        tableView.enumerateAvailableRowViews { rowView, _ in
            (rowView.view(atColumn: 0) as? MessageCell)?.needsDisplay = true
        }
        // The scroll view takes the new style on the same notification; hover waits for it.
        Task { @MainActor [weak self] in
            self?.updatePointer()
        }
    }

    @objc private func windowShownOrHidden(_ notification: Notification) {
        if notification.object as? NSWindow === tableView.window {
            updateRelativeTimer()
            reportLine()
        }
    }

    // Rows whose relative text changed, shown or not: an unshown one's height is kept too.
    private func relativeTimeChanged() {
        relativeTimer = nil
        let now = now()
        lastRelativeFire = now
        var due = IndexSet()
        // A box's time keeps its row's height; a body's relative time may not.
        var remeasured = IndexSet()
        for (index, item) in timeline.items.enumerated() {
            guard case .message(let row, _) = item else {
                continue
            }
            let body = relativeTimes[row.id].map { $0 <= now } ?? false
            let box = boxTimes[row.id].map { $0 <= now } ?? false
            // A line is one line high whatever its time says.
            let reply = replyTimes[row.id].map { $0 <= now } ?? false
            if reply {
                replyTexts[row.id] = nil
                replyTimes[row.id] = nil
            }
            if body {
                remeasured.insert(index)
                rowHeights[item.id] = nil
                texts[row.id] = nil
                embedTexts[row.id] = nil
            }
            if body || box || reply {
                due.insert(index)
                boxTimes[row.id] = nil
            }
        }
        if !due.isEmpty {
            keepingPlace {
                // Not only the visible rows: AppKit prepares row views beyond them, shown as
                // they are.
                var held = IndexSet()
                tableView.enumerateAvailableRowViews { _, row in
                    if due.contains(row) {
                        held.insert(row)
                    }
                }
                if !held.isEmpty {
                    reloadRows(held)
                }
                noteHeights(of: remeasured)
            }
            barStale = true
            updatePointer()
        }
        updateRelativeTimer()
    }

    func tableView(_ tableView: NSTableView, shouldSelectRow row: Int) -> Bool {
        false
    }

    private func configure() {
        let column = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("messages"))
        column.resizingMask = .autoresizingMask
        tableView.addTableColumn(column)
        tableView.headerView = nil
        tableView.style = .plain
        tableView.usesAutomaticRowHeights = false
        tableView.intercellSpacing = .zero
        tableView.selectionHighlightStyle = .none
        tableView.gridStyleMask = []
        tableView.backgroundColor = Palette.chat
        tableView.columnAutoresizingStyle = .uniformColumnAutoresizingStyle
        tableView.dataSource = self
        tableView.delegate = self
        scrollView.contentView = clipView
        scrollView.documentView = tableView
        scrollView.hasVerticalScroller = true
        scrollView.autohidesScrollers = true
        scrollView.backgroundColor = Palette.chat
        scrollView.automaticallyAdjustsContentInsets = false
        // The native bounce at both ends; the list never scrolls sideways.
        scrollView.verticalScrollElasticity = .automatic
        scrollView.horizontalScrollElasticity = .none
        scrollView.contentInsets = NSEdgeInsets(top: 0, left: 0, bottom: Self.restingInset, right: 0)
        tableView.didLayout = { [weak self] in
            self?.placeBar()
            self?.settle()
            self?.reportLine()
            // A jump or the keyboard brings rows in without the pointer: their GIFs decide here.
            self?.updateMediaAnimation()
        }
        NotificationCenter.default.addObserver(
            self, selector: #selector(retryFailedImages), name: ImageCache.retryFailedNotification,
            object: nil)
        // The composer below grows and shrinks the list without a layout of the table.
        scrollView.postsFrameChangedNotifications = true
        NotificationCenter.default.addObserver(
            self, selector: #selector(listResized), name: NSView.frameDidChangeNotification,
            object: scrollView)
        tableView.onEscape = { [weak self] in
            self?.actions?.escape()
        }
        tableView.onShiftEscape = { [weak self] in
            self?.actions?.markServerRead()
        }
        tableView.onShiftPageUp = { [weak self] in
            self?.actions?.jumpToUnread()
        }
        tableView.pointerMoved = { [weak self] in
            self?.updatePointer()
        }
        tableView.cursorAt = { [weak self] in self?.cursor(at: $0) }
        tableView.overlay = hoverBar
        tableView.addSubview(hoverBar)
        hoverBar.onPress = { [weak self] pressed in
            guard let self else {
                return
            }
            barPressed = pressed
            if !pressed {
                updatePointer()
            }
        }
        hoverBar.onAction = { [weak self] action, button in
            guard let self, let row = barShown?.row else {
                return
            }
            perform(action, on: row, from: button)
        }
        emojiPicker.onClose = { [weak self] in self?.pickerClosed() }
        editor.onText = { [weak self] text in
            guard let self, let shown = state.editing else {
                return
            }
            actions?.editChanged(text, in: shown)
        }
        editor.onResize = { [weak self] in self?.editorResized() }
        editor.onFocus = { [weak self] focused in self?.actions?.editFocused(focused) }
        editor.onSave = { [weak self] in
            guard let self, let shown = state.editing else {
                return
            }
            actions?.saveEdit(shown)
        }
        editor.onCancel = { [weak self] in
            guard let self, let shown = state.editing else {
                return
            }
            actions?.cancelEdit(shown)
        }
        editor.onCaret = { [weak self] in self?.revealCaret() }
        editor.remaining = { [weak self] in self?.actions?.editRemaining() }
        editor.textView.onShiftEscape = { [weak self] in self?.actions?.markServerRead() }
        editor.textView.onShiftPageUp = { [weak self] in self?.actions?.jumpToUnread() }
        hoverBar.onQuick = { [weak self] quick in
            guard let self, let id = barShown?.row, let row = row(id) else {
                return
            }
            actions?.react(quick, on: row, from: .hoverBar)
        }
        let monitoredEvents: NSEvent.EventTypeMask = [
            .flagsChanged, .leftMouseDown, .leftMouseDragged, .leftMouseUp,
        ]
        eventMonitor = NSEvent.addLocalMonitorForEvents(matching: monitoredEvents) {
            [weak self] event in
            guard let self else {
                return event
            }
            return monitored(event) ? nil : event
        }
        let center = NotificationCenter.default
        // The browser's panel takes the key and gives it back over a still pointer.
        for name in [NSWindow.didBecomeKeyNotification, NSWindow.didResignKeyNotification] {
            center.addObserver(self, selector: #selector(keyChanged), name: name, object: nil)
        }
        notifications.addObserver(
            self, selector: #selector(menuOpened), name: NSMenu.didBeginTrackingNotification,
            object: nil)
        notifications.addObserver(
            self, selector: #selector(menuClosed), name: NSMenu.didEndTrackingNotification,
            object: nil)
        center.addObserver(
            self, selector: #selector(liveScrollStarted),
            name: NSScrollView.willStartLiveScrollNotification, object: scrollView)
        center.addObserver(
            self, selector: #selector(liveScrolled), name: NSScrollView.didLiveScrollNotification,
            object: scrollView)
        center.addObserver(
            self, selector: #selector(liveScrollEnded(_:)),
            name: NSScrollView.didEndLiveScrollNotification, object: scrollView)
        center.addObserver(
            self, selector: #selector(columnResized), name: NSTableView.columnDidResizeNotification,
            object: tableView)
        // Not necessarily posted on the main thread.
        for name in [
            Notification.Name.NSCalendarDayChanged, .NSSystemTimeZoneDidChange,
            NSLocale.currentLocaleDidChangeNotification,
        ] {
            timeObservers.append(
                notifications.addObserver(forName: name, object: nil, queue: .main) {
                    [weak self] _ in
                    MainActor.assumeIsolated {
                        self?.refreshTimes()
                    }
                })
        }
        for name in [
            NSWindow.didChangeOcclusionStateNotification, NSWindow.didMiniaturizeNotification,
            NSWindow.didDeminiaturizeNotification,
        ] {
            notifications.addObserver(
                self, selector: #selector(windowShownOrHidden(_:)), name: name, object: nil)
        }
        notifications.addObserver(
            self, selector: #selector(scrollerStyleChanged),
            name: NSScroller.preferredScrollerStyleDidChangeNotification, object: nil)
        tableView.windowChanged = { [weak self] in
            self?.updateRelativeTimer()
        }
        // Wheel, keyboard and accessibility scrolls post no live-scroll notifications; every
        // scroll moves the clip view.
        scrollView.contentView.postsBoundsChangedNotifications = true
        NotificationCenter.default.addObserver(
            self, selector: #selector(clipMoved), name: NSView.boundsDidChangeNotification,
            object: scrollView.contentView)
    }

    // After a layout, a live scroll's end, or its quiet timeout: pin or keep the reader's place.
    private func settle() {
        guard !isLiveScrolling else {
            return
        }
        heldPinBottom = nil
        // Also the first page of an empty list, which isn't filled until it lands.
        if let held = heldState {
            show(held)
        }
        guard filled else {
            return
        }
        ownChanges += 1
        defer { ownChanges -= 1 }
        if pinsToBottom {
            if !isPinnedToBottom {
                scrollToBottom()
            }
        } else {
            restoreAnchor()
        }
        alignShortContent()
        prefetchMedia()
    }

    // D135: the media of rows within a screen above and below the visible ones, at the pixels
    // their tiles will ask; what leaves that range is let go. Covered media isn't asked.
    func prefetchMedia() {
        guard let images = state.images.cache, let window = tableView.window, onScreen(window),
            let column = tableView.tableColumns.first
        else {
            cancelPrefetches()
            return
        }
        let scale = window.backingScaleFactor
        let visible = tableView.visibleRect
        let shown = tableView.rows(in: visible)
        let near = tableView.rows(in: visible.insetBy(dx: 0, dy: -visible.height))
        let width = MessageCell.textWidth(cell: column.width)
        var wanted = Set<ImageSpec>()
        for index in near.location..<(near.location + near.length) where !NSLocationInRange(index, shown) {
            guard timeline.items.indices.contains(index),
                case .message(let row, _) = timeline.items[index]
            else {
                continue
            }
            let attachments = row.shown.attachments
            let media = attachments.filter { $0.display == .media }
            guard !media.isEmpty else {
                continue
            }
            let cells = AttachmentsView.layout(attachments, width: width).cells
            let state = mediaState(of: row.id)
            for (attachment, cell) in zip(media, cells)
            where !MediaTileView.hides(MessageCell.cover(attachment, state)) {
                let pixels = ImageLayerView.pixels(cell.size, scale: scale)
                wanted.insert(ImageSpec(key: attachment.key, width: pixels.0, height: pixels.1, fit: .cover))
            }
        }
        for (spec, task) in prefetching where !wanted.contains(spec) {
            task.cancel()
            prefetching[spec] = nil
        }
        for spec in wanted
        where prefetching[spec] == nil && !prefetchFailed.contains(spec) && images.cached(spec) == nil {
            prefetching[spec] = Task { [weak self] in
                let failed = (try? await images.image(spec, tier: .media)) == nil
                guard let self, !Task.isCancelled else {
                    return
                }
                prefetching[spec] = nil
                // Asked again once the cache says failed images may retry.
                if failed {
                    prefetchFailed.insert(spec)
                }
            }
        }
    }

    @objc private func retryFailedImages(_ notification: Notification) {
        guard notification.object as AnyObject === state.images.cache else {
            return
        }
        prefetchFailed.removeAll()
    }

    private func cancelPrefetches() {
        prefetching.values.forEach { $0.cancel() }
        prefetching = [:]
    }

    // A list that grew below its rows looks like a bounce past the bottom, which settling leaves
    // to AppKit; here it's the frame, so a pinned list goes to the exact bottom.
    @objc private func listResized(_ notification: Notification) {
        updatePlaceholderHeight()
        if pinsToBottom, !isLiveScrolling {
            ownChanges += 1
            defer { ownChanges -= 1 }
            scrollToBottom()
        }
        settle()
    }

    @objc private func columnResized(_ notification: Notification) {
        guard let width = tableView.tableColumns.first?.width, width != rowHeightsWidth else {
            return
        }
        // The table keeps no row in place when heights change; settle() restores this one. Not in
        // our own update: a scroller appearing in it narrows the column before the rows are placed.
        if ownChanges == 0, !pinsToBottom, let place = visibleAnchor(skipping: []) {
            anchor = place
        }
        noteHeights(of: IndexSet(integersIn: 0..<tableView.numberOfRows))
    }

    @objc private func liveScrollStarted(_ notification: Notification) {
        ScrollLog.log("table \(number) live scroll starts")
        Signposts.event("live scroll starts")
        liveScrollEnded = false
        liveScrolled(notification)
    }

    @objc private func liveScrolled(_ notification: Notification) {
        lastLiveScroll = Date()
        liveScrollGeneration += 1
        let generation = liveScrollGeneration
        let quiet = liveScrollQuiet
        Task { [weak self] in
            repeat {
                try? await Task.sleep(for: .seconds(quiet + 0.05))
                guard let self, self.liveScrollGeneration == generation else {
                    return
                }
            } while self?.isLiveScrolling == true
            guard let self else {
                return
            }
            ScrollLog.log("table \(self.number) live scroll went quiet")
            Signposts.event("live scroll settles")
            self.settle()
        }
    }

    @objc private func liveScrollEnded(_ notification: Notification) {
        ScrollLog.log("table \(number) live scroll ends")
        Signposts.event("live scroll settles")
        liveScrollEnded = true
        settle()
    }

    // The list's one pointer authority: the hovered row, the thread box and hover link under the
    // pointer, and the cursor, from what's there now. Nothing in the rows tracks the pointer.
    private func updatePointer() {
        let location = pointer()
        var hit = hitView(at: location)
        let barBefore = (hoverBar.isHidden, hoverBar.frame, barShown?.row, barShown?.shift)
        updateHover(at: location, hit: hit)
        if hoverBar.isHidden != barBefore.0 || hoverBar.frame != barBefore.1
            || barShown?.row != barBefore.2 || barShown?.shift != barBefore.3
        {
            hit = hitView(at: location)
        }
        let target = location.flatMap { self.target(at: $0, hit: hit) }
        let text = target?.view as? MessageTextView
        if underlinedText !== text {
            underlinedText?.underline(at: nil)
        }
        if let text, let location {
            text.underline(at: text.convert(location, from: nil))
        }
        underlinedText = text
        let box = target?.view as? ThreadBoxView
        if hoveredBox !== box {
            hoveredBox?.hovered = false
        }
        box?.hovered = true
        hoveredBox = box
        let overlay = target?.view as? OverlayButton
        let tile = (target?.view as? MediaTileView) ?? (overlay?.superview as? MediaTileView)
            ?? enclosing(MediaTileView.self, around: hit)
        let action = target?.view as? HoverActionButton
        if hoveredAction !== action {
            hoveredAction?.isHovered = false
        }
        action?.isHovered = true
        hoveredAction = action
        let reply =
            target?.view is ReplyContentButton || target?.view is ReplySpineView
            ? enclosing(MessageCell.self, around: target?.view) : nil
        if hoveredReply !== reply {
            hoveredReply?.replyHovered = false
        }
        reply?.replyHovered = true
        hoveredReply = reply
        let link = target?.view as? EditorLink
        if hoveredEditorLink !== link {
            hoveredEditorLink?.isHovered = false
        }
        link?.isHovered = true
        hoveredEditorLink = link
        let barButton = target?.view as? HoverBarButton
        if hoveredBarButton !== barButton {
            hoveredBarButton?.isHovered = false
        }
        barButton?.isHovered = true
        hoveredBarButton = barButton
        let quick = target?.view as? QuickReactionButton
        if hoveredQuick !== quick {
            hoveredQuick?.isHovered = false
        }
        quick?.isHovered = true
        hoveredQuick = quick
        updateQuickAnimation()
        let add = target?.view as? ReactionAddButton
        if hoveredAdd !== add {
            hoveredAdd?.isHovered = false
        }
        add?.isHovered = true
        hoveredAdd = add
        let pill = target?.view as? ReactionPillButton
        let pillChanged = hoveredPill !== pill
        if pillChanged {
            hoveredPill?.isHovered = false
        }
        pill?.isHovered = true
        hoveredPill = pill
        let more = target?.view as? ReactionMoreButton
        if hoveredMore !== more {
            hoveredMore?.isHovered = false
        }
        more?.isHovered = true
        hoveredMore = more
        // The pointer resting on a pill asks for the names its tooltip shows.
        if let pill, pill.isEnabled, let shown = pill.pill, shown.count > 0,
            let row = reactionRow(of: pill)
        {
            actions?.reactionHovered(shown, on: row)
        } else {
            actions?.reactionHovered(nil, on: nil)
        }
        let file = enclosing(FileRowView.self, around: hit)
        if hoveredFile !== file {
            hoveredFile?.isHovered = false
            file?.isHovered = true
            hoveredFile = file
        }
        if hoveredOverlay !== overlay {
            hoveredOverlay?.isHovered = false
        }
        overlay?.isHovered = true
        hoveredOverlay = overlay
        let fileName = target?.view as? FileNameButton
        if hoveredFileName !== fileName {
            hoveredFileName?.isHovered = false
        }
        fileName?.isHovered = true
        hoveredFileName = fileName
        let starterJump = target?.view as? StarterJumpButton
        if hoveredJump !== starterJump {
            hoveredJump?.isHovered = false
        }
        starterJump?.isHovered = true
        hoveredJump = starterJump
        let tileChanged = hoveredTile !== tile
        if tileChanged {
            hoveredTile?.isHovered = false
            tile?.isHovered = true
            hoveredTile = tile
        }
        if tileChanged || pillChanged {
            updateMediaAnimation()
        }
        target?.cursor.set()
        hoverCard.images = state.images.cache
        hoverCard.motion = state.motion
        hoverCard.focused = state.focused
        hoverCard.hover(
            expressionPopout.windows.panel == nil && emojiPicker.windows.panel == nil
                ? location.flatMap { hoverItem(at: $0, over: target?.view) } : nil,
            in: tableView.window)
    }

    // The row whose message a pill's reactions are on: its own, or a post bar's first message.
    private func reactionRow(of pill: NSView) -> MessageListModel.Row? {
        var view: NSView? = pill
        while let current = view, !(current is NSTableCellView) {
            view = current.superview
        }
        guard let cell = view else {
            return nil
        }
        let index = tableView.row(for: cell)
        guard timeline.items.indices.contains(index) else {
            return nil
        }
        switch timeline.items[index] {
        case .message(let row, _): return row
        case .postBar(let bar, _): return row(.message(bar.post))
        default: return nil
        }
    }

    // The emoji or sticker under the pointer, with the part of its box the list shows, in
    // window coordinates.
    private func hoverItem(at location: NSPoint, over view: NSView?) -> (target: ExpressionTarget, rect: NSRect)? {
        let item: (ExpressionTarget, NSRect)? =
            if let text = view as? MessageTextView,
                let hit = text.expression(at: text.convert(location, from: nil))
            {
                (hit.target, text.convert(hit.rect, to: nil))
            } else if let sticker = view as? StickerView, let shown = sticker.sticker {
                (.sticker(shown), sticker.convert(sticker.bounds, to: nil))
            } else {
                nil
            }
        guard let (target, rect) = item else {
            return nil
        }
        let shown = rect.intersection(tableView.convert(tableView.visibleRect, to: nil))
        return shown.isEmpty ? nil : (target, shown)
    }

    // A click on an emoji or a sticker: its popout, beside it.
    private func openExpression(_ target: ExpressionTarget, at rect: NSRect) {
        hoverCard.hide()
        guard let window = tableView.window, let model = actions?.expressionPopout(target) else {
            return
        }
        expressionPopout.openGuild = { [weak self] in self?.actions?.openGuild($0) }
        expressionPopout.motion = state.motion
        expressionPopout.focused = state.focused
        expressionPopout.show(model, anchor: rect, in: window, images: state.images.cache)
    }

    /// The table leaves: its card and popout go with it.
    func dismantle() {
        hoverCard.hide()
        expressionPopout.close()
        emojiPicker.close()
        altText?.close()
        viewer.close()
        cancelPrefetches()
    }

    /// The cursor the list shows at `location` (window coordinates): the I-beam over a message's
    /// text, the pointing hand over a link, a thread box or a button, the arrow elsewhere, over
    /// what lies over the list too; `nil` outside it.
    func cursor(at location: NSPoint) -> NSCursor? {
        target(at: location)?.cursor
    }

    private func target(at location: NSPoint) -> (view: NSView?, cursor: NSCursor)? {
        self.target(at: location, hit: hitView(at: location))
    }

    private func target(at location: NSPoint, hit: NSView?) -> (view: NSView?, cursor: NSCursor)? {
        guard tableView.visibleRect.contains(tableView.convert(location, from: nil)),
            let content = tableView.window?.contentView
        else {
            return nil
        }
        guard let hit, hit.isDescendant(of: tableView) else {
            // A bar over the list, or a floating split's card: what lies there decides.
            let window = content.window
            return (nil, window.map { CursorArea.cursor(at: location, in: $0) } ?? .arrow)
        }
        var view: NSView? = hit
        while let current = view, current !== tableView {
            if let text = current as? MessageTextView {
                return (text, text.cursor(at: text.convert(location, from: nil)))
            }
            if current === editor.textView {
                return (current, .iBeam)
            }
            // A reaction that only shows: the official client's not-allowed cursor.
            if let pill = current as? ReactionPillButton, !pill.isEnabled {
                return (pill, .operationNotAllowed)
            }
            if let button = current as? NSButton, button.isEnabled {
                return (button, .pointingHand)
            }
            view = current.superview
        }
        return (nil, .arrow)
    }

    private func rowAt(_ point: NSPoint) -> Int {
        let row = tableView.row(at: point)
        // The space before a group and the scrollbar's gutter belong to no message.
        if row >= 0,
            let cell = tableView.view(atColumn: 0, row: row, makeIfNecessary: false)
                as? MessageMenuRow,
            !cell.box.contains(cell.convert(point, from: tableView))
        {
            return -1
        }
        return row
    }

    private func updateHover(at location: NSPoint?, hit: NSView?) {
        var row = -1
        var overBar = false
        var pointer: NSPoint?
        if let selected {
            row = timeline.items.firstIndex { $0.id == selected } ?? -1
            if row < 0 {
                self.selected = nil
            }
        }
        // The rows may have moved since the bar was placed, and the pointer is judged by it.
        placeBar()
        if barPressed {
            // Rows can move under a press: its click is the pressed message's, never another's.
            row = barShown.flatMap { timelineIndex(of: $0.row) } ?? -1
            if row >= 0, let location {
                let point = tableView.convert(location, from: nil)
                pointer = point
                overBar = hoverBar.frame.contains(point)
            }
        } else if selected == nil, let location {
            let point = tableView.convert(location, from: nil)
            if tableView.visibleRect.contains(point), hit?.isDescendant(of: tableView) == true {
                pointer = point
                // The bar belongs to its row, also where it lies over the row above.
                if !hoverBar.isHidden, hoverBar.frame.contains(point), let shown = barShown?.row,
                    let index = timelineIndex(of: shown)
                {
                    row = index
                    overBar = true
                } else {
                    row = rowAt(point)
                }
            }
        }
        hovered = timeline.items.indices.contains(row) ? timeline.items[row].id : nil
        hoveredIndex = row
        updateBar()
        // Shifting the bar narrower can leave a pointer that was over its overhang on another row.
        if selected == nil, !barPressed, overBar, let pointer,
            hoverBar.isHidden || !hoverBar.frame.contains(pointer)
        {
            row = rowAt(pointer)
            hovered = timeline.items.indices.contains(row) ? timeline.items[row].id : nil
            hoveredIndex = row
            updateBar()
        }
        hoverBar.isPointerInside =
            !hoverBar.isHidden && pointer.map { hoverBar.frame.contains($0) } == true
        tableView.enumerateAvailableRowViews { rowView, index in
            let cell = rowView.view(atColumn: 0)
            if let message = cell as? MessageCell {
                message.isHovered = index == row
            } else if let notice = cell as? NoticeCell {
                notice.isHovered = index == row
            }
        }
        // The table can briefly hold more rows than the timeline while it updates.
        let group =
            timeline.items.indices.contains(row)
            ? groupStart(of: row).map { timeline.items[$0].id } : nil
        if group != hoveredGroup {
            hoveredGroup = group
            updateAvatarAnimation()
        }
        updateMediaAnimation()
    }

    // The hovered row's bar, read when the row, Shift, the row's content, or channel actions change.
    private func updateBar() {
        if barPressed {
            placeBar()
            return
        }
        let shift = selected == nil && modifiers().contains(.shift)
        guard let hovered, let actions, let index = timelineIndex(of: hovered),
            case .message(let row, _) = timeline.items[index]
        else {
            hideBar()
            return
        }
        // As in the official client, the message being edited has no bar; its row stays lit.
        if edits(row) {
            hideBar()
            return
        }
        if barStale || barShown?.row != hovered || barShown?.shift != shift {
            let (items, quick) = actions.hoverBar(for: row, shift: shift)
            hoverBar.show(items, quick: quick)
            barShown = (hovered, shift)
            barStale = false
            // Rows with the same buttons keep the bar's views: the lit one would stay lit.
            hoveredBarButton?.isHovered = false
            hoveredBarButton = nil
            hoveredQuick?.isHovered = false
            hoveredQuick = nil
            hoverBar.button(.more)?.isSelected = moreSelected
            hoverBar.button(.addReaction)?.isSelected = pickerBar != nil && hovered == pickerBar
        }
        placeBar()
    }

    private func updateQuickAnimation() {
        for button in hoverBar.quickButtons {
            button.animates =
                !hoverBar.isHidden
                && state.motion.plays(
                    .emoji,
                    MotionPolicy.Context(
                        windowKey: state.focused, appActive: state.focused, hovered: button === hoveredQuick))
        }
    }

    private func hideBar() {
        hoverBar.isHidden = true
        hoverBar.isPointerInside = false
        barShown = nil
        updateQuickAnimation()
    }

    // Over the row's box, from the row's place in the table: its right edge 14 inside the box's,
    // its top 25 above the box's (16 over a group's first message), kept inside what shows.
    private func placeBar() {
        guard let shown = barShown, !hoverBar.items.isEmpty,
            let index = timelineIndex(of: shown.row),
            index < tableView.numberOfRows,
            tableView.rect(ofRow: index).intersects(tableView.visibleRect),
            case .message(let row, let startsGroup) = timeline.items[index],
            let cell = tableView.view(atColumn: 0, row: index, makeIfNecessary: false)
                as? MessageMenuRow
        else {
            hoverBar.isHidden = true
            updateQuickAnimation()
            return
        }
        let rect = tableView.rect(ofRow: index)
        let box = cell.box
        let top = rect.minY + cell.bounds.height - box.height
        let header = startsGroup && !(cell is NoticeCell) && row.reply == nil
        let overhang = header ? MessageHoverBar.headerOverhang : MessageHoverBar.overhang
        let width = hoverBar.fittingWidth
        let frame = NSRect(
            x: rect.minX + box.maxX - MessageHoverBar.trailing - width,
            y: max(top - overhang, tableView.visibleRect.minY + state.startRoom + 4), width: width,
            height: MessageHoverBar.height)
        hoverBar.frame = tableView.backingAlignedRect(frame, options: .alignAllEdgesNearest)
        hoverBar.isHidden = false
        updateQuickAnimation()
        if tableView.subviews.last !== hoverBar {
            tableView.addSubview(hoverBar, positioned: .above, relativeTo: nil)
        }
    }

    // Shift shows the longer bar at once, the pointer still; an Option-click marks unread, and
    // its drag and release go with it: without their press they would act on what is under them.
    func monitored(_ event: NSEvent) -> Bool {
        guard let window = tableView.window, event.window === window else {
            return false
        }
        switch event.type {
        case .flagsChanged:
            updatePointer()
            return false
        case .leftMouseDown:
            notePress(event)
            optionClickTaken = optionClick(event)
            return optionClickTaken
        case .leftMouseDragged:
            return optionClickTaken
        case .leftMouseUp:
            defer { optionClickTaken = false }
            return optionClickTaken
        default:
            return false
        }
    }

    private func notePress(_ event: NSEvent) {
        let index = tableView.row(at: tableView.convert(event.locationInWindow, from: nil))
        pressedCell = index < 0 ? nil : tableView.view(atColumn: 0, row: index, makeIfNecessary: false)
    }

    /// An Option-click in a message's box, outside its buttons, marks the channel unread from
    /// that message and does nothing else; `true` when the click was taken. A message that
    /// can't be marked keeps its click.
    func optionClick(_ event: NSEvent) -> Bool {
        let flags = event.modifierFlags.intersection([.option, .shift, .control, .command])
        guard event.type == .leftMouseDown, flags == .option, pointer() != nil,
            let hit = hitView(at: event.locationInWindow), hit.isDescendant(of: tableView)
        else {
            return false
        }
        var view: NSView? = hit
        while let current = view, current !== tableView {
            if current is NSButton || current === hoverBar || current === editor {
                return false
            }
            view = current.superview
        }
        let point = tableView.convert(event.locationInWindow, from: nil)
        let index = tableView.row(at: point)
        guard timeline.items.indices.contains(index), case .message(let row, _) = timeline.items[index],
            let cell = tableView.view(atColumn: 0, row: index, makeIfNecessary: false)
                as? MessageMenuRow,
            cell.box.contains(cell.convert(point, from: tableView)),
            let actions, actions.messageMenu(for: row).joined().contains(where: { $0.action == .markUnread })
        else {
            return false
        }
        actions.markUnread(from: row)
        return true
    }

    // Custom emoji play by the setting while at least 70 % of their message shows and it is
    // among the 100 nearest the bottom, or while the message is hovered (D139); stickers by
    // `animate_stickers` and the hover (D140); GIFs by `gif_auto_play` and their own hover
    // (D136); the window key for all.
    private func updateMediaAnimation() {
        let visible = tableView.visibleRect
        let nearBottom = nearBottomStart()
        tableView.enumerateAvailableRowViews { rowView, index in
            if let bar = rowView.view(atColumn: 0) as? PostBarCell {
                bar.animatesEmoji = emojiPlays(at: index, visible: visible, nearBottom: nearBottom)
                return
            }
            if let line = rowView.view(atColumn: 0) as? NoticeCell {
                line.animatesEmoji = emojiPlays(at: index, visible: visible, nearBottom: nearBottom)
            }
            guard let cell = rowView.view(atColumn: 0) as? MessageCell else {
                return
            }
            cell.animatesEmoji = emojiPlays(at: index, visible: visible, nearBottom: nearBottom)
            cell.animatesStickers = stickersPlay(at: index, visible: visible)
            updateMedia(of: cell, at: index, visible: visible)
        }
    }

    // Each GIF by how much of it shows and whether the pointer is over it.
    private func updateMedia(of cell: MessageCell, at index: Int, visible: NSRect) {
        let tiles = (cell.attachments?.tiles ?? []) + (cell.embeds?.tiles ?? [])
        guard !tiles.isEmpty, timeline.items.indices.contains(index) else {
            return
        }
        for tile in tiles where !tile.isHidden {
            let moves = tile.content.map { $0.media.animated || $0.media.loops } ?? false
            guard moves, tile.window != nil else {
                if tile.animates, let key = tile.content?.media.key {
                    ImageLog.log("list: \(ImageLog.name(key)) rests (not in the window)")
                }
                tile.animates = false
                continue
            }
            let rect = tile.convert(tile.bounds, to: tableView)
            let shown = rect.intersection(visible)
            let fraction =
                rect.height > 0 && rect.width > 0 && !shown.isNull
                ? (shown.width * shown.height) / (rect.width * rect.height) : 0
            let plays = state.motion.plays(
                .gif,
                MotionPolicy.Context(
                    windowKey: state.focused, appActive: state.focused, hovered: tile === hoveredTile,
                    visibleFraction: fraction))
            if plays != tile.animates, let key = tile.content?.media.key {
                ImageLog.log(
                    "list: \(ImageLog.name(key)) \(plays ? "plays" : "rests") (window key and app active "
                        + "\(state.focused), \(Int(fraction * 100)) % shown, hovered \(tile === hoveredTile), "
                        + "GIF autoplay \(state.motion.gifAutoPlay), Reduce Motion \(state.motion.reduceMotion))")
            }
            tile.animates = plays
        }
    }

    // What's under the pointer in the window, the list's or not.
    private func hitView(at location: NSPoint?) -> NSView? {
        guard let location, let content = tableView.window?.contentView else {
            return nil
        }
        return content.hitTest(content.superview?.convert(location, from: nil) ?? location)
    }

    // A tile or file card around `hit`, also where it takes no click (a covered tile) or under
    // one of its buttons: hover still shows.
    private func enclosing<View: NSView>(_ kind: View.Type, around hit: NSView?) -> View? {
        var view = hit
        while let current = view, current !== tableView {
            if let found = current as? View {
                return found.isDescendant(of: tableView) ? found : nil
            }
            view = current.superview
        }
        return nil
    }

    private func emojiPlays(at index: Int, visible: NSRect, nearBottom: Int) -> Bool {
        guard let context = mediaContext(at: index, visible: visible, nearBottom: index >= nearBottom)
        else {
            return false
        }
        return state.motion.plays(.emoji, context)
    }

    private func stickersPlay(at index: Int, visible: NSRect) -> Bool {
        // The table can briefly hold more rows than the timeline while it updates.
        guard timeline.items.indices.contains(index), case .message(let row, _) = timeline.items[index],
            !row.shown.stickers.isEmpty,
            let context = mediaContext(at: index, visible: visible, nearBottom: true)
        else {
            return false
        }
        return state.motion.plays(.sticker, context)
    }

    // What the policy asks about a message or post bar row: hovered, how much of it shows.
    private func mediaContext(at index: Int, visible: NSRect, nearBottom: Bool) -> MotionPolicy.Context? {
        guard timeline.items.indices.contains(index) else {
            return nil
        }
        let isHovered: Bool
        switch timeline.items[index] {
        case .message:
            isHovered = timeline.items[index].id == hovered
        case .postBar:
            let pillInRow = hoveredPill.map { tableView.row(for: $0) == index } ?? false
            isHovered = timeline.items[index].id == hovered || pillInRow
        default:
            return nil
        }
        let rect = tableView.rect(ofRow: index)
        let shown = rect.intersection(visible)
        let fraction = rect.height > 0 && !shown.isNull ? shown.height / rect.height : 0
        return MotionPolicy.Context(
            windowKey: state.focused, appActive: state.focused,
            hovered: isHovered, visibleFraction: fraction,
            nearBottom: nearBottom)
    }

    // The row of the 100th message from the bottom; rows before it are too far up.
    private func nearBottomStart() -> Int {
        var remaining = 100
        for index in timeline.items.indices.reversed() {
            if case .message = timeline.items[index] {
                remaining -= 1
                if remaining == 0 {
                    return index
                }
            }
        }
        return 0
    }

    // Hovering any message of a group animates the group's header avatar (Discord), while the
    // window is key and the app active. Every row the table holds, on screen or prepared.
    private func updateAvatarAnimation() {
        tableView.enumerateAvailableRowViews { rowView, index in
            guard let cell = rowView.view(atColumn: 0) as? MessageCell, cell.showsHeader else {
                return
            }
            cell.animatesAvatar = avatarPlays(groupStartOf: index)
        }
    }

    // Whether the header at `start` plays: a message of its group is hovered.
    private func avatarPlays(groupStartOf start: Int) -> Bool {
        guard let hoveredGroup, timeline.items.indices.contains(start),
            timeline.items[start].id == hoveredGroup
        else {
            return false
        }
        return state.motion.plays(
            .messageAvatar,
            MotionPolicy.Context(windowKey: state.focused, appActive: state.focused, hovered: true))
    }

    // The row of the group's first message, for a message row; nil for anything else. The new
    // messages line starts no group.
    private func groupStart(of row: Int) -> Int? {
        var index = row
        while index >= 0 {
            switch timeline.items[index] {
            case .message(_, let startsGroup):
                if startsGroup {
                    return index
                }
            case .newMessages:
                break
            case .edge, .day, .postBar:
                return nil
            }
            index -= 1
        }
        return nil
    }

    @objc private func keyChanged(_ notification: Notification) {
        if let window = tableView.window,
            (notification.object as? NSWindow)?.isFamily(of: window) == true
        {
            updatePointer()
        }
    }

    @objc private func clipMoved(_ notification: Notification) {
        let origin = scrollView.contentView.bounds.origin
        if origin != lastClipOrigin {
            altText?.close()
            altText = nil
        }
        defer { lastClipOrigin = origin }
        ScrollLog.log(
            "table \(number) y \(origin.y) range \(clipView.originRange) rows "
                + "\(tableView.contentHeight) frame \(tableView.frame.height) clip "
                + "\(clipView.bounds.height) elasticity "
                + "\(ScrollLog.name(scrollView.verticalScrollElasticity)) live \(isLiveScrolling) "
                + "own \(ownChanges > 0) layout \(tableView.isLayingOut)")
        // Content moves under a still pointer on every scroll, the controller's own included.
        updatePointer()
        updateRelativeTimer()
        // The table re-anchors inside its own layout; that isn't the user scrolling either.
        guard ownChanges == 0, !tableView.isLayingOut, origin != lastClipOrigin else {
            return
        }
        reportLine()
        if let held = heldPinBottom {
            // Follows the user down into rows that came, and up to where rows now end.
            let bottom = min(
                tableView.contentHeight,
                max(held, clipView.bounds.maxY - scrollView.contentInsets.bottom))
            heldPinBottom = bottom
            sticksToBottom = isPinned(to: bottom)
        } else {
            sticksToBottom = isPinnedToBottom
        }
        actions?.userScrolled(by: lastClipOrigin.y - origin.y, height: clipView.bounds.height)
        anchor = sticksToBottom ? nil : visibleAnchor(skipping: [])
        askForMore()
        if !isLiveScrolling {
            prefetchMedia()
        }
    }

    // Read before the update: `timeline` and the table still hold the old rows.
    private func visibleAnchor(skipping removed: IndexSet) -> (
        id: MessageTimeline.ItemId, offset: CGFloat
    )? {
        let top = scrollView.contentView.bounds.minY
        let visible = tableView.rows(in: scrollView.contentView.bounds)
        // Edges and day dividers keep their place when a page lands next to them, so only a
        // message holds the reader's, even when it's below the visible rows.
        for row in visible.location..<timeline.items.count where !removed.contains(row) {
            guard case .message = timeline.items[row] else {
                continue
            }
            return (timeline.items[row].id, anchorTop(ofRow: row) - top)
        }
        return nil
    }

    // A message under the line has given its space above to the line's row; anchored where its
    // row would start without the line, its text stays put when the line comes or goes.
    private func anchorTop(ofRow row: Int) -> CGFloat {
        let top = tableView.rect(ofRow: row).minY
        guard followsLine(row), case .message(let item, let startsGroup) = timeline.items[row]
        else {
            return top
        }
        let afterDay = followsDay(row - 1)
        if item.notice != nil {
            return top + NoticeCell.textTop(followsDay: false, followsLine: true)
                - NoticeCell.textTop(followsDay: afterDay, followsLine: false)
        }
        let spacing = MessageCell.spacing(
            startsGroup: startsGroup, followsDay: afterDay, followsLine: false)
        return top - spacing
    }

    private func restoreAnchor() {
        guard let anchor, let row = timeline.items.firstIndex(where: { $0.id == anchor.id }) else {
            return
        }
        let range = clipView.originRange
        let target = anchorTop(ofRow: row) - anchor.offset
        let y = min(max(target, range.lowerBound), range.upperBound)
        guard abs(clipView.bounds.minY - y) > 0.5 else {
            return
        }
        ScrollLog.log("table \(number) restores its anchor: y \(clipView.bounds.minY) to \(y)")
        clipView.scroll(to: NSPoint(x: clipView.bounds.minX, y: y))
        scrollView.reflectScrolledClipView(clipView)
    }

    // The table's frame stretches to fill the view, so new rows never re-constrain the clip view
    // on their own. Longer lists are left alone: their origin may be mid-bounce.
    private func alignShortContent() {
        let range = clipView.originRange
        guard range.lowerBound == range.upperBound, clipView.bounds.minY != range.lowerBound else {
            return
        }
        ScrollLog.log(
            "table \(number) realigns: y \(clipView.bounds.minY) to \(range.lowerBound)")
        clipView.setBoundsOrigin(NSPoint(x: clipView.bounds.minX, y: range.lowerBound))
        scrollView.reflectScrolledClipView(clipView)
    }

    private func reuse(_ identifier: NSUserInterfaceItemIdentifier) -> NSView? {
        let view = tableView.makeView(withIdentifier: identifier, owner: nil)
        guard let pressedCell, view === pressedCell else {
            return view
        }
        guard leftButtonDown() else {
            self.pressedCell = nil
            return view
        }
        // Asked again, the table gives another cell, or a reloaded row its own; out of the queue,
        // the pressed one lives on in `pressedCell` until the release.
        return tableView.makeView(withIdentifier: identifier, owner: nil)
    }

    private func scrollToBottom() {
        heldPinBottom = nil
        let bottom = clipView.originRange.upperBound
        guard tableView.numberOfRows > 0, clipView.bounds.minY != bottom else {
            return
        }
        ScrollLog.log(
            "table \(number) scrolls to the bottom: y \(clipView.bounds.minY) to \(bottom)")
        clipView.scroll(to: NSPoint(x: clipView.bounds.minX, y: bottom))
        scrollView.reflectScrolledClipView(clipView)
    }
}

// A conversation shorter than the view sits at its bottom, as in Discord: a negative origin in
// the flipped clip view moves the table down.
final class BottomClipView: NSClipView {
    // Where our own scrolls may go; a single origin, below zero, while the rows are shorter
    // than the view. The elastic bounce goes past it.
    var originRange: ClosedRange<CGFloat> {
        let rows = (documentView as? MessageTableView)?.contentHeight ?? 0
        let top = -contentInsets.top
        let bottom = rows + contentInsets.bottom - bounds.height
        return bottom < top ? bottom...bottom : top...bottom
    }

    override func constrainBoundsRect(_ proposedBounds: NSRect) -> NSRect {
        var bounds = super.constrainBoundsRect(proposedBounds)
        if let table = documentView as? MessageTableView {
            let content = table.contentHeight + contentInsets.bottom
            if content < bounds.height {
                bounds.origin.y = content - bounds.height
            }
        }
        return bounds
    }
}

// NSTableView re-anchors the scroll position inside its layout, so pinning comes after it.
class MessageTableView: NSTableView, CursorAuthority {
    var didLayout: (() -> Void)?
    var onEscape: (() -> Void)?
    var onShiftEscape: (() -> Void)?
    var onShiftPageUp: (() -> Void)?
    var currentEvent: () -> NSEvent? = { NSApp.currentEvent }
    var pointerMoved: (() -> Void)?
    var cursorAt: ((NSPoint) -> NSCursor?)?
    /// The hover bar: over the rows, whatever order the table keeps its row views in.
    weak var overlay: NSView?

    override func hitTest(_ point: NSPoint) -> NSView? {
        if let overlay, !overlay.isHidden, let hit = overlay.hitTest(convert(point, from: superview)) {
            return hit
        }
        return super.hitTest(point)
    }

    func cursor(at point: NSPoint) -> NSCursor? {
        cursorAt?(point)
    }
    var windowChanged: (() -> Void)?
    private(set) var isLayingOut = false

    // The rows' extent; the frame itself stretches to fill a taller clip view.
    var contentHeight: CGFloat {
        numberOfRows > 0 ? rect(ofRow: numberOfRows - 1).maxY : 0
    }

    // Shift+Escape and Cmd+. arrive as the same command.
    override func cancelOperation(_ sender: Any?) {
        guard let event = currentEvent(), event.isEscapeKey else {
            super.cancelOperation(sender)
            return
        }
        if event.modifierFlags.contains(.shift) {
            onShiftEscape?()
        } else {
            onEscape?()
        }
    }

    // Page Up doesn't reach AppKit's key bindings in a table, so Shift+Page Up (Shift+Fn+Up on a
    // laptop) is caught here.
    override func keyDown(with event: NSEvent) {
        let flags = event.modifierFlags.intersection([.shift, .control, .option, .command])
        if event.specialKey == .pageUp, flags == .shift {
            onShiftPageUp?()
        } else {
            super.keyDown(with: event)
        }
    }

    // Shift+Page Up's command, from a message's text.
    override func pageUpAndModifySelection(_ sender: Any?) {
        onShiftPageUp?()
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        windowChanged?()
    }


    override func layout() {
        isLayingOut = true
        super.layout()
        isLayingOut = false
        didLayout?()
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        for area in trackingAreas where area.owner === self {
            removeTrackingArea(area)
        }
        addTrackingArea(
            NSTrackingArea(
                rect: .zero,
                options: [
                    .mouseMoved, .mouseEnteredAndExited, .cursorUpdate, .activeInKeyWindow,
                    .inVisibleRect,
                ],
                owner: self))
    }

    override func cursorUpdate(with event: NSEvent) {
        pointerMoved?()
    }

    override func mouseMoved(with event: NSEvent) {
        super.mouseMoved(with: event)
        pointerMoved?()
    }

    override func mouseEntered(with event: NSEvent) {
        super.mouseEntered(with: event)
        pointerMoved?()
    }

    override func mouseExited(with event: NSEvent) {
        super.mouseExited(with: event)
        pointerMoved?()
    }
}

extension NSEvent {
    static let escapeKeyCode: UInt16 = 53

    var isEscapeKey: Bool {
        type == .keyDown && keyCode == Self.escapeKeyCode
    }
}
