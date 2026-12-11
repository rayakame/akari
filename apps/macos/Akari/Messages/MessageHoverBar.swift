import AkariKit
import AppKit

/// The buttons over a hovered message, as the official client's hover bar: one view for the
/// whole list, placed and lit by the table's controller.
final class MessageHoverBar: NSView {
    static let height: CGFloat = 34
    // The border and the padding inside it.
    static let padding: CGFloat = 3
    /// From the row's right edge to the bar's.
    static let trailing: CGFloat = 14
    /// How far the bar's top lies above its row's box; less over a group's first message.
    static let overhang: CGFloat = 25
    static let headerOverhang: CGFloat = 16
    static let label = "Message Actions"

    // After the quick reactions: Discord's 1 × 24 line with 4 on each side.
    static let separatorWidth: CGFloat = 9

    private(set) var items: [MessageActionItem] = []
    private(set) var buttons: [HoverBarButton] = []
    /// The emoji before the buttons, each a reaction in one click.
    private(set) var quick: [QuickReaction] = []
    private(set) var quickButtons: [QuickReactionButton] = []
    let separator = NSView()
    /// Custom quick reactions' images.
    var images: ImageCache? {
        didSet {
            if images !== oldValue {
                quickButtons.forEach { $0.picture.images = images }
            }
        }
    }
    /// A button's click, with the button.
    var onAction: (MessageAction, HoverBarButton) -> Void = { _, _ in }
    var onQuick: (QuickReaction) -> Void = { _ in }

    /// The pointer is over the bar: the stronger border and shadow.
    var isPointerInside = false {
        didSet {
            if isPointerInside != oldValue {
                updateColors(animated: true)
            }
        }
    }

    /// A button's press began (`true`) or ended, with a click or without one.
    var onPress: (Bool) -> Void = { _ in }

    init() {
        super.init(frame: .zero)
        wantsLayer = true
        layer?.cornerRadius = 8
        layer?.borderWidth = 1
        layer?.masksToBounds = false
        layer?.zPosition = 1
        isHidden = true
        separator.wantsLayer = true
        separator.layer?.cornerRadius = 0.5
        separator.isHidden = true
        addSubview(separator)
        setAccessibilityElement(true)
        setAccessibilityRole(.group)
        setAccessibilityLabel(Self.label)
        updateColors(animated: false)
    }

    required init?(coder: NSCoder) {
        nil
    }

    override var isFlipped: Bool { true }

    static func width(buttons: Int, quick: Int = 0) -> CGFloat {
        CGFloat(buttons + quick) * HoverBarButton.size + (quick > 0 ? separatorWidth : 0)
            + 2 * padding
    }

    /// The bar's width with what it shows now.
    var fittingWidth: CGFloat {
        Self.width(buttons: items.count, quick: quick.count)
    }

    func show(_ items: [MessageActionItem], quick: [QuickReaction] = []) {
        guard items != self.items || quick != self.quick else {
            return
        }
        self.items = items
        self.quick = quick
        for button in buttons as [NSView] + quickButtons {
            button.removeFromSuperview()
        }
        var x = Self.padding
        quickButtons = quick.map { reaction in
            let button = QuickReactionButton(reaction)
            button.picture.images = images
            button.frame = NSRect(
                x: x, y: Self.padding, width: HoverBarButton.size, height: HoverBarButton.size)
            button.target = self
            button.action = #selector(quickClicked(_:))
            addSubview(button)
            x += HoverBarButton.size
            return button
        }
        separator.isHidden = quick.isEmpty
        if !quick.isEmpty {
            separator.frame = NSRect(x: x + 4, y: Self.padding + 2, width: 1, height: 24)
            x += Self.separatorWidth
        }
        buttons = items.map { item in
            let button = HoverBarButton(item)
            button.frame = NSRect(
                x: x, y: Self.padding, width: HoverBarButton.size, height: HoverBarButton.size)
            button.target = self
            button.action = #selector(clicked(_:))
            addSubview(button)
            x += HoverBarButton.size
            return button
        }
        setAccessibilityChildren(quickButtons as [NSView] + buttons)
    }

    func button(_ action: MessageAction) -> HoverBarButton? {
        buttons.first { $0.item.action == action }
    }

    @objc private func clicked(_ sender: HoverBarButton) {
        onAction(sender.item.action, sender)
    }

    @objc private func quickClicked(_ sender: QuickReactionButton) {
        onQuick(sender.reaction)
    }

    // A click beside the buttons stays the bar's: the row under it gets nothing.
    override func mouseDown(with event: NSEvent) {}

    override func rightMouseDown(with event: NSEvent) {}

    override func menu(for event: NSEvent) -> NSMenu? {
        nil
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        updateColors(animated: false)
    }

    private func updateColors(animated: Bool) {
        guard let layer else {
            return
        }
        let dark = effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
        var border = CGColor.clear
        var background = CGColor.clear
        effectiveAppearance.performAsCurrentDrawingAppearance {
            background = Palette.surfaceHigh.cgColor
            border = (isPointerInside ? Palette.borderSubtle : Palette.borderMuted).cgColor
            separator.layer?.backgroundColor = Palette.borderSubtle.cgColor
        }
        // Discord's shadow-low and shadow-medium.
        let opacity: Float = isPointerInside ? (dark ? 0.16 : 0.08) : (dark ? 0.14 : 0.08)
        let radius: CGFloat = isPointerInside ? 4 : 2
        let offset = CGSize(width: 0, height: isPointerInside ? -4 : -1)
        if animated {
            for (key, from, to) in [
                ("borderColor", layer.borderColor as Any, border as Any),
                ("shadowOpacity", layer.shadowOpacity as Any, opacity as Any),
                ("shadowRadius", layer.shadowRadius as Any, radius as Any),
                ("shadowOffset", layer.shadowOffset as Any, offset as Any),
            ] {
                let animation = CABasicAnimation(keyPath: key)
                animation.fromValue = from
                animation.toValue = to
                animation.duration = 0.1
                animation.timingFunction = CAMediaTimingFunction(name: .easeOut)
                layer.add(animation, forKey: key)
            }
        }
        layer.backgroundColor = background
        layer.borderColor = border
        layer.shadowColor = .black
        layer.shadowOpacity = opacity
        layer.shadowRadius = radius
        layer.shadowOffset = offset
    }
}

/// One button of the hover bar; the controller says when the pointer is over it.
final class HoverBarButton: NSButton {
    static let size: CGFloat = 28

    let item: MessageActionItem

    var isHovered = false {
        didSet {
            if isHovered != oldValue {
                updateColors()
            }
        }
    }

    /// Its menu is open.
    var isSelected = false {
        didSet {
            if isSelected != oldValue {
                updateColors()
            }
        }
    }

    private(set) var isPressed = false {
        didSet { updateColors() }
    }

    init(_ item: MessageActionItem) {
        self.item = item
        super.init(frame: .zero)
        isBordered = false
        title = ""
        refusesFirstResponder = true
        image = Self.icon(item.symbol)
        imagePosition = .imageOnly
        imageScaling = .scaleNone
        (cell as? NSButtonCell)?.highlightsBy = []
        isEnabled = item.enabled
        alphaValue = item.enabled ? 1 : 0.5
        toolTip = item.title
        setAccessibilityLabel(item.title)
        wantsLayer = true
        layer?.cornerRadius = 6
        updateColors()
    }

    required init?(coder: NSCoder) {
        nil
    }

    /// One size for every symbol: at 16 their ink stays inside Discord's 20 point icon box.
    static func icon(_ symbol: String) -> NSImage? {
        NSImage(systemSymbolName: symbol, accessibilityDescription: nil)?
            .withSymbolConfiguration(.init(pointSize: 16, weight: .medium))
    }

    override func mouseDown(with event: NSEvent) {
        let bar = superview as? MessageHoverBar
        isPressed = true
        bar?.onPress(true)
        super.mouseDown(with: event)
        isPressed = false
        bar?.onPress(false)
    }

    override func menu(for event: NSEvent) -> NSMenu? {
        nil
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        updateColors()
    }

    private func updateColors() {
        let fill: NSColor? =
            if isSelected {
                Palette.selectedBackground
            } else if isPressed {
                Palette.interactiveBackgroundActive
            } else if isHovered && isEnabled {
                Palette.hoverBackground
            } else {
                nil
            }
        effectiveAppearance.performAsCurrentDrawingAppearance {
            layer?.backgroundColor = fill?.cgColor
        }
        contentTintColor =
            item.destructive
            ? Palette.textError
            : (isHovered && isEnabled) || isSelected ? Palette.interactiveTextActive : Palette.interactiveText
    }
}

/// One quick reaction of the hover bar: the emoji in a button's box, a custom one from the image
/// tier; the controller says when the pointer is over it and whether it plays.
final class QuickReactionButton: NSButton {
    static let emojiSide: CGFloat = 20

    let reaction: QuickReaction
    let glyph = EmojiGlyphView()
    let picture = ImageLayerView()
    var animates: Bool {
        get { picture.animates }
        set { picture.animates = newValue }
    }

    var isHovered = false {
        didSet {
            if isHovered != oldValue {
                updateColors()
            }
        }
    }

    private(set) var isPressed = false {
        didSet { updateColors() }
    }

    init(_ reaction: QuickReaction) {
        self.reaction = reaction
        super.init(frame: .zero)
        isBordered = false
        title = ""
        refusesFirstResponder = true
        (cell as? NSButtonCell)?.highlightsBy = []
        // The official client's two lines: the emoji's name over what a click does.
        toolTip = "\(reaction.name)\n\(reaction.hint)"
        setAccessibilityLabel(reaction.accessibilityLabel)
        wantsLayer = true
        layer?.cornerRadius = 6
        picture.fit = .contain
        picture.placeholder = .none
        if let key = reaction.emoji.key {
            glyph.isHidden = true
            picture.fallbackText = reaction.name
            picture.show(ImageLayerView.Content(key: key))
        } else {
            picture.isHidden = true
            glyph.emoji = reaction.emoji.name ?? ""
        }
        addSubview(glyph)
        addSubview(picture)
    }

    required init?(coder: NSCoder) {
        nil
    }

    override var isFlipped: Bool { true }

    override func layout() {
        super.layout()
        let box = NSRect(
            x: (bounds.width - Self.emojiSide) / 2, y: (bounds.height - Self.emojiSide) / 2,
            width: Self.emojiSide, height: Self.emojiSide)
        glyph.frame = box
        picture.frame = box
    }

    override func mouseDown(with event: NSEvent) {
        let bar = superview as? MessageHoverBar
        isPressed = true
        bar?.onPress(true)
        super.mouseDown(with: event)
        isPressed = false
        bar?.onPress(false)
    }

    override func menu(for event: NSEvent) -> NSMenu? {
        nil
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        updateColors()
    }

    private func updateColors() {
        let fill: NSColor? =
            isPressed ? Palette.interactiveBackgroundActive : isHovered ? Palette.hoverBackground : nil
        effectiveAppearance.performAsCurrentDrawingAppearance {
            layer?.backgroundColor = fill?.cgColor
        }
    }
}
