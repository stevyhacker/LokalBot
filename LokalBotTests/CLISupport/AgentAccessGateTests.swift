import XCTest
@testable import LokalBot

final class AgentAccessGateTests: XCTestCase {
    private func makeGate() -> (AgentAccessGate, URL) {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("lokalbot-gate-\(UUID().uuidString)", isDirectory: true)
        return (AgentAccessGate(root: root), root)
    }

    func testDisabledByDefaultAndEnableDisableRoundTrip() throws {
        let (gate, root) = makeGate()
        defer { try? FileManager.default.removeItem(at: root) }
        XCTAssertFalse(gate.isEnabled)
        try gate.enable()
        XCTAssertTrue(gate.isEnabled)
        XCTAssertTrue(FileManager.default.fileExists(
            atPath: root.appendingPathComponent("control/agent-access-enabled").path))
        gate.disable()
        XCTAssertFalse(gate.isEnabled)
    }

    func testACommandRefusedForASwitchThatIsOffNamesItsCode() throws {
        let (gate, root) = makeGate()
        defer { try? FileManager.default.removeItem(at: root) }
        XCTAssertThrowsError(try gate.requireCommandAccess(environment: [:])) { error in
            XCTAssertEqual(error.localizedDescription,
                           "[access_disabled] " + FileLibraryToolProvider.accessDisabledMessage)
        }
        try gate.enable()
        XCTAssertNoThrow(try gate.requireCommandAccess(environment: [:]))

        XCTAssertEqual(FilesSearchTool.Failure.disabled.commandError?.localizedDescription,
                       "[files_access_disabled] " + FilesSearchTool.disabledMessage)
        XCTAssertEqual(FilesSearchTool.Failure.unavailable.commandError?.localizedDescription,
                       "[files_unavailable] " + FilesSearchTool.unavailableMessage)
        XCTAssertNil(FilesSearchTool.Failure.invalid("bad").commandError)
        XCTAssertEqual(PersonalContextTool.Failure.disabled.commandError?.localizedDescription,
                       "[personal_context_disabled] " + PersonalContextTool.disabledMessage)
        XCTAssertEqual(PersonalContextTool.Failure.unavailable.commandError?.localizedDescription,
                       "[personal_context_unavailable] " + PersonalContextTool.unavailableMessage)
        XCTAssertNil(PersonalContextTool.Failure.invalid("bad").commandError)
    }

    func testWakeTouchConsumeCycle() throws {
        let (gate, root) = makeGate()
        defer { try? FileManager.default.removeItem(at: root) }
        XCTAssertFalse(gate.pendingWake)
        XCTAssertFalse(gate.consumeWake())
        try gate.touchWake()
        XCTAssertTrue(gate.pendingWake)
        XCTAssertTrue(gate.consumeWake())
        XCTAssertFalse(gate.pendingWake)
    }

    func testWakeErrorRoundTrip() throws {
        let (gate, root) = makeGate()
        defer { try? FileManager.default.removeItem(at: root) }
        XCTAssertNil(gate.readWakeError())
        gate.writeWakeError("engine offline")
        XCTAssertEqual(gate.readWakeError(), "engine offline")
        gate.clearWakeError()
        XCTAssertNil(gate.readWakeError())
    }

    func testDefaultRootFollowsStorageRootOverride() {
        let previousStorageRoot = ProcessInfo.processInfo.environment["LOKALBOT_STORAGE_ROOT"]
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("lokalbot-gate-env-\(UUID().uuidString)", isDirectory: true)
        setenv("LOKALBOT_STORAGE_ROOT", root.path, 1)
        defer {
            if let previousStorageRoot {
                setenv("LOKALBOT_STORAGE_ROOT", previousStorageRoot, 1)
            } else {
                unsetenv("LOKALBOT_STORAGE_ROOT")
            }
            try? FileManager.default.removeItem(at: root)
        }
        XCTAssertEqual(AgentAccessGate().root.path, root.path)
    }

    func testScopedCapabilityAuthorizesOnlyWhilePresentAndUnexpired() throws {
        let (gate, root) = makeGate()
        defer { try? FileManager.default.removeItem(at: root) }
        let capability = try gate.issueScopedCapability(validFor: 120)
        let environment = [AgentAccessGate.capabilityEnvironmentKey: capability.token]

        XCTAssertTrue(gate.isAuthorized(environment: environment))
        XCTAssertFalse(gate.isAuthorized(
            environment: environment,
            now: Date().addingTimeInterval(121)))
        XCTAssertFalse(gate.isAuthorized(environment: [
            AgentAccessGate.capabilityEnvironmentKey: capability.token + "tampered",
        ]))

        gate.revoke(capability)
        XCTAssertFalse(gate.isAuthorized(environment: environment))
    }

    func testGlobalToggleAuthorizesWithoutCapability() throws {
        let (gate, root) = makeGate()
        defer { try? FileManager.default.removeItem(at: root) }
        XCTAssertFalse(gate.isAuthorized(environment: [:]))
        try gate.enable()
        XCTAssertTrue(gate.isAuthorized(environment: [:]))
    }

    func testGateControlFilesAndDirectoriesUsePrivatePermissions() throws {
        let (gate, root) = makeGate()
        defer { try? FileManager.default.removeItem(at: root) }

        func mode(of url: URL) throws -> Int {
            let attributes = try FileManager.default.attributesOfItem(atPath: url.path)
            let number = try XCTUnwrap(attributes[.posixPermissions] as? NSNumber)
            return number.intValue & 0o777
        }

        try FileManager.default.createDirectory(
            at: gate.controlDirectory,
            withIntermediateDirectories: true,
            attributes: [.posixPermissions: 0o755])
        try FileManager.default.setAttributes(
            [.posixPermissions: 0o755],
            ofItemAtPath: gate.controlDirectory.path)
        try Data("stale".utf8).write(to: gate.accessMarkerURL)
        try FileManager.default.setAttributes(
            [.posixPermissions: 0o644],
            ofItemAtPath: gate.accessMarkerURL.path)

        try gate.enable()
        let capability = try gate.issueScopedCapability(validFor: 120)
        try gate.touchWake()
        gate.writeWakeError("server unavailable")

        let screenGate = ScreenMemoryAccessGate(root: root)
        try screenGate.enable(profile: .safeDefault)

        let settingsGate = SettingsControlGate(root: root)
        try settingsGate.enable()

        let filesGate = FilesAccessGate(root: root)
        try filesGate.enable()
        try filesGate.writeProjection(FilesAccessProjection(
            generatedAt: Date(timeIntervalSince1970: 1_780_000_000),
            folders: ["/tmp/docs"]))

        let personalGate = PersonalContextAccessGate(root: root)
        try personalGate.enable()
        try personalGate.writeProjection(PersonalContextProjection(
            generatedAt: Date(timeIntervalSince1970: 1_780_000_000),
            claims: []))

        let notesGate = AgentNotesAccessGate(root: root)
        try notesGate.enable()

        let setupURL = gate.controlDirectory.appendingPathComponent("setup-request.json")
        try AgentSetup.write(["mode": "local"], to: setupURL)

        XCTAssertEqual(try mode(of: gate.controlDirectory), 0o700)
        XCTAssertEqual(try mode(of: gate.capabilityDirectory), 0o700)
        XCTAssertEqual(try mode(of: gate.accessMarkerURL), 0o600)
        XCTAssertEqual(try mode(of: gate.wakeFileURL), 0o600)
        XCTAssertEqual(try mode(of: gate.wakeErrorURL), 0o600)
        XCTAssertEqual(try mode(of: screenGate.accessMarkerURL), 0o600)
        XCTAssertEqual(try mode(of: settingsGate.markerURL), 0o600)
        XCTAssertEqual(try mode(of: filesGate.accessMarkerURL), 0o600)
        XCTAssertEqual(try mode(of: filesGate.projectionURL), 0o600)
        XCTAssertEqual(try mode(of: personalGate.accessMarkerURL), 0o600)
        XCTAssertEqual(try mode(of: personalGate.projectionURL), 0o600)
        XCTAssertEqual(try mode(of: notesGate.accessMarkerURL), 0o600)
        XCTAssertEqual(try mode(of: setupURL), 0o600)

        let capabilityID = try XCTUnwrap(capability.token.split(separator: ".").first).lowercased()
        let capabilityFile = gate.capabilityDirectory.appendingPathComponent("\(capabilityID).json")
        XCTAssertEqual(try mode(of: capabilityFile), 0o600)

        let blockingDir = gate.controlDirectory.appendingPathComponent("occupied", isDirectory: true)
        try FileManager.default.createDirectory(at: blockingDir, withIntermediateDirectories: true)
        XCTAssertThrowsError(try PrivateFileWriter.writeAtomically(Data("x".utf8), to: blockingDir))
        let entries = try FileManager.default.contentsOfDirectory(atPath: gate.controlDirectory.path)
        XCTAssertFalse(entries.contains { $0.hasSuffix(".tmp") })
    }

    func testASymlinkedRuntimeFolderIsMadePrivateButASymlinkedControlFolderIsRefused() throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("lokalbot-private-root-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let target = root.appendingPathComponent("on-another-disk", isDirectory: true)
        try FileManager.default.createDirectory(
            at: target, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o755])
        let link = root.appendingPathComponent("me.dotenv.LokalBot", isDirectory: true)
        try FileManager.default.createSymbolicLink(at: link, withDestinationURL: target)
        func mode(of url: URL) throws -> Int {
            let attributes = try FileManager.default.attributesOfItem(atPath: url.path)
            let number = try XCTUnwrap(attributes[.posixPermissions] as? NSNumber)
            return number.intValue & 0o777
        }

        try PrivateFileWriter.ensurePrivateRootDirectory(at: link)
        XCTAssertEqual(try mode(of: target), 0o700)
        XCTAssertEqual(
            try FileManager.default.attributesOfItem(atPath: link.path)[.type] as? FileAttributeType,
            .typeSymbolicLink)
        XCTAssertThrowsError(try PrivateFileWriter.ensurePrivateDirectory(at: link))

        let gate = AgentAccessGate(root: root)
        let elsewhere = root.appendingPathComponent("elsewhere", isDirectory: true)
        try FileManager.default.createDirectory(at: elsewhere, withIntermediateDirectories: true)
        try FileManager.default.createSymbolicLink(at: gate.controlDirectory, withDestinationURL: elsewhere)
        XCTAssertThrowsError(try gate.enable())
        XCTAssertFalse(FileManager.default.fileExists(
            atPath: elsewhere.appendingPathComponent(gate.accessMarkerURL.lastPathComponent).path))
    }
}
