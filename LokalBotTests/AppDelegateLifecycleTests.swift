import AppKit
import os
import XCTest
@testable import LokalBot

@MainActor
final class AppDelegateLifecycleTests: XCTestCase {
    func testClosingTheLastWindowKeepsTheAppRunning() {
        let delegate: NSApplicationDelegate = AppDelegate()

        XCTAssertEqual(
            delegate.applicationShouldTerminateAfterLastWindowClosed?(NSApplication.shared),
            false)
    }

    func testDockPolicyCachesMenuBarOnlyAcrossRepeatedChecksAndInvalidatesOnWrite() {
        let previousApp = AppDelegate.appState
        AppDelegate.appState = nil
        defer { AppDelegate.appState = previousApp }

        let state = OSAllocatedUnfairLock(initialState: (loads: 0, value: true))
        DockPolicy.withMenuBarOnlyLoaderForTesting({
            state.withLock { current in
                current.loads += 1
                return current.value
            }
        }) {
            for _ in 0..<5 {
                XCTAssertTrue(DockPolicy.resolvedMenuBarOnly())
            }
            XCTAssertEqual(state.withLock { $0.loads }, 1)

            state.withLock { $0.value = false }
            XCTAssertTrue(DockPolicy.resolvedMenuBarOnly())
            XCTAssertEqual(state.withLock { $0.loads }, 1)

            DockPolicy.invalidateSettingsCache()
            XCTAssertFalse(DockPolicy.resolvedMenuBarOnly())
            XCTAssertFalse(DockPolicy.resolvedMenuBarOnly())
            XCTAssertEqual(state.withLock { $0.loads }, 2)

            DockPolicy.updateMenuBarOnly(true)
            XCTAssertTrue(DockPolicy.resolvedMenuBarOnly())
            XCTAssertEqual(state.withLock { $0.loads }, 2)
        }
    }

    func testDockPolicyReadsLiveAppStateWithoutDecodingSettings() {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("dock-policy-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let app = AppState(storage: StorageManager(rootURL: root))
        let previousApp = AppDelegate.appState
        AppDelegate.appState = app
        defer { AppDelegate.appState = previousApp }

        let loads = OSAllocatedUnfairLock(initialState: 0)
        DockPolicy.withMenuBarOnlyLoaderForTesting({
            loads.withLock { $0 += 1 }
            return true
        }) {
            app.settings.menuBarOnly = false
            XCTAssertFalse(DockPolicy.resolvedMenuBarOnly())
            XCTAssertFalse(DockPolicy.resolvedMenuBarOnly())
            app.settings.menuBarOnly = true
            XCTAssertTrue(DockPolicy.resolvedMenuBarOnly())
            XCTAssertEqual(loads.withLock { $0 }, 0)
        }
    }

    func testScheduledTerminationAllowsNestedMainActorTasksToDrain() {
        let finished = expectation(description: "scheduled termination callback ran")
        var nestedMainActorTaskRan = false

        PermissionManager.scheduleTermination(after: 0.01) {
            Task { @MainActor in
                nestedMainActorTaskRan = true
            }
            let deadline = Date().addingTimeInterval(0.5)
            while !nestedMainActorTaskRan, Date() < deadline {
                RunLoop.main.run(mode: .default, before: Date().addingTimeInterval(0.01))
            }
            finished.fulfill()
        }

        wait(for: [finished], timeout: 2.0)
        XCTAssertTrue(nestedMainActorTaskRan)
    }
}
