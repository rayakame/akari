import AkariKit
import Foundation

// What the table asks of the message list; the app wires it to the channel's models.
@MainActor
protocol MessageListActions: AnyObject {
    func retry(_ message: MessageId)
    func delete(_ message: MessageId)
    func loadMore(_ edge: MessageTimeline.Edge)
    // The model's latest page; scrolling to the bottom is the table's part.
    func jumpToLatest()
    // One action for Escape from the list and the composer: marks read and jumps to the present.
    func escape()
    // Shift+Escape from the list and the composer.
    func markServerRead()
    // Shift+Page Up from the list and the composer; the table scrolls once the model has jumped.
    func jumpToUnread()
    // Whether the new messages line before `line` is on screen; nothing while the window doesn't
    // show.
    func newMessagesLineOnScreen(_ onScreen: Bool, line: MessageId)
    // Whether the list is at its bottom, after the user's scrolls and the table's own.
    func atBottomChanged(_ atBottom: Bool)
    // The user's scrolls only, positive toward older messages; after atBottomChanged for a move.
    func userScrolled(by distance: CGFloat, height: CGFloat)
    func reveal(_ spoiler: SpoilerKey)
    // Wherever the channel is: another server's, or a conversation.
    func openChannel(_ id: ChannelId)
    // A "started a thread" line's thread, fetched first when the store doesn't have it.
    func openThread(_ id: ChannelId, from parent: ChannelId)
    // "threads" in a "started a thread" line: the channel's Threads modal.
    func openThreads(of channel: ChannelId)
    func togglePins(of channel: ChannelId)
    // "a message" in a pin's line; the table scrolls once the model has jumped.
    func jump(to message: MessageId)
    // A click on a reply's line: to the message it answers.
    func jumpToTarget(of row: MessageListModel.Row)
    // A thread's starter row's Jump: to the message the thread started from.
    func jumpToOriginal(of row: MessageListModel.Row)
    // The table scrolled to a jump, and the last one any table of the list scrolled to.
    func jumpShown(_ number: Int)
    func lastShownJump() -> Int
    // A server a system line names.
    func openGuild(_ id: GuildId)
    // A masked link may ask first (D65).
    func openLink(_ url: URL, masked: Bool)
    // A message's hover bar and menu, asked when they show: the model's words and order.
    func messageBar(for row: MessageListModel.Row, shift: Bool) -> [MessageActionItem]
    func hoverBar(
        for row: MessageListModel.Row, shift: Bool
    ) -> (items: [MessageActionItem], quick: [QuickReaction])
    func messageMenu(for row: MessageListModel.Row) -> [[MessageActionItem]]
    // A button's or an item's click, with Shift as it was then.
    func perform(
        _ action: MessageAction, on row: MessageListModel.Row, shift: Bool,
        from surface: MessageActionsModel.Surface)
    // An Option-click on a message.
    func markUnread(from row: MessageListModel.Row)
    // The emoji before the bar's buttons.
    func quickReactions(
        for row: MessageListModel.Row, shift: Bool, from location: ReactionLocation
    ) -> [QuickReaction]
    // The emoji of Add Reaction's submenu in the menu.
    func menuReactions(for row: MessageListModel.Row) -> [QuickReaction]
    // The emoji picker for the row's message, whose picks react from `location`; nil where Add
    // Reaction isn't offered.
    func emojiPicker(for row: MessageListModel.Row, from location: ReactionLocation) -> EmojiPickerModel?
    func react(_ quick: QuickReaction, on row: MessageListModel.Row, from location: ReactionLocation)
    // A click on a pill under a message or in a post's bar, and on a forum's default reaction.
    func toggleReaction(
        _ emoji: ReactionEmoji, of row: MessageListModel.Row, from location: ReactionLocation)
    // What "Remove Reactions" lists, and a choice from it or "Remove All Reactions" (`nil`).
    func removableReactions(for row: MessageListModel.Row) -> [ReactionPill]
    func removeReactions(of pill: ReactionPill?, on row: MessageListModel.Row, shift: Bool)
    // A pill's tooltip as it reads now; the pointer resting on a pill asks for its names.
    func reactionTooltip(of pill: ReactionPill, on row: MessageListModel.Row) -> String?
    func reactionHovered(_ pill: ReactionPill?, on row: MessageListModel.Row?)
    // A post bar's "+N": the reactions window.
    func viewReactions(of row: MessageListModel.Row)
    // A clicked emoji's or sticker's popout; nil where there's none to show.
    func expressionPopout(_ target: ExpressionTarget) -> ExpressionPopoutModel?
    // A file's name, or media the viewer can't show: the original in the browser.
    func openMedia(_ key: ImageKey)
    // The viewer on a row's media from `index` (D146); nil leaves it to the browser.
    func viewer(_ items: [ViewerModel.Item], at index: Int, of row: MessageListModel.Row) -> ViewerModel?
    func mediaViewerOpen(_ open: Bool)
    // A spoilered attachment's click, for the session.
    func revealMedia(_ key: MediaKey)
    // A sensitive attachment's eye.
    func toggleSensitive(_ key: MediaKey)
    // A GIFV's video, which plays in the list.
    func mediaURL(_ key: ImageKey) async -> URL?
    // The shown message's channel takes Download from its videos and audio.
    func hidesDownloads(of row: MessageListModel.Row) -> Bool
    // An attachment's Download, once the save panel answered.
    func saveOriginal(_ key: ImageKey, to destination: URL) async throws
    // The post's bar: Follow or Following.
    func followPost(_ follows: Bool)
    func copyPostLink()
    // The inline editor: the text an edit opens with, each change, the counter, Return and Escape.
    func editText() -> String
    func editChanged(_ text: String, in edit: EditModel.Editing)
    func editRemaining() -> Int?
    func saveEdit(_ edit: EditModel.Editing)
    func cancelEdit(_ edit: EditModel.Editing)
    func editFocused(_ focused: Bool)
}

extension MessageListActions {
    func togglePins(of channel: ChannelId) {}
    func jumpToTarget(of row: MessageListModel.Row) {}
    func jumpShown(_ number: Int) {}
    func lastShownJump() -> Int { .max }
    func jumpToOriginal(of row: MessageListModel.Row) {}
    func messageBar(for row: MessageListModel.Row, shift: Bool) -> [MessageActionItem] { [] }
    func hoverBar(
        for row: MessageListModel.Row, shift: Bool
    ) -> (items: [MessageActionItem], quick: [QuickReaction]) {
        (messageBar(for: row, shift: shift), quickReactions(for: row, shift: shift, from: .hoverBar))
    }
    func messageMenu(for row: MessageListModel.Row) -> [[MessageActionItem]] { [] }
    func perform(
        _ action: MessageAction, on row: MessageListModel.Row, shift: Bool,
        from surface: MessageActionsModel.Surface
    ) {}
    func markUnread(from row: MessageListModel.Row) {}
    func quickReactions(
        for row: MessageListModel.Row, shift: Bool, from location: ReactionLocation
    ) -> [QuickReaction] { [] }
    func menuReactions(for row: MessageListModel.Row) -> [QuickReaction] { [] }
    func emojiPicker(for row: MessageListModel.Row, from location: ReactionLocation) -> EmojiPickerModel? {
        nil
    }
    func react(_ quick: QuickReaction, on row: MessageListModel.Row, from location: ReactionLocation) {}
    func toggleReaction(
        _ emoji: ReactionEmoji, of row: MessageListModel.Row, from location: ReactionLocation
    ) {}
    func removableReactions(for row: MessageListModel.Row) -> [ReactionPill] { [] }
    func removeReactions(of pill: ReactionPill?, on row: MessageListModel.Row, shift: Bool) {}
    func reactionTooltip(of pill: ReactionPill, on row: MessageListModel.Row) -> String? { nil }
    func reactionHovered(_ pill: ReactionPill?, on row: MessageListModel.Row?) {}
    func viewReactions(of row: MessageListModel.Row) {}
    func expressionPopout(_ target: ExpressionTarget) -> ExpressionPopoutModel? { nil }
    func openMedia(_ key: ImageKey) {}
    func viewer(_ items: [ViewerModel.Item], at index: Int, of row: MessageListModel.Row) -> ViewerModel? {
        nil
    }
    func mediaViewerOpen(_ open: Bool) {}
    func revealMedia(_ key: MediaKey) {}
    func toggleSensitive(_ key: MediaKey) {}
    func mediaURL(_ key: ImageKey) async -> URL? { nil }
    func hidesDownloads(of row: MessageListModel.Row) -> Bool { false }
    func saveOriginal(_ key: ImageKey, to destination: URL) async throws {}
    func followPost(_ follows: Bool) {}
    func copyPostLink() {}
    func editText() -> String { "" }
    func editChanged(_ text: String, in edit: EditModel.Editing) {}
    func editRemaining() -> Int? { nil }
    func saveEdit(_ edit: EditModel.Editing) {}
    func cancelEdit(_ edit: EditModel.Editing) {}
    func editFocused(_ focused: Bool) {}
}
