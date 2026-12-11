import Foundation
import Network
import Testing
@testable import LokalBotCompanionKit

@Suite("Platform policies")
struct PlatformPolicyTests {
    @Test func appLockStartsLockedOnlyWhenEnabled() {
        let disabled = AppLockPolicy(isEnabled: false)
        #expect(!disabled.isEnabled)
        #expect(!disabled.isLocked)
        #expect(!disabled.isObscured)

        let enabled = AppLockPolicy(isEnabled: true)
        #expect(enabled.isEnabled)
        #expect(enabled.isLocked)
        #expect(!enabled.isObscured)
    }

    @Test func appLockObscuresOnInactiveAndRelocksAfterGracePeriod() {
        let start = Date(timeIntervalSince1970: 1_762_765_200)
        var lock = AppLockPolicy(isEnabled: true)
        lock.finishUnlock(succeeded: false)
        #expect(lock.isLocked)
        lock.finishUnlock(succeeded: true)
        #expect(!lock.isLocked)

        let promptOnInactive = lock.transition(to: .inactive, at: start)
        #expect(!promptOnInactive)
        #expect(lock.isObscured)
        #expect(!lock.isLocked)

        let promptOnActiveUnlocked = lock.transition(to: .active, at: start.addingTimeInterval(2))
        #expect(!promptOnActiveUnlocked)
        #expect(!lock.isObscured)
        #expect(!lock.isLocked)

        let promptOnBackground = lock.transition(to: .background, at: start.addingTimeInterval(10))
        #expect(!promptOnBackground)
        #expect(!lock.isLocked)
        #expect(lock.isObscured)

        let promptOnQuickReturn = lock.transition(to: .active, at: start.addingTimeInterval(25))
        #expect(!promptOnQuickReturn)
        #expect(!lock.isObscured)
        #expect(!lock.isLocked)

        _ = lock.transition(to: .background, at: start.addingTimeInterval(30))
        let promptAfterGrace = lock.transition(to: .active, at: start.addingTimeInterval(65))
        #expect(promptAfterGrace)
        #expect(!lock.isObscured)
        #expect(lock.isLocked)
    }

    @Test func appLockRefusesDisablingWhileLocked() {
        var lock = AppLockPolicy(isEnabled: true)
        lock.applyEnableChange(enabled: false, authenticated: false)
        #expect(lock.isEnabled)
        #expect(lock.isLocked)

        lock.finishUnlock(succeeded: true)
        lock.applyEnableChange(enabled: false, authenticated: false)
        #expect(lock.isEnabled)

        lock.applyEnableChange(enabled: false, authenticated: true)
        #expect(!lock.isEnabled)
        #expect(!lock.isObscured)

        lock.applyEnableChange(enabled: true, authenticated: false)
        #expect(!lock.isEnabled)
        lock.applyEnableChange(enabled: true, authenticated: true)
        #expect(lock.isEnabled)
    }

    @Test func macDiscoveryOrdersMatchingFingerprintFirstAndDropsMismatchedMacs() {
        let instances = [
            MacDiscovery.Instance(name: "Other Mac", fingerprint: "aaaa", address: "192.168.1.10:17890"),
            MacDiscovery.Instance(name: "Legacy Mac", fingerprint: nil, address: "192.168.1.11:17890"),
            MacDiscovery.Instance(name: "My Mac", fingerprint: "bbbb", address: "192.168.1.12:17890"),
        ]
        #expect(MacDiscovery.orderedAddresses(from: instances, preferringFingerprint: "bbbb")
                == ["192.168.1.12:17890", "192.168.1.11:17890"])
        #expect(MacDiscovery.orderedAddresses(from: instances, preferringFingerprint: nil)
                == ["192.168.1.10:17890", "192.168.1.11:17890", "192.168.1.12:17890"])
    }

    @Test func macDiscoveryFormatsIPv4IPv6AndNamedEndpoints() throws {
        let port = try #require(NWEndpoint.Port(rawValue: 17_890))
        let ipv4 = try #require(IPv4Address("192.168.1.24"))
        #expect(MacDiscovery.format(.ipv4(ipv4), port) == "192.168.1.24:17890")

        let ipv6 = try #require(IPv6Address("fd7a:115c:a1e0::1"))
        #expect(MacDiscovery.format(.ipv6(ipv6), port) == "[fd7a:115c:a1e0:0:0:0:0:1]:17890")

        #expect(MacDiscovery.format(.name("macbook.local", nil), port) == "macbook.local:17890")
    }

    @Test func meetingsPageSkipsCorruptRowsAndPreservesHasMore() throws {
        let meeting = Meeting(
            id: "m1",
            title: "Sync",
            startedAt: Date(timeIntervalSince1970: 1_762_765_200),
            endedAt: Date(timeIntervalSince1970: 1_762_765_800),
            day: "2026-11-10",
            timeZoneOffsetMinutes: 0,
            durationSeconds: 600)
        let valid = try CompanionJSON.encodeString(meeting)
        let page = MeetingsPage(rows: [valid, "{corrupt", valid], limit: 2)
        #expect(page.meetings.count == 1)
        #expect(page.meetings.first?.id == "m1")
        #expect(page.hasMore)

        let shortPage = MeetingsPage(rows: [valid, "{corrupt"], limit: 2)
        #expect(shortPage.meetings.count == 1)
        #expect(!shortPage.hasMore)
    }

    @Test func clientSlotDropsRevokedClientEvenWhenRecreationFails() throws {
        final class FakeClient: Sendable {
            let generation: Int
            init(_ generation: Int) { self.generation = generation }
        }
        enum FakeError: Error { case keychainUnavailable }

        let state = NSLock()
        nonisolated(unsafe) var nextGeneration = 1
        nonisolated(unsafe) var shouldFailMake = false
        nonisolated(unsafe) var eraseCount = 0

        let first = FakeClient(0)
        let slot = ClientSlot<FakeClient>(
            initial: first,
            make: {
                try state.withLock {
                    if shouldFailMake { throw FakeError.keychainUnavailable }
                    let gen = nextGeneration
                    nextGeneration += 1
                    return FakeClient(gen)
                }
            },
            eraseIdentity: {
                state.withLock { eraseCount += 1 }
            })

        #expect(try slot.acquire() === first)
        state.withLock { shouldFailMake = true }
        slot.reset()
        #expect(!slot.hasLiveClient)
        #expect(state.withLock { eraseCount } == 1)
        #expect(throws: FakeError.keychainUnavailable) { _ = try slot.acquire() }
        #expect(!slot.hasLiveClient)

        state.withLock { shouldFailMake = false }
        let second = try slot.acquire()
        #expect(second !== first)
        #expect(second.generation == 1)

        slot.reset(ifSameAs: first)
        #expect(try slot.acquire() === second)
        #expect(state.withLock { eraseCount } == 1)

        slot.reset(ifSameAs: second)
        #expect(!slot.hasLiveClient)
        #expect(state.withLock { eraseCount } == 2)
    }
}
