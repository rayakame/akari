import AppKit
import Testing

@testable import Akari

// The Dock icon's badge (D179), on a stand-in: the test host has no Dock icon.
@MainActor
struct AppDockTileTests {
    nonisolated final class StandIn: NSDockTile {
        private(set) var labels: [String?] = []
        private var label: String?

        override var badgeLabel: String? {
            get { label }
            set {
                label = newValue
                labels.append(newValue)
            }
        }
    }

    @Test
    func theDockTileSetsItsLabel() {
        let standIn = StandIn()
        let tile = AppDockTile(standIn)

        tile.badgeLabel = "3"
        #expect(tile.badgeLabel == "3")
        tile.badgeLabel = "•"
        tile.badgeLabel = nil

        #expect(standIn.labels == ["3", "•", nil])
        #expect(tile.badgeLabel == nil)
    }
}
