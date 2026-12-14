import AkariKit
import Foundation

// The window's title while hosted tests run, so a test can name the window the way a session
// does, through navigationTitle.
@MainActor @Observable
final class TestingWindowTitle {
    static let shared = TestingWindowTitle()
    var text = "Akari"
}

enum Launch {
    enum State {
        // Hosted tests run inside the app; they must not reach the Keychain or Discord.
        case testing
        case failed(String)
        case running(AppModel)

        var app: AppModel? {
            if case .running(let app) = self { app } else { nil }
        }
    }

    // Hosted test runs, Swift Testing included, set this in the app's environment.
    static var isTesting: Bool {
        ProcessInfo.processInfo.environment["XCTestConfigurationFilePath"] != nil
    }

    static func start(_ defaults: UserDefaults = .standard) -> State {
        if isTesting {
            return .testing
        }
        LaunchLog.mark("app started")
        enableLoggingIfAsked(defaults) { filter in
            ScrollLog.enabled = ScrollLog.isAsked(by: filter)
            LoadLog.enabled = LoadLog.isAsked(by: filter)
            ImageLog.enabled = ImageLog.isAsked(by: filter)
            try enableLogging(filter: filter)
        }
        let cache = CacheDirectory.make()
        if cache == nil {
            LaunchLog.mark("cache unavailable")
        }
        let images = CacheDirectory.makeImages(
            bundle: Bundle.main.bundleIdentifier ?? "app.akari.Akari")
        if images == nil {
            LaunchLog.mark("images unavailable")
        }
        // Which form animations are asked in on this Mac; GIF, the safe one, until it's known.
        Task { await AnimatedFormatProbe.install() }
        do {
            let client = try DiscordClient(
                host: .current,
                tokenStore: KeychainTokenStore(
                    service: tokenService(for: Bundle.main.bundleIdentifier)),
                cacheDirectory: cache?.path(percentEncoded: false),
                imageDirectory: images?.path(percentEncoded: false))
            LaunchLog.mark("client created")
            return .running(
                AppModel(
                    client: client, presenter: UserNotificationPresenter(),
                    dockTile: AppDockTile()))
        } catch {
            return .failed(error.localizedDescription)
        }
    }

    // Debug builds and the test host share the login keychain with the release app.
    static func tokenService(for bundleIdentifier: String?) -> String {
        bundleIdentifier == "app.akari.Akari" ? "app.akari.tokens" : "app.akari.dev.tokens"
    }

    static func enableLoggingIfAsked(_ defaults: UserDefaults, enable: (String) throws -> Void) {
        guard let filter = defaults.string(forKey: "AkariLog") else {
            return
        }
        do {
            try enable(filter)
        } catch {
            FileHandle.standardError.write(Data("AkariLog: \(error.localizedDescription)\n".utf8))
        }
    }
}
