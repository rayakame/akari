import AppKit
import Foundation
import Testing

@testable import Akari

struct ThemeTests {
    nonisolated struct Token: CustomTestStringConvertible, Sendable {
        let name: String
        let dark: String
        let light: String
        let alpha: (dark: Double, light: Double)

        init(_ name: String, _ dark: String, _ light: String, alpha: (Double, Double) = (1, 1)) {
            self.name = name
            self.dark = dark
            self.light = light
            self.alpha = alpha
        }

        var testDescription: String { name }
    }

    // Copied from docs/ui/theme.md.
    nonisolated static let tokens: [Token] = [
        Token("frame", "#121214", "#f3f3f4"),
        Token("chat", "#1a1a1e", "#fbfbfb"),
        Token("panel", "#202024", "#fbfbfb"),
        Token("card", "#28282d", "#ffffff"),
        Token("frameBorder", "#97979f", "#97979f", alpha: (0.12, 0.28)),
        Token("borderSubtle", "#97979f", "#97979f", alpha: (0.12, 0.28)),
        Token("borderMuted", "#97979f", "#97979f", alpha: (0.04, 0.20)),
        Token("textDefault", "#efeff1", "#2e2e34"),
        Token("textStrong", "#fbfbfb", "#28282d"),
        Token("textMuted", "#96979e", "#6c6d76"),
        Token("chatTextMuted", "#81828a", "#70717a"),
        Token("textLink", "#4d96ee", "#006dd4"),
        Token("textError", "#f87e7a", "#b92733"),
        Token("channelDefault", "#81828a", "#666770"),
        Token("interactiveText", "#abacb2", "#595a63"),
        Token("interactiveTextActive", "#fbfbfb", "#28282d"),
        Token("hoverBackground", "#97979f", "#97979f", alpha: (0.12, 0.12)),
        Token("selectedBackground", "#97979f", "#97979f", alpha: (0.20, 0.24)),
        Token("inputBackground", "#000000", "#000000", alpha: (0.12, 0.02)),
        Token("danger", "#f23f43", "#da373c"),
        Token("brand", "#5865f2", "#5865f2"),
        Token("composer", "#222327", "#ffffff"),
        // The disc an avatar shows while it loads, and when it failed (Discord's
        // background-mod-subtle, 31/255 in both themes).
        Token("avatarPlaceholder", "#97979f", "#97979f", alpha: (31.0 / 255, 31.0 / 255)),
        Token("mentionText", "#c9cdfb", "#4752c4"),
        Token("mentionBackground", "#5865f2", "#5865f2", alpha: (0.30, 0.15)),
        Token("mentionedBackground", "#f8a300", "#f8a300", alpha: (0.08, 0.10)),
        Token("mentionedBar", "#f8a300", "#f8a300"),
        Token("codeBackground", "#97979f", "#97979f", alpha: (0.08, 0.10)),
        Token("codeBorder", "#97979f", "#97979f", alpha: (0.16, 0.24)),
        Token("quoteBar", "#97979f", "#97979f", alpha: (0.40, 0.40)),
        Token("spoilerHidden", "#121214", "#d6d7dc"),
        Token("spoilerRevealed", "#97979f", "#97979f", alpha: (0.16, 0.16)),
        Token("timestampBackground", "#97979f", "#97979f", alpha: (0.12, 0.12)),
        Token("folder", "#97979f", "#97979f", alpha: (0.16, 0.20)),
        Token("mentionBadge", "#d22d39", "#d22d39"),
        Token("mentionBadgeText", "#ffffff", "#ffffff"),
        Token("newMessages", "#d22d39", "#d22d39"),
        Token("newMessagesText", "#ffffff", "#ffffff"),
    ]

    let colors: [String: NSColor] = [
        "frame": Palette.frame, "chat": Palette.chat, "panel": Palette.panel,
        "card": Palette.card, "frameBorder": Palette.frameBorder,
        "borderSubtle": Palette.borderSubtle, "borderMuted": Palette.borderMuted,
        "textDefault": Palette.textDefault, "textStrong": Palette.textStrong,
        "textMuted": Palette.textMuted, "chatTextMuted": Palette.chatTextMuted,
        "textLink": Palette.textLink, "textError": Palette.textError,
        "channelDefault": Palette.channelDefault, "interactiveText": Palette.interactiveText,
        "interactiveTextActive": Palette.interactiveTextActive,
        "hoverBackground": Palette.hoverBackground,
        "selectedBackground": Palette.selectedBackground,
        "inputBackground": Palette.inputBackground, "danger": Palette.danger,
        "mentionText": Palette.mentionText,
        "mentionBackground": Palette.mentionBackground,
        "mentionedBackground": Palette.mentionedBackground,
        "mentionedBar": Palette.mentionedBar,
        "codeBackground": Palette.codeBackground,
        "codeBorder": Palette.codeBorder,
        "quoteBar": Palette.quoteBar,
        "spoilerHidden": Palette.spoilerHidden,
        "spoilerRevealed": Palette.spoilerRevealed,
        "timestampBackground": Palette.timestampBackground, "folder": Palette.folder,
        "mentionBadge": Palette.mentionBadge, "mentionBadgeText": Palette.mentionBadgeText,
        "newMessages": Palette.newMessages, "newMessagesText": Palette.newMessagesText,
        "brand": Palette.brand, "composer": Palette.composer,
        "avatarPlaceholder": Palette.avatarPlaceholder,
    ]

    static func components(_ color: NSColor, in appearance: NSAppearance.Name) -> [Double] {
        var components: [Double] = []
        NSAppearance(named: appearance)?.performAsCurrentDrawingAppearance {
            if let srgb = color.usingColorSpace(.sRGB) {
                components = [
                    srgb.redComponent, srgb.greenComponent, srgb.blueComponent,
                    srgb.alphaComponent,
                ].map(Double.init)
            }
        }
        return components
    }

    static func expected(_ hex: String, alpha: Double) -> [Double] {
        let value = UInt32(hex.dropFirst(), radix: 16) ?? 0
        let channel = { (shift: UInt32) in Double((value >> shift) & 0xff) / 255 }
        return [channel(16), channel(8), channel(0), alpha]
    }

    @Test(arguments: tokens)
    func everyTokenResolvesToTheDocumentedHexPerAppearance(token: Token) throws {
        let color = try #require(colors[token.name])
        let dark = Self.components(color, in: .darkAqua)
        let light = Self.components(color, in: .aqua)

        let tolerance = [1.0 / 255, 1.0 / 255, 1.0 / 255, 0.01]
        let close = { (got: [Double], want: [Double]) in
            got.count == 4 && zip(zip(got, want), tolerance).allSatisfy { abs($0.0 - $0.1) <= $1 }
        }
        #expect(close(dark, Self.expected(token.dark, alpha: token.alpha.dark)), "dark \(dark)")
        #expect(
            close(light, Self.expected(token.light, alpha: token.alpha.light)), "light \(light)")
    }

    @Test
    func tokensResolveOffTheMainThread() async {
        let color = Palette.chat

        // Blocking the main actor can deadlock AppKit's appearance setup. No other test resolves
        // this appearance, so the provider runs instead of a cache.
        let (red, offMain) = await withCheckedContinuation { continuation in
            DispatchQueue.global().async {
                let offMain = !Thread.isMainThread
                var resolved: CGFloat = -1
                NSAppearance(named: .accessibilityHighContrastDarkAqua)?
                    .performAsCurrentDrawingAppearance {
                        resolved = color.usingColorSpace(.sRGB)?.redComponent ?? -1
                    }
                continuation.resume(returning: (resolved, offMain))
            }
        }

        #expect(offMain)
        #expect(abs(red - 0x1a / 255.0) < 0.01)
    }

    @Test
    func everyTokenIsChecked() {
        #expect(Set(colors.keys) == Set(Self.tokens.map(\.name)))
    }

    @Test
    func darkIsTheDefaultAndChoicesRoundTrip() {
        let defaults = MemoryDefaults()

        #expect(ThemeChoice.stored(in: defaults) == .dark)
        ThemeChoice.light.store(in: defaults)
        #expect(ThemeChoice.stored(in: defaults) == .light)
        #expect(ThemeChoice.dark.appearance?.name == .darkAqua)
        #expect(ThemeChoice.light.appearance?.name == .aqua)
        #expect(ThemeChoice.system.appearance == nil)
    }
}
