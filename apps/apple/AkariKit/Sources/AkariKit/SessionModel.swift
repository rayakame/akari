import Observation
import os

/// A logged-in account's session: its connection, the current user, and the guild, channel and
/// message lists, all fed in order from one store subscription.
@MainActor @Observable
public final class SessionModel {
    public enum Place: Hashable, Sendable {
        case home
        case guild(GuildId)
    }

    /// "Join Thread" or "Leave Thread" in a thread's menus.
    public struct MembershipItem: Equatable, Sendable {
        public let joins: Bool
        /// Archived threads can be neither joined nor left.
        public let enabled: Bool

        public var title: String { joins ? "Join Thread" : "Leave Thread" }

        public init(joins: Bool, enabled: Bool) {
            self.joins = joins
            self.enabled = enabled
        }
    }

    /// Why joining or leaving a thread failed, in Discord's words.
    public struct MembershipError: Equatable, Sendable {
        public let title: String
        public let message: String

        public init(title: String, message: String) {
            self.title = title
            self.message = message
        }
    }

    public let userId: UserId
    public private(set) var connection: ConnectionState = .offline
    public private(set) var currentUser: User?
    /// The decoded images of this account's boxes, over the account's files.
    public let images: ImageCache
    /// Discord's placeholders under media while it loads.
    public let placeholders = PlaceholderCache()
    /// `view_image_descriptions`: media with a description shows its ALT button.
    public private(set) var showsAltText = false
    /// Whether animations play: the display settings, read again when they change, and the
    /// system's Reduce Motion (`setReduceMotion`).
    public private(set) var motion = MotionPolicy.default
    /// The window is key and the app active: what every animation needs besides its own rule,
    /// and the focus the core hears (`setWindowFocused`).
    public private(set) var focused = false
    public let servers: ServerListModel
    public let directMessages: DirectMessageListModel
    /// The core's notifications on the system's centre.
    public let notifications: NotificationsModel
    let appBadge: AppBadgeModel
    /// Collapsed categories, Akari's own: Discord's clients don't sync them.
    public let collapsed: CollapsedCategories
    public private(set) var place: Place = .home {
        didSet {
            if place != oldValue {
                inbox?.placeChanged(to: placeGuild)
            }
        }
    }
    /// The open guild's channels; `nil` at home.
    public private(set) var channels: ChannelListModel? {
        didSet { channels?.setOpen(openChannelId) }
    }
    /// The open channel's messages. The session can replace it on its own, when the open channel
    /// is deleted or hidden, and a new model loads nothing until the view calls `open()`, e.g.
    /// with `.task(id: messages.channelId) { await messages.open() }`.
    public private(set) var messages: MessageListModel? {
        didSet {
            oldValue?.retire()
            channels?.setOpen(openChannelId)
            if oldValue?.channelId != messages?.channelId {
                threadBrowser = nil
                pins = nil
                rereadPinsDot()
            }
            syncSplit()
            syncForm()
            updateCreateHere()
            tellOpenChannels()
        }
    }
    /// The open forum's page, in the message list's place; `nil` otherwise. Its Sort & View and
    /// tag filter stay with the forum for the session.
    public private(set) var forum: ForumModel? {
        didSet {
            guard oldValue?.forumId != forum?.forumId else {
                return
            }
            channels?.setOpen(openChannelId)
            tellOpenForum()
            syncSplit()
            tellOpenChannels()
        }
    }
    /// The channel the window shows: the message list's or the forum's.
    public var openChannelId: ChannelId? {
        messages?.channelId ?? forum?.forumId
    }
    /// The thread beside the open channel, in the split view. Each channel keeps its own:
    /// opening another channel hides it, coming back shows it again, and so does a relaunch,
    /// unless Discord says the thread is gone or the user can no longer see it. Like `messages`,
    /// a new model loads nothing until the view calls `open()`.
    public private(set) var split: MessageListModel? {
        didSet {
            oldValue?.retire()
            tellOpenChannels()
        }
    }
    /// The split thread's channel, for its header and menu.
    public private(set) var splitChannel: Channel?
    /// The open channel's "New Thread" form, in the split view's place: opening it closes the
    /// channel's split and opening a split closes it, as in the official client. Each channel
    /// keeps its own while the session lasts, and what's typed in it stays until the thread is
    /// created or the form is discarded.
    public private(set) var threadForm: ThreadFormModel?
    /// Set when a form opened, so its first field takes the focus; the view calls
    /// `threadFormFocused()` once it has.
    public private(set) var focusThreadForm = false
    /// Whether ⌘⇧⌥N has a form to open: the open channel's, or the open thread's parent's,
    /// where the user may create a thread.
    public private(set) var canCreateThreadHere = false
    /// Set when the user opened the split, so its composer takes the focus; the view calls
    /// `splitFocused()` once it has.
    public private(set) var focusSplit = false
    /// Set when the X or Escape closed the split, so the channel's composer takes the focus; the
    /// view calls `channelFocused()` once it has.
    public private(set) var focusChannel = false
    /// The open Threads browser: the popout under the header's Threads button or the modal "See
    /// all threads" opens. Opening another channel closes it.
    public private(set) var threadBrowser: ThreadBrowserModel? {
        didSet {
            if oldValue?.parentId != threadBrowser?.parentId {
                account.setBrowsing(parentId: threadBrowser?.parentId)
            }
        }
    }
    /// The open pins popout, under the header's pins button. Opening another channel or the
    /// Threads browser closes it.
    public private(set) var pins: PinsModel? {
        didSet {
            oldValue?.retire()
        }
    }
    /// The dot on the header's pins button: the channel has pins the user hasn't seen.
    public private(set) var pinsUnread = false
    /// The open inbox, under the title bar's Inbox button. Opening the pins popout or the
    /// Threads browser closes it.
    public private(set) var inbox: InboxModel? {
        didSet {
            if oldValue !== inbox {
                oldValue?.close()
            }
        }
    }
    /// The channel list's "More Active Threads" popout's threads, following the store while
    /// `peek(at:)` names a channel; empty otherwise.
    public private(set) var peekedThreads: [ThreadPeek] = []
    @ObservationIgnored private var peeked: ChannelId?
    /// The last join or leave that failed, until `dismissMembershipError()`.
    public private(set) var membershipError: MembershipError?
    /// The last message action that failed (Mark Unread, a reaction Discord refused with
    /// words), until `dismissMessageActionFailure()`.
    public private(set) var messageActionFailure: MessageActionsModel.Failure?
    /// What a message action asks before it removes reactions, until
    /// `answerMessageConfirmation(_:)`.
    public private(set) var messageConfirmation: MessageActionsModel.Confirmation?
    /// What Delete asks, with the message, until `answerDeleteQuestion(_:)` or the message's
    /// deletion.
    public private(set) var deleteQuestion: MessageActionsModel.DeleteQuestion?
    /// What Pin and Unpin ask, with the message, until `answerPinQuestion(_:)`, the message's
    /// deletion, or a pin or unpin elsewhere that leaves nothing to ask.
    public private(set) var pinQuestion: MessageActionsModel.PinQuestion?
    /// Something modal is up (a question about a message, an alert, the reactions window, the
    /// Threads browser's modal, the media viewer): ⌘P neither opens nor closes the pins popout
    /// meanwhile, as in the official client.
    public var showsModal: Bool {
        deleteQuestion != nil || pinQuestion != nil || messageConfirmation != nil
            || messageActionFailure != nil || membershipError != nil || reactors != nil
            || threadBrowser?.presentation == .modal
            || messages?.mediaViewerOpen == true || split?.mediaViewerOpen == true
    }
    /// The open reactions window ("View Reactions"); it closes itself when its message has no
    /// reactions left.
    public private(set) var reactors: ReactorsModel? {
        didSet {
            if oldValue !== reactors {
                oldValue?.retire()
            }
        }
    }
    /// Counts the reactions Discord refused without words; the host's stand-in for the
    /// official client's shake follows it.
    public private(set) var refusedReactions = 0
    /// The channels the user is reading: the open channel and the split thread, each while its
    /// list is fresh at the present's bottom, and unless the user scrolled clearly away from it
    /// or the session showed it on its own since the last click or key press; both only while
    /// the session is online, the app active, its window key and visible and the user engaged.
    /// The core hears of a change a list reports on the next turn.
    public private(set) var reading: Set<ChannelId> = []
    /// What the connection bar says; `nil` while online.
    public var notice: ConnectionNotice? {
        switch connection {
        case .online: nil
        case .offline where suspended: .offline
        case .offline, .connecting: wasOnline ? .reconnecting : .connecting
        case .closed(let error): .closed(error)
        }
    }

    let loop = EventLoop()
    let drafts: Drafts
    private var wasOnline = false
    // Before the first connect the store says offline too; only a suspend is "offline".
    private var suspended = false
    @ObservationIgnored private let account: Account
    @ObservationIgnored private let store: Store
    @ObservationIgnored private let onClosed: @MainActor (GatewayError?) -> Void
    @ObservationIgnored private let memory: AccountMemory
    @ObservationIgnored private var subscription: StoreSubscription?
    @ObservationIgnored private var lastChannels: [GuildId: ChannelId] = [:]
    // A link's channel being fetched before it opens.
    @ObservationIgnored private var goingTo: ChannelId?
    // Bumped when a gate may have changed, so views reading `ageGate(of:)` update.
    private var ageGates = 0
    @ObservationIgnored private var lastHomeChannel: ChannelId?
    // Only channels opened here can hold this session's unsent messages.
    @ObservationIgnored private var openedChannels: Set<ChannelId> = []
    @ObservationIgnored private var forumSettings: [ChannelId: ForumModel.Settings] = [:]
    // Each forum's post form for the session, so a create in flight stays its form's.
    @ObservationIgnored private var postForms: [ChannelId: PostFormModel] = [:]
    // The forum the core was told shows: none while the age gate stands before it.
    @ObservationIgnored private var toldForum: ChannelId?
    @ObservationIgnored private var clickedThread: ChannelId?
    // Each channel's thread in the split view, with the channel's server, kept across launches.
    @ObservationIgnored private var splits: [ChannelId: AccountMemory.Split]
    // Split threads Discord answered for, or the user opened, since this session's READY.
    @ObservationIgnored private var checkedSplits: Set<ChannelId> = []
    // Each channel's form for its lifetime, so a late answer reaches the one the user sees; those
    // in `shownForms` are open in their channel's slot.
    @ObservationIgnored private var formModels: [ChannelId: ThreadFormModel] = [:]
    @ObservationIgnored private var shownForms: Set<ChannelId> = []
    // Forms whose thread is being created: someone else's thread can't take them over.
    @ObservationIgnored private var creating: Set<ChannelId> = []
    // One Get Channel per thread at a time: a box click shares the launch's.
    @ObservationIgnored private var threadRequests: [ChannelId: Task<Bool?, Never>] = [:]
    @ObservationIgnored private var sawReady = false
    @ObservationIgnored private(set) var splitFetch: Task<Void, Never>?
    @ObservationIgnored private(set) var escaping: Task<Void, Never>?
    @ObservationIgnored private(set) var jumping: Task<Void, Never>?
    @ObservationIgnored private var spotToRestore: AccountMemory.Spot?
    // A launch or pre-READY click whose channel isn't in the store yet; READY fetches it if needed.
    @ObservationIgnored private var pendingNotification: NotificationRoute?
    @ObservationIgnored private var ended = false
    @ObservationIgnored private var appActive = false
    @ObservationIgnored private var windowKey = false
    @ObservationIgnored private var toldFocus: Bool?
    @ObservationIgnored private var windowVisible = false
    // The official client acks after a break only once the user clicks or types (D88).
    @ObservationIgnored private var engaged = false
    // Lists the user scrolled clearly away from, or a split the session showed on its own: they
    // wait for the next click or key press.
    @ObservationIgnored private var waitingLists: Set<ChannelId> = []
    @ObservationIgnored private var holdingReading = false
    // The core forgets the channel whenever the connection drops; a call that raced the drop
    // may have set it again, so the next derivation is sent whatever it is.
    @ObservationIgnored private var resendReading = false
    @ObservationIgnored private var toldReading: [ChannelId] = []
    @ObservationIgnored private var toldOpen: [ChannelId] = []
    @ObservationIgnored private var navigations = 0
    @ObservationIgnored private var readingUntold = false
    // On a 401 the core has stopped reading itself, and close() can come inside that batch.
    @ObservationIgnored private var accountClosed = false
    @ObservationIgnored private var reduceMotion = false
    // The list reports from inside the table's scroll callbacks, too often for a call into the
    // core each; it hears the last value.
    @ObservationIgnored private(set) var pendingReading: Task<Void, Never>?

    /// `onClosed` runs once when the session ends without `close()`; `AuthenticationFailed`
    /// means the user has to log in again. The first READY reopens the place and channel
    /// `memory` holds for the account. Notifications go to `presenter`, the app badge to
    /// `dockTile`.
    public convenience init(
        userId: UserId, account: Account, memory: AccountMemory = AccountMemory(),
        presenter: NotificationPresenter = SilentPresenter(), dockTile: DockTile? = nil,
        onClosed: @escaping @MainActor (GatewayError?) -> Void
    ) {
        self.init(
            userId: userId, account: account, memory: memory, drafts: Drafts(),
            presenter: presenter, dockTile: dockTile, onClosed: onClosed)
    }

    init(
        userId: UserId, account: Account, memory: AccountMemory, drafts: Drafts,
        presenter: NotificationPresenter = SilentPresenter(), dockTile: DockTile? = nil,
        onClosed: @escaping @MainActor (GatewayError?) -> Void
    ) {
        self.userId = userId
        self.account = account
        self.memory = memory
        self.drafts = drafts
        self.onClosed = onClosed
        spotToRestore = memory.lastSpot(of: userId)
        splits = memory.splits(of: userId)
        store = account.store()
        let images = ImageCache(source: account)
        self.images = images
        servers = ServerListModel(store: store, account: userId, memory: memory)
        directMessages = DirectMessageListModel(store: store)
        notifications = NotificationsModel(
            accountId: userId, store: store, presenter: presenter,
            preferences: { memory.notificationPreferences },
            avatar: { key in await NotificationAvatar.file(for: key, in: images) })
        appBadge = AppBadgeModel(
            store: store, tile: dockTile, preferences: { memory.notificationPreferences })
        collapsed = memory.collapsedCategories()
        drafts.refusalWaits = { [weak self] channel in
            for list in [self?.messages, self?.split].compactMap({ $0 }) where list.channelId == channel {
                list.editor.reopenRefused()
            }
        }
    }

    deinit {
        loop.cancel()
    }

    /// Subscribes, reads, connects and applies changes until the session ends.
    public func start() {
        navigations += 1
        defer { navigated() }
        guard subscription == nil, !ended else {
            return
        }
        let subscription = store.subscribe()
        self.subscription = subscription
        connection = store.connection()
        currentUser = store.currentUser()
        readMotion()
        servers.reload()
        directMessages.reload()
        appBadge.reload()
        // Restored before this subscription, so no event will say so.
        if currentUser != nil {
            restoreFromCache()
        } else if let pending = pendingNotification, store.channel(id: pending.channel) != nil {
            openNotified(pending)
        }
        // Before Identify, which tells Discord whether the window has focus.
        tellFocus()
        do {
            try account.connect()
        } catch {
            subscription.close()
            closed(error as? GatewayError)
            return
        }
        loop.start(
            Task { [weak self] in
                await withTaskCancellationHandler {
                    while let events = await subscription.next() {
                        guard let self else {
                            return
                        }
                        self.apply(EventBatch(events))
                    }
                } onCancel: {
                    subscription.close()
                }
            })
        LaunchLog.mark("session started")
        // The store keeps a window for a channel it doesn't know yet, so the last channel's
        // messages load while the gateway connects; READY then places it.
        if let channel = spotToRestore?.channel {
            if store.channel(id: channel)?.opensForum == true {
                forum = forumPage(of: channel)
            } else {
                openedChannels.insert(channel)
                messages = list(of: channel)
            }
        }
        // Reopening the last place counts as opening it, also when the cache or READY does.
        engage()
        updateReading()
    }

    /// The system's Reduce Motion, which the app reads and follows live.
    public func setReduceMotion(_ reduceMotion: Bool) {
        guard reduceMotion != self.reduceMotion else {
            return
        }
        self.reduceMotion = reduceMotion
        motion.reduceMotion = reduceMotion
    }

    private func readMotion() {
        let settings = store.displaySettings()
        let next = MotionPolicy(settings: settings, reduceMotion: reduceMotion)
        if next != motion {
            motion = next
        }
        if settings.viewImageDescriptions != showsAltText {
            showsAltText = settings.viewImageDescriptions
        }
    }

    /// Whether the channel's messages wait behind the age gate (D-10). Read in a view, it
    /// follows the agreement, the channel's and server's restriction and the user's age.
    public func ageGate(of channel: ChannelId) -> AgeGate {
        _ = ageGates
        return store.ageGate(channelId: channel)
    }

    /// Continue: the server's age-restricted channels open, now and in later sessions.
    public func agreeToAgeRestricted(in channel: ChannelId) {
        guard let guild = store.channel(id: channel)?.guildId else {
            return
        }
        account.agreeToAgeRestricted(guildId: guild)
        ageGates += 1
        tellOpenForum()
        updateReading()
    }

    /// Go Back: the server's first channel unless it's gated too, else Home (the official
    /// client's `nsfwReturnToSafety`).
    public func leaveAgeGate() {
        navigations += 1
        defer { navigated() }
        let safe = channels?.channels.first {
            $0.opensMessageList && !$0.isThread && store.ageGate(channelId: $0.id) == .open
        }
        if case .guild = place, let safe {
            open(channel: safe.id)
        } else {
            open(.home)
        }
    }

    /// The hosts the account trusts for masked links, kept with the rest of its memory.
    public func trustedLinks() -> TrustedLinks {
        memory.trustedLinks(of: userId)
    }

    /// A guild opens the channel last opened there, else its first text channel; home opens
    /// the conversation last opened there while it's listed.
    public func open(_ place: Place) {
        navigations += 1
        defer { navigated() }
        goingTo = nil
        engage()
        enter(place)
    }

    /// A row of the channel or DM list. Opening a channel engages the user, also the one
    /// already open. As in the official client, the open channel's row closes its split, and a
    /// thread's row closes its channel's split, which the channel forgets.
    public func open(channel id: ChannelId) {
        navigations += 1
        defer { navigated() }
        engage()
        if id == openChannelId {
            forgetSplit(of: id)
            shownForms.remove(id)
            syncForm()
        }
        if let thread = store.channel(id: id), thread.isThread, let parent = thread.parentId {
            forgetSplit(of: parent)
        }
        show(channel: id)
    }

    /// Opens a channel where it lives: in its guild, or at home for a conversation. A channel
    /// the store doesn't have opens where the user is; one without a message list doesn't open.
    public func go(to channel: ChannelId) {
        navigations += 1
        defer { navigated() }
        guard let found = store.channel(id: channel) else {
            fetchThenGo(to: channel)
            return
        }
        // The place opens its own last or first channel on the way, which isn't being read.
        readingOnce {
            guard found.opensPage else {
                return
            }
            let place: Place = found.guildId.map { .guild($0) } ?? .home
            if place != self.place {
                open(place)
            }
            engage()
            show(channel: channel)
        }
    }

    // A channel without a page, a voice or stage chat, opens its server: Akari doesn't open
    // those chats yet.
    func openNotified(_ route: NotificationRoute) {
        // Before start or before the cache/READY knows the channel: wait without loading the old place.
        if subscription == nil || (store.channel(id: route.channel) == nil && !sawReady) {
            spotToRestore = nil
            pendingNotification = route
            return
        }
        pendingNotification = nil
        spotToRestore = nil
        closeInbox()
        if let found = store.channel(id: route.channel), !found.opensPage, let guild = found.guildId {
            open(.guild(guild))
        } else {
            go(to: route.channel)
        }
    }

    // A link's channel the store doesn't have (an unsynced thread, one the user can't see) opens
    // once Discord gave it: the age gate needs its parent, and Discord may refuse it. Nothing
    // opens when the user went elsewhere meanwhile.
    private func fetchThenGo(to channel: ChannelId) {
        goingTo = channel
        Task { [weak self, account] in
            let found = (try? await account.fetchThread(parentId: channel, threadId: channel)) ?? false
            guard let self, found, goingTo == channel, store.channel(id: channel) != nil else {
                return
            }
            go(to: channel)
        }
    }

    /// The box under a message in the open channel `parent`, or a "started a thread" line's
    /// thread name there: opens the thread beside the channel, in place of the one there. A
    /// thread the store doesn't have (archived, or never synced) is fetched first; nothing opens
    /// when Discord refuses it, it's gone or the fetch fails, nor once the user opened something
    /// else or clicked another thread meanwhile.
    public func openBeside(thread id: ChannelId, from parent: ChannelId) async {
        guard openChannelId == parent else {
            return
        }
        clickedThread = id
        engage()
        if store.channel(id: id) == nil {
            let (opened, page) = (messages, forum)
            let found = await ask(about: id, in: parent, check: false) ?? false
            guard found, !ended, clickedThread == id, messages === opened, forum === page else {
                return
            }
            // The launch's request may have shown it meanwhile; the click is the user's.
            waitingLists.remove(id)
        }
        // A thread of another channel has no place beside this one.
        guard store.channel(id: id)?.parentId == parent else {
            return
        }
        if sawReady {
            checkedSplits.insert(id)
        }
        if let guild = store.channel(id: parent)?.guildId {
            splits[parent] = .init(thread: id, guild: guild)
            rememberSplits()
        }
        shownForms.remove(parent)
        syncForm()
        syncSplit()
        focusSplit = split != nil
        updateReading()
    }

    /// The post form's "Post": the new post joins the forum's list and opens beside it, unless
    /// the user went elsewhere meanwhile.
    public func submitPost() async {
        guard let page = forum, let post = await page.form.create() else {
            return
        }
        // The forum's page may be another model by now: left and come back to.
        guard let open = forum, open.forumId == page.forumId else {
            return
        }
        open.refresh()
        await openBeside(thread: post, from: open.forumId)
    }

    /// The split view's X: closes it, and the channel forgets it.
    public func closeSplit() {
        guard let open = openChannelId, split != nil else {
            return
        }
        forgetSplit(of: open)
        focusChannel = messages != nil
        updateReading()
    }

    /// The split view's "Open in Full View" and its title: the thread opens full width. The
    /// channel keeps its split, as in the official client, which only navigates there.
    public func openInFullView() {
        guard let thread = split?.channelId else {
            return
        }
        go(to: thread)
    }

    /// The split's composer has the focus the user asked for with `openBeside` or
    /// `openInSplitView`.
    public func splitFocused() {
        focusSplit = false
    }

    public func channelFocused() {
        focusChannel = false
    }

    /// The channel's composer takes the focus again, e.g. when the Threads browser closed and
    /// nothing else took it, unless the split's or a form's asked for it; see `focusChannel`.
    public func refocusChannel() {
        if !focusSplit, !focusThreadForm {
            focusChannel = true
        }
    }

    private func forgetSplit(of channel: ChannelId) {
        guard splits[channel] != nil else {
            return
        }
        splits[channel] = nil
        rememberSplits()
        syncSplit()
    }

    /// The full view's "Open in Split View" for a thread: its channel opens with the thread
    /// beside it.
    public func openInSplitView() {
        navigations += 1
        defer { navigated() }
        guard let open = messages?.channelId, let thread = channels?.channel(open),
            thread.isThread, let parent = thread.parentId,
            let found = store.channel(id: parent), found.opensMessageList || found.opensForum,
            let guild = found.guildId
        else {
            return
        }
        splits[parent] = .init(thread: open, guild: guild)
        shownForms.remove(parent)
        if sawReady {
            checkedSplits.insert(open)
        }
        rememberSplits()
        go(to: parent)
        focusSplit = split != nil
    }

    /// Escape in either list: marks the open channel and the split thread read, ends both new
    /// messages lines, and loads each present a list doesn't show; scrolling both to the bottom
    /// is the view's part. With nothing to mark or load in either, it ends both lines and closes
    /// the split instead, as the official client does, also with a list scrolled up, and returns
    /// false: nothing to scroll. Before any of that it ends an open edit, else cancels a pending
    /// reply, and does nothing else: the pane Escape was pressed in (`pane`) first, else the
    /// open channel.
    @discardableResult public func escape(from pane: ChannelId? = nil) -> Bool {
        let lists = [messages, split].compactMap { $0 }
        for list in lists.filter({ $0.channelId == pane }) + lists {
            let returnsFocus = threadForm == nil && (pane == nil || list.channelId == pane)
            if list.cancelPendingInput(returnsFocus: returnsFocus) {
                return false
            }
        }
        if threadForm != nil {
            closeThreadForm()
            return false
        }
        if split != nil, !lists.contains(where: \.escapeHasWork) {
            for list in lists {
                list.endNewMessagesLine()
            }
            closeSplit()
            return false
        }
        // The key found nothing to end: a refusal's editor that opens before the lists' turn stays.
        escaping = Task {
            await withDiscardingTaskGroup { group in
                for list in lists {
                    group.addTask { await list.escapeToPresent() }
                }
            }
        }
        return true
    }

    /// Jumps to a message in another channel than the list asking: in the open list that shows
    /// the channel, else the channel opens where it lives and jumps once its list is open.
    public func jump(to message: MessageId, in channel: ChannelId) {
        if let list = [messages, split].compactMap({ $0 }).first(where: { $0.channelId == channel }) {
            if list.jumpOnOpen != nil || store.ageGate(channelId: channel) != .open {
                list.jumpOnOpen = message
            } else {
                jumping = Task { await list.jump(to: message) }
            }
            return
        }
        go(to: channel)
        if let list = messages, list.channelId == channel {
            list.jumpOnOpen = message
        }
    }

    /// Which threads the user may create in `channel`, for the Threads browser's buttons.
    public func threadCreation(in channel: ChannelId) -> ThreadCreation {
        store.threadCreation(parentId: channel)
    }

    /// Opens the "New Thread" form of `parent`, going there first, in place of its split: from
    /// `message` when given. The channel composer's text moves into an empty form's message, and
    /// an open Threads browser closes. Nothing opens where the user may create no thread. The
    /// channel's form stays the same: opened for another message it follows that one, also while
    /// its thread is being created.
    public func openThreadForm(
        in parent: ChannelId, from message: MessageId? = nil, location: CreateThreadLocation
    ) {
        navigations += 1
        defer { navigated() }
        let creation = store.threadCreation(parentId: parent)
        let allowed =
            message.map { store.canStartThread(channelId: parent, messageId: $0) }
            ?? (creation.public || creation.private)
        guard allowed, store.ageGate(channelId: parent) == .open else {
            return
        }
        engage()
        // A box click still fetching its thread is overtaken.
        clickedThread = nil
        threadBrowser = nil
        closePins()
        closeInbox()
        if messages?.channelId != parent {
            go(to: parent)
        }
        guard messages?.channelId == parent else {
            return
        }
        let source = message.flatMap { store.messages(channelId: parent, ids: [$0]).first }
        guard message == nil || source != nil else {
            return
        }
        if let form = formModels[parent] {
            form.retarget(source: source, location: location)
        } else {
            formModels[parent] = ThreadFormModel(
                parentId: parent, source: source, location: location, account: account,
                store: store, drafts: drafts)
        }
        shownForms.insert(parent)
        forgetSplit(of: parent)
        syncForm()
        if let form = threadForm, form.message.isEmpty, let composer = messages?.composer,
            !composer.draft.isEmpty
        {
            form.message = composer.draft
            composer.draft = ""
        }
        focusThreadForm = true
        updateReading()
    }

    /// ⌘⇧⌥N: the form of the open channel, or of the open thread's parent.
    public func openThreadFormHere() {
        guard !showsModal, let parent = threadsButtonParent else {
            return
        }
        openThreadForm(in: parent, location: .keyboardShortcut)
    }

    /// Escape: closes the form; what's typed stays for the next time.
    public func closeThreadForm() {
        guard let form = threadForm else {
            return
        }
        shownForms.remove(form.parentId)
        syncForm()
        focusChannel = true
        updateReading()
    }

    /// The form's X, once the user said so: closes it and forgets what's typed.
    public func discardThreadForm() {
        guard let form = threadForm else {
            return
        }
        form.clear()
        if !creating.contains(form.parentId) {
            formModels[form.parentId] = nil
        }
        closeThreadForm()
    }

    public func threadFormFocused() {
        focusThreadForm = false
    }

    /// Enter in the form: creates the thread, then shows it beside its channel with its
    /// composer focused, unless the user went elsewhere, closed the form or opened it for another
    /// message meanwhile, and sends the first message there. Nothing is created while a field
    /// says what's missing or a dialog why it failed.
    public func submitThreadForm() async {
        guard let form = threadForm, !creating.contains(form.parentId) else {
            return
        }
        let parent = form.parentId
        creating.insert(parent)
        let created = await form.create()
        creating.remove(parent)
        guard let created else {
            takeOverForms(onItsOwn: true)
            return
        }
        // The later action wins: a form opened for another message stays, without what went out.
        let retargeted = form.source?.id != created.source || form.location != created.location
        let shown = shownForms.contains(parent) && !retargeted
        if retargeted {
            form.consume(created)
        } else {
            form.clearDrafts()
            formModels[parent] = nil
            shownForms.remove(parent)
        }
        let thread = created.thread
        if shown, messages?.channelId == parent, let guild = store.channel(id: parent)?.guildId {
            splits[parent] = .init(thread: thread, guild: guild)
            if sawReady {
                checkedSplits.insert(thread)
            }
            rememberSplits()
        }
        syncForm()
        syncSplit()
        if shown {
            focusSplit = split?.channelId == thread
        }
        updateReading()
        await sendFirstMessage(created.firstMessage, in: thread)
    }

    // A failed send stays in the thread, with Retry; one the core refused keeps its text.
    private func sendFirstMessage(_ content: String, in thread: ChannelId) async {
        openedChannels.insert(thread)
        let pending: MessageId
        do {
            pending = try account.queueMessage(channelId: thread, content: content)
        } catch {
            if let shown = split, shown.channelId == thread {
                shown.composer.draft = content
            } else {
                drafts[thread] = content
            }
            return
        }
        _ = try? await account.deliverMessage(channelId: thread, pendingId: pending)
    }

    private func syncForm() {
        let shown = messages.flatMap { list in
            shownForms.contains(list.channelId) && store.ageGate(channelId: list.channelId) == .open
                ? formModels[list.channelId] : nil
        }
        if threadForm !== shown {
            threadForm = shown
        }
        if shown == nil {
            focusThreadForm = false
        }
    }

    // Each form follows its message's edits and lets go of it once deleted; a form whose
    // channel no longer allows its thread closes, keeping what's typed.
    private func followForms(_ batch: EventBatch) {
        // The core names a line's mentions on each read.
        let renamed =
            batch.everythingChanged || batch.currentUserChanged || !batch.usersChanged.isEmpty
            || !batch.guildsChanged.isEmpty || !batch.membersChanged.isEmpty
            || !batch.channelsChanged.isEmpty
        for (channel, form) in formModels {
            guard let source = form.source?.id else {
                continue
            }
            let targetChanged =
                form.sourceReply.map { batch.replyTargetsChanged[$0.channelId]?.contains($0.messageId) == true }
                ?? false
            var followed = false
            if batch.deletedMessages[channel]?.contains(source) == true {
                form.dropSource()
            } else if batch.updatedMessages[channel]?.contains(source) == true
                || batch.clearedWindows.contains(channel) || targetChanged,
                let edited = store.messages(channelId: channel, ids: [source]).first
            {
                form.follow(edited)
                followed = true
            }
            if form.sourceReply != nil, !followed, renamed || targetChanged {
                form.readSourceReply()
            }
        }
        let permissions =
            batch.everythingChanged || !batch.guildsChanged.isEmpty
            || !batch.membersChanged.isEmpty || !batch.channelsChanged.isEmpty
        if permissions {
            for channel in shownForms where formModels[channel]?.allowed != true {
                shownForms.remove(channel)
            }
        }
    }

    private func updateCreateHere() {
        let allowed = threadsButtonParent.map { parent in
            let creation = store.threadCreation(parentId: parent)
            return creation.public || creation.private
        } ?? false
        if allowed != canCreateThreadHere {
            canCreateThreadHere = allowed
        }
    }

    // Someone's thread from a form's message: the form turns into that thread, its message the
    // thread's draft, as in the official client.
    private func takeOverForms(onItsOwn: Bool) {
        var changed = false
        for (channel, form) in formModels where !creating.contains(channel) {
            guard let source = form.source?.id,
                let thread = store.channel(id: ChannelId(rawValue: source.rawValue)),
                thread.isThread, thread.parentId == channel, let guild = thread.guildId
            else {
                continue
            }
            let typed = drafts.forms[channel]?.message ?? ""
            if !typed.isEmpty {
                drafts[thread.id] = typed
            }
            drafts.forms[channel] = nil
            formModels[channel] = nil
            shownForms.remove(channel)
            splits[channel] = .init(thread: thread.id, guild: guild)
            if sawReady {
                checkedSplits.insert(thread.id)
            }
            changed = true
        }
        if changed {
            rememberSplits()
            syncForm()
            syncSplit(onItsOwn: onItsOwn)
        }
    }

    /// The channel whose threads the header's Threads button browses: the open text or
    /// announcement channel, or the parent of a thread open full width; `nil` elsewhere (forums,
    /// voice, DMs), where it doesn't show.
    public var threadsButtonParent: ChannelId? {
        guard let open = messages?.channelId, ageGate(of: open) == .open, let channels,
            let shown = channels.channel(open)
        else {
            return nil
        }
        let browsed = shown.isThread ? shown.parentId.flatMap(channels.channel) : shown
        guard let browsed, browsed.kind == .guildText || browsed.kind == .guildNews else {
            return nil
        }
        return browsed.id
    }

    /// Opens `parent`'s Threads browser, in place of one already open.
    /// A clicked emoji's or sticker's popout, for a message in `channel` ("this server" is the
    /// channel's).
    public func expressionPopout(_ target: ExpressionTarget, in channel: ChannelId) -> ExpressionPopoutModel {
        ExpressionPopoutModel(
            target: target, channelGuild: store.channel(id: channel)?.guildId, store: store,
            lookups: account)
    }

    public func openThreadBrowser(of parent: ChannelId, as presentation: ThreadBrowserModel.Presentation) {
        // Its rows show the channel's messages.
        guard store.ageGate(channelId: parent) == .open else {
            return
        }
        engage()
        pins = nil
        inbox = nil
        threadBrowser = ThreadBrowserModel(
            parentId: parent, presentation: presentation, userId: userId, store: store,
            account: account)
    }

    public func closeThreadBrowser() {
        threadBrowser = nil
    }

    /// The channel whose pins the header's button shows: the open message list's, not the system
    /// DM's; `nil` where the button doesn't show.
    public var pinsChannel: ChannelId? {
        guard let open = messages?.channelId else {
            return nil
        }
        let conversation = directMessages.conversations.first { $0.id == open }
        if conversation?.channel.kind == .dm, conversation?.recipients.first?.system == true {
            return nil
        }
        return open
    }

    /// The pins button can't be used: its channel waits behind the age gate, or the user can't
    /// see it any more (a private thread they were removed from).
    public var pinsDisabled: Bool {
        pinsChannel.map { pinsShut($0) } ?? false
    }

    private func pinsShut(_ channel: ChannelId) -> Bool {
        ageGate(of: channel) != .open || store.channel(id: channel).map { !canView($0) } == true
    }

    /// The header's pins button and ⌘P: opens the popout of `pinsChannel` (closing the Threads
    /// browser) or closes the open one; nothing while `showsModal`.
    public func togglePins() {
        guard !showsModal else {
            return
        }
        if pins != nil {
            closePins()
            return
        }
        guard let channel = pinsChannel, !pinsDisabled else {
            return
        }
        engage()
        threadBrowser = nil
        inbox = nil
        pins = PinsModel(
            channelId: channel, store: store, account: account,
            jump: { [weak self] message, shift in
                if !shift {
                    self?.closePins()
                }
                self?.jump(to: message, in: channel)
            },
            ask: { [weak self] in self?.askPin($0) },
            confirm: { [weak self] in self?.messageConfirmation = $0 },
            failed: { [weak self] in self?.messageActionFailure = $0 })
    }

    /// "pinned messages" in a pin's line: toggles the popout of the line's channel, which opens
    /// first where it isn't the open one, as in the official client.
    public func togglePins(of channel: ChannelId) {
        if messages?.channelId != channel {
            go(to: channel)
        }
        guard messages?.channelId == channel else {
            return
        }
        togglePins()
    }

    public func closePins() {
        pins = nil
    }

    /// The title bar's Inbox button and ⌘I: opens the inbox (closing the pins popout and the
    /// Threads popout) or closes it; nothing while `showsModal`, as in the official client.
    public func toggleInbox() {
        guard !showsModal else {
            return
        }
        if inbox != nil {
            closeInbox()
            return
        }
        engage()
        closePins()
        threadBrowser = nil
        inbox = InboxModel(
            userId: userId, guildId: placeGuild, store: store, account: account, memory: memory,
            jump: { [weak self] message, channelId, shift in
                guard let self else {
                    return
                }
                if !shift {
                    closeInbox()
                }
                // Akari doesn't open a voice or stage chat yet: its server, as for a notification.
                if let found = store.channel(id: channelId), !found.opensPage, let guild = found.guildId {
                    open(.guild(guild))
                } else {
                    jump(to: message, in: channelId)
                }
            })
    }

    public func closeInbox() {
        inbox = nil
    }

    private var placeGuild: GuildId? {
        if case .guild(let guild) = place { guild } else { nil }
    }

    private func rereadPinsDot() {
        let unread = pinsChannel.map { store.pinsUnread(channelId: $0) } ?? false
        if unread != pinsUnread {
            pinsUnread = unread
        }
    }

    /// A row of the Threads browser or the channel list's "More Active Threads": closes the
    /// browser; a click opens the thread full width and closes its channel's split, as a row
    /// does, and Shift+click opens it beside its channel, going there first.
    public func open(browsed thread: ChannelId, beside: Bool) async {
        let parent = threadBrowser?.parentId ?? store.channel(id: thread)?.parentId
        threadBrowser = nil
        guard let parent else {
            return
        }
        guard beside else {
            open(channel: thread)
            return
        }
        if messages?.channelId != parent {
            go(to: parent)
        }
        await openBeside(thread: thread, from: parent)
    }

    /// The active threads of a channel the list doesn't show (not joined, or joined but past
    /// their window), the newest message first, at most three: the channel list's "More Active
    /// Threads" popout.
    public func moreActiveThreads(of channel: ChannelId) -> [ThreadPeek] {
        let browser = store.threadBrowser(parentId: channel)
        let listed = Set(channels?.channels.map(\.id) ?? []).union(messages.map { [$0.channelId] } ?? [])
        let threads = store.channels(ids: (browser.joined + browser.others).filter { !listed.contains($0) })
        return threads
            .sorted { Self.newest($0) > Self.newest($1) }
            .prefix(3)
            .map { thread in
                let owner = thread.thread?.ownerId
                return ThreadPeek(
                    id: thread.id, name: thread.name ?? "", ownerId: owner,
                    owner: owner.flatMap { $0 == userId ? currentUser : store.user(id: $0) },
                    time: thread.thread.map { ThreadBrowserModel.lastActivity(thread, $0) }
                        ?? ThreadBox.time(of: thread.id.rawValue))
            }
    }

    /// The channel whose "More Active Threads" shows, `nil` once it closes.
    public func peek(at channel: ChannelId?) {
        peeked = channel
        peekedThreads = channel.map(moreActiveThreads(of:)) ?? []
    }

    private static func newest(_ thread: Channel) -> UInt64 {
        thread.thread?.lastMessageId?.rawValue ?? thread.id.rawValue
    }

    /// What a thread of the open server, or the split thread, offers in its menus; `nil` for
    /// anything else.
    public func membershipItem(for thread: ChannelId) -> MembershipItem? {
        let shown =
            channels?.channel(thread) ?? splitChannel.flatMap { $0.id == thread ? $0 : nil }
            ?? threadBrowser?.channel(thread)
        guard let info = shown?.thread else {
            return nil
        }
        return MembershipItem(joins: !info.joined, enabled: !info.archived)
    }

    /// Joins the thread; the store lists it once Discord says yes.
    public func join(thread: ChannelId, from location: ThreadLocation) async {
        await changeMembership(of: thread, joins: true, from: location)
    }

    /// Leaves the thread. An open thread stays open, its row on top until the user goes elsewhere.
    public func leave(thread: ChannelId, from location: ThreadLocation) async {
        await changeMembership(of: thread, joins: false, from: location)
    }

    /// "Follow" and "Following" under a forum post's first message.
    public func setFollowing(_ follows: Bool, post: ChannelId) async {
        await changeMembership(of: post, joins: follows, from: Self.postBarLocation)
    }

    public func dismissMembershipError() {
        membershipError = nil
    }

    /// What the messages of `list` offer in their hover bars and menus; `copy` is the host's
    /// pasteboard.
    public func messageActions(
        for list: MessageListModel, copy: @escaping (String) -> Void
    ) -> MessageActionsModel {
        MessageActionsModel(
            store: store, account: account, copy: copy,
            retry: { [composer = list.composer] id in Task { await composer.retry(id) } },
            discard: { [composer = list.composer] in composer.discard($0) },
            createThread: { [weak self] channel, message in
                self?.openThreadForm(in: channel, from: message, location: .message)
            },
            viewThread: { [weak self] thread, parent in
                Task { await self?.openBeside(thread: thread, from: parent) }
            },
            marking: { [weak list] channel, message in
                list?.channelId == channel ? list?.markUnread(from: message) : nil
            },
            reply: { [weak list] row, shift in list?.composer.startReply(to: row, shift: shift) },
            reactions: list.reactions,
            viewReactions: { [weak self] row in self?.viewReactions(of: row) },
            confirm: { [weak self] in self?.messageConfirmation = $0 },
            edit: { [weak list] row in list?.editor.start(row) },
            askDelete: { [weak self] in self?.askDelete($0) },
            beginDelete: { [weak self] in self?.beginDelete($0) },
            askPin: { [weak self] in self?.askPin($0) },
            failed: { [weak self] in self?.messageActionFailure = $0 })
    }

    private func beginDelete(_ message: MessageId) -> (() -> Void)? {
        guard let finish = drafts.beginDelete(message) else {
            return nil
        }
        if deleteQuestion?.row.message.id == message {
            deleteQuestion = nil
        }
        return finish
    }

    /// The answer to `pinQuestion`: its yes pins or unpins the message.
    public func answerPinQuestion(_ confirmed: Bool) {
        let asked = pinQuestion
        pinQuestion = nil
        if confirmed {
            asked?.run()
        }
    }

    private func askPin(_ question: MessageActionsModel.PinQuestion) {
        engage()
        pinQuestion = question
    }

    /// The answer to `deleteQuestion`: "Delete" deletes the message.
    public func answerDeleteQuestion(_ delete: Bool) {
        let asked = deleteQuestion
        deleteQuestion = nil
        if delete {
            asked?.run()
        }
    }

    private func askDelete(_ question: MessageActionsModel.DeleteQuestion) {
        guard drafts.deleting[question.row.message.id] == nil else {
            return
        }
        engage()
        deleteQuestion = question
    }

    public func dismissMessageActionFailure() {
        messageActionFailure = nil
    }

    /// The answer to `messageConfirmation`: "Yes" does what it asked about.
    public func answerMessageConfirmation(_ confirmed: Bool) {
        let asked = messageConfirmation
        messageConfirmation = nil
        if confirmed {
            asked?.run()
        }
    }

    /// "View Reactions", and a forum post's "+N": the reactions window of the row's message,
    /// on `emoji` when the message has it, else on the one with the most reactions.
    public func viewReactions(of row: MessageListModel.Row, emoji: ReactionPill.ID? = nil) {
        viewReactions(channelId: row.message.channelId, messageId: row.message.id, emoji: emoji)
    }

    public func viewReactions(
        channelId: ChannelId, messageId: MessageId, emoji: ReactionPill.ID? = nil
    ) {
        guard !ended, store.ageGate(channelId: channelId) == .open,
            store.channel(id: channelId)?.parentId.map({ store.ageGate(channelId: $0) == .open })
                != false
        else {
            return
        }
        let window = ReactorsModel(
            channelId: channelId, messageId: messageId, emoji: emoji, userId: userId, store: store,
            account: account)
        guard !window.isEmpty else {
            return
        }
        window.refused = { [weak self] in self?.refusedReactions += 1 }
        engage()
        reactors = window
    }

    public func closeReactors() {
        reactors = nil
    }

    private func follow(_ reactions: ReactionsModel) {
        reactions.failed = { [weak self] in self?.messageActionFailure = $0 }
        reactions.refused = { [weak self] in self?.refusedReactions += 1 }
    }

    private func changeMembership(
        of thread: ChannelId, joins: Bool, from location: ThreadLocation
    ) async {
        guard let item = membershipItem(for: thread), item.enabled, item.joins == joins else {
            return
        }
        do {
            if joins {
                try await account.joinThread(threadId: thread, location: location)
            } else {
                try await account.leaveThread(threadId: thread, location: location)
            }
        } catch {
            let parent = store.channel(id: thread)?.parentId.flatMap { store.channel(id: $0) }
            membershipError = Self.membershipError(
                error as? RequestError, post: parent?.opensForum == true)
        }
    }

    static let postBarLocation = ThreadLocation.forumToolbar

    // TOO_MANY_THREAD_MEMBERS.
    private static let threadFull: UInt32 = 30033

    private static func membershipError(_ error: RequestError?, post: Bool) -> MembershipError {
        if case .Discord(_, threadFull, _)? = error {
            let kind = post ? "post" : "thread"
            return MembershipError(
                title: "Cannot join \(kind)",
                message: "This \(kind) has reached the maximum possible number of members.")
        }
        return MembershipError(title: "Error", message: "An error occurred, please try again.")
    }

    /// The thread header's link: opens the open thread's channel.
    public func openParent() {
        guard let open = messages?.channelId,
            let thread = channels?.channel(open), thread.isThread, let parent = thread.parentId
        else {
            return
        }
        go(to: parent)
    }

    // Without engaging: only the user's choices and the launch do.
    private func enter(_ place: Place) {
        navigations += 1
        defer { navigated() }
        defer { updateReading() }
        guard place != self.place else {
            // The session starts at home, so choosing home before READY cancels a server restore.
            if pendingNotification != nil {
                pendingNotification = nil
                closePage()
                rememberSpot()
            } else if case .guild = spotToRestore?.place {
                spotToRestore = nil
                closePage()
                rememberSpot()
            }
            return
        }
        // Where the user went before the first READY wins over where they were last time.
        pendingNotification = nil
        spotToRestore = nil
        self.place = place
        defer { rememberSpot() }
        guard case .guild(let guildId) = place else {
            channels = nil
            if let last = lastHomeChannel,
                directMessages.conversations.contains(where: { $0.id == last })
            {
                show(channel: last)
            } else {
                closePage()
            }
            return
        }
        let list = ChannelListModel(guildId: guildId, store: store)
        channels = list
        openListedChannel(in: list, guildId: guildId)
    }

    /// Whether "Mark As Read" has something to mark: the server's badge shows unread or
    /// mentions.
    public func canMarkRead(guild: GuildId) -> Bool {
        Self.showsUnread(servers.badge(of: guild))
    }

    public func canMarkRead(folder: ServerListModel.FolderItem) -> Bool {
        Self.showsUnread(servers.badge(of: folder))
    }

    /// A channel of the open server, or a conversation.
    public func canMarkRead(channel: ChannelId) -> Bool {
        (channels?.badges[channel] ?? directMessages.badges[channel]).map(Self.showsUnread)
            ?? false
    }

    /// Also ends the new messages line of the open channel when it is in the server.
    public func markRead(guild: GuildId) {
        account.markGuildsRead(guildIds: [guild])
        markedRead(guilds: [guild])
    }

    /// One bulk ack for all of the folder's servers.
    public func markRead(folder: ServerListModel.FolderItem) {
        let guilds = folder.guilds.map(\.id)
        account.markGuildsRead(guildIds: guilds)
        markedRead(guilds: guilds)
    }

    /// Also ends the new messages line when it is the open channel or the split thread.
    public func markRead(channel: ChannelId) {
        account.markRead(channelId: channel)
        for list in [messages, split] where list?.channelId == channel {
            list?.endNewMessagesLine()
        }
    }

    private func markedRead(guilds: [GuildId]) {
        if case .guild(let open) = place, guilds.contains(open) {
            messages?.endNewMessagesLine()
            split?.endNewMessagesLine()
        }
    }

    /// Shift+Escape: marks the open server read; does nothing at home.
    public func markServerRead() {
        if case .guild(let guildId) = place {
            markRead(guild: guildId)
        }
    }

    /// What reading needs from the host: the app active, and its window key and visible (not
    /// minimized or covered). Losing one ends the user's engagement until the next click or
    /// key press.
    public func setAppActive(_ active: Bool) {
        let lost = appActive && !active
        appActive = active
        updateFocused()
        readingInputChanged(lost: lost)
    }

    public func setWindowKey(_ key: Bool) {
        let lost = windowKey && !key
        windowKey = key
        updateFocused()
        readingInputChanged(lost: lost)
    }

    private func updateFocused() {
        let next = appActive && windowKey
        if next != focused {
            focused = next
        }
        tellFocus()
    }

    // The core hears the window's focus from the start on: what notifies, and what Discord hears.
    private func tellFocus() {
        guard subscription != nil, !accountClosed, toldFocus != focused else {
            return
        }
        toldFocus = focused
        account.setWindowFocused(focused: focused)
    }

    public func setWindowVisible(_ visible: Bool) {
        let lost = windowVisible && !visible
        windowVisible = visible
        if lost {
            images.dropMedia()
        }
        readingInputChanged(lost: lost)
    }

    /// A click or key press in the window; scroll-wheel events aren't one. While suspended, a
    /// click doesn't count: the next one after `resume()` does.
    public func userInteracted() {
        guard !suspended else {
            return
        }
        engage()
        updateReading()
    }

    /// Disconnects but keeps the session, e.g. before the Mac sleeps. Reading resumes after the
    /// next click or key press.
    public func suspend() {
        suspended = true
        engaged = false
        updateReading()
        account.disconnect()
    }

    public func resume() {
        suspended = false
        do {
            try account.connect()
        } catch {
            closed(error as? GatewayError)
        }
    }

    // A pick's save waits 10 s; it goes beside the cache so a slow answer can't hold the cache back.
    func flushCache() async {
        async let settings: Void = account.flushSettings()
        await account.flushCache()
        await settings
    }

    // A new account starts with an empty outbox, so its text moves into the drafts.
    func keepUnsentAsDrafts() {
        for channel in openedChannels.sorted() {
            guard let pending = store.window(channelId: channel)?.pendingIds, !pending.isEmpty
            else {
                continue
            }
            let lines = store.messages(channelId: channel, ids: pending).map(\.content)
            drafts.append(lines, to: channel)
        }
        drafts.refusedReplies.removeAll()
        drafts.clearSessionEditState()
    }

    /// Ends the session. Releasing the model without calling it ends the event loop too.
    public func close() {
        ended = true
        reactors = nil
        pins?.retire()
        closeInbox()
        updateReading()
        tellOpenChannels()
        account.close()
        accountClosed = true
        subscription?.close()
        loop.cancel()
        if case .closed = connection {
            return
        }
        connection = .closed(error: nil)
    }

    func apply(_ batch: EventBatch) {
        if batch.ready || batch.leftOnline, !toldReading.isEmpty {
            resendReading = true
        }
        // A list that hasn't applied the batch yet, e.g. READY's stale mark, isn't being read.
        readingOnce { update(with: batch) }
    }

    private func update(with batch: EventBatch) {
        navigations += 1
        defer { navigated() }
        // Before anything here sets the channel as being read, which the core acks at once.
        if batch.ready {
            sawReady = true
            checkedSplits.removeAll()
            messages?.newSession()
            split?.newSession()
        }
        if let state = batch.connection {
            if case .closed(let error) = state {
                closed(error)
            } else {
                let cameOnline = state == .online && connection != .online
                connection = state
                if state == .online {
                    wasOnline = true
                }
                if cameOnline {
                    images.retryFailed()
                    notifications.askPermissionOnce()
                }
            }
        }
        if batch.everythingChanged || batch.currentUserChanged {
            currentUser = store.currentUser()
        }
        if batch.everythingChanged || batch.displaySettingsChanged {
            readMotion()
        }
        if batch.everythingChanged || batch.ageGatesChanged || batch.currentUserChanged
            || !batch.guildsChanged.isEmpty || !batch.channelsChanged.isEmpty
        {
            ageGates += 1
            if let browser = threadBrowser, store.ageGate(channelId: browser.parentId) != .open {
                threadBrowser = nil
            }
            shownForms = shownForms.filter { store.ageGate(channelId: $0) == .open }
        }
        // A list the session replaces on its own isn't one the user chose to read.
        if case .guild(let id) = place,
            ((batch.ready || batch.guildListChanged) && store.guild(id: id) == nil)
                || batch.droppedGuilds.contains(id)
        {
            engaged = false
            enter(.home)
        }
        let open = openChannelId
        // An open thread stays open when it stops being listed, as in the official client.
        let wasListed = open.flatMap(listed).map { !$0.isThread } ?? false
        // A thread needs its parent's VIEW_CHANNEL; losing it sends no THREAD_DELETE.
        let parent = open.flatMap { channels?.channel($0) }.flatMap {
            $0.isThread ? $0.parentId : nil
        }
        let parentWasListed = parent.flatMap(listed) != nil
        servers.apply(batch)
        directMessages.apply(batch)
        notifications.apply(batch)
        appBadge.apply(batch)
        channels?.apply(batch)
        if batch.ready {
            forgetSplitsOfLeftServers(removed: batch.removedChannels)
        } else {
            keepSplits { channel, split in
                !batch.removedChannels.contains(channel)
                    && !batch.removedChannels.contains(split.thread)
                    && !batch.removedGuilds.contains(split.guild)
            }
        }
        // A split shown after READY came from a batch or Discord's answer, not the user.
        let onItsOwn = sawReady && !batch.ready
        formModels = formModels.filter { !batch.removedChannels.contains($0.key) }
        shownForms.subtract(batch.removedChannels)
        for channel in batch.removedChannels {
            drafts.replies.removeValue(forKey: channel)
        }
        drafts.forgetChannels(batch.removedChannels)
        drafts.forgetGuilds(batch.removedGuilds)
        if batch.ready || batch.guildListChanged {
            drafts.pruneAfterReady(store: store)
        }
        followForms(batch)
        if !batch.channelsChanged.isEmpty || batch.everythingChanged {
            takeOverForms(onItsOwn: onItsOwn)
        }
        // Before a channel the user can no longer see gives way, so its split goes with it.
        syncSplit(onItsOwn: onItsOwn)
        // DMs and threads the list doesn't show leave when removed, a thread also with its parent.
        let lostThread = open.flatMap { store.channel(id: $0) }.flatMap {
            $0.isThread && !canView($0) ? $0 : nil
        }
        if let open,
            batch.removedChannels.contains(open) || (wasListed && listed(open) == nil)
                || (parentWasListed && parent.flatMap(listed) == nil) || lostThread != nil
        {
            engaged = false
            if case .guild(let guildId) = place, let list = channels {
                // Discord's SelectedChannelStore: a thread the user can't view gives way to its parent.
                if let parent = lostThread?.parentId,
                    list.channels.contains(where: { $0.id == parent && $0.opensPage })
                {
                    show(channel: parent)
                } else {
                    openListedChannel(in: list, guildId: guildId)
                }
            } else {
                closePage()
                rememberSpot()
            }
        }
        if batch.restored {
            restoreFromCache()
        }
        if batch.ready {
            LaunchLog.mark("READY in the app")
        }
        if batch.ready {
            if let pending = pendingNotification {
                pendingNotification = nil
                openNotified(pending)
            } else if let spot = spotToRestore {
                spotToRestore = nil
                restore(spot)
            }
        }
        syncSplit(onItsOwn: onItsOwn)
        if let thread = split?.channelId,
            batch.everythingChanged || batch.channelsChanged.values.contains(where: { $0.contains(thread) })
        {
            let read = store.channel(id: thread)
            if let read, read != splitChannel {
                splitChannel = read
            }
        }
        syncForm()
        updateCreateHere()
        messages?.apply(batch)
        split?.apply(batch)
        tellOpenForum()
        forum?.apply(batch)
        for form in formModels.values {
            form.apply(batch)
        }
        threadBrowser?.apply(batch)
        if let shown = pins, pinsChannel != shown.channelId || pinsShut(shown.channelId) {
            closePins()
        }
        pins?.apply(batch)
        inbox?.apply(batch)
        if let open = pinsChannel,
            batch.everythingChanged || batch.pinsUnreadChanged.contains(open)
                || !batch.guildSettingsChanged.isEmpty
                || batch.channelsChanged.values.contains(where: { $0.contains(open) })
        {
            rereadPinsDot()
        }
        if let window = reactors {
            window.apply(batch)
            if window.isEmpty {
                reactors = nil
            }
        }
        drafts.forget(batch.deletedMessages)
        // Losing View Channel or the permission to delete takes the question with it.
        if let question = deleteQuestion,
            !stands(question.row, guild: question.guildId, in: batch, allowed: \.delete)
        {
            deleteQuestion = nil
        }
        // Pinned or unpinned elsewhere, or a lost View Channel or Pin Messages: its yes would fail.
        if let asked = pinQuestion,
            !stands(asked.row, guild: asked.guildId, in: batch, allowed: { asked.pins ? $0.pin : $0.unpin })
        {
            pinQuestion = nil
        }
        if let peeked {
            let threads = moreActiveThreads(of: peeked)
            if threads != peekedThreads {
                peekedThreads = threads
            }
        }
    }

    private func deleted(_ row: MessageListModel.Row, in batch: EventBatch) -> Bool {
        let own = row.message
        // A deleted channel takes its messages along without a delete of each.
        return batch.deletedMessages[own.channelId]?.contains(own.id) == true
            || batch.removedChannels.contains(own.channelId)
    }

    private func stands(
        _ row: MessageListModel.Row, guild: GuildId?, in batch: EventBatch,
        allowed: (MessageActions) -> Bool
    ) -> Bool {
        let own = row.message
        if deleted(row, in: batch) || guild.map(batch.removedGuilds.contains) == true {
            return false
        }
        return allowed(store.messageActions(channelId: own.channelId, messageId: own.id))
            && ageGate(of: own.channelId) == .open
            && store.channel(id: own.channelId).map({ !canView($0) }) != true
    }

    private func keepSplits(where keep: (ChannelId, AccountMemory.Split) -> Bool) {
        let kept = splits.filter { keep($0.key, $0.value) }
        if kept.count != splits.count {
            splits = kept
            rememberSplits()
        }
    }

    // READY leaves out a server the user left, or a channel, and lists a server that's down as
    // unavailable. A split thread it didn't list is checked instead: READY omits archived ones.
    private func forgetSplitsOfLeftServers(removed: Set<ChannelId>) {
        let down = Set(store.unavailableGuildIds())
        keepSplits { channel, split in
            (store.guild(id: split.guild) != nil && !removed.contains(channel))
                || down.contains(split.guild)
        }
    }

    private func syncSplit(onItsOwn: Bool = false) {
        guard let open = openChannelId, let thread = splits[open]?.thread else {
            showSplit(nil)
            return
        }
        guard let found = store.channel(id: thread), found.isThread, found.parentId == open else {
            showSplit(nil)
            // Before READY the cache or the gateway may still bring it; without its channel
            // Discord's answer couldn't be placed.
            if sawReady, store.channel(id: open) != nil {
                checkSplit(thread, of: open)
            }
            return
        }
        guard canView(found) else {
            splits[open] = nil
            rememberSplits()
            showSplit(nil)
            return
        }
        // READY lists the active joined threads; the cache keeps the others, deleted ones too.
        if sawReady, found.thread?.joined != true || found.thread?.archived == true {
            checkSplit(thread, of: open)
        }
        guard split?.channelId != thread else {
            return
        }
        openedChannels.insert(thread)
        showSplit(list(of: thread), channel: found)
        if onItsOwn {
            waitingLists.insert(thread)
        }
    }

    private func canView(_ thread: Channel) -> Bool {
        store.canView(thread)
    }

    private func showSplit(_ list: MessageListModel?, channel: Channel? = nil) {
        if split !== list {
            split = list
            focusSplit = false
        }
        if splitChannel != channel {
            splitChannel = channel
        }
    }

    // Once per session. A failed request isn't Discord's answer: the split waits for the next
    // launch; an answer for a server the store lacks is asked again.
    private func checkSplit(_ thread: ChannelId, of parent: ChannelId) {
        guard checkedSplits.insert(thread).inserted else {
            return
        }
        splitFetch = Task { [weak self] in
            guard let self, let found = await ask(about: thread, in: parent, check: true), !ended
            else {
                return
            }
            if found {
                if openChannelId == parent {
                    syncSplit(onItsOwn: true)
                    updateReading()
                }
            } else if store.threadUnavailable(threadId: thread) {
                keepSplits { channel, split in channel != parent || split.thread != thread }
                syncSplit()
            } else {
                checkedSplits.remove(thread)
            }
        }
    }

    // `nil` when the request failed.
    private func ask(about thread: ChannelId, in parent: ChannelId, check: Bool) async -> Bool? {
        if let running = threadRequests[thread] {
            return await running.value
        }
        let request = Task { [account] in
            if check {
                try? await account.checkThread(parentId: parent, threadId: thread)
            } else {
                try? await account.fetchThread(parentId: parent, threadId: thread)
            }
        }
        threadRequests[thread] = request
        let found = await request.value
        if threadRequests[thread] == request {
            threadRequests[thread] = nil
        }
        return found
    }

    private func rememberSplits() {
        memory.remember(splits: splits, of: userId)
    }

    // Once per session: the cache's state shows the last place before READY.
    private func restoreFromCache() {
        LaunchLog.mark("cache restored")
        if let pending = pendingNotification {
            if store.channel(id: pending.channel) != nil {
                openNotified(pending)
            }
            return
        }
        // A place the cache doesn't have, e.g. a guild unavailable at the last write, is READY's.
        guard let spot = spotToRestore, isCached(spot) else {
            return
        }
        spotToRestore = nil
        restore(spot)
    }

    private func isCached(_ spot: AccountMemory.Spot) -> Bool {
        switch spot.place {
        case .guild(let guildId):
            return servers.guilds.contains { $0.id == guildId }
        case .home:
            return spot.channel.map { channel in
                directMessages.conversations.contains { $0.id == channel }
            } ?? true
        }
    }

    private func listed(_ channel: ChannelId) -> Channel? {
        channels?.channels.first { $0.id == channel }
    }

    private func restore(_ spot: AccountMemory.Spot) {
        navigations += 1
        defer { navigated() }
        switch spot.place {
        case .guild(let guildId):
            guard servers.guilds.contains(where: { $0.id == guildId }) else {
                closePage()
                rememberSpot()
                return
            }
            if let channel = spot.channel {
                lastChannels[guildId] = channel
            }
            enter(.guild(guildId))
        case .home:
            enter(.home)
            if let channel = spot.channel,
                directMessages.conversations.contains(where: { $0.id == channel })
            {
                show(channel: channel)
            } else {
                closePage()
                rememberSpot()
            }
        }
    }

    private func rememberSpot() {
        memory.remember(.init(place: place, channel: openChannelId), of: userId)
    }

    private func openListedChannel(in list: ChannelListModel, guildId: GuildId) {
        let last = lastChannels[guildId].flatMap { last in
            list.channels.first { $0.id == last && $0.opensPage }
        }
        let first = list.channels.first { $0.opensMessageList && !$0.isThread }
        if let channel = last ?? first {
            show(channel: channel.id)
        } else {
            closePage()
        }
    }

    private func tellOpenForum() {
        let shown = forum.map(\.forumId).flatMap { store.ageGate(channelId: $0) == .open ? $0 : nil }
        guard shown != toldForum else {
            return
        }
        toldForum = shown
        account.openForum(forumId: shown)
        if let shown {
            account.viewChannel(channelId: shown)
        }
    }

    private func closePage() {
        navigations += 1
        defer { navigated() }
        forum = nil
        messages = nil
    }

    private func show(channel id: ChannelId) {
        navigations += 1
        defer { navigated() }
        pendingNotification = nil
        spotToRestore = nil
        goingTo = nil
        switch place {
        case .guild(let guildId): lastChannels[guildId] = id
        case .home: lastHomeChannel = id
        }
        defer {
            rememberSpot()
            updateReading()
        }
        // A channel opened before the store knew it as a forum, at launch, turns into its page.
        let opensForum = store.channel(id: id)?.opensForum == true
        guard (opensForum ? forum?.forumId : messages?.channelId) != id else {
            return
        }
        if opensForum {
            forum = forumPage(of: id)
            messages = nil
            return
        }
        openedChannels.insert(id)
        forum = nil
        messages = list(of: id)
    }

    private func forumPage(of id: ChannelId) -> ForumModel {
        let form =
            postForms[id]
            ?? PostFormModel(forumId: id, account: account, store: store, drafts: drafts)
        postForms[id] = form
        form.reread()
        let page = ForumModel(
            forumId: id, settings: forumSettings[id], store: store, account: account, form: form
        ) {
            [weak self] settings in
            self?.forumSettings[id] = settings
        }
        follow(page.reactions)
        return page
    }

    private func list(of channel: ChannelId) -> MessageListModel {
        let list = MessageListModel(
            channelId: channel, userId: userId, account: account, store: store, drafts: drafts)
        list.jumpElsewhere = { [weak self] channel, message in
            self?.jump(to: message, in: channel)
        }
        list.editor.askDelete = { [weak self, account, store] row in
            // As the menu: no question for a message that may no longer be deleted.
            guard store.messageActions(channelId: row.message.channelId, messageId: row.message.id).delete
            else {
                return
            }
            self?.askDelete(
                MessageActionsModel.deleteQuestion(
                    row, showsTip: false, account: account,
                    beginDelete: { [weak self] in self?.beginDelete($0) }
                ) {
                    [weak self] in self?.messageActionFailure = $0
                })
        }
        follow(list.reactions)
        list.bottomChanged = { [weak self, weak list] scrolledAway in
            guard let self, let list, list === self.messages || list === self.split else {
                return
            }
            if scrolledAway {
                waitingLists.insert(list.channelId)
            }
            updateReading(later: true)
        }
        return list
    }

    private func engage() {
        engaged = true
        waitingLists.removeAll()
    }

    private func readingOnce(_ body: () -> Void) {
        let held = holdingReading
        holdingReading = true
        body()
        holdingReading = held
        updateReading()
    }

    private func readingInputChanged(lost: Bool) {
        if lost {
            engaged = false
        }
        updateReading()
    }

    private func updateReading(later: Bool = false) {
        guard !holdingReading else {
            return
        }
        // Not before READY: the core would ack inside READY's write, over Discord's position.
        let reads =
            connection == .online && !suspended && engaged && appActive && windowKey
            && windowVisible && !ended
        // A gated channel shows none of its messages: nothing is read.
        let lists = [messages, split].compactMap { $0 }.filter { list in
            reads && list.atPresentBottom && !waitingLists.contains(list.channelId)
                && store.ageGate(channelId: list.channelId) == .open
        }
        for list in lists {
            list.noteReading()
        }
        // The forum's page is read like a channel: the core acks it at "now".
        let forums = [forum?.forumId].compactMap { $0 }.filter {
            reads && store.ageGate(channelId: $0) == .open
        }
        let channels = Set(lists.map(\.channelId) + forums)
        if channels != reading {
            reading = channels
        }
        if !later {
            pendingReading?.cancel()
            pendingReading = nil
            tellReading()
        } else if pendingReading == nil {
            pendingReading = Task { [weak self] in
                guard let self, !Task.isCancelled else {
                    return
                }
                pendingReading = nil
                tellReading()
            }
        }
    }

    // The core ends a mark's hold on a channel a report leaves out: a navigation that changes
    // the lists in steps names them once, as they are when it is done.
    private func navigated() {
        navigations -= 1
        guard navigations == 0 else {
            return
        }
        tellOpenChannels()
        if readingUntold {
            readingUntold = false
            tellReading()
        }
    }

    // The lists the window shows, read or not: a channel the user marked unread stays unread
    // until it leaves them. From the lists' own setters, so every way a list goes tells the core.
    private func tellOpenChannels() {
        let open = ended ? [] : [openChannelId, split?.channelId].compactMap { $0 }
        guard navigations == 0, !accountClosed, open != toldOpen else {
            return
        }
        toldOpen = open
        account.setOpenChannels(channelIds: open)
    }

    private func tellReading() {
        // After the open lists: the core stops reading a channel that leaves them.
        guard navigations == 0 else {
            readingUntold = true
            return
        }
        let channels = [messages?.channelId, split?.channelId, forum?.forumId].compactMap { $0 }
            .filter(reading.contains)
        guard !accountClosed, channels != toldReading || resendReading else {
            return
        }
        resendReading = false
        toldReading = channels
        account.setReading(channelIds: channels)
    }

    private static func showsUnread(_ badge: Badge) -> Bool {
        badge.unread || badge.mentions > 0
    }

    private func closed(_ error: GatewayError?) {
        guard !ended else {
            return
        }
        ended = true
        reactors = nil
        pins?.retire()
        closeInbox()
        connection = .closed(error: error)
        updateReading()
        onClosed(error)
    }
}


// A Sendable holder, so the model's nonisolated deinit can cancel the loop.
final class EventLoop: Sendable {
    private let task = OSAllocatedUnfairLock<Task<Void, Never>?>(initialState: nil)

    var running: Task<Void, Never>? {
        task.withLock { $0 }
    }

    func start(_ task: Task<Void, Never>) {
        self.task.withLock { $0 = task }
    }

    func cancel() {
        running?.cancel()
    }
}
