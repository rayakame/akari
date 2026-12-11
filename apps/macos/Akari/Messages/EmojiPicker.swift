import AkariKit
import AppKit

/// The emoji picker for reacting to a message, as a panel beside what opened it in the session
/// window's `ChildWindows` (key, over a clear shield: a press outside or Escape closes it).
@MainActor
final class EmojiPickerPresenter {
    /// Which side of its opener the picker stands on; its top is the opener's.
    enum Side {
        case left, right
    }

    static let gap: CGFloat = 8
    static let margin: CGFloat = 8

    let windows = ChildWindows(keyable: true)
    private(set) var model: EmojiPickerModel?
    private(set) var view: EmojiPickerView?
    /// The picker closed, however.
    var onClose: () -> Void = {}

    init() {
        windows.label = EmojiPickerModel.label
        windows.onClose = { [weak self] in self?.close() }
    }

    /// Shows `model` beside `anchor` (`window`'s coordinates), in place of a picker already open.
    func show(
        _ model: EmojiPickerModel, beside anchor: NSRect, on side: Side, in window: NSWindow,
        images: ImageCache?, motion: MotionPolicy
    ) {
        if let shown = self.model, shown !== model {
            shown.onClose = {}
            shown.close()
        }
        self.model = model
        model.onClose = { [weak self, weak model] in
            guard let self, let model, self.model === model else {
                return
            }
            self.finish()
        }
        let view = EmojiPickerView(model: model, notifications: windows.focus.notifications)
        view.images = images
        view.motion = motion
        view.isKey = { [weak view] in view?.window?.isKeyWindow == true && NSApp.isActive }
        self.view = view
        let frame = Self.frame(
            beside: window.convertToScreen(anchor), on: side, size: EmojiPickerView.size, in: window.frame)
        windows.show(view, at: frame, in: window, dimmed: false)
        // Laid out at once: the grid reveals its selection and the pointer finds its cells.
        view.layoutSubtreeIfNeeded()
        windows.panel?.makeFirstResponder(view.field.text)
    }

    /// Escape, a press outside, the list going.
    func close() {
        guard let model else {
            return
        }
        if model.isOpen {
            model.close()
        } else {
            finish()
        }
    }

    private func finish() {
        model = nil
        view = nil
        windows.tearDown(refocus: true)
        onClose()
    }

    /// The picker's frame beside `anchor` (both on the screen), its top at the anchor's, inside
    /// `bounds` by the margin: on the other side where `side` has no room.
    static func frame(beside anchor: NSRect, on side: Side, size: NSSize, in bounds: NSRect) -> NSRect {
        let left = anchor.minX - gap - size.width
        let right = anchor.maxX + gap
        let leftFits = left >= bounds.minX + margin
        let rightFits = right + size.width <= bounds.maxX - margin
        var x: CGFloat
        switch side {
        case .left: x = leftFits || !rightFits ? left : right
        case .right: x = rightFits || !leftFits ? right : left
        }
        x = min(max(x, bounds.minX + margin), bounds.maxX - margin - size.width)
        let y = min(max(anchor.maxY - size.height, bounds.minY + margin), bounds.maxY - margin - size.height)
        return NSRect(x: x.rounded(), y: y.rounded(), width: size.width, height: size.height)
    }
}

/// The picker: the search field and the skin tone's hand over everything, the sections' strip on
/// the left, the grid with its sticky header, and the footer naming the selected emoji. It follows
/// its model's changes; the arrow keys and Enter reach it through the field, which keeps the
/// keyboard's focus.
final class EmojiPickerView: NSView {
    static let size = NSSize(
        width: EmojiStripView.width + EmojiGridLayout.width + EmojiGridLayout.inset,
        height: header + 340 + footer)
    static let header: CGFloat = 52
    static let footer: CGFloat = 48
    /// Akari's words where a search found nothing.
    static let nothingFound = "No emoji match your search"

    let model: EmojiPickerModel
    let field = PickerSearchField()
    let toneButton = SkinToneButton()
    let toneList = SkinToneListView()
    let toneShield = ToneShield()
    let strip = EmojiStripView()
    let scrollView = NSScrollView()
    let grid = EmojiGridView()
    let sticky = PinnedHeaderView()
    let stickyTitle = EmojiGridView.makeTitle()
    let footerView = EmojiFooterView()
    let empty = NSTextField(labelWithString: EmojiPickerView.nothingFound)
    private let headerLine = NSView()
    private let footerLine = NSView()
    private let stickyBand = FlippedView()
    var images: ImageCache? {
        didSet {
            grid.images = images
            strip.images = images
            footerView.images = images
        }
    }
    var motion = MotionPolicy.default {
        didSet {
            grid.motion = motion
            footerView.motion = motion
            updateAnimation()
        }
    }
    /// The picker's window is key and the app active: custom emoji may play.
    var isKey: () -> Bool = { false } {
        didSet {
            grid.isKey = isKey
            footerView.isKey = isKey
        }
    }
    /// Shift at a key press, for Enter.
    var modifiers: () -> NSEvent.ModifierFlags = { NSApp.currentEvent?.modifierFlags ?? [] }
    var refuse: () -> Void = { NSSound.beep() }
    nonisolated(unsafe) private let notifications: NotificationCenter
    nonisolated(unsafe) private var boundsObserver: NSObjectProtocol?
    nonisolated(unsafe) private var windowObservers: [NSObjectProtocol] = []

    init(model: EmojiPickerModel, notifications: NotificationCenter = .default) {
        self.model = model
        self.notifications = notifications
        super.init(frame: NSRect(origin: .zero, size: Self.size))
        wantsLayer = true
        layer?.cornerRadius = 8
        layer?.borderWidth = 1
        layer?.masksToBounds = true
        setAccessibilityElement(true)
        setAccessibilityRole(.group)
        setAccessibilityLabel(EmojiPickerModel.label)
        field.placeholder = EmojiPickerModel.placeholder
        field.text.setAccessibilityLabel(EmojiPickerModel.searchLabel)
        field.onChange = { [weak self] text in self?.model.search(text) }
        field.onCommand = { [weak self] command in self?.perform(command) ?? false }
        model.onRefused = { [weak self] in self?.refuse() }
        strip.onJump = { [weak self] kind in self?.model.jump(to: kind) }
        toneButton.target = self
        toneButton.action = #selector(toneButtonClicked)
        toneList.onChoose = { [weak self] tone in self?.model.chooseTone(tone) }
        toneShield.onPress = { [weak self] in self?.model.closeTones() }
        toneShield.scrollTarget = scrollView
        scrollView.drawsBackground = false
        scrollView.hasVerticalScroller = true
        scrollView.autohidesScrollers = true
        scrollView.hasHorizontalScroller = false
        scrollView.horizontalScrollElasticity = .none
        scrollView.documentView = grid
        scrollView.contentView.postsBoundsChangedNotifications = true
        boundsObserver = NotificationCenter.default.addObserver(
            forName: NSView.boundsDidChangeNotification, object: scrollView.contentView, queue: nil
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.grid.tile() }
        }
        grid.onPoint = { [weak self] position in self?.model.select(position) }
        grid.onClick = { [weak self] position, shift in self?.model.pick(position, keepOpen: shift) }
        grid.onTop = { [weak self] top in self?.showTop(top) }
        sticky.wantsLayer = true
        sticky.layer?.masksToBounds = true
        stickyBand.wantsLayer = true
        stickyBand.addSubview(stickyTitle)
        sticky.addSubview(stickyBand)
        empty.font = .systemFont(ofSize: TypeScale.size(14))
        empty.textColor = Palette.textMuted
        empty.alignment = .center
        empty.isHidden = true
        for line in [headerLine, footerLine] {
            line.wantsLayer = true
        }
        for view in [
            strip, scrollView, sticky, empty, footerView, headerLine, footerLine, field, toneButton, toneShield,
            toneList,
        ] as [NSView] {
            addSubview(view)
        }
        model.onChange = { [weak self] change in self?.apply(change) }
        apply(.sections(fromTop: true))
        apply(.tones)
        updateColors()
    }

    required init?(coder: NSCoder) {
        nil
    }

    deinit {
        if let boundsObserver {
            NotificationCenter.default.removeObserver(boundsObserver)
        }
        windowObservers.forEach(notifications.removeObserver)
    }

    override var isFlipped: Bool { true }

    override func layout() {
        super.layout()
        let width = bounds.width
        let body = Self.header
        let hand = SkinToneButton.side
        field.frame = NSRect(x: 12, y: 10, width: width - 24 - hand - 8, height: 32)
        toneButton.frame = NSRect(x: width - 12 - hand, y: 10, width: hand, height: hand)
        toneList.frame = NSRect(
            x: toneButton.frame.minX - 1, y: toneButton.frame.minY - 1, width: hand + 2,
            height: CGFloat(SkinToneListView.count) * hand + 2)
        toneShield.frame = bounds
        headerLine.frame = NSRect(x: 0, y: body - 1, width: width, height: 1)
        strip.frame = NSRect(x: 0, y: body, width: EmojiStripView.width, height: max(0, bounds.height - body))
        let gridX = EmojiStripView.width
        let gridHeight = max(0, bounds.height - body - Self.footer)
        scrollView.frame = NSRect(x: gridX, y: body, width: width - gridX, height: gridHeight)
        grid.frame.size.width = scrollView.contentSize.width
        sticky.frame = NSRect(x: gridX, y: body, width: EmojiGridLayout.width, height: EmojiGridLayout.header)
        stickyBand.frame.size = sticky.bounds.size
        stickyTitle.frame = EmojiGridView.titleFrame(in: sticky.bounds)
        footerLine.frame = NSRect(x: gridX, y: bounds.height - Self.footer, width: width - gridX, height: 1)
        footerView.frame = NSRect(
            x: gridX, y: bounds.height - Self.footer + 1, width: width - gridX, height: Self.footer - 1)
        let emptyHeight = empty.fittingSize.height
        empty.frame = NSRect(
            x: gridX + 16, y: body + (gridHeight - emptyHeight) / 2, width: width - gridX - 32,
            height: emptyHeight)
        grid.tile()
    }

    // MARK: The model's changes

    private func apply(_ change: EmojiPickerModel.Change) {
        if model.query.isEmpty, !field.text.stringValue.isEmpty {
            field.clear()
        }
        switch change {
        case .sections(let fromTop):
            strip.show(model.browsingSections)
            grid.show(model.sections, selection: model.selection, fromTop: fromTop)
            empty.isHidden = !model.foundNothing
            footerView.show(model.selected, detail: model.selected.flatMap(model.detail(of:)))
        case .selection(let reveal):
            grid.select(model.selection)
            if let selection = model.selection {
                grid.reveal(selection, reveal)
            }
            footerView.show(model.selected, detail: model.selected.flatMap(model.detail(of:)))
        case .tones:
            toneButton.show(glyph: model.toneGlyph, label: model.toneButtonLabel)
            toneList.isHidden = !model.isChoosingTone
            toneShield.isHidden = !model.isChoosingTone
            if model.isChoosingTone {
                toneList.show(model.toneChoices, highlight: model.toneHighlight)
            }
        }
    }

    @objc private func toneButtonClicked() {
        model.openTones()
    }

    private func showTop(_ top: (section: Int, offset: CGFloat)?) {
        let searching = model.sections.first?.kind == .results
        sticky.isHidden = top == nil
        if let top {
            stickyTitle.stringValue = grid.sections[top.section].title
            stickyBand.frame.origin.y = top.offset
        }
        strip.light(searching ? nil : top?.section)
    }

    // The field's arrow keys and Enter: the grid's, as in the official picker, or the open skin
    // tone list's.
    private func perform(_ command: Selector) -> Bool {
        if model.isChoosingTone {
            return performInTones(command)
        }
        switch command {
        case #selector(NSResponder.moveUp(_:)), #selector(NSResponder.moveUpAndModifySelection(_:)):
            model.move(.up)
        case #selector(NSResponder.moveDown(_:)), #selector(NSResponder.moveDownAndModifySelection(_:)):
            model.move(.down)
        case #selector(NSResponder.moveLeft(_:)), #selector(NSResponder.moveLeftAndModifySelection(_:)):
            model.move(.left)
        case #selector(NSResponder.moveRight(_:)), #selector(NSResponder.moveRightAndModifySelection(_:)):
            model.move(.right)
        case #selector(NSResponder.insertNewline(_:)), #selector(NSResponder.insertNewlineIgnoringFieldEditor(_:)):
            model.pick(keepOpen: modifiers().contains(.shift))
        case #selector(NSResponder.cancelOperation(_:)): model.close()
        default: return false
        }
        return true
    }

    private func performInTones(_ command: Selector) -> Bool {
        switch command {
        case #selector(NSResponder.moveUp(_:)), #selector(NSResponder.moveUpAndModifySelection(_:)):
            model.moveTone(.up)
        case #selector(NSResponder.moveDown(_:)), #selector(NSResponder.moveDownAndModifySelection(_:)):
            model.moveTone(.down)
        case #selector(NSResponder.moveLeft(_:)), #selector(NSResponder.moveLeftAndModifySelection(_:)),
            #selector(NSResponder.moveRight(_:)), #selector(NSResponder.moveRightAndModifySelection(_:)):
            break
        case #selector(NSResponder.insertNewline(_:)), #selector(NSResponder.insertNewlineIgnoringFieldEditor(_:)):
            model.chooseHighlightedTone()
        case #selector(NSResponder.cancelOperation(_:)): model.closeTones()
        default: return false
        }
        return true
    }

    func updateAnimation() {
        grid.updateAnimation()
        footerView.updateAnimation()
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        windowObservers.forEach(notifications.removeObserver)
        windowObservers.removeAll()
        guard let window else {
            return
        }
        for name in [NSWindow.didBecomeKeyNotification, NSWindow.didResignKeyNotification] {
            windowObservers.append(
                notifications.addObserver(forName: name, object: window, queue: nil) { [weak self] _ in
                    MainActor.assumeIsolated { self?.updateAnimation() }
                })
        }
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        updateColors()
    }

    private func updateColors() {
        effectiveAppearance.performAsCurrentDrawingAppearance {
            layer?.backgroundColor = Palette.surfaceHigh.cgColor
            layer?.borderColor = Palette.borderSubtle.cgColor
            stickyBand.layer?.backgroundColor = Palette.surfaceHigh.cgColor
            headerLine.layer?.backgroundColor = Palette.borderMuted.cgColor
            footerLine.layer?.backgroundColor = Palette.borderMuted.cgColor
        }
    }
}

/// The picker's search field: the magnifier, the text, and the X that clears it. It keeps the
/// keyboard's focus for the whole picker.
final class PickerSearchField: NSView, NSTextFieldDelegate {
    let text = NSTextField()
    let clearButton = NSButton()
    private let glass = NSImageView()
    var onChange: (String) -> Void = { _ in }
    /// A key's command (the arrows, Enter); `true` when it was taken.
    var onCommand: (Selector) -> Bool = { _ in false }
    var placeholder = "" {
        didSet {
            text.placeholderAttributedString = NSAttributedString(
                string: placeholder,
                attributes: [.foregroundColor: Palette.textMuted, .font: Self.font])
            text.setAccessibilityPlaceholderValue(placeholder)
        }
    }

    static var font: NSFont { .systemFont(ofSize: TypeScale.size(14)) }

    init() {
        super.init(frame: .zero)
        wantsLayer = true
        layer?.cornerRadius = 8
        layer?.borderWidth = 1
        glass.image = NSImage(systemSymbolName: "magnifyingglass", accessibilityDescription: nil)?
            .withSymbolConfiguration(.init(pointSize: 12, weight: .semibold))
        glass.contentTintColor = Palette.interactiveTextActive
        text.isBordered = false
        text.drawsBackground = false
        text.focusRingType = .none
        text.font = Self.font
        text.textColor = Palette.textDefault
        text.cell?.isScrollable = true
        text.cell?.wraps = false
        text.delegate = self
        clearButton.isBordered = false
        clearButton.title = ""
        clearButton.image = NSImage(systemSymbolName: "xmark.circle.fill", accessibilityDescription: nil)?
            .withSymbolConfiguration(.init(pointSize: 12, weight: .regular))
        clearButton.contentTintColor = Palette.interactiveText
        clearButton.refusesFirstResponder = true
        clearButton.setAccessibilityLabel("Clear")
        clearButton.target = self
        clearButton.action = #selector(clearClicked)
        clearButton.isHidden = true
        for view in [glass, text, clearButton] as [NSView] {
            addSubview(view)
        }
        updateColors()
    }

    required init?(coder: NSCoder) {
        nil
    }

    override var isFlipped: Bool { true }

    override func layout() {
        super.layout()
        glass.frame = NSRect(x: 10, y: (bounds.height - 16) / 2, width: 16, height: 16)
        let height = text.fittingSize.height
        text.frame = NSRect(
            x: 32, y: ((bounds.height - height) / 2).rounded(), width: bounds.width - 32 - 30, height: height)
        clearButton.frame = NSRect(x: bounds.width - 26, y: (bounds.height - 18) / 2, width: 18, height: 18)
    }

    /// Without `onChange`.
    func clear() {
        text.stringValue = ""
        clearButton.isHidden = true
    }

    @objc private func clearClicked() {
        clear()
        onChange("")
        window?.makeFirstResponder(text)
    }

    func controlTextDidChange(_ notification: Notification) {
        clearButton.isHidden = text.stringValue.isEmpty
        onChange(text.stringValue)
    }

    func control(_ control: NSControl, textView: NSTextView, doCommandBy commandSelector: Selector) -> Bool {
        onCommand(commandSelector)
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        updateColors()
    }

    private func updateColors() {
        effectiveAppearance.performAsCurrentDrawingAppearance {
            layer?.backgroundColor = Palette.inputBackground.cgColor
            layer?.borderColor = Palette.borderSubtle.cgColor
        }
    }
}

/// Under the grid: the selected emoji large, its `:name:`, and why it is locked or which server
/// it is from.
final class EmojiFooterView: NSView {
    static let emoji: CGFloat = 28

    let glyph = EmojiGlyphView()
    let picture = ImageLayerView()
    let name = NSTextField(labelWithString: "")
    let detail = NSTextField(labelWithString: "")
    private(set) var item: EmojiPickerModel.Item?
    var images: ImageCache? {
        get { picture.images }
        set { picture.images = newValue }
    }
    var motion = MotionPolicy.default
    var isKey: () -> Bool = { false }

    init() {
        super.init(frame: .zero)
        picture.fit = .contain
        picture.placeholder = .none
        name.font = .systemFont(ofSize: TypeScale.size(14), weight: .semibold)
        name.textColor = Palette.textStrong
        detail.font = .systemFont(ofSize: TypeScale.size(12))
        detail.textColor = Palette.textMuted
        for label in [name, detail] {
            label.lineBreakMode = .byTruncatingTail
        }
        for view in [glyph, picture, name, detail] as [NSView] {
            addSubview(view)
        }
        setAccessibilityElement(false)
    }

    required init?(coder: NSCoder) {
        nil
    }

    override var isFlipped: Bool { true }

    func show(_ item: EmojiPickerModel.Item?, detail text: String?) {
        self.item = item
        name.stringValue = item?.name ?? ""
        detail.stringValue = text ?? ""
        detail.isHidden = text == nil
        if let key = item?.key {
            glyph.isHidden = true
            picture.isHidden = false
            picture.fallbackText = item?.name
            picture.show(ImageLayerView.Content(key: key))
        } else {
            picture.show(nil)
            picture.isHidden = true
            glyph.isHidden = item == nil
            glyph.emoji = item?.glyph ?? ""
        }
        updateAnimation()
        needsLayout = true
    }

    func updateAnimation() {
        picture.animates =
            item?.animated == true
            && motion.plays(.emoji, MotionPolicy.Context(windowKey: isKey(), appActive: isKey(), hovered: true))
    }

    override func layout() {
        super.layout()
        let box = NSRect(x: 12, y: (bounds.height - Self.emoji) / 2, width: Self.emoji, height: Self.emoji)
        glyph.frame = box
        picture.frame = box
        let x = box.maxX + 12
        let width = bounds.width - x - 12
        let nameHeight = name.fittingSize.height
        let detailHeight = detail.isHidden ? 0 : detail.fittingSize.height
        let top = ((bounds.height - nameHeight - detailHeight) / 2).rounded()
        name.frame = NSRect(x: x, y: top, width: width, height: nameHeight)
        detail.frame = NSRect(x: x, y: top + nameHeight, width: width, height: detailHeight)
    }
}

final class FlippedView: NSView {
    override var isFlipped: Bool { true }
}

// It lies over the grid, whose wheel and pointer it must not take.
final class PinnedHeaderView: NSView {
    override var isFlipped: Bool { true }

    override func hitTest(_ point: NSPoint) -> NSView? {
        nil
    }
}

/// The skin tone's hand right of the search field: 👏 in the user's tone, which opens the list of
/// tones. No tooltip, as in the official client.
final class SkinToneButton: NSButton {
    static let side: CGFloat = 32
    static let emoji: CGFloat = 24

    let glyph = EmojiGlyphView()
    private var isHovered = false {
        didSet {
            if isHovered != oldValue {
                updateColors()
            }
        }
    }
    private var area: NSTrackingArea?

    init() {
        super.init(frame: .zero)
        isBordered = false
        title = ""
        refusesFirstResponder = true
        (cell as? NSButtonCell)?.highlightsBy = []
        wantsLayer = true
        layer?.cornerRadius = 8
        setAccessibilityRole(.button)
        addSubview(glyph)
    }

    required init?(coder: NSCoder) {
        nil
    }

    override var isFlipped: Bool { true }

    func show(glyph emoji: String, label: String) {
        glyph.emoji = emoji
        setAccessibilityLabel(label)
    }

    override func layout() {
        super.layout()
        let emoji = SkinToneButton.emoji
        glyph.frame = NSRect(
            x: (bounds.width - emoji) / 2, y: (bounds.height - emoji) / 2, width: emoji, height: emoji)
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let area {
            removeTrackingArea(area)
        }
        let area = NSTrackingArea(
            rect: .zero, options: [.mouseEnteredAndExited, .cursorUpdate, .activeInKeyWindow, .inVisibleRect],
            owner: self)
        addTrackingArea(area)
        self.area = area
    }

    override func mouseEntered(with event: NSEvent) { isHovered = true }
    override func mouseExited(with event: NSEvent) { isHovered = false }
    override func cursorUpdate(with event: NSEvent) { NSCursor.pointingHand.set() }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        updateColors()
    }

    private func updateColors() {
        effectiveAppearance.performAsCurrentDrawingAppearance {
            layer?.backgroundColor = isHovered ? Palette.hoverBackground.cgColor : nil
        }
    }
}

/// The skin tones over the hand, the current one first: a click or Return chooses one.
final class SkinToneListView: NSView {
    static let count = 6

    private(set) var choices: [SkinToneChoiceView] = []
    var onChoose: (SkinTone) -> Void = { _ in }

    init() {
        super.init(frame: .zero)
        wantsLayer = true
        layer?.cornerRadius = 8
        layer?.borderWidth = 1
        isHidden = true
        setAccessibilityElement(true)
        setAccessibilityRole(.list)
        updateColors()
    }

    required init?(coder: NSCoder) {
        nil
    }

    override var isFlipped: Bool { true }

    func show(_ tones: [EmojiPickerModel.ToneChoice], highlight: Int?) {
        if choices.map(\.choice) != tones {
            choices.forEach { $0.removeFromSuperview() }
            choices = tones.enumerated().map { index, choice in
                let view = SkinToneChoiceView(choice, current: index == 0)
                view.target = self
                view.action = #selector(chose(_:))
                addSubview(view)
                return view
            }
            setAccessibilityChildren(choices)
            needsLayout = true
        }
        for (index, view) in choices.enumerated() {
            view.isLit = index == highlight
        }
    }

    @objc private func chose(_ sender: SkinToneChoiceView) {
        onChoose(sender.choice.tone)
    }

    override func layout() {
        super.layout()
        let side = SkinToneButton.side
        for (index, view) in choices.enumerated() {
            view.frame = NSRect(x: 1, y: 1 + CGFloat(index) * side, width: side, height: side)
        }
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        updateColors()
    }

    private func updateColors() {
        effectiveAppearance.performAsCurrentDrawingAppearance {
            layer?.backgroundColor = Palette.surfaceHigher.cgColor
            layer?.borderColor = Palette.borderSubtle.cgColor
        }
    }
}

/// One tone in the list: 👏 in it, lit under the pointer and where the keys are.
final class SkinToneChoiceView: NSButton {
    let choice: EmojiPickerModel.ToneChoice
    let glyph = EmojiGlyphView()
    var isLit = false {
        didSet {
            if isLit != oldValue {
                updateColors()
            }
        }
    }
    private var isHovered = false {
        didSet {
            if isHovered != oldValue {
                updateColors()
            }
        }
    }
    private var area: NSTrackingArea?

    init(_ choice: EmojiPickerModel.ToneChoice, current: Bool) {
        self.choice = choice
        super.init(frame: .zero)
        isBordered = false
        title = ""
        refusesFirstResponder = true
        (cell as? NSButtonCell)?.highlightsBy = []
        wantsLayer = true
        layer?.cornerRadius = 6
        glyph.emoji = choice.glyph
        addSubview(glyph)
        setAccessibilityRole(.button)
        setAccessibilityLabel(choice.label)
        setAccessibilitySelected(current)
        updateColors()
    }

    required init?(coder: NSCoder) {
        nil
    }

    override var isFlipped: Bool { true }

    override func layout() {
        super.layout()
        let emoji = SkinToneButton.emoji
        glyph.frame = NSRect(
            x: (bounds.width - emoji) / 2, y: (bounds.height - emoji) / 2, width: emoji, height: emoji)
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let area {
            removeTrackingArea(area)
        }
        let area = NSTrackingArea(
            rect: .zero, options: [.mouseEnteredAndExited, .cursorUpdate, .activeInKeyWindow, .inVisibleRect],
            owner: self)
        addTrackingArea(area)
        self.area = area
    }

    override func mouseEntered(with event: NSEvent) { isHovered = true }
    override func mouseExited(with event: NSEvent) { isHovered = false }
    override func cursorUpdate(with event: NSEvent) { NSCursor.pointingHand.set() }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        updateColors()
    }

    private func updateColors() {
        effectiveAppearance.performAsCurrentDrawingAppearance {
            layer?.backgroundColor = isLit || isHovered ? Palette.hoverBackground.cgColor : nil
        }
    }
}

// Under the open list: a press anywhere else in the picker only closes the list, as Akari's
// popovers do; the wheel still scrolls the grid.
final class ToneShield: NSView {
    var onPress: () -> Void = {}
    weak var scrollTarget: NSView?

    override init(frame: NSRect) {
        super.init(frame: frame)
        isHidden = true
    }

    required init?(coder: NSCoder) {
        nil
    }

    override func mouseDown(with event: NSEvent) {
        onPress()
    }

    override func scrollWheel(with event: NSEvent) {
        scrollTarget?.scrollWheel(with: event)
    }
}
