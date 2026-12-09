import AppKit

/// A thread's starter row's one control, as in the official client: "Jump", to the message the
/// thread started from. The row shows it while it is hovered, at the hover bar's right edge on
/// the name's line; the list says when the pointer is over it.
final class StarterJumpButton: NSButton {
    static let title = "Jump"
    static let height: CGFloat = 20
    private static let padding: CGFloat = 8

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

    init() {
        super.init(frame: .zero)
        isBordered = false
        refusesFirstResponder = true
        (cell as? NSButtonCell)?.highlightsBy = []
        setAccessibilityLabel(Self.title)
        wantsLayer = true
        layer?.cornerRadius = 6
        layer?.borderWidth = 1
        layer?.masksToBounds = false
        updateColors()
    }

    required init?(coder: NSCoder) {
        nil
    }

    var fittingWidth: CGFloat {
        (attributedTitle.size().width + 2 * Self.padding).rounded(.up)
    }

    override func mouseDown(with event: NSEvent) {
        isPressed = true
        super.mouseDown(with: event)
        isPressed = false
    }

    // The official client gives the row no menu.
    override func menu(for event: NSEvent) -> NSMenu? {
        nil
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        updateColors()
    }

    // The hover bar's look: its surface, border and shadow, lit under the pointer as the bar is.
    private func updateColors() {
        let dark = effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
        effectiveAppearance.performAsCurrentDrawingAppearance {
            let base = Palette.surfaceHigh.usingColorSpace(.sRGB) ?? Palette.surfaceHigh
            let tint: NSColor? =
                isPressed ? Palette.interactiveBackgroundActive : isHovered ? Palette.hoverBackground : nil
            let fill =
                tint?.usingColorSpace(.sRGB).flatMap {
                    base.blended(withFraction: $0.alphaComponent, of: $0.withAlphaComponent(1))
                } ?? base
            layer?.backgroundColor = fill.cgColor
            layer?.borderColor = (isHovered ? Palette.borderSubtle : Palette.borderMuted).cgColor
        }
        layer?.shadowColor = .black
        layer?.shadowOpacity = isHovered ? (dark ? 0.16 : 0.08) : (dark ? 0.14 : 0.08)
        layer?.shadowRadius = isHovered ? 4 : 2
        layer?.shadowOffset = CGSize(width: 0, height: isHovered ? -4 : -1)
        attributedTitle = NSAttributedString(
            string: Self.title,
            attributes: [
                .font: TypeScale.starterJump.nsFont,
                .foregroundColor: isHovered || isPressed ? Palette.interactiveTextActive : Palette.interactiveText,
            ])
    }
}
