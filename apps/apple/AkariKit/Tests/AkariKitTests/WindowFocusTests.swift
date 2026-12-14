import Testing

@testable import AkariKit

// The main window's focus as the official client tracks it (D172c): the core hears every
// change, and the first value before Identify.
@MainActor @Suite(.timeLimit(.minutes(1)))
final class WindowFocusTests {
    let account = FakeAccount()

    @Test
    func windowFocusReachesTheCoreOnEveryChange() {
        let session = testSession(account: account)
        session.start()
        #expect(account.focusCalls.current == [false])
        #expect(account.focusBeforeConnect.current == [false], "Identify says what it is")

        session.setAppActive(true)
        session.setWindowKey(true)
        session.setWindowKey(true)
        session.setAppActive(false)
        session.setAppActive(true)
        session.setWindowKey(false)

        #expect(account.focusCalls.current == [false, true, false, true, false])
        session.close()
        session.setWindowKey(true)
        #expect(account.focusCalls.current.count == 5, "not after the account closed")
    }

    // A host may say what the window is before the session starts.
    @Test
    func aFocusSetBeforeTheStartIsToldAtTheStart() {
        let session = testSession(account: account)
        session.setAppActive(true)
        session.setWindowKey(true)

        session.start()

        #expect(account.focusCalls.current == [true])
        session.close()
    }
}
