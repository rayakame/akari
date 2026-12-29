import AkariKit
import SwiftUI

extension EnvironmentValues {
    @Entry var refusalSound: @MainActor () -> Void = { NSSound.beep() }
}

struct SessionView<MessageArea: View>: View {
    let session: SessionModel
    var warning: AppModel.Warning?
    var dismissWarning: () -> Void = {}
    var reconnect: () -> Void = {}
    var splitWidth = SplitWidth.shared
    @State var hover = ThreadsHover()
    @ViewBuilder let messageArea: (MessageListModel, ChannelName) -> MessageArea
    @State private var sidebarWidth = SidebarWidth.stored(in: .standard)
    @State private var pinHeights = PinHeightCache()
    @State private var inboxHeights = PinHeightCache()
    @Environment(\.refusalSound) private var refusalSound

    var body: some View {
        VStack(spacing: 0) {
            TitleBar(
                title: windowTitle,
                inbox: InboxButton(selected: session.inbox != nil, toggle: session.toggleInbox))
            ConnectionBar(notice: session.notice, reconnect: reconnect)
            // The login screen shows the logout warning; only this one belongs to a session.
            if warning == .tokenNotSaved, let warning {
                WarningLine(text: warning.text, dismiss: dismissWarning)
            }
            GeometryReader { geometry in
                let pageWidth = geometry.size.width - sidebarWidth
                HStack(spacing: 0) {
                    sidebar.frame(width: sidebarWidth)
                    page(width: pageWidth)
                }
                .overlay(alignment: .topLeading) { headerLine(pageWidth: pageWidth) }
            }
        }
        .overlayPreferenceValue(ThreadsButtonBounds.self) { anchor in
            GeometryReader { proxy in
                if let browser = session.threadBrowser,
                    let frame = ThreadBrowserPlacement.frame(
                        of: browser, button: anchor.map { proxy[$0] }, area: proxy.size)
                {
                    ChildWindowsHost(
                        content: AnyView(
                            ThreadBrowserPanel(browser: browser, session: session, size: frame.size)
                                .imageEnvironment(session)),
                        frame: frame, browser: true, dimmed: browser.presentation == .modal,
                        label: ThreadsButton.label, onClose: session.closeThreadBrowser,
                        refocus: session.refocusChannel
                    )
                    .frame(width: proxy.size.width, height: proxy.size.height)
                    .id(ObjectIdentifier(browser))
                }
            }
        }
        .overlayPreferenceValue(PinsButtonBounds.self) { anchor in
            GeometryReader { proxy in
                if let pins = session.pins, let anchor {
                    let frame = PinsLayout.frame(
                        of: pins, button: proxy[anchor], area: proxy.size, heights: pinHeights)
                    ChildWindowsHost(
                        content: AnyView(
                            PinsPanel(pins: pins, size: frame.size, heights: pinHeights)
                                .imageEnvironment(session)),
                        frame: frame, browser: true, label: PinsModel.title,
                        restoresFocus: true, onClose: session.closePins, refocus: session.refocusChannel
                    )
                    .frame(width: proxy.size.width, height: proxy.size.height)
                    .id(ObjectIdentifier(pins))
                }
            }
        }
        .overlayPreferenceValue(InboxButtonBounds.self) { anchor in
            GeometryReader { proxy in
                if let inbox = session.inbox, let anchor {
                    let frame = InboxLayout.frame(
                        of: inbox, button: proxy[anchor], area: proxy.size, heights: inboxHeights)
                    ChildWindowsHost(
                        content: AnyView(
                            InboxPanel(inbox: inbox, size: frame.size, heights: inboxHeights)
                                .imageEnvironment(session)),
                        frame: frame, browser: true, label: InboxModel.title,
                        restoresFocus: true, onClose: session.closeInbox, refocus: session.refocusChannel
                    )
                    .frame(width: proxy.size.width, height: proxy.size.height)
                    .id(ObjectIdentifier(inbox))
                }
            }
        }
        .overlay {
            GeometryReader { proxy in
                if let reactors = session.reactors {
                    let frame = ReactorsLayout.frame(in: proxy.size)
                    ChildWindowsHost(
                        content: AnyView(
                            ReactorsPanel(
                                reactors: reactors, size: frame.size, close: session.closeReactors
                            )
                            .imageEnvironment(session)),
                        frame: frame, browser: true, dimmed: true, label: ReactionWords.window,
                        restoresFocus: true, onClose: session.closeReactors, refocus: session.refocusChannel
                    )
                    .frame(width: proxy.size.width, height: proxy.size.height)
                    .id(ObjectIdentifier(reactors))
                }
            }
        }
        .overlay {
            GeometryReader { proxy in
                if let question = session.deleteQuestion {
                    ask(question, in: proxy.size, answer: session.answerDeleteQuestion)
                }
            }
        }
        .overlay {
            GeometryReader { proxy in
                if let question = session.pinQuestion {
                    ask(question, in: proxy.size, answer: session.answerPinQuestion)
                }
            }
        }
        .overlayPreferenceValue(PeekRowBounds.self) { anchor in
            GeometryReader { proxy in
                if let channel = hover.channel, let anchor, !session.peekedThreads.isEmpty {
                    moreActiveThreads(of: channel, beside: proxy[anchor], area: proxy.size)
                        .frame(width: proxy.size.width, height: proxy.size.height)
                }
            }
        }
        .onChange(of: hover.channel, initial: true) { _, channel in session.peek(at: channel) }
        .ignoresSafeArea(edges: .top)
        .navigationTitle(windowTitle.text)
        .alert(
            session.membershipError?.title ?? "",
            isPresented: Binding(
                get: { session.membershipError != nil },
                set: { if !$0 { session.dismissMembershipError() } }),
            presenting: session.membershipError
        ) { _ in
            Button("OK") { session.dismissMembershipError() }
        } message: { error in
            Text(error.message)
        }
        .alert(
            session.messageActionFailure?.title ?? "",
            isPresented: Binding(
                get: { session.messageActionFailure != nil },
                set: { if !$0 { session.dismissMessageActionFailure() } }),
            presenting: session.messageActionFailure
        ) { _ in
            Button("OK") { session.dismissMessageActionFailure() }
        } message: { failure in
            Text(failure.message)
        }
        .alert(
            session.messageConfirmation?.title ?? "",
            isPresented: Binding(
                get: { session.messageConfirmation != nil },
                set: { if !$0 { session.answerMessageConfirmation(false) } }),
            presenting: session.messageConfirmation
        ) { question in
            Button(question.confirm, role: question.confirmRole) { session.answerMessageConfirmation(true) }
            Button(question.cancel, role: .cancel) { session.answerMessageConfirmation(false) }
        } message: { question in
            Text(question.message)
        }
        // Akari's stand-in for the official client's shake when Discord refuses a reaction.
        .onChange(of: session.refusedReactions) { refusalSound() }
        .onChange(of: session.pins.map(ObjectIdentifier.init)) { _, _ in pinHeights.clear() }
        .onChange(of: session.inbox.map(ObjectIdentifier.init)) { _, _ in inboxHeights.clear() }
    }

    private func ask(
        _ question: some MessageQuestion, in area: CGSize, answer: @escaping (Bool) -> Void
    ) -> some View {
        let frame = MessageQuestionLayout.frame(for: question, in: area)
        return ChildWindowsHost(
            content: AnyView(
                MessageQuestionPanel(
                    question: question, size: frame.size,
                    maxHeight: max(0, area.height - 2 * MessageQuestionLayout.margin), answer: answer
                )
                .imageEnvironment(session)),
            frame: frame, browser: true, dimmed: true, label: question.words.title,
            closesOnDeactivate: false, restoresFocus: true, onClose: { answer(false) },
            refocus: session.refocusChannel
        )
        .frame(width: area.width, height: area.height)
        .id(question.id)
    }

    private var threadMenu: ThreadMenu? {
        guard let open = openChannel, open.isThread,
            let item = session.membershipItem(for: open.id)
        else {
            return nil
        }
        return .fullView(membership: item, splittable: openParent?.opensMessageList == true)
    }

    // A panel of its own beside the row, never key; the hover's timers close it.
    private func moreActiveThreads(of channel: ChannelId, beside row: CGRect, area: CGSize)
        -> some View
    {
        let peeks = session.peekedThreads
        let height = MoreActiveThreadsPopout.height(threads: peeks.count)
        let frame = CGRect(
            x: row.maxX + MoreActiveThreadsPopout.spacing,
            y: MoreActiveThreadsPopout.top(row: row, height: height, area: area.height),
            width: MoreActiveThreadsPopout.minWidth, height: height)
        let popout = MoreActiveThreadsPopout(
            peeks: peeks,
            open: { thread, beside in
                hover.dismiss()
                Task { await session.open(browsed: thread, beside: beside) }
            },
            seeAllThreads: {
                hover.dismiss()
                session.openThreadBrowser(of: channel, as: .modal)
            }
        )
        .onHover { hover.hoverPopout($0) }
        .firstClicks()
        return ChildWindowsHost(
            content: AnyView(popout.imageEnvironment(session)), frame: frame, fitsWidth: true,
            onClose: hover.dismiss)
    }

    private var threadsButton: ThreadsButton? {
        session.threadsButtonParent.map { parent in
            let selected =
                session.threadBrowser.map { $0.presentation == .popout && $0.parentId == parent }
                ?? false
            return ThreadsButton(selected: selected) {
                if selected {
                    session.closeThreadBrowser()
                } else {
                    session.openThreadBrowser(of: parent, as: .popout)
                }
            }
        }
    }

    private var pinsButton: PinsButton? {
        session.pinsChannel.map { _ in
            PinsButton(
                selected: session.pins != nil, unread: session.pinsUnread,
                disabled: session.pinsDisabled, toggle: session.togglePins)
        }
    }

    private func act(_ item: ThreadMenu.Item, on thread: ChannelId, in menu: ThreadMenu) {
        switch item {
        case .membership(let membership):
            Task { [session] in
                if membership.joins {
                    await session.join(thread: thread, from: menu.location)
                } else {
                    await session.leave(thread: thread, from: menu.location)
                }
            }
        case .openInSplitView:
            session.openInSplitView()
        case .openInFullView:
            session.openInFullView()
        }
    }

    private var sidebar: some View {
        ZStack(alignment: .bottom) {
            HStack(spacing: 0) {
                ServerRail(session: session).frame(width: SidebarWidth.rail)
                // Over the list, not above it, so its header starts level with the channel header.
                list
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .padding(.leading, 1)
                    .overlay {
                        ContentCorner().stroke(Color(nsColor: Palette.frameBorder), lineWidth: 1)
                    }
            }
            UserPanel(user: session.currentUser).padding(8)
        }
        .background(Color(nsColor: Palette.frame))
        .overlay(alignment: .trailing) {
            SidebarResizer(width: $sidebarWidth)
        }
    }

    // One line under the server and channel headers; it starts where the channel list does, so
    // resizing the sidebar can't break it. The split draws its own.
    private func headerLine(pageWidth: CGFloat) -> some View {
        let shown = splitWidth.shown(in: pageWidth)
        let trailing: CGFloat =
            slot == nil
            ? 0 : SplitWidth.floats(in: pageWidth) ? shown : SplitWidth.gap + shown + 1
        return Rectangle()
            .fill(Color(nsColor: Palette.borderSubtle))
            .frame(height: 1)
            .padding(.leading, hasListHeader ? SidebarWidth.rail + 1 : sidebarWidth)
            .padding(.trailing, trailing)
            .offset(y: ChannelHeader.height)
            .allowsHitTesting(false)
    }

    private var hasListHeader: Bool {
        session.place == .home || session.channels != nil
    }

    @ViewBuilder private var list: some View {
        switch session.place {
        case .home:
            DirectMessageList(session: session)
        case .guild(let guildId):
            if let channels = session.channels {
                ChannelSidebar(
                    session: session, list: channels, collapsed: session.collapsed,
                    guildName: session.servers.guilds.first { $0.id == guildId }?.name ?? "",
                    hover: hover)
            }
        }
    }

    // What the split view's slot shows: a thread, or the channel's "New Thread" form.
    private enum Slot {
        case split(MessageListModel, Channel)
        case form(ThreadFormModel)
    }

    private var slot: Slot? {
        if let form = session.threadForm {
            return .form(form)
        }
        return session.split.flatMap { split in session.splitChannel.map { .split(split, $0) } }
    }

    // Each card keeps one place in the tree, so opening, closing or floating the split never
    // rebuilds a list: a docked split's room is held by a clear frame under it.
    private func page(width: CGFloat) -> some View {
        let open = slot
        let floats = SplitWidth.floats(in: width)
        let shown = splitWidth.shown(in: width)
        return ZStack(alignment: .trailing) {
            HStack(spacing: 0) {
                channelCard(docked: open != nil && !floats)
                if open != nil, !floats {
                    SplitGap(split: splitWidth, page: width)
                    Color.clear.frame(width: shown)
                }
            }
            if open != nil, floats {
                // Only the shadow is clipped to the page: clipping a card would clip its tables.
                UnevenRoundedRectangle(topLeadingRadius: SplitCardEdge.radius)
                    .fill(Color.black)
                    .shadow(color: .black.opacity(0.52), radius: 20, y: 8)
                    .frame(width: shown)
                    .frame(maxWidth: .infinity, alignment: .trailing)
                    .clipped()
                    .allowsHitTesting(false)
            }
            switch open {
            case .split(let split, let thread)?:
                splitCard(split, thread: thread, floating: floats)
                    .frame(width: shown)
            case .form(let form)?:
                slotCard(floating: floats) {
                    ThreadFormView(form: form, session: session)
                }
                .id(ObjectIdentifier(form))
                .frame(width: shown)
            case nil:
                EmptyView()
            }
        }
        .background(Color(nsColor: Palette.frame), ignoresSafeAreaEdges: [])
    }

    private func channelCard(docked: Bool) -> some View {
        main
            // A background reaches into the title bar by default, over the strip.
            .background(Color(nsColor: Palette.chat), ignoresSafeAreaEdges: [])
            // The top edge of the list's frame runs on over the page, in the same color: the
            // official line is one color across the window, so it's laid over the frame's.
            .overlay(alignment: .top) {
                // Not a background: that would reach up into the title bar, over the title.
                ZStack {
                    Color(nsColor: Palette.frame)
                    Color(nsColor: Palette.frameBorder)
                }
                .frame(height: 1)
            }
            .overlay {
                if docked {
                    ZStack {
                        CornerCap(corner: .topTrailing).fill(Color(nsColor: Palette.frame))
                        ChannelCardEdge().stroke(Color(nsColor: Palette.frame), lineWidth: 1)
                        ChannelCardEdge().stroke(Color(nsColor: Palette.frameBorder), lineWidth: 1)
                    }
                    .allowsHitTesting(false)
                }
            }
    }

    private func splitCard(
        _ split: MessageListModel, thread: Channel, floating: Bool
    ) -> some View {
        slotCard(floating: floating) {
            VStack(spacing: 0) {
                SplitHeader(
                    thread: thread, menu: splitMenu,
                    act: { item in
                        if let menu = splitMenu {
                            act(item, on: thread.id, in: menu)
                        }
                    }, openFullView: session.openInFullView, close: session.closeSplit)
                messageArea(
                    split,
                    ChannelName(
                        kind: split.postStart.map { .post($0) } ?? .thread(owner: split.threadOwner),
                        name: thread.name ?? ""))
            }
        }
    }

    private func slotCard<Content: View>(
        floating: Bool, @ViewBuilder content: () -> Content
    ) -> some View {
        content()
        .background(Color(nsColor: Palette.chat), ignoresSafeAreaEdges: [])
        // The top border lies over the header's first point, as the channel's top line does.
        .padding(.horizontal, 1)
        .overlay {
            ZStack {
                CornerCap(corner: .topLeading)
                    .fill(Color(nsColor: floating ? Palette.chat : Palette.frame))
                SplitCardEdge().stroke(Color(nsColor: Palette.frame), lineWidth: 1)
                SplitCardEdge()
                    .stroke(
                        Color(nsColor: floating ? Palette.chat : Palette.frameBorder),
                        lineWidth: 1)
            }
            .allowsHitTesting(false)
        }
    }

    private var splitMenu: ThreadMenu? {
        .splitView(of: session)
    }

    private var main: some View {
        VStack(spacing: 0) {
            ChannelHeader(
                channel: openChannel, name: openName, parent: openParent,
                openParent: session.openParent, threads: threadsButton, pins: pinsButton,
                menu: threadMenu
            ) { item in
                if let open = openChannel, let menu = threadMenu {
                    act(item, on: open.id, in: menu)
                }
            }
            if let messages = session.messages {
                messageArea(messages, channelName)
            } else if let forum = session.forum {
                let gate = session.ageGate(of: forum.forumId)
                if gate == .open {
                    ForumPage(forum: forum, session: session)
                        .id(ObjectIdentifier(forum))
                } else {
                    AgeGateView(
                        gate: gate,
                        agree: { session.agreeToAgeRestricted(in: forum.forumId) },
                        back: session.leaveAgeGate)
                }
            } else if session.currentUser == nil {
                EmptyState(text: nil)
            } else if session.place == .home {
                EmptyState(text: "No conversation open")
            } else {
                EmptyState(text: "No text channels you can see here")
            }
        }
        .frame(maxWidth: .infinity)
    }

    private var windowTitle: WindowTitle {
        let server: Guild? =
            switch session.place {
            case .home: nil
            case .guild(let guildId): session.servers.guilds.first { $0.id == guildId }
            }
        // The picture the DM list shows for it: the person's avatar, or a group's icon.
        let open = conversation.map { conversation in
            let person = conversation.channel.kind == .dm ? conversation.recipients.first : nil
            let avatar = person?.avatar ?? conversation.channel.icon
            return (name: conversation.name, avatar: avatar)
        }
        return WindowTitle.at(
            session.place, server: server?.name, serverIcon: server?.icon, conversation: open)
    }

    private var conversation: DirectMessageListModel.Conversation? {
        session.messages.flatMap { messages in
            session.directMessages.conversations.first { $0.id == messages.channelId }
        }
    }

    private var openChannel: Channel? {
        guard let id = session.openChannelId else {
            return nil
        }
        return session.channels?.channel(id) ?? conversation?.channel
    }

    private var openParent: Channel? {
        guard let openChannel, openChannel.isThread, let parentId = openChannel.parentId else {
            return nil
        }
        return session.channels?.channel(parentId)
    }

    private var openName: String {
        conversation?.name ?? openChannel?.name ?? ""
    }

    private var channelName: ChannelName {
        let kind: ChannelName.Kind =
            switch openChannel?.kind {
            case .dm: .direct(conversation?.recipients.first)
            case .groupDm: .group
            case .publicThread?, .privateThread?, .newsThread?:
                session.messages?.postStart.map { .post($0) }
                    ?? .thread(owner: session.messages?.threadOwner)
            case let kind?: .guildChannel(kind)
            case nil: .guildChannel(.guildText)
            }
        return ChannelName(kind: kind, name: openName)
    }
}

extension MessageActionsModel.Confirmation {
    var confirmRole: ButtonRole? {
        destructive ? .destructive : nil
    }
}
