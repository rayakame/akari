import Foundation
import Testing

@testable import AkariKit

func reaction(
    _ emoji: String, _ normal: UInt32 = 1, burst: UInt32 = 0, me: Bool = false, meBurst: Bool = false
) -> Reaction {
    Reaction(emoji: .unicode(emoji), normal: normal, burst: burst, me: me, meBurst: meBurst)
}

func custom(_ raw: UInt64, _ name: String? = "wave", animated: Bool = false) -> ReactionEmoji {
    ReactionEmoji(
        id: id(raw), name: name, animated: animated,
        key: .emoji(emojiId: id(raw), animated: animated))
}

func reacting(react: Bool = true, toggle: Bool = true, remove: Bool = false) -> MessageActions {
    var actions = allowed(react: react)
    actions.toggleReaction = toggle
    actions.removeReactions = remove
    return actions
}

struct ReactionPillTests {
    @Test
    func plainAndSuperReactionsAreOnePill() {
        let pills = ReactionPill.merged([
            reaction("👍", 2, burst: 3), reaction("🎉", 0, burst: 1, meBurst: true),
            reaction("😀", 4, me: true), reaction("👀", 0),
        ])

        #expect(pills.map(\.name) == [":thumbsup:", ":tada:", ":grinning:"])
        #expect(pills.map(\.count) == [5, 1, 4])
        #expect(pills.map(\.mine) == [false, true, true])
    }

    @Test
    func pillCountSaturatesInsteadOfOverflowing() {
        let pill = ReactionPill(emoji: .unicode("👍"), normal: .max, burst: 1, mine: false)
        #expect(pill.count == .max)

        let merged = ReactionPill.merged([reaction("👍", .max, burst: .max)])
        #expect(merged.map(\.count) == [.max])
    }

    @Test
    func aCustomEmojiIsToldApartByItsIDAndNamedInColons() {
        let renamed = ReactionPill(emoji: custom(7, "hello"), normal: 1, mine: false)
        let pill = ReactionPill(emoji: custom(7), normal: 1, mine: false)

        #expect(pill.id == renamed.id)
        #expect(pill.id != ReactionPill(emoji: custom(8), normal: 1, mine: false).id)
        #expect(pill.name == ":wave:")
        #expect(ReactionPill(emoji: custom(7, nil), normal: 1, mine: false).name == ":emoji:")
    }

    @Test
    func unicodeEmojiAreToldApartExactly() {
        let heart = ReactionPill(emoji: .unicode("❤️"), normal: 1, mine: false)
        let bare = ReactionPill(emoji: .unicode("❤"), normal: 1, mine: false)

        #expect(heart.id != bare.id)
    }

    @Test
    func voiceOverReadsTheOfficialWords() {
        #expect(
            ReactionPill(emoji: custom(7, "party_parrot"), normal: 1, mine: false).accessibilityLabel
                == "party parrot, 1 reaction, press to react")
        #expect(
            ReactionPill(emoji: .unicode("👍"), normal: 2, burst: 1, mine: true).accessibilityLabel
                == "thumbsup, 3 reactions, press to remove your reaction")
    }

    @Test
    func aPillThatOnlyShowsPromisesNoPress() {
        let pill = ReactionPill(emoji: .unicode("👍"), normal: 2, mine: true)

        #expect(pill.accessibilityLabel(toggles: false) == "thumbsup, 2 reactions")
        #expect(pill.accessibilityLabel(toggles: true) == pill.accessibilityLabel)
    }

    @Test
    func theMostReactionsComeFirstAndTiesKeepTheirOrder() {
        let pills = ReactionPill.merged([
            reaction("a", 1), reaction("b", 3), reaction("c", 1, burst: 2), reaction("d", 2),
        ])

        #expect(ReactionPill.byCount(pills).map(\.emoji.name) == ["b", "c", "d", "a"])
    }

    @Test(arguments: [
        ([], 0, nil),
        ([], 1, "👍 reacted by 1 person"),
        ([], 4, "👍 reacted by 4 people"),
        (["Ann"], 1, "👍 reacted by Ann"),
        (["Ann"], 2, "👍 reacted by Ann and 1 other"),
        (["Ann", "Bo"], 2, "👍 reacted by Ann and Bo"),
        (["Ann", "Bo"], 5, "👍 reacted by Ann, Bo, and 3 others"),
        (["Ann", "Bo", "Cy"], 3, "👍 reacted by Ann, Bo, and Cy"),
        (["Ann", "Bo", "Cy"], 4, "👍 reacted by Ann, Bo, Cy, and 1 other"),
        (["Ann", "Bo", "Cy", "Di"], 9, "👍 reacted by Ann, Bo, Cy, and 6 others"),
    ] as [([String], UInt32, String?)])
    func theTooltipNamesUpToThreeAndCountsTheRest(names: [String], count: UInt32, text: String?) {
        #expect(ReactionWords.tooltip(emoji: "👍", names: names, count: count) == text)
    }

    @Test
    func theBarShowsAsManyPillsAsTheOfficialClient() {
        #expect(PostBar.pillsShown(width: 200) == 0)
        #expect(PostBar.pillsShown(width: 337) == 0)
        #expect(PostBar.pillsShown(width: 338) == 1)
        #expect(PostBar.pillsShown(width: 700) == 7)
    }
}

// Channel 11 in guild 1 with message 100.
@MainActor @Suite(.timeLimit(.minutes(1)))
final class ReactionsModelTests {
    let store = FakeStore()
    let account: FakeAccount
    let here: ChannelId = id(11)
    let it: MessageId = id(100)
    var failures: [MessageActionsModel.Failure] = []
    var refusals = 0
    var tooltips: [String] = []

    init() {
        account = FakeAccount(store: store)
        store.update { state in
            state.add(guild(1))
            state.list([channel(11)], in: 1)
            state.allow(reacting(), message: 100, in: 11)
        }
    }

    func model(delay: Duration = .zero) -> ReactionsModel {
        let model = ReactionsModel(store: store, account: account, tooltipDelay: delay)
        model.failed = { [unowned self] in failures.append($0) }
        model.refused = { [unowned self] in refusals += 1 }
        model.tooltipChanged = { [unowned self] message, pill in
            tooltips.append("\(message.rawValue) \(pill.unicode ?? "custom")")
        }
        return model
    }

    func row(_ raw: UInt64 = 100) -> MessageListModel.Row {
        MessageListModel.Row(id: id(raw), message: message(raw, in: 11))
    }

    func react(_ reactions: Reaction..., on raw: UInt64 = 100) {
        store.update { $0.reactions[id(raw)] = reactions }
    }

    func pill(_ emoji: String) throws -> ReactionPill {
        try #require(
            ReactionPill.merged(store.reactions(channelId: here, messageId: it)).first {
                $0.emoji.name == emoji
            })
    }

    var calls: [CallLog.Call] { store.log.actions }

    @Test
    func aRowHasItsPillsAndWhatTheCoreAllows() {
        react(reaction("👍", 2), reaction("🎉", 1, me: true))
        store.update { $0.allow(reacting(react: false), message: 100, in: 11) }

        let row = model().row(channelId: here, messageId: it)

        #expect(row?.pills.map(\.name) == [":thumbsup:", ":tada:"])
        #expect(row?.adds == false)
        #expect(row?.toggles == true)
    }

    @Test
    func aMessageWithoutReactionsHasNoRow() {
        #expect(model().row(channelId: here, messageId: it) == nil)
    }

    @Test
    func aClickOnAPillThatIsntMineReactsFromTheInlineButton() async throws {
        react(reaction("👍", 2))

        await model().toggle(try pill("👍"), on: row())

        #expect(calls == [.react(here, it, "👍", .inlineButton)])
        #expect(try pill("👍").mine)
    }

    @Test
    func aClickOnMyPillTakesTheReactionBack() async throws {
        react(reaction("👍", 2, me: true))

        await model().toggle(try pill("👍"), on: row())

        #expect(calls == [.unreact(here, it, "👍", .inlineButton)])
        #expect(try !pill("👍").mine)
    }

    @Test
    func aPillThatIsMineOnlyAsASuperReactionIsTakenBack() async throws {
        react(reaction("👍", 1, burst: 1, meBurst: true))

        await model().toggle(try pill("👍"), on: row())

        #expect(calls == [.unreact(here, it, "👍", .inlineButton)])
    }

    @Test
    func aCustomEmojiGoesWithItsNameAndID() async throws {
        store.update { $0.reactions[id(100)] = [Reaction(emoji: custom(7), normal: 1, burst: 0, me: false, meBurst: false)] }
        let pill = try #require(model().row(channelId: here, messageId: it)?.pills.first)

        await model().toggle(pill, on: row(), from: .forumToolbar)

        #expect(calls == [.react(here, it, "wave:7", .forumToolbar)])
    }

    @Test
    func pillsThatOnlyShowTakeNoClick() async throws {
        react(reaction("👍", 2))
        store.update { $0.allow(reacting(toggle: false), message: 100, in: 11) }

        await model().toggle(try pill("👍"), on: row())

        #expect(calls.isEmpty)
    }

    @Test
    func aNewEmojiNeedsThePermissionToReact() async {
        store.update { $0.allow(reacting(react: false), message: 100, in: 11) }
        let model = model()

        await model.toggle(.unicode("💯"), on: row(), from: .hoverBar)
        #expect(calls.isEmpty)

        store.update { $0.allow(reacting(), message: 100, in: 11) }
        await model.toggle(.unicode("💯"), on: row(), from: .hoverBar)
        #expect(calls == [.react(here, it, "💯", .hoverBar)])
    }

    @Test
    func aQuickReactionThatIsMineIsTakenBack() async {
        react(reaction("💯", 1, me: true))

        await model().toggle(.unicode("💯"), on: row(), from: .contextMenu)

        #expect(calls == [.unreact(here, it, "💯", .contextMenu)])
    }

    @Test
    func theQuickReactionsAreTheCoresForTheChannelUpToTheEmojiThisSystemDraws() {
        store.update { $0.quickReactions[id(11)] = [pickerEmoji(7, "wave"), pickerEmoji("😆"), pickerEmoji("💖")] }
        react(reaction("😆", 3, me: true))

        let quick = model().quick(for: row())

        #expect(quick.map(\.name) == [":wave:", ":laughing:", ":sparkling_heart:"])
        #expect(quick.map(\.mine) == [false, true, false])
        #expect(quick[0].emoji == custom(7))
        #expect(store.reads.contains(.quickReactions(here, EmojiCatalog.newest)))
    }

    @Test
    func aCustomQuickReactionThatIsMineSaysSo() {
        store.update { $0.quickReactions[id(11)] = [pickerEmoji(7, "wave")] }
        store.update { $0.reactions[id(100)] = [Reaction(emoji: custom(7, nil), normal: 1, burst: 0, me: true, meBurst: false)] }

        #expect(model().quick(for: row()).map(\.mine) == [true])
    }

    @Test
    func theQuickReactionsAreTheDefaultsAndSayWhichAreMine() {
        react(reaction("💯", 2), reaction("😆", 3, me: true))

        let quick = model().quick(for: row())

        #expect(quick.map(\.name) == [":100:", ":laughing:", ":sparkling_heart:"])
        #expect(quick.map(\.mine) == [false, true, false])
        #expect(quick.map(\.hint) == ["Click to react", "Click to remove", "Click to react"])
        #expect(quick[1].accessibilityLabel == "Click to remove laughing")
        #expect(quick[0].accessibilityLabel == "Click to react with 100")
        #expect(!store.reads.contains(.skinTone), "none of them takes a tone")
    }

    // The official client names them in the picker's words; VoiceOver keeps the plain name.
    @Test
    func theQuickReactionsComeInTheUsersToneAndAreMineByIt() {
        store.update { state in
            state.skinTone = .medium
            state.quickReactions[id(11)] = ["👍", "🤝", "💯"].map(pickerEmoji)
        }
        react(reaction("👍🏽", 1, me: true), reaction("💯", 1, me: true))

        let quick = model().quick(for: row())

        #expect(quick.map(\.emoji.name) == ["👍🏽", "🤝", "💯"])
        #expect(quick.map(\.name) == [":thumbsup::skin-tone-3:", ":handshake:", ":100:"])
        #expect(quick.map(\.mine) == [true, false, true])
        #expect(quick[0].accessibilityLabel == "Click to remove thumbsup")
        #expect(store.reads.contains(.skinTone))
    }

    @Test
    func theMenuComesInTheUsersToneToo() {
        store.update { state in
            state.skinTone = .dark
            state.recentReactions[id(11)] = ["👍", "😆"].map(pickerEmoji)
            state.quickReactions[id(11)] = ["👍", "💯"].map(pickerEmoji)
        }
        react(reaction("👍", 1, me: true))

        let menu = model().menu(for: row())

        #expect(menu.map(\.emoji.name) == ["👍🏿", "😆", "💯"])
        #expect(menu.map(\.name) == [":thumbsup::skin-tone-5:", ":laughing:", ":100:"])
        #expect(menu.map(\.mine) == [false, false, false])
    }

    @Test
    func theMenuListsTheRecentlyUsedTheUserMayUseHereThenTheQuickOnesEachOnce() {
        store.update { state in
            state.recentReactions[id(11)] = [
                pickerEmoji("😆"), pickerEmoji(8, "locked", access: .nitroLocked), pickerEmoji(7, "wave"),
            ]
            state.quickReactions[id(11)] = [pickerEmoji("😆"), pickerEmoji(7, "wave"), pickerEmoji("💯")]
        }
        react(reaction("💯", 1, me: true))

        let menu = model().menu(for: row())

        #expect(menu.map(\.name) == [":laughing:", ":wave:", ":100:"])
        #expect(menu.map(\.mine) == [false, false, true])
        #expect(store.reads.contains(.recentReactions(id(11), EmojiCatalog.newest)))
        #expect(store.reads.contains(.quickReactions(id(11), EmojiCatalog.newest)))
    }

    @Test
    func theMenuListsTwelveAtMost() {
        let faces = ["😀", "😃", "😄", "😁", "😆", "😅", "🤣", "😂", "🙂", "🙃", "🫠", "😉", "😊", "😇"]
        store.update { $0.recentReactions[id(11)] = faces.map(pickerEmoji) }

        let menu = model().menu(for: row())

        #expect(menu.map(\.emoji.name) == Array(faces.prefix(12)))
        #expect(ReactionsModel.menuLimit == 12)
    }

    @Test
    func theMenuCapsQuickReactionsAtMenuLimitWhenRecentsAreJustBelowIt() {
        let recents = ["😀", "😃", "😄", "😁", "😆", "😅", "🤣", "😂", "🙂", "🙃", "🫠"]
        let quicks = ["🔥", "🎉", "💯"]
        store.update { state in
            state.recentReactions[id(11)] = recents.map(pickerEmoji)
            state.quickReactions[id(11)] = quicks.map(pickerEmoji)
        }

        let menu = model().menu(for: row())

        #expect(menu.count == ReactionsModel.menuLimit)
        #expect(store.reads.contains(.quickReactions(here, EmojiCatalog.newest)))
        #expect(menu.map(\.emoji.name) == recents + ["🔥"])
    }

    @Test
    func withoutAnythingUsedTheMenuListsTheQuickReactions() {
        #expect(model().menu(for: row()).map(\.emoji.name) == ["💯", "😆", "💖"])
    }

    @Test
    func noMenuReactionsWhereTheUserMayNotReact() {
        store.update { $0.allow(reacting(react: false), message: 100, in: 11) }

        #expect(model().menu(for: row()).isEmpty)
    }

    @Test
    func anAddNeverTakesTheUsersReactionBack() async {
        react(reaction("👍", 2, me: true))
        let model = model()

        await model.add(.unicode("👍"), channelId: here, messageId: it, from: .picker)
        #expect(calls.isEmpty)

        await model.add(.unicode("🎉"), channelId: here, messageId: it, from: .picker)
        #expect(calls == [.react(here, it, "🎉", .picker)])
    }

    @Test
    func anAddJoinsAReactionWithoutThePermissionForANewEmoji() async {
        react(reaction("👍", 2))
        store.update { $0.allow(reacting(react: false), message: 100, in: 11) }
        let model = model()

        await model.add(.unicode("🎉"), channelId: here, messageId: it, from: .picker)
        await model.add(.unicode("👍"), channelId: here, messageId: it, from: .picker)

        #expect(calls == [.react(here, it, "👍", .picker)])
    }

    @Test
    func anAddThatIsRefusedShowsWhatAClickShows() async {
        account.reactionError.withLock { $0 = .TooMany }

        await model().add(.unicode("🎉"), channelId: here, messageId: it, from: .picker)

        #expect(failures.map(\.title) == ["We appreciate the enthusiasm, but..."])
    }

    @Test
    func noQuickReactionsWhereTheUserMayNotReactOrTheMessageIsntSent() {
        let model = model()
        store.update { $0.allow(reacting(react: false), message: 100, in: 11) }
        #expect(model.quick(for: row()).isEmpty)

        store.update { $0.allow(reacting(), message: 101, in: 11) }
        let failed = MessageListModel.Row(
            id: id(101), message: message(101, in: 11, delivery: .failed))
        #expect(model.quick(for: failed).isEmpty)
    }

    @Test
    func tooManyReactionsShowTheOfficialAlert() async {
        account.reactionError.withLock { $0 = .TooMany }

        await model().toggle(.unicode("💯"), on: row(), from: .hoverBar)

        #expect(
            failures == [
                .init(
                    title: "We appreciate the enthusiasm, but...",
                    message:
                        "Your reaction was not added because there are too many reactions on this message."
                )
            ])
        #expect(refusals == 0)
        #expect(store.reactions(channelId: here, messageId: it).isEmpty)
    }

    @Test(arguments: [ReactionError.Blocked, .Forbidden])
    func aRefusalWithoutWordsIsFelt(error: ReactionError) async {
        account.reactionError.withLock { $0 = error }

        await model().toggle(.unicode("💯"), on: row(), from: .hoverBar)

        #expect(refusals == 1)
        #expect(failures.isEmpty)
    }

    @Test(arguments: [
        ReactionError.UnknownEmoji, .RateLimited(retryAfter: nil),
        .Request(error: .Network(kind: .other)), .Request(error: .InvalidRequest),
    ])
    func otherFailuresAreQuietAsInTheOfficialClient(error: ReactionError) async {
        account.reactionError.withLock { $0 = error }

        await model().toggle(.unicode("💯"), on: row(), from: .hoverBar)

        #expect(refusals == 0)
        #expect(failures.isEmpty)
    }

    @Test
    func withTheSettingOffNothingShowsAndNothingReacts() async throws {
        react(reaction("👍", 2))
        let shown = try pill("👍")
        store.update { $0.displaySettings.renderReactions = false }
        let model = model()

        #expect(!model.shows)
        #expect(model.row(channelId: here, messageId: it) == nil)
        #expect(model.quick(for: row()).isEmpty)
        await model.toggle(shown, on: row())
        #expect(calls.isEmpty)
    }

    // A post's bar and the forum's cards keep their reactions with the setting off.
    @Test
    func withTheSettingOffTheForumsToolbarStillReacts() async {
        react(reaction("👍", 2))
        store.update { $0.displaySettings.renderReactions = false }

        await model().toggle(.unicode("👍"), on: row(), from: .forumToolbar)

        #expect(calls == [.react(here, it, "👍", .forumToolbar)])
    }

    @Test
    func theSettingIsReadAgainWhenItChanges() {
        react(reaction("👍", 2))
        let model = model()
        store.update { $0.displaySettings.renderReactions = false }

        model.apply(EventBatch([.messageReactionsChanged(channelId: here, messageId: it)]))
        #expect(model.shows)

        model.apply(EventBatch([.displaySettingsChanged]))
        #expect(!model.shows)
    }

    // MARK: The tooltip

    // Each of the pointer's waits ends when the test releases it, a cancelled one at once.
    let rests = AsyncQueue<Void>()
    let waited = Locked<[Duration]>([])

    func resting() -> ReactionsModel {
        let model = model(delay: ReactionsModel.tooltipDelay)
        model.wait = { [rests, waited] duration in
            waited.withLock { $0.append(duration) }
            guard await rests.next() != nil else {
                throw CancellationError()
            }
        }
        return model
    }

    func people(
        _ names: String..., emoji: String = "👍", kind: ReactionKind = .normal,
        startingAt firstId: UInt64 = 2
    ) {
        let users = names.enumerated().map { user(firstId + UInt64($0), name: $1) }
        account.reactorLists.withLock {
            $0[FakeAccount.reactorsKey(.unicode(emoji), kind)] = users
        }
    }

    @Test
    func theTooltipCountsPeopleUntilTheNamesArrive() async throws {
        react(reaction("👍", 5))
        people("Ann", "Bo", "Cy", "Di", "Ed")
        let model = model()
        let shown = try pill("👍")
        #expect(model.tooltip(of: shown, on: row()) == ":thumbsup: reacted by 5 people")

        model.pointerEntered(shown, on: row())
        try await eventually { self.tooltips == ["100 👍"] }

        #expect(model.tooltip(of: shown, on: row()) == ":thumbsup: reacted by Ann, Bo, Cy, and 2 others")
        #expect(calls == [.reactors(here, it, "👍", .normal, after: nil, limit: 3)])
    }

    @Test
    func theTooltipKeepsDistinctUsersWhoShareADisplayName() async throws {
        react(reaction("👍", 2))
        people("Alex", "Alex")
        let reactions = model()
        let shown = try pill("👍")

        reactions.pointerEntered(shown, on: row())
        try await eventually { self.tooltips == ["100 👍"] }

        #expect(reactions.tooltip(of: shown, on: row()) == ":thumbsup: reacted by Alex and Alex")
    }

    @Test
    func theNamesAreAskedOncePerMessageAndEmoji() async throws {
        react(reaction("👍", 2), reaction("🎉", 1))
        people("Ann", "Bo")
        people("Cy", emoji: "🎉")
        let model = model()

        model.pointerEntered(try pill("👍"), on: row())
        try await eventually { self.tooltips.count == 1 }
        model.pointerLeft()
        model.pointerEntered(try pill("👍"), on: row())
        model.pointerEntered(try pill("🎉"), on: row())
        try await eventually { self.tooltips.count == 2 }
        model.pointerEntered(try pill("👍"), on: row())
        react(reaction("👍", 1), on: 101)
        model.pointerEntered(try pill("👍"), on: row(101))
        try await eventually { self.tooltips.count == 3 }

        #expect(
            calls == [
                .reactors(here, it, "👍", .normal, after: nil, limit: 3),
                .reactors(here, it, "🎉", .normal, after: nil, limit: 3),
                .reactors(here, id(101), "👍", .normal, after: nil, limit: 3),
            ])
    }

    @Test
    func theNamesAreAskedOnceThePointerRestedAsLongAsTheOfficialClientWaits() async throws {
        react(reaction("👍", 1))
        people("Ann")
        let model = resting()

        model.pointerEntered(try pill("👍"), on: row())
        await rests.pulled(1)
        #expect(calls.isEmpty)
        rests.send(())

        try await eventually { self.tooltips == ["100 👍"] }
        #expect(waited.current == [.milliseconds(500)])
    }

    @Test
    func thePointerEnteringItsPillAgainKeepsItsWait() async throws {
        react(reaction("👍", 1))
        people("Ann")
        let model = resting()

        model.pointerEntered(try pill("👍"), on: row())
        await rests.pulled(1)
        model.pointerEntered(try pill("👍"), on: row())
        rests.send(())

        try await eventually { self.tooltips == ["100 👍"] }
        #expect(waited.current.count == 1)
    }

    @Test
    func thePointerLeavingAndEnteringAgainWaitsAgain() async throws {
        react(reaction("👍", 1))
        people("Ann")
        let model = resting()

        model.pointerEntered(try pill("👍"), on: row())
        await rests.pulled(1)
        model.pointerLeft()
        model.pointerEntered(try pill("👍"), on: row())
        rests.send(())

        try await eventually { self.tooltips == ["100 👍"] }
        #expect(waited.current.count == 2)
        #expect(calls.count == 1)
    }

    @Test
    func enteringAnotherPillEndsTheFirstOnesWait() async throws {
        react(reaction("👍", 1), reaction("🎉", 1))
        people("Ann")
        people("Cy", emoji: "🎉")
        let model = resting()

        model.pointerEntered(try pill("👍"), on: row())
        await rests.pulled(1)
        model.pointerEntered(try pill("🎉"), on: row())
        await rests.pulled(2)
        rests.send(())

        try await eventually { !self.tooltips.isEmpty }
        #expect(tooltips == ["100 🎉"])
        #expect(calls == [.reactors(here, it, "🎉", .normal, after: nil, limit: 3)])
    }

    @Test
    func aPillWhoseNamesAreOnTheirWayIsntAskedAgain() async throws {
        react(reaction("👍", 1))
        people("Ann")
        account.holdReactors.withLock { $0 = true }
        let model = resting()
        model.pointerEntered(try pill("👍"), on: row())
        rests.send(())
        await account.reactorReplies.pulled(1)

        model.pointerLeft()
        model.pointerEntered(try pill("👍"), on: row())
        account.reactorReplies.send(())

        try await eventually { self.tooltips == ["100 👍"] }
        #expect(waited.current.count == 1)
        #expect(calls.count == 1)
    }

    @Test
    func aPillWhoseNamesCameIsntAskedAgainWhenThePointerRestsOnItAgain() async throws {
        react(reaction("👍", 1), reaction("🎉", 1))
        people("Ann")
        people("Cy", emoji: "🎉")
        let model = resting()
        model.pointerEntered(try pill("👍"), on: row())
        rests.send(())
        try await eventually { self.tooltips == ["100 👍"] }

        model.pointerLeft()
        model.pointerEntered(try pill("👍"), on: row())
        model.pointerEntered(try pill("🎉"), on: row())
        await rests.pulled(2)
        rests.send(())

        try await eventually { self.tooltips.count == 2 }
        #expect(waited.current.count == 2, "no wait for the names that came")
        #expect(calls.count == 2)
    }

    // Discord had no one, or the ask failed: the next rest asks again.
    @Test
    func aPillWhoseAskBroughtNoNamesIsAskedAgain() async throws {
        react(reaction("👍", 1), reaction("🎉", 1))
        people("Cy", emoji: "🎉")
        let model = model()
        model.pointerEntered(try pill("👍"), on: row())
        try await eventually { self.calls.count == 1 }
        model.pointerEntered(try pill("🎉"), on: row())
        try await eventually { !self.tooltips.isEmpty }
        #expect(tooltips == ["100 🎉"], "no names, no change")

        people("Ann")
        model.pointerEntered(try pill("👍"), on: row())

        try await eventually { self.tooltips.count == 2 }
        #expect(model.tooltip(of: try pill("👍"), on: row()) == ":thumbsup: reacted by Ann")
    }

    @Test
    func superReactionsArentAskedForWhenThePlainOnesNameThree() async throws {
        react(reaction("👍", 3, burst: 1))
        people("Ann", "Bo", "Cy")
        people("Di", kind: .burst)
        let model = model()

        model.pointerEntered(try pill("👍"), on: row())
        try await eventually { !self.tooltips.isEmpty }

        #expect(model.tooltip(of: try pill("👍"), on: row()) == ":thumbsup: reacted by Ann, Bo, Cy, and 1 other")
        #expect(calls == [.reactors(here, it, "👍", .normal, after: nil, limit: 3)])
    }

    @Test
    func theNamesAreThePeoplesDisplayNames() async throws {
        react(reaction("👍", 1))
        let ann = User(
            id: id(2), username: "ann_99", globalName: "Ann", displayName: "Ann", bot: false,
            system: false, avatar: .defaultAvatar(index: 2))
        account.reactorLists.withLock { $0[FakeAccount.reactorsKey(.unicode("👍"), .normal)] = [ann] }
        let model = model()

        model.pointerEntered(try pill("👍"), on: row())
        try await eventually { !self.tooltips.isEmpty }

        #expect(model.tooltip(of: try pill("👍"), on: row()) == ":thumbsup: reacted by Ann")
    }

    @Test
    func superReactionsFillTheNamesUp() async throws {
        react(reaction("👍", 1, burst: 2))
        people("Ann")
        people("Bo", "Cy", kind: .burst, startingAt: 3)
        let model = model()

        model.pointerEntered(try pill("👍"), on: row())
        try await eventually { !self.tooltips.isEmpty }

        #expect(model.tooltip(of: try pill("👍"), on: row()) == ":thumbsup: reacted by Ann, Bo, and Cy")
        #expect(
            calls == [
                .reactors(here, it, "👍", .normal, after: nil, limit: 3),
                .reactors(here, it, "👍", .burst, after: nil, limit: 3),
            ])
    }

    @Test
    func aUserWithBothKindsIsNamedOnce() async throws {
        react(reaction("👍", 1, burst: 2))
        people("Ann")
        people("Ann", "Bo", kind: .burst)
        let model = model()

        model.pointerEntered(try pill("👍"), on: row())
        try await eventually { !self.tooltips.isEmpty }

        #expect(model.tooltip(of: try pill("👍"), on: row()) == ":thumbsup: reacted by Ann, Bo, and 1 other")
    }

    @Test
    func aChangeOfTheMessagesReactionsDropsItsNamesOnly() async throws {
        react(reaction("👍", 1))
        react(reaction("👍", 1), on: 101)
        people("Ann")
        let model = model()
        let other = MessageListModel.Row(id: id(101), message: message(101, in: 11))
        model.pointerEntered(try pill("👍"), on: row())
        try await eventually { self.tooltips.count == 1 }
        model.pointerEntered(try pill("👍"), on: other)
        try await eventually { self.tooltips.count == 2 }

        model.apply(EventBatch([.messageReactionsChanged(channelId: here, messageId: it)]))

        #expect(model.tooltip(of: try pill("👍"), on: row()) == ":thumbsup: reacted by 1 person")
        #expect(model.tooltip(of: try pill("👍"), on: other) == ":thumbsup: reacted by Ann")

        model.pointerEntered(try pill("👍"), on: row())
        try await eventually { self.tooltips.count == 3 }
        #expect(model.tooltip(of: try pill("👍"), on: row()) == ":thumbsup: reacted by Ann")
    }

    @Test
    func aMessageThatArrivesWholeAgainDropsItsNames() async throws {
        react(reaction("👍", 1))
        people("Ann")
        let model = model()
        model.pointerEntered(try pill("👍"), on: row())
        try await eventually { self.tooltips.count == 1 }

        model.apply(EventBatch([.messageUpdated(channelId: here, messageId: it)]))

        #expect(model.tooltip(of: try pill("👍"), on: row()) == ":thumbsup: reacted by 1 person")
    }

    func listing(_ shown: MessageWindow) -> MessageListModel {
        store.update { $0.windows[here] = shown }
        let messages = MessageListModel(channelId: here, userId: id(1), account: account, store: store)
        messages.reactions.wait = { _ in }
        messages.reactions.tooltipChanged = { [unowned self] message, pill in
            tooltips.append("\(message.rawValue) \(pill.unicode ?? "custom")")
        }
        return messages
    }

    func move(_ messages: MessageListModel, to shown: MessageWindow, _ events: StoreEvent...) {
        store.update { $0.windows[here] = shown }
        messages.apply(EventBatch(events))
    }

    // A page that replaces the window names none of its rows, and a reaction to a message no
    // window holds changes no row: Ann took hers back and Bo reacted while the jump was away.
    @Test
    func aMessageAJumpTookAwayComesBackWithoutItsOldNames() async throws {
        store.update { $0.show(message(50, in: 11), message(100, in: 11)) }
        react(reaction("👍", 1))
        people("Ann")
        let list = self.listing(window([100]))
        list.reactions.pointerEntered(try pill("👍"), on: try #require(list.rows.last))
        try await eventually { self.tooltips == ["100 👍"] }

        move(
            list, to: window([50], latest: false), .messagesCleared(channelId: here),
            .messagesLoaded(channelId: here, first: id(50), last: id(50)))
        people("Bo")
        move(
            list, to: window([100]), .messagesCleared(channelId: here),
            .messagesLoaded(channelId: here, first: it, last: it))

        let back = try #require(list.rows.first { $0.message.id == it })
        let shown = try pill("👍")
        let words = list.reactions.tooltip(of: shown, on: back)
        #expect(words == "\(shown.name) reacted by 1 person")
        list.reactions.pointerEntered(shown, on: back)
        try await eventually { self.tooltips.count == 2 }
        let asked = list.reactions.tooltip(of: shown, on: back)
        #expect(asked == "\(shown.name) reacted by Bo")
    }

    // Older pages trim the newest rows away; the newer page that brings one back names no row.
    @Test
    func aMessageScrolledAwayComesBackWithoutItsOldNames() async throws {
        store.update { $0.show(message(80, in: 11), message(90, in: 11), message(100, in: 11)) }
        react(reaction("👍", 1))
        people("Ann")
        let list = self.listing(window([90, 100]))
        list.reactions.pointerEntered(try pill("👍"), on: try #require(list.rows.last))
        try await eventually { self.tooltips == ["100 👍"] }

        move(
            list, to: window([80, 90], latest: false),
            .messagesLoaded(channelId: here, first: id(80), last: id(80)),
            .messagesTrimmed(channelId: here, first: id(80), last: id(90)))
        people("Bo")
        move(
            list, to: window([90, 100]), .messagesLoaded(channelId: here, first: it, last: it),
            .messagesTrimmed(channelId: here, first: id(90), last: it))

        let back = try #require(list.rows.first { $0.message.id == it })
        let shown = try pill("👍")
        let words = list.reactions.tooltip(of: shown, on: back)
        #expect(words == "\(shown.name) reacted by 1 person")
    }

    // The store dropped the channel's window, the one it viewed least recently, with every row.
    @Test
    func aMessageWhoseWindowWentComesBackWithoutItsOldNames() async throws {
        store.update { $0.show(message(100, in: 11)) }
        react(reaction("👍", 1))
        people("Ann")
        let list = self.listing(window([100]))
        list.reactions.pointerEntered(try pill("👍"), on: try #require(list.rows.last))
        try await eventually { self.tooltips == ["100 👍"] }

        store.update { $0.windows[here] = nil }
        list.apply(EventBatch([.messagesCleared(channelId: here)]))
        #expect(list.rows.isEmpty)
        people("Bo")
        move(list, to: window([100]), .messagesLoaded(channelId: here, first: it, last: it))

        let back = try #require(list.rows.first { $0.message.id == it })
        let shown = try pill("👍")
        let words = list.reactions.tooltip(of: shown, on: back)
        #expect(words == "\(shown.name) reacted by 1 person")
    }

    @Test
    func aRowThatLeavesTheListEndsThePointersWait() async throws {
        store.update { $0.show(message(50, in: 11), message(100, in: 11)) }
        react(reaction("👍", 1))
        react(reaction("🎉", 1), on: 50)
        people("Ann")
        people("Cy", emoji: "🎉")
        let list = self.listing(window([100]))
        list.reactions.wait = { [rests] _ in
            guard await rests.next() != nil else {
                throw CancellationError()
            }
        }
        list.reactions.pointerEntered(try pill("👍"), on: try #require(list.rows.last))
        await rests.pulled(1)

        move(
            list, to: window([50], latest: false), .messagesCleared(channelId: here),
            .messagesLoaded(channelId: here, first: id(50), last: id(50)))
        rests.send(())
        list.reactions.pointerEntered(ReactionPill(reaction("🎉", 1)), on: try #require(list.rows.first))

        try await eventually { !self.tooltips.isEmpty }
        #expect(tooltips == ["50 🎉"])
    }

    @Test
    func namesThatArriveAfterTheRowLeftTheListArentKept() async throws {
        store.update { $0.show(message(50, in: 11), message(100, in: 11)) }
        react(reaction("👍", 1))
        react(reaction("🎉", 1), on: 50)
        people("Ann")
        people("Cy", emoji: "🎉")
        account.holdReactors.withLock { $0 = true }
        let list = self.listing(window([100]))
        list.reactions.pointerEntered(try pill("👍"), on: try #require(list.rows.last))
        await account.reactorReplies.pulled(1)

        move(
            list, to: window([50], latest: false), .messagesCleared(channelId: here),
            .messagesLoaded(channelId: here, first: id(50), last: id(50)))
        account.reactorReplies.send(())
        list.reactions.pointerEntered(ReactionPill(reaction("🎉", 1)), on: try #require(list.rows.first))
        await account.reactorReplies.pulled(2)
        account.reactorReplies.send(())

        try await eventually { self.tooltips.contains("50 🎉") }
        #expect(tooltips == ["50 🎉"])
    }

    @Test
    func aNewSessionDropsEveryName() async throws {
        react(reaction("👍", 1))
        people("Ann")
        let model = model()
        model.pointerEntered(try pill("👍"), on: row())
        try await eventually { self.tooltips.count == 1 }

        model.apply(EventBatch([.ready]))

        #expect(model.tooltip(of: try pill("👍"), on: row()) == ":thumbsup: reacted by 1 person")
    }

    @Test
    func aPointerThatLeavesBeforeTheDelayAsksNothing() async throws {
        react(reaction("👍", 1), reaction("🎉", 1))
        people("Ann")
        people("Cy", emoji: "🎉")
        let model = resting()

        model.pointerEntered(try pill("👍"), on: row())
        await rests.pulled(1)
        model.pointerLeft()
        rests.send(())
        model.pointerEntered(try pill("🎉"), on: row())

        try await eventually { !self.tooltips.isEmpty }
        #expect(tooltips == ["100 🎉"])
        #expect(calls == [.reactors(here, it, "🎉", .normal, after: nil, limit: 3)])
    }

    // The pill it waits for may have changed or gone.
    @Test
    func aChangeWhileThePointerRestsEndsItsWait() async throws {
        react(reaction("👍", 1), reaction("🎉", 1))
        people("Ann")
        people("Cy", emoji: "🎉")
        let model = resting()

        model.pointerEntered(try pill("👍"), on: row())
        await rests.pulled(1)
        model.apply(EventBatch([.messageReactionsChanged(channelId: here, messageId: it)]))
        rests.send(())
        model.pointerEntered(try pill("🎉"), on: row())

        try await eventually { !self.tooltips.isEmpty }
        #expect(tooltips == ["100 🎉"])
        #expect(calls == [.reactors(here, it, "🎉", .normal, after: nil, limit: 3)])
    }

    @Test
    func namesThatArriveAfterTheReactionsChangedArentKept() async throws {
        react(reaction("👍", 1))
        people("Ann")
        account.holdReactors.withLock { $0 = true }
        let model = model()
        model.pointerEntered(try pill("👍"), on: row())
        await account.reactorReplies.pulled(1)

        model.apply(EventBatch([.messageReactionsChanged(channelId: here, messageId: it)]))
        account.reactorReplies.send(())
        react(reaction("👍", 1), on: 101)
        model.pointerEntered(try pill("👍"), on: row(101))
        await account.reactorReplies.pulled(2)
        account.reactorReplies.send(())

        try await eventually { self.tooltips.contains("101 👍") }
        #expect(tooltips == ["101 👍"])
        #expect(model.tooltip(of: try pill("👍"), on: row()) == ":thumbsup: reacted by 1 person")
    }

    // The first ask goes on to the super reactions after the second began: its pulls tell
    // where each is.
    @Test
    func namesAskedBeforeAChangeNeverTakeThePlaceOfThoseAskedAfterIt() async throws {
        react(reaction("👍", 1, burst: 1))
        people("Ann")
        people("Cy", kind: .burst, startingAt: 3)
        account.holdReactors.withLock { $0 = true }
        let model = model()
        model.pointerEntered(try pill("👍"), on: row())
        await account.reactorReplies.pulled(1)

        model.apply(EventBatch([.messageReactionsChanged(channelId: here, messageId: it)]))
        model.pointerLeft()
        model.pointerEntered(try pill("👍"), on: row())
        await account.reactorReplies.pulled(2)
        account.reactorReplies.send(())
        await account.reactorReplies.pulled(3)
        people("Bo")
        account.reactorReplies.send(())
        await account.reactorReplies.pulled(4)
        account.reactorReplies.send(())
        account.reactorReplies.send(())

        try await eventually {
            (try? self.pill("👍")).map { model.tooltip(of: $0, on: self.row()) }
                == ":thumbsup: reacted by Bo and Cy"
        }
        #expect(tooltips == ["100 👍"])
    }

    @Test
    func namesAreKeptForAsManyPillsAsTheCapOnly() async throws {
        let cap = UInt64(ReactionsModel.namesKept)
        people("Ann")
        let model = model()
        let rows = (0...cap).map { MessageListModel.Row(id: id(200 + $0), message: message(200 + $0, in: 11)) }
        let shown = ReactionPill(reaction("👍", 1))
        for (index, row) in rows.enumerated() {
            model.pointerEntered(shown, on: row)
            try await eventually { self.tooltips.count == index + 1 }
        }
        store.log.forget()

        #expect(model.tooltip(of: shown, on: rows[0]) == ":thumbsup: reacted by 1 person", "the oldest went")
        #expect(model.tooltip(of: shown, on: rows[1]) == ":thumbsup: reacted by Ann")
        model.pointerEntered(shown, on: try #require(rows.last))
        model.pointerEntered(shown, on: rows[0])
        try await eventually { self.tooltips.count == rows.count + 1 }
        #expect(calls == [.reactors(here, id(200), "👍", .normal, after: nil, limit: 3)])
    }

    @Test
    func reactionsInAnotherChannelKeepCachedTooltipNamesHere() async throws {
        react(reaction("👍", 1))
        people("Ann")
        let model = model()
        model.pointerEntered(try pill("👍"), on: row())
        try await eventually { !self.tooltips.isEmpty }
        #expect(model.tooltip(of: try pill("👍"), on: row()) == ":thumbsup: reacted by Ann")

        model.apply(
            EventBatch([.messageReactionsChanged(channelId: id(99), messageId: it)]),
            channelId: here)

        #expect(model.tooltip(of: try pill("👍"), on: row()) == ":thumbsup: reacted by Ann")
    }
}
