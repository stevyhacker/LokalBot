import XCTest
@testable import LokalBot

@MainActor
final class SettingsStoreTests: XCTestCase {
    func testFlushWritesOnlyAPendingChange() throws {
        guard UITestRuntime.isUnitTesting else {
            throw XCTSkip("requires the hosted LokalBot unit-test process")
        }
        let suite = try XCTUnwrap(UITestRuntime.defaultsSuiteName)
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        let previous = defaults.data(forKey: AppSettings.key)
        defer {
            if let previous {
                defaults.set(previous, forKey: AppSettings.key)
            } else {
                defaults.removeObject(forKey: AppSettings.key)
            }
        }
        let unreadable = Data("settings another process wrote".utf8)
        defaults.set(unreadable, forKey: AppSettings.key)

        let store = SettingsStore(initialSettings: AppSettings())
        store.flush()
        XCTAssertEqual(defaults.data(forKey: AppSettings.key), unreadable)

        store.current.menuBarOnly.toggle()
        store.flush()
        let saved = try XCTUnwrap(defaults.data(forKey: AppSettings.key))
        let decoded = try JSONDecoder().decode(AppSettings.self, from: saved)
        XCTAssertEqual(decoded.menuBarOnly, store.current.menuBarOnly)

        defaults.set(unreadable, forKey: AppSettings.key)
        store.flush()
        XCTAssertEqual(defaults.data(forKey: AppSettings.key), unreadable)
    }
}
