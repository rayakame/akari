import AkariKit
import AppKit
import SwiftUI

// From Discord's stylesheets (0.0.427): the popout, its header and tabs, the list's boxes, the
// empty state. The channel header's stylesheet isn't in the copy: its sizes are Akari's.
enum InboxLayout {
    static let width: CGFloat = 560
    static let radius: CGFloat = 8
    static let inset: CGFloat = 16
    static let iconBox: CGFloat = 20
    static let titleGap: CGFloat = 8
    static let control: CGFloat = 32
    static let tabTop: CGFloat = 16
    // The tab's 20 line and the 16 under it.
    static let tabHeight: CGFloat = 36
    // As one of the official client's five tabs.
    static let tabWidth = ((width - 4 * 4) / 5).rounded(.down)
    static let headerHeight = inset + control + tabTop + tabHeight + 1
    // Under the title bar's button.
    static let gap: CGFloat = 8
    static let listTop: CGFloat = 16
    static let cardGap: CGFloat = 16
    static let cardWidth = width - 2 * inset
    static let channelTop: CGFloat = 12
    static let channelLeading: CGFloat = 16
    static let channelTrailing: CGFloat = 12
    static let channelRow: CGFloat = 36
    static let channelIcon: CGFloat = 32
    static let channelGap: CGFloat = 8
    static let buttonsGap: CGFloat = 8
    static let messageMargin: CGFloat = 12
    static let spinner: CGFloat = 32
    static let spinnerMargin: CGFloat = 48
    static let moreBottom: CGFloat = 16
    static let retryTop: CGFloat = 16
    static let emptyHeight: CGFloat = 360
    static let emptyIcon: CGFloat = 36
    static let emptyIconPadding: CGFloat = 22
    // Discord asks for the next page within 250 of the list's end.
    static let loadDistance: CGFloat = 250

    static func frame(button: CGRect, content: CGFloat, area: CGSize) -> CGRect {
        CGRect(
            x: max(0, button.maxX - width), y: button.maxY + gap, width: width,
            height: height(content: content, window: area.height))
    }

    // 70 % of the window, 80 % at 800 or less, 85 % at 700 or less.
    static func height(content: CGFloat, window: CGFloat) -> CGFloat {
        let share: CGFloat = window <= 700 ? 0.85 : window <= 800 ? 0.8 : 0.7
        return min(headerHeight + content, (window * share).rounded(.down))
    }

    @MainActor
    static func frame(
        of inbox: InboxModel, button: CGRect, area: CGSize, heights: PinHeightCache? = nil,
        scrollers: NSScroller.Style = NSScroller.preferredScrollerStyle
    ) -> CGRect {
        frame(
            button: button,
            content: contentHeight(inbox, upTo: area.height, heights: heights, scrollers: scrollers),
            area: area)
    }

    @MainActor
    static func contentHeight(
        _ inbox: InboxModel, upTo limit: CGFloat, heights: PinHeightCache? = nil,
        scrollers: NSScroller.Style = NSScroller.preferredScrollerStyle
    ) -> CGFloat {
        switch inbox.phase {
        case .loading:
            return 2 * spinnerMargin + spinner
        case .failed, .empty:
            return emptyHeight
        case .list:
            let measured = previewWidth(for: cardWidth(for: listWidth(scrollers)))
            var height = listTop
            for row in inbox.rows where height <= limit {
                height += cardHeight(row, previewWidth: measured, heights: heights) + cardGap
            }
            // The last card's gap is the space before the spinner or the button.
            if inbox.loadingMore {
                height += 2 * spinnerMargin + spinner - cardGap
            } else if inbox.offersMore {
                height += control + moreBottom
            } else if inbox.offersRetry {
                height += PinsLayout.wordsHeight(InboxModel.failedText) + retryTop + control + moreBottom
            }
            return height
        }
    }

    static func listWidth(_ scrollers: NSScroller.Style) -> CGFloat {
        scrollers == .legacy
            ? width - NSScroller.scrollerWidth(for: .regular, scrollerStyle: .legacy) : width
    }

    static func cardWidth(for contentWidth: CGFloat) -> CGFloat {
        max(0, contentWidth - 2 * inset)
    }

    // The message as the list draws it, inside the card's border; Discord's keeps 24 on its right,
    // the row 16.
    static func previewWidth(for cardWidth: CGFloat) -> CGFloat {
        max(0, cardWidth - 2 - (24 - 16))
    }

    static func cardHeight(preview: CGFloat) -> CGFloat {
        2 + channelTop + channelRow + 2 * messageMargin + preview
    }

    @MainActor
    static func cardHeight(
        _ row: InboxModel.Row, previewWidth: CGFloat, heights: PinHeightCache? = nil
    ) -> CGFloat {
        cardHeight(preview: PinsLayout.previewHeight(row.row, width: previewWidth, heights: heights))
    }
}

struct InboxButtonBounds: PreferenceKey {
    static let defaultValue: Anchor<CGRect>? = nil

    static func reduce(value: inout Anchor<CGRect>?, nextValue: () -> Anchor<CGRect>?) {
        value = value ?? nextValue()
    }
}

/// The title bar's Inbox button, at its trailing edge as in the official client.
struct InboxButton: View {
    static let symbol = "tray"
    static let size: CGFloat = 24
    static let radius: CGFloat = 6
    static let trailing: CGFloat = 12

    let selected: Bool
    /// Fixed for tests; otherwise the pointer's.
    var hovered: Bool?
    let toggle: () -> Void
    @State private var pointerOver = false

    var body: some View {
        let lit = (hovered ?? pointerOver) && !selected
        Button(action: toggle) {
            Image(systemName: Self.symbol)
                .font(.system(size: 15))
                .foregroundStyle(Color(nsColor: color(lit: lit)))
                .frame(width: Self.size, height: Self.size)
                .background(
                    lit ? Color(nsColor: Palette.hoverBackground) : Color.clear,
                    in: RoundedRectangle(cornerRadius: Self.radius))
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { pointerOver = $0 }
        .background(CursorArea(.pointingHand))
        .anchorPreference(key: InboxButtonBounds.self, value: .bounds) { $0 }
        .help(Self.tooltip(selected: selected))
        .accessibilityLabel(InboxModel.title)
        .accessibilityAddTraits(Self.traits(selected: selected))
    }

    static func tooltip(selected: Bool) -> String {
        selected ? "" : InboxModel.title
    }

    static func traits(selected: Bool) -> AccessibilityTraits {
        selected ? .isSelected : []
    }

    private func color(lit: Bool) -> NSColor {
        selected ? Palette.interactiveTextActive : lit ? Palette.interactiveText : Palette.textMuted
    }
}

struct InboxPanel: View {
    let inbox: InboxModel
    let size: CGSize
    var heights: PinHeightCache?

    var body: some View {
        InboxPopoutView(inbox: inbox, heights: heights)
            .frame(width: size.width, height: size.height)
            .background(Color(nsColor: Palette.surfaceHigh))
            .clipShape(RoundedRectangle(cornerRadius: InboxLayout.radius))
            .overlay {
                RoundedRectangle(cornerRadius: InboxLayout.radius)
                    .strokeBorder(Color(nsColor: Palette.shadowBorder), lineWidth: 1)
            }
            .accessibilityElement(children: .contain)
            .firstClicks()
            .task(id: ObjectIdentifier(inbox)) { await inbox.open() }
    }
}

struct InboxPopoutView: View {
    let inbox: InboxModel
    var heights: PinHeightCache?

    var body: some View {
        VStack(spacing: 0) {
            InboxHeader(inbox: inbox)
            content
                .frame(maxWidth: .infinity, minHeight: 0, maxHeight: .infinity, alignment: .top)
                .clipped()
        }
    }

    @ViewBuilder private var content: some View {
        switch inbox.phase {
        case .loading:
            ProgressView()
                .controlSize(.regular)
                .frame(width: InboxLayout.spinner, height: InboxLayout.spinner)
                .padding(.vertical, InboxLayout.spinnerMargin)
                .frame(maxWidth: .infinity)
        case .failed:
            InboxEmptyState(title: InboxModel.failedText) {
                Task { await inbox.retry() }
            }
        case .empty:
            InboxEmptyState(title: InboxModel.emptyTitle, protip: InboxModel.protip)
        case .list:
            InboxList(inbox: inbox, heights: heights)
        }
    }
}

/// "Inbox", the filter, and the Mentions tab, the inbox's only one.
struct InboxHeader: View {
    let inbox: InboxModel

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: InboxLayout.titleGap) {
                Image(systemName: InboxButton.symbol)
                    .font(.system(size: 16))
                    .foregroundStyle(Color(nsColor: Palette.textStrong))
                    .frame(width: InboxLayout.iconBox, height: InboxLayout.iconBox)
                    .accessibilityHidden(true)
                Text(InboxModel.title)
                    .font(TypeScale.popoutTitle.font)
                    .foregroundStyle(Color(nsColor: Palette.interactiveTextActive))
                    .lineLimit(1)
                    .accessibilityAddTraits(.isHeader)
                Spacer(minLength: 0)
                InboxFilterButton(inbox: inbox)
            }
            .frame(height: InboxLayout.control)
            .padding(.horizontal, InboxLayout.inset)
            .padding(.top, InboxLayout.inset)
            HStack(spacing: 0) {
                InboxTab(title: InboxModel.mentionsTab)
                Spacer(minLength: 0)
            }
            .padding(.top, InboxLayout.tabTop)
            Rectangle()
                .fill(Color(nsColor: Palette.borderSubtle))
                .frame(height: 1)
        }
        .frame(height: InboxLayout.headerHeight)
    }
}

// The selected tab: the brand's text over a 2 line.
struct InboxTab: View {
    let title: String

    var body: some View {
        Text(title)
            .font(TypeScale.inboxTab.font)
            .foregroundStyle(Color(nsColor: Palette.textBrand))
            .lineLimit(1)
            .frame(height: TypeScale.inboxTab.line)
            .padding(.horizontal, 8)
            .padding(.bottom, InboxLayout.tabHeight - TypeScale.inboxTab.line)
            .frame(width: InboxLayout.tabWidth)
            .overlay(alignment: .bottom) {
                UnevenRoundedRectangle(topLeadingRadius: 2, topTrailingRadius: 2)
                    .fill(Color(nsColor: Palette.textBrand))
                    .frame(height: 2)
            }
            .accessibilityAddTraits([.isHeader, .isSelected])
    }
}

/// The filter's menu: @everyone, roles, and, in a server, all servers.
struct InboxFilterButton: View {
    struct Item: Equatable {
        let title: String
        let checked: Bool
        let toggled: InboxFilter
    }

    let inbox: InboxModel
    @State private var hovered = false

    static func items(_ inbox: InboxModel) -> [Item] {
        let filter = inbox.filter
        var everyone = filter
        everyone.everyone.toggle()
        var roles = filter
        roles.roles.toggle()
        var all = filter
        all.allServers.toggle()
        var items = [
            Item(title: InboxModel.includeEveryone, checked: filter.everyone, toggled: everyone),
            Item(title: InboxModel.includeRoles, checked: filter.roles, toggled: roles),
        ]
        if inbox.offersServerFilter {
            items.append(Item(title: InboxModel.includeAllServers, checked: filter.allServers, toggled: all))
        }
        return items
    }

    var body: some View {
        Menu {
            ForEach(Self.items(inbox), id: \.title) { item in
                Toggle(
                    item.title,
                    isOn: Binding(get: { item.checked }, set: { _ in inbox.setFilter(item.toggled) }))
            }
        } label: {
            Image(systemName: "line.3.horizontal.decrease")
                .font(.system(size: 13, weight: .semibold))
                .foregroundStyle(Color(nsColor: Palette.textStrong))
                .frame(width: InboxLayout.control, height: InboxLayout.control)
                .background(
                    Color(nsColor: hovered ? Palette.backgroundModStrong : Palette.backgroundModNormal),
                    in: RoundedRectangle(cornerRadius: 8))
                .contentShape(RoundedRectangle(cornerRadius: 8))
        }
        // A borderless menu button tints its label in the system's color.
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .fixedSize()
        .onHover { hovered = $0 }
        .background(CursorArea(.pointingHand))
        .help(InboxModel.filterLabel)
        .accessibilityLabel(InboxModel.filterLabel)
    }
}

struct InboxList: View {
    let inbox: InboxModel
    var heights: PinHeightCache?
    @State private var contentWidth = InboxLayout.width

    var body: some View {
        let cardWidth = InboxLayout.cardWidth(for: contentWidth)
        ScrollView {
            LazyVStack(alignment: .leading, spacing: InboxLayout.cardGap) {
                ForEach(inbox.rows) { row in
                    InboxCard(
                        row: row, cardWidth: cardWidth, heights: heights,
                        jump: { shift in inbox.jump(to: row, shift: shift) },
                        check: { inbox.remove(row) })
                }
                if inbox.loadingMore {
                    ProgressView()
                        .controlSize(.regular)
                        .frame(width: InboxLayout.spinner, height: InboxLayout.spinner)
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, InboxLayout.spinnerMargin - InboxLayout.cardGap)
                } else if inbox.offersMore {
                    BrandButton(title: InboxModel.loadMore, size: .small, secondary: true, fills: true) {
                        Task { await inbox.loadMore() }
                    }
                } else if inbox.offersRetry {
                    VStack(spacing: InboxLayout.retryTop) {
                        PinsWords(text: InboxModel.failedText)
                            .frame(height: PinsLayout.wordsHeight(InboxModel.failedText))
                        BrandButton(title: InboxModel.retry, size: .small, secondary: true) {
                            Task { await inbox.retry() }
                        }
                    }
                    .frame(maxWidth: .infinity)
                }
            }
            .padding(.top, InboxLayout.listTop)
            .padding(.bottom, InboxLayout.cardGap)
            .padding(.horizontal, InboxLayout.inset)
            .background {
                ScrollEnd(
                    distance: InboxLayout.loadDistance,
                    onContentWidth: { width in
                        if width != contentWidth {
                            contentWidth = width
                        }
                    }
                ) {
                    Task { await inbox.reachedEnd() }
                }
            }
        }
    }
}

/// A recent mention: its channel's header with Jump and ✓, then the message as the list draws it.
struct InboxCard: View {
    let row: InboxModel.Row
    var cardWidth: CGFloat = InboxLayout.cardWidth
    var heights: PinHeightCache?
    let jump: (_ shift: Bool) -> Void
    let check: () -> Void
    @Environment(\.clickModifiers) private var modifiers

    var body: some View {
        let previewWidth = InboxLayout.previewWidth(for: cardWidth)
        let preview = PinsLayout.previewHeight(row.row, width: previewWidth, heights: heights)
        VStack(alignment: .leading, spacing: 0) {
            InboxChannelHeader(
                header: row.header, jump: { jump(modifiers().contains(.shift)) }, check: check)
            PinnedPreview(row: row.row)
                .frame(width: previewWidth, height: preview)
                .padding(.top, InboxLayout.messageMargin)
        }
        .padding(1)
        .frame(width: cardWidth, height: InboxLayout.cardHeight(preview: preview), alignment: .topLeading)
        .cardChrome()
        .accessibilityElement(children: .contain)
        .accessibilityAction(named: InboxModel.jump) { jump(false) }
        .accessibilityAction(named: InboxModel.markRead) { check() }
    }
}

// The official client's channel header over a mention: a click on the channel jumps too.
struct InboxChannelHeader: View {
    let header: InboxModel.Header
    let jump: () -> Void
    let check: () -> Void

    var body: some View {
        HStack(spacing: InboxLayout.channelGap) {
            Button(action: jump) {
                HStack(spacing: InboxLayout.channelGap) {
                    icon
                    VStack(alignment: .leading, spacing: 0) {
                        HStack(spacing: 4) {
                            if header.guildId != nil {
                                Image(systemName: ChannelSymbols.name(for: header.kind))
                                    .font(.system(size: 11, weight: .semibold))
                                    .foregroundStyle(Color(nsColor: Palette.textMuted))
                                    .accessibilityHidden(true)
                            }
                            Text(header.name)
                                .font(TypeScale.inboxChannel.font)
                                .foregroundStyle(Color(nsColor: Palette.textDefault))
                                .lineLimit(1)
                        }
                        .frame(height: TypeScale.inboxChannel.line)
                        if let place = header.place {
                            Text(place)
                                .font(TypeScale.inboxPlace.font)
                                .foregroundStyle(Color(nsColor: Palette.textDefault))
                                .lineLimit(1)
                                .frame(height: TypeScale.inboxPlace.line)
                        }
                    }
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .background(CursorArea(.pointingHand))
            .accessibilityLabel(header.place.map { "\(header.name), \($0)" } ?? header.name)
            Spacer(minLength: 0)
            HStack(spacing: InboxLayout.buttonsGap) {
                CardIconButton(symbol: "arrow.right.circle", label: InboxModel.jump, action: jump)
                CardIconButton(symbol: "checkmark", label: InboxModel.markRead, action: check)
            }
        }
        .frame(height: InboxLayout.channelRow)
        .padding(.top, InboxLayout.channelTop)
        .padding(.leading, InboxLayout.channelLeading)
        .padding(.trailing, InboxLayout.channelTrailing)
    }

    @ViewBuilder private var icon: some View {
        switch header.icon {
        case .server(let name, let key):
            ServerPicture(name: name, icon: key, size: InboxLayout.channelIcon, cornerRadius: 8)
        case .avatar(let key):
            UserAvatar(key: key, size: InboxLayout.channelIcon)
        }
    }
}

// The official client's empty state; Akari's failed state with Try Again in its place.
struct InboxEmptyState: View {
    let title: String
    var protip: String?
    var retry: (() -> Void)?

    var body: some View {
        VStack(spacing: 0) {
            Image(systemName: "at")
                .font(.system(size: 28, weight: .medium))
                .foregroundStyle(Color(nsColor: Palette.textMuted))
                .frame(width: InboxLayout.emptyIcon, height: InboxLayout.emptyIcon)
                .padding(InboxLayout.emptyIconPadding)
                .background(Color(nsColor: Palette.chat), in: Circle())
                .padding(.bottom, 16)
                .accessibilityHidden(true)
            Text(title)
                .font(TypeScale.inboxEmptyTitle.font)
                .foregroundStyle(Color(nsColor: Palette.textStrong))
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.bottom, 8)
            if let protip {
                (Text(InboxModel.protipLabel + " ")
                    .font(TypeScale.inboxProtip.font)
                    .foregroundStyle(Color(nsColor: Palette.statusPositive))
                    + Text(protip)
                    .font(TypeScale.inboxTip.font)
                    .foregroundStyle(Color(nsColor: Palette.textDefault)))
                    .multilineTextAlignment(.center)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let retry {
                BrandButton(title: InboxModel.retry, size: .small, secondary: true, action: retry)
                    .padding(.top, InboxLayout.retryTop - 8)
            }
        }
        .padding(.horizontal, InboxLayout.inset)
        .frame(maxWidth: .infinity, minHeight: InboxLayout.emptyHeight)
    }
}
