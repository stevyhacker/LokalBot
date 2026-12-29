import Darwin
import XCTest
@testable import LokalBot

final class LlamaServerIsolationTests: XCTestCase {

    func testReleasePortsNeverMove() {
        XCTAssertEqual(LlamaServerRole.allCases.map { $0.port(for: .release) },
                       [17_872, 17_873, 17_874, 17_875, 17_876, 17_877, 17_878])
        XCTAssertEqual(LlamaServerRole.allCases.map(\.releasePort),
                       [17_872, 17_873, 17_874, 17_875, 17_876, 17_877, 17_878])
    }

    func testEveryAppCopyGetsItsOwnPorts() {
        let ports = LocalRuntimeOwner.allCases.flatMap { owner in
            LlamaServerRole.allCases.map { $0.port(for: owner) }
        }
        XCTAssertEqual(Set(ports).count, LocalRuntimeOwner.allCases.count * LlamaServerRole.allCases.count)
    }

    func testRuntimeOwnerFollowsIdentityAndTheUnitTestHost() {
        XCTAssertEqual(LocalRuntimeOwner.resolve(identity: .release, isUnitTesting: false), .release)
        XCTAssertEqual(LocalRuntimeOwner.resolve(identity: .development, isUnitTesting: false), .development)
        XCTAssertEqual(LocalRuntimeOwner.resolve(identity: .uiTestHost, isUnitTesting: false), .uiTestHost)
        XCTAssertEqual(LocalRuntimeOwner.resolve(identity: .release, isUnitTesting: true), .unitTests)
    }

    func testResidencyIDsNameTheRoleNotThePort() {
        for role in LlamaServerRole.allCases {
            XCTAssertEqual(LlamaServerRole(residencyID: role.residencyID), role)
            for owner in LocalRuntimeOwner.allCases {
                XCTAssertFalse(role.residencyID.contains(String(role.port(for: owner))), role.residencyID)
            }
        }
        XCTAssertEqual(Set(LlamaServerRole.allCases.map(\.residencyID)).count, LlamaServerRole.allCases.count)
        XCTAssertNil(LlamaServerRole(residencyID: "llama-server:17873"))
    }

    func testOnlyTheUnitTestHostGetsADifferentRuntimeFolder() {
        let parent = URL(fileURLWithPath: "/Users/me/Library/Application Support", isDirectory: true)
        func folder(_ owner: LocalRuntimeOwner) -> String {
            AppDirectories.localServerSupport(for: owner, under: parent).lastPathComponent
        }
        XCTAssertEqual(folder(.release), "me.dotenv.LokalBot")
        XCTAssertEqual(folder(.development), "me.dotenv.LokalBot.dev")
        XCTAssertEqual(folder(.uiTestHost), "me.dotenv.LokalBot.uitesthost")
        XCTAssertEqual(folder(.unitTests), "me.dotenv.LokalBot.unit-tests")
    }

    func testUnitTestHostStaysOffTheInstalledAppsPortsAndMarkers() {
        XCTAssertEqual(LocalRuntimeOwner.current, .unitTests)
        let releasePorts = Set(LlamaServerRole.allCases.map(\.releasePort))
        for server in [LlamaServer.shared, .embedder, .cotyping] {
            XCTAssertFalse(releasePorts.contains(server.port), "port \(server.port)")
        }
        XCTAssertEqual(LlamaServer.embedder.port, LlamaServerRole.embedder.port(for: .unitTests))
        XCTAssertFalse(releasePorts.contains(LlamaServerRole.graniteASR.port))
        XCTAssertFalse(releasePorts.contains(URLSessionLlamaChatClient.mainServerBaseURL.port ?? 0))

        let installedApp = AppDirectories.applicationSupport(
            for: .release, under: AppDirectories.userApplicationSupport).standardizedFileURL
        XCTAssertNotEqual(AppDirectories.localServerSupport.standardizedFileURL, installedApp)
        XCTAssertNotEqual(
            LocalLlamaServerAuthentication.markerURL(port: LlamaServer.embedder.port)
                .deletingLastPathComponent().standardizedFileURL,
            installedApp)
    }

    func testRuntimeFolderAcceptsOnlyLokalBotLlamaCppRuntimes() {
        let support = URL(fileURLWithPath: "/Users/me/Library/Application Support", isDirectory: true)
        func folder(_ relativePath: String) -> String? {
            OrphanedLlamaServerPolicy.runtimeFolder(
                forExecutable: support.path + "/" + relativePath, under: support)?.lastPathComponent
        }
        XCTAssertEqual(folder("me.dotenv.LokalBot/llama-cpp/0c73a9/llama-server"), "me.dotenv.LokalBot")
        XCTAssertEqual(folder("me.dotenv.LokalBot.uitesthost/llama-cpp/0c73a9/llama-server"),
                       "me.dotenv.LokalBot.uitesthost")
        XCTAssertEqual(folder("me.dotenv.LokalBot.unit-tests/llama-cpp/0c73a9/llama-server"),
                       "me.dotenv.LokalBot.unit-tests")
        XCTAssertEqual(folder("me.dotenv.LokalBot.dev/llama-cpp/llama-server"), "me.dotenv.LokalBot.dev")

        XCTAssertNil(folder("me.dotenv.LokalBotOther/llama-cpp/0c73a9/llama-server"))
        XCTAssertNil(folder("com.example.Other/llama-cpp/0c73a9/llama-server"))
        XCTAssertNil(folder("me.dotenv.LokalBot/models/llama-server"))
        XCTAssertNil(folder("me.dotenv.LokalBot/llama-cpp/0c73a9/sherpa-onnx"))
        XCTAssertNil(folder("me.dotenv.LokalBot/llama-cpp/../../../bin/llama-server"))
        XCTAssertNil(OrphanedLlamaServerPolicy.runtimeFolder(
            forExecutable: "/opt/homebrew/bin/llama-server", under: support))
    }

    func testRuntimeFolderAcceptsLokalBotInferdRuntimesAndBundles() throws {
        let support = URL(fileURLWithPath: "/Users/me/Library/Application Support", isDirectory: true)
        func folder(_ relativePath: String) -> String? {
            OrphanedLlamaServerPolicy.runtimeFolder(
                forExecutable: support.path + "/" + relativePath, under: support)?.lastPathComponent
        }
        XCTAssertEqual(folder("me.dotenv.LokalBot/lokalbot-inferd/0c73a9/lokalbot-inferd"), "me.dotenv.LokalBot")
        XCTAssertEqual(folder("me.dotenv.LokalBot.dev/lokalbot-inferd/lokalbot-inferd"), "me.dotenv.LokalBot.dev")
        XCTAssertEqual(folder("me.dotenv.LokalBot.unit-tests/llama-cpp/lokalbot-inferd"), "me.dotenv.LokalBot.unit-tests")
        XCTAssertEqual(
            OrphanedLlamaServerPolicy.runtimeFolder(
                forExecutable: "/Applications/LokalBot.app/Contents/Helpers/lokalbot-inferd",
                under: support)?.lastPathComponent,
            "me.dotenv.LokalBot")
        XCTAssertEqual(
            OrphanedLlamaServerPolicy.runtimeFolder(
                forExecutable: "/Applications/LokalBot Dev.app/Contents/Helpers/lokalbot-inferd",
                under: support)?.lastPathComponent,
            "me.dotenv.LokalBot.dev")
        XCTAssertEqual(
            OrphanedLlamaServerPolicy.runtimeFolder(
                forExecutable: "/tmp/LokalBot UI Test Host.app/Contents/Helpers/lokalbot-inferd",
                under: support)?.lastPathComponent,
            "me.dotenv.LokalBot.uitesthost")

        XCTAssertNil(folder("com.example.Other/lokalbot-inferd/lokalbot-inferd"))
        XCTAssertNil(OrphanedLlamaServerPolicy.runtimeFolder(
            forExecutable: "/opt/homebrew/bin/lokalbot-inferd", under: support))
        XCTAssertNil(OrphanedLlamaServerPolicy.runtimeFolder(
            forExecutable: "/Applications/Other.app/Contents/Helpers/lokalbot-inferd", under: support))

        let tempRoot = FileManager.default.temporaryDirectory
            .appendingPathComponent("spoof-bundle-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempRoot) }
        let spoofContents = tempRoot.appendingPathComponent("LokalBot.app/Contents", isDirectory: true)
        let spoofHelpers = spoofContents.appendingPathComponent("Helpers", isDirectory: true)
        try FileManager.default.createDirectory(at: spoofHelpers, withIntermediateDirectories: true)
        let spoofPlist = """
        <?xml version="1.0" encoding="UTF-8"?>
        <!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
        <plist version="1.0"><dict><key>CFBundleIdentifier</key><string>com.example.Spoof</string></dict></plist>
        """
        try Data(spoofPlist.utf8).write(to: spoofContents.appendingPathComponent("Info.plist"))
        let spoofInferd = spoofHelpers.appendingPathComponent("lokalbot-inferd")
        XCTAssertNil(OrphanedLlamaServerPolicy.runtimeFolder(forExecutable: spoofInferd.path, under: support))
    }

    func testOnlyAMarkerWithALiveOwnerProtectsAHelper() {
        let marker = LocalLlamaServerMarker(
            pid: 42, port: 17_873, binaryPath: "/x/llama-server", modelPath: "/x/model.gguf",
            ownerID: UUID(), ownerPID: 7, ownerStartTime: 100, processStartTime: 500)
        func protects(_ marker: LocalLlamaServerMarker, helperStartTime: UInt64 = 500,
                      ownerExists: Bool, liveOwnerStartTime: UInt64?) -> Bool {
            OrphanedLlamaServerPolicy.markerShowsLiveOwner(
                marker, helperStartTime: helperStartTime,
                ownerExists: ownerExists, liveOwnerStartTime: liveOwnerStartTime)
        }

        XCTAssertTrue(protects(marker, ownerExists: true, liveOwnerStartTime: 100))
        XCTAssertTrue(protects(marker, ownerExists: true, liveOwnerStartTime: nil))
        XCTAssertFalse(protects(marker, ownerExists: false, liveOwnerStartTime: nil))
        XCTAssertFalse(protects(marker, ownerExists: true, liveOwnerStartTime: 999),
                       "the owner's PID now belongs to another process")
        XCTAssertFalse(protects(marker, helperStartTime: 501, ownerExists: true, liveOwnerStartTime: 100),
                       "the marker described an earlier process with the helper's PID")
        var unowned = marker
        unowned.ownerPID = nil
        XCTAssertFalse(protects(unowned, ownerExists: true, liveOwnerStartTime: 100))
    }
}

final class OrphanedLlamaServerReclaimTests: XCTestCase {
    private var root: URL!
    private var helpers: [pid_t] = []

    override func setUpWithError() throws {
        root = FileManager.default.temporaryDirectory
            .appendingPathComponent("lokalbot-orphan-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws {
        for pid in helpers where kill(pid, 0) == 0 { kill(pid, SIGKILL) }
        try? FileManager.default.removeItem(at: root)
    }

    func testStopsAHelperLeftBehindByAnotherAppCopy() async throws {
        let port = try unusedPort()
        let helper = try startHelper(in: "me.dotenv.LokalBot.uitesthost", port: port, reparented: true)
        try writeMarker(in: "me.dotenv.LokalBot.uitesthost", helper: helper, port: port,
                        ownerPID: try exitedProcessIdentifier(), ownerStartTime: 1)

        let stopped = await LlamaServer.stopOrphanedHelpers(
            LlamaServer.listeningPIDs(onPort: port), port: port, applicationSupport: root)

        XCTAssertEqual(stopped, [helper])
        XCTAssertTrue(LlamaServer.listeningPIDs(onPort: port).isEmpty)
    }

    func testStopsAnUnrecordedHelperOfTheSameCopy() async throws {
        let port = try unusedPort()
        let helper = try startHelper(in: "me.dotenv.LokalBot.unit-tests", port: port, reparented: true)

        let stopped = await LlamaServer.stopOrphanedHelpers([helper], port: port, applicationSupport: root)

        XCTAssertEqual(stopped, [helper])
    }

    func testLeavesAHelperAdoptedByALiveApp() async throws {
        let port = try unusedPort()
        let helper = try startHelper(in: "me.dotenv.LokalBot.dev", port: port, reparented: true)
        let owner = try XCTUnwrap(SystemResourceSampler.processUsage(for: getpid()))
        try writeMarker(in: "me.dotenv.LokalBot.dev", helper: helper, port: port,
                        ownerPID: getpid(), ownerStartTime: owner.startTime)

        let stopped = await LlamaServer.stopOrphanedHelpers([helper], port: port, applicationSupport: root)

        XCTAssertTrue(stopped.isEmpty)
        XCTAssertEqual(LlamaServer.listeningPIDs(onPort: port), [helper])
    }

    func testLeavesAHelperWhoseAppIsStillRunning() async throws {
        let port = try unusedPort()
        let helper = try startHelper(in: "me.dotenv.LokalBot.dev", port: port, reparented: false)

        let stopped = await LlamaServer.stopOrphanedHelpers([helper], port: port, applicationSupport: root)

        XCTAssertTrue(stopped.isEmpty)
        XCTAssertEqual(LlamaServer.listeningPIDs(onPort: port), [helper])
    }

    func testLeavesAServerOutsideLokalBotRuntimes() async throws {
        let port = try unusedPort()
        let helper = try startHelper(in: "com.example.Other", port: port, reparented: true)

        let stopped = await LlamaServer.stopOrphanedHelpers([helper], port: port, applicationSupport: root)

        XCTAssertTrue(stopped.isEmpty)
        XCTAssertEqual(LlamaServer.listeningPIDs(onPort: port), [helper])
    }

    func testStopsOrphanedBundledInferdAndProtectsLiveOwnerAcrossRuntimeFolders() async throws {
        let port = try unusedPort()
        let appHelpers = root
            .appendingPathComponent("LokalBot.app/Contents/Helpers", isDirectory: true)
        let helper = try startStandIn(in: appHelpers, executableName: "lokalbot-inferd", port: port, reparented: true)

        let unitTestsDir = root.appendingPathComponent("me.dotenv.LokalBot.unit-tests", isDirectory: true)
        try FileManager.default.createDirectory(at: unitTestsDir, withIntermediateDirectories: true)
        let owner = try XCTUnwrap(SystemResourceSampler.processUsage(for: getpid()))
        try writeMarker(in: "me.dotenv.LokalBot.unit-tests", helper: helper, port: port,
                        ownerPID: getpid(), ownerStartTime: owner.startTime)

        let whileLive = await LlamaServer.stopOrphanedHelpers([helper], port: port, applicationSupport: root)
        XCTAssertTrue(whileLive.isEmpty)
        XCTAssertEqual(LlamaServer.listeningPIDs(onPort: port), [helper])

        try writeMarker(in: "me.dotenv.LokalBot.unit-tests", helper: helper, port: port,
                        ownerPID: try exitedProcessIdentifier(), ownerStartTime: 1)
        let afterOwnerDied = await LlamaServer.stopOrphanedHelpers([helper], port: port, applicationSupport: root)
        XCTAssertEqual(afterOwnerDied, [helper])
        XCTAssertTrue(LlamaServer.listeningPIDs(onPort: port).isEmpty)
    }

    private func startHelper(in folder: String, port: Int, reparented: Bool) throws -> pid_t {
        let directory = root.appendingPathComponent(folder, isDirectory: true)
            .appendingPathComponent("llama-cpp/test", isDirectory: true)
        return try startStandIn(in: directory, executableName: "llama-server", port: port, reparented: reparented)
    }

    private func startStandIn(
        in directory: URL,
        executableName: String,
        port: Int,
        reparented: Bool
    ) throws -> pid_t {
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let executable = directory.appendingPathComponent(executableName)
        let source = try XCTUnwrap(Bundle(for: Self.self).url(
            forResource: "loopback-listener", withExtension: "c", subdirectory: "Fixtures"))
        let compiler = try run("/usr/bin/xcrun", ["--sdk", "macosx", "clang", source.path, "-o", executable.path])
        guard compiler.status == 0 else {
            throw HelperFailure(description: "Could not build the stand-in helper: \(compiler.output)")
        }
        let pid: pid_t
        if reparented {
            let shell = try run("/bin/sh", [
                "-c", "\"$0\" \"$1\" </dev/null >/dev/null 2>&1 & echo $!",
                executable.path, String(port),
            ])
            guard shell.status == 0, let started = pid_t(shell.output.trimmingCharacters(in: .whitespacesAndNewlines)) else {
                throw HelperFailure(description: "Could not start the stand-in helper: \(shell.output)")
            }
            pid = started
        } else {
            let process = Process()
            process.executableURL = executable
            process.arguments = [String(port)]
            process.standardInput = FileHandle.nullDevice
            process.standardOutput = FileHandle.nullDevice
            process.standardError = FileHandle.nullDevice
            try process.run()
            pid = process.processIdentifier
        }
        helpers.append(pid)
        for _ in 0..<100 {
            if LlamaServer.listeningPIDs(onPort: port).contains(pid) {
                XCTAssertEqual(LlamaServer.parentProcessIdentifier(of: pid) == 1, reparented)
                return pid
            }
            usleep(20_000)
        }
        throw HelperFailure(description: "listeningPIDs(onPort: \(port)) never reported the stand-in helper (pid \(pid))")
    }

    private struct HelperFailure: Error, CustomStringConvertible {
        let description: String
    }

    private func writeMarker(in folder: String, helper: pid_t, port: Int,
                             ownerPID: pid_t, ownerStartTime: UInt64) throws {
        let marker = LocalLlamaServerMarker(
            pid: helper, port: port,
            binaryPath: LlamaServer.processPath(for: helper) ?? "",
            modelPath: "/tmp/model.gguf",
            ownerID: UUID(), ownerPID: ownerPID, ownerStartTime: ownerStartTime,
            processStartTime: SystemResourceSampler.processUsage(for: helper)?.startTime)
        try JSONEncoder().encode(marker).write(to: root
            .appendingPathComponent(folder, isDirectory: true)
            .appendingPathComponent("llama-server-\(port).pid.json"))
    }

    private func exitedProcessIdentifier() throws -> pid_t {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/true")
        try process.run()
        process.waitUntilExit()
        return process.processIdentifier
    }

    private func unusedPort() throws -> Int {
        for _ in 0..<20 {
            let port = Int.random(in: 50_000...59_000)
            if LlamaServer.listeningPIDs(onPort: port).isEmpty { return port }
        }
        throw HelperFailure(description: "listeningPIDs reported a listener on 20 random ports in a row")
    }

    @discardableResult
    private func run(_ path: String, _ arguments: [String]) throws -> (status: Int32, output: String) {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: path)
        process.arguments = arguments
        let pipe = Pipe()
        process.standardOutput = pipe
        process.standardError = pipe
        try process.run()
        let data = pipe.fileHandleForReading.readDataToEndOfFile()
        process.waitUntilExit()
        return (process.terminationStatus, String(decoding: data, as: UTF8.self))
    }
}
