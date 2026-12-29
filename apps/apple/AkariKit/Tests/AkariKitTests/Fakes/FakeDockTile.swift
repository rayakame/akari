import AkariKit

// The Dock icon's badge, with every label it was given.
@MainActor
final class FakeDockTile: DockTile {
    private(set) var labels: [String?] = []

    var badgeLabel: String? {
        didSet { labels.append(badgeLabel) }
    }
}
