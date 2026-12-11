import Darwin
import Foundation
import os

@MainActor
final class AgentRuntimeInstaller: ObservableObject {

    typealias PackageInstaller = @Sendable (_ bun: URL, _ template: URL, _ destination: URL) async throws -> Void
    typealias InstallationChecker = (_ root: URL, _ manifest: AgentRuntimeManifest) -> Bool
    typealias RuntimeVerifier = @Sendable (URL, AgentRuntimeManifest) async -> Bool

    nonisolated static let packageInstallTimeout: Duration = .seconds(600)
    nonisolated static let unpackTimeout: Duration = .seconds(120)

    private nonisolated static let workQueue = DispatchQueue(
        label: "me.dotenv.LokalBot.agent-installer",
        qos: .utility)

    enum Phase: Equatable {
        case checking
        case idle
        case downloading(name: String, progress: Double)
        case installing(name: String)
        case installed
        case failed(String)
    }

    @Published private(set) var phase: Phase = .idle

    private let root: URL
    private let session: URLSession
    private let runtimeTemplate: URL
    private let packageInstaller: PackageInstaller
    private let installationChecker: InstallationChecker
    private let runtimeVerifier: RuntimeVerifier
    private var operationInProgress = false
    private var activeInstallTask: Task<Void, Never>?

    init(root: URL = AgentRuntimeLayout.defaultRoot,
         session: URLSession = .shared,
         runtimeTemplate: URL? = nil,
         packageInstaller: @escaping PackageInstaller = {
             try await AgentRuntimeInstaller.installPackages(bun: $0, template: $1, destination: $2)
         },
         installationChecker: @escaping InstallationChecker = { root, manifest in
             AgentRuntimeLayout.isInstalled(under: root, manifest: manifest)
         },
         runtimeVerifier: @escaping RuntimeVerifier = { root, manifest in
             await AgentRuntimeInstaller.verifyInstalledRuntime(root: root, manifest: manifest)
         }) {
        self.root = root
        self.session = session
        self.runtimeTemplate = runtimeTemplate
            ?? Bundle.main.resourceURL?.appendingPathComponent("pi/runtime", isDirectory: true)
            ?? URL(fileURLWithPath: "pi/runtime", isDirectory: true)
        self.packageInstaller = packageInstaller
        self.installationChecker = installationChecker
        self.runtimeVerifier = runtimeVerifier
#if LOKALBOT_UI_TEST_HOST
        if ProcessInfo.processInfo.environment["LOKALBOT_AGENT_UI_TEST_READY"] == "1" {
            phase = .installed
        } else {
            phase = installationChecker(root, .current) ? .installed : .idle
        }
#else
        phase = installationChecker(root, .current) ? .installed : .idle
#endif
    }

    func cancel() {
        activeInstallTask?.cancel()
    }

    @discardableResult
    func verifyInstalledState(manifest: AgentRuntimeManifest = .current) async -> Bool {
#if LOKALBOT_UI_TEST_HOST
        if ProcessInfo.processInfo.environment["LOKALBOT_AGENT_UI_TEST_READY"] == "1" {
            phase = .installed
            return true
        }
#endif
        guard !operationInProgress else { return phase == .installed }
        operationInProgress = true
        phase = .checking
        let installed = await runtimeVerifier(root, manifest)
        operationInProgress = false
        phase = installed
            ? .installed
            : .failed("The installed Agent runtime failed its integrity check. Repair it before starting another session.")
        return installed
    }

    func installIfNeeded(manifest: AgentRuntimeManifest = .current) async {
        await install(manifest: manifest, force: false)
    }

    func repair(manifest: AgentRuntimeManifest = .current) async {
        await install(manifest: manifest, force: true)
    }

    private func install(manifest: AgentRuntimeManifest, force: Bool) async {
        guard !operationInProgress else { return }
        operationInProgress = true
        let task = Task<Void, Never> { @MainActor [weak self] in
            await self?.performInstall(manifest: manifest, force: force)
        }
        activeInstallTask = task
        await withTaskCancellationHandler {
            await task.value
        } onCancel: {
            task.cancel()
        }
        if activeInstallTask == task { activeInstallTask = nil }
        operationInProgress = false
    }

    private func performInstall(manifest: AgentRuntimeManifest, force: Bool) async {
        if !force, installationChecker(root, manifest) {
            phase = .installed
            return
        }
        let root = self.root
        let template = self.runtimeTemplate
        let installer = self.packageInstaller
        let staging = root.deletingLastPathComponent()
            .appendingPathComponent("agent-runtime.staging-\(UUID().uuidString)", isDirectory: true)
        do {
            try await Self.runBlocking {
                try FileManager.default.createDirectory(at: staging, withIntermediateDirectories: true)
            }

            let bunArchive = try await download(manifest.bun, into: staging)

            phase = .installing(name: manifest.bun.name)
            let bunStage = staging.appendingPathComponent("bun-extract", isDirectory: true)
            try await Self.unpack(bunArchive, kind: manifest.bun.archiveKind, into: bunStage)

            let (bunBinary, bunBinaryDigest) = try await Self.runBlocking { () -> (URL, String) in
                let binary = bunStage.appendingPathComponent("bun-darwin-aarch64/bun")
                guard FileManager.default.fileExists(atPath: binary.path) else {
                    throw InstallError.layout("bun binary missing from archive")
                }
                try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: binary.path)
                let digest = try SHA256Verifier.hexDigest(of: binary)
                if let expected = manifest.bunBinarySHA256, digest != expected.lowercased() {
                    throw InstallError.checksum(manifest.bun.name)
                }
                try Self.verifyTemplate(template, manifest: manifest)
                return (binary, digest)
            }

            phase = .installing(name: "pi \(AgentRuntimeManifest.piVersion)")
            let piStage = staging.appendingPathComponent("pi-install", isDirectory: true)
            try await Self.runPackageInstaller(installer, bun: bunBinary, template: template, destination: piStage)

            try await Self.runBlocking {
                let stagedCLI = piStage.appendingPathComponent(
                    "node_modules/@earendil-works/pi-coding-agent/dist/bundle/cli.js")
                guard FileManager.default.fileExists(atPath: stagedCLI.path) else {
                    throw InstallError.layout("pi cli.js missing from bundle")
                }
                let piCLIDigest = try SHA256Verifier.hexDigest(of: stagedCLI)
                if let expected = manifest.piCLISHA256, piCLIDigest != expected.lowercased() {
                    throw InstallError.checksum("pi \(AgentRuntimeManifest.piVersion)")
                }
                let piRuntimeTreeDigest = try SHA256Verifier.treeHexDigest(of: piStage)
                if let expected = manifest.piRuntimeTreeSHA256,
                   piRuntimeTreeDigest != expected.lowercased() {
                    throw InstallError.checksum("pi \(AgentRuntimeManifest.piVersion) runtime")
                }

                let assembled = staging.appendingPathComponent("agent-runtime", isDirectory: true)
                try FileManager.default.createDirectory(
                    at: assembled.appendingPathComponent("bun", isDirectory: true),
                    withIntermediateDirectories: true)
                let installedBun = assembled.appendingPathComponent("bun/bun")
                try FileManager.default.moveItem(at: bunBinary, to: installedBun)
                try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: installedBun.path)
                try FileManager.default.moveItem(at: piStage, to: assembled.appendingPathComponent("pi"))

                let packageDigest = try SHA256Verifier.hexDigest(
                    of: assembled.appendingPathComponent("pi/package.json"))
                let lockDigest = try SHA256Verifier.hexDigest(
                    of: assembled.appendingPathComponent("pi/bun.lock"))
                let marker = AgentRuntimeVersionMarker(
                    bunVersion: AgentRuntimeManifest.bunVersion,
                    piVersion: AgentRuntimeManifest.piVersion,
                    bunArchiveSHA256: manifest.bun.sha256.lowercased(),
                    bunBinarySHA256: bunBinaryDigest,
                    piCLISHA256: piCLIDigest,
                    packageJSONSHA256: packageDigest,
                    lockfileSHA256: lockDigest,
                    piRuntimeTreeSHA256: piRuntimeTreeDigest)
                let markerURL = AgentRuntimeLayout.versionMarker(under: assembled)
                try JSONEncoder().encode(marker).write(to: markerURL, options: .atomic)
                try FileManager.default.setAttributes(
                    [.posixPermissions: 0o600], ofItemAtPath: markerURL.path)

                try Self.replaceDirectoryAtomically(at: root, with: assembled)
            }
            await Self.removeDirectoryOffMain(staging)
            phase = .installed
        } catch is CancellationError {
            await Self.removeDirectoryOffMain(staging)
            phase = installationChecker(root, manifest) ? .installed : .idle
        } catch {
            await Self.removeDirectoryOffMain(staging)
            if Task.isCancelled {
                phase = installationChecker(root, manifest) ? .installed : .idle
            } else {
                phase = .failed(Self.userMessage(for: error))
            }
        }
    }

    nonisolated private static func runPackageInstaller(
        _ installer: @escaping PackageInstaller,
        bun: URL,
        template: URL,
        destination: URL
    ) async throws {
        try Task.checkCancellation()
        try await installer(bun, template, destination)
    }

    nonisolated private static func replaceDirectoryAtomically(at root: URL, with assembled: URL) throws {
        let parent = root.deletingLastPathComponent()
        try FileManager.default.createDirectory(at: parent, withIntermediateDirectories: true)
        if FileManager.default.fileExists(atPath: root.path) {
            _ = try FileManager.default.replaceItemAt(
                root,
                withItemAt: assembled,
                backupItemName: nil,
                options: .usingNewMetadataOnly)
        } else {
            do {
                try FileManager.default.moveItem(at: assembled, to: root)
            } catch CocoaError.fileWriteFileExists {
                _ = try FileManager.default.replaceItemAt(
                    root,
                    withItemAt: assembled,
                    backupItemName: nil,
                    options: .usingNewMetadataOnly)
            }
        }
    }

    nonisolated static func verifyInstalledRuntime(
        root: URL,
        manifest: AgentRuntimeManifest
    ) async -> Bool {
        await withCheckedContinuation { continuation in
            workQueue.async {
                continuation.resume(returning: AgentRuntimeLayout.isIntegrityValid(under: root, manifest: manifest))
            }
        }
    }

    nonisolated static func installPackages(
        bun: URL,
        template: URL,
        destination: URL,
        timeout: Duration = packageInstallTimeout
    ) async throws {
        let logURL = destination.appendingPathComponent("install.log")
        let cacheDir = destination.deletingLastPathComponent()
            .appendingPathComponent("bun-cache-\(UUID().uuidString)", isDirectory: true)
        let log: FileHandle = try await runBlocking {
            let packageJSON = template.appendingPathComponent("package.json")
            let lockfile = template.appendingPathComponent("bun.lock")
            guard FileManager.default.fileExists(atPath: packageJSON.path),
                  FileManager.default.fileExists(atPath: lockfile.path) else {
                throw InstallError.layout("the bundled pi package manifest is missing")
            }

            try FileManager.default.createDirectory(at: destination, withIntermediateDirectories: true)
            try FileManager.default.createDirectory(at: cacheDir, withIntermediateDirectories: true)
            try FileManager.default.copyItem(at: packageJSON,
                                             to: destination.appendingPathComponent("package.json"))
            try FileManager.default.copyItem(at: lockfile,
                                             to: destination.appendingPathComponent("bun.lock"))

            FileManager.default.createFile(atPath: logURL.path, contents: nil)
            return try FileHandle(forWritingTo: logURL)
        }

        var environment = ProcessInfo.processInfo.environment
        environment["BUN_INSTALL_CACHE_DIR"] = cacheDir.path
        environment["BUN_NO_UPDATE_NOTIFIER"] = "1"

        let process = Process()
        process.executableURL = bun
        process.arguments = ["install", "--production", "--frozen-lockfile", "--ignore-scripts"]
        process.currentDirectoryURL = destination
        process.environment = environment
        process.standardOutput = log
        process.standardError = log

        let status: Int32
        do {
            status = try await runProcess(process, label: "pi package install", timeout: timeout)
        } catch {
            await runCleanup {
                try? log.close()
                try? FileManager.default.removeItem(at: logURL)
                try? FileManager.default.removeItem(at: cacheDir)
            }
            throw error
        }

        let detail: String? = await runCleanup {
            try? log.synchronize()
            try? log.close()
            let snippet: String?
            if status != 0 {
                let data = (try? Data(contentsOf: logURL)) ?? Data()
                let fullDetail = String(data: data, encoding: .utf8)?
                    .trimmingCharacters(in: .whitespacesAndNewlines)
                snippet = fullDetail.map { String($0.suffix(2_000)) }
            } else {
                snippet = nil
            }
            try? FileManager.default.removeItem(at: logURL)
            try? FileManager.default.removeItem(at: cacheDir)
            return snippet
        }
        guard status == 0 else {
            throw InstallError.packageInstall(detail?.isEmpty == false ? detail! : "exit \(status)")
        }
    }

    nonisolated private static func verifyTemplate(
        _ template: URL,
        manifest: AgentRuntimeManifest
    ) throws {
        let packageJSON = template.appendingPathComponent("package.json")
        let lockfile = template.appendingPathComponent("bun.lock")
        if let expected = manifest.packageJSONSHA256,
           try SHA256Verifier.hexDigest(of: packageJSON) != expected.lowercased() {
            throw InstallError.checksum("pi package manifest")
        }
        if let expected = manifest.lockfileSHA256,
           try SHA256Verifier.hexDigest(of: lockfile) != expected.lowercased() {
            throw InstallError.checksum("pi lockfile")
        }
    }

    private func download(_ artifact: AgentRuntimeArtifact, into staging: URL) async throws -> URL {
        phase = .downloading(name: artifact.name, progress: 0)
        let destination = staging.appendingPathComponent(artifact.url.lastPathComponent)
        if artifact.url.isFileURL {
            try await Self.runBlocking {
                try FileManager.default.copyItem(at: artifact.url, to: destination)
            }
        } else {
            phase = .downloading(name: artifact.name, progress: -1)
            let (temporary, response) = try await session.download(from: artifact.url)
            if let http = response as? HTTPURLResponse, http.statusCode != 200 {
                await Self.removeDirectoryOffMain(temporary)
                throw InstallError.download(artifact.name, "HTTP \(http.statusCode)")
            }
            try await Self.runBlocking {
                do {
                    try FileManager.default.moveItem(at: temporary, to: destination)
                } catch {
                    try? FileManager.default.removeItem(at: temporary)
                    throw error
                }
            }
        }
        phase = .downloading(name: artifact.name, progress: 1)

        let matches = try await Self.runBlocking {
            try SHA256Verifier.hexDigest(of: destination).lowercased() == artifact.sha256.lowercased()
        }
        guard matches else {
            throw InstallError.checksum(artifact.name)
        }
        return destination
    }

    nonisolated static func unpack(
        _ archive: URL,
        kind: AgentArchiveKind,
        into directory: URL,
        timeout: Duration = unpackTimeout
    ) async throws {
        try await runBlocking {
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        }
        let process = Process()
        switch kind {
        case .zip:
            process.executableURL = URL(fileURLWithPath: "/usr/bin/unzip")
            process.arguments = ["-q", archive.path, "-d", directory.path]
        case .tarGz:
            process.executableURL = URL(fileURLWithPath: "/usr/bin/tar")
            process.arguments = ["-xzf", archive.path, "-C", directory.path]
        }
        let status = try await runProcess(process, label: archive.lastPathComponent, timeout: timeout)
        guard status == 0 else {
            throw InstallError.unpack(archive.lastPathComponent, status)
        }
    }

    nonisolated private static func runBlocking<T: Sendable>(
        _ work: @escaping @Sendable () throws -> T
    ) async throws -> T {
        try Task.checkCancellation()
        let cancelled = OSAllocatedUnfairLock(initialState: false)
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                workQueue.async {
                    if cancelled.withLock({ $0 }) {
                        continuation.resume(throwing: CancellationError())
                        return
                    }
                    continuation.resume(with: Result { try work() })
                }
            }
        } onCancel: {
            cancelled.withLock { $0 = true }
        }
    }

    nonisolated private static func runCleanup<T: Sendable>(
        _ work: @escaping @Sendable () -> T
    ) async -> T {
        await withCheckedContinuation { continuation in
            workQueue.async {
                continuation.resume(returning: work())
            }
        }
    }

    nonisolated private static func removeDirectoryOffMain(_ url: URL) async {
        await runCleanup {
            try? FileManager.default.removeItem(at: url)
        }
    }

    private final class ProcessRunState: @unchecked Sendable {
        enum Outcome {
            case exited(Int32)
            case cancelled
            case timedOut
            case launchFailed(Error)
        }

        private struct Data {
            var continuation: CheckedContinuation<Outcome, Never>?
            var finished: Outcome?
            var started = false
            var pendingStop: Outcome?
            var killScheduled = false
        }

        private let lock = OSAllocatedUnfairLock(initialState: Data())

        func attach(_ continuation: CheckedContinuation<Outcome, Never>) {
            let immediate: Outcome? = lock.withLock { state in
                if let finished = state.finished { return finished }
                state.continuation = continuation
                return nil
            }
            if let immediate { continuation.resume(returning: immediate) }
        }

        func shouldLaunch() -> Outcome? {
            lock.withLock { $0.pendingStop }
        }

        func markStarted() -> Outcome? {
            lock.withLock { state in
                state.started = true
                return state.pendingStop
            }
        }

        func requestStop(_ reason: Outcome) -> Bool {
            lock.withLock { state in
                guard state.finished == nil else { return false }
                if state.pendingStop == nil { state.pendingStop = reason }
                return state.started
            }
        }

        func markKillScheduled() -> Bool {
            lock.withLock { state in
                guard state.finished == nil, !state.killScheduled else { return false }
                state.killScheduled = true
                return true
            }
        }

        func finishOnExit(status: Int32) {
            let outcome: Outcome = lock.withLock { state in
                state.pendingStop ?? .exited(status)
            }
            finish(outcome)
        }

        func finish(_ outcome: Outcome) {
            let continuation: CheckedContinuation<Outcome, Never>? = lock.withLock { state in
                guard state.finished == nil else { return nil }
                state.finished = outcome
                let pending = state.continuation
                state.continuation = nil
                return pending
            }
            continuation?.resume(returning: outcome)
        }
    }

    nonisolated private static func dispatchInterval(for duration: Duration) -> DispatchTimeInterval {
        let components = duration.components
        let millis = components.seconds * 1_000 + components.attoseconds / 1_000_000_000_000_000
        return .milliseconds(Int(max(1, min(millis, Int64(Int.max)))))
    }

    nonisolated private static func terminateProcess(
        _ process: Process,
        state: ProcessRunState,
        reason: ProcessRunState.Outcome
    ) {
        guard state.markKillScheduled() else { return }
        let pid = process.processIdentifier
        if process.isRunning {
            process.terminate()
        }
        workQueue.asyncAfter(deadline: .now() + .seconds(2)) {
            if process.isRunning, pid > 0 {
                kill(pid, SIGKILL)
            }
            workQueue.asyncAfter(deadline: .now() + .seconds(1)) {
                state.finish(reason)
            }
        }
    }

    nonisolated private static func runProcess(
        _ process: Process,
        label: String,
        timeout: Duration
    ) async throws -> Int32 {
        try Task.checkCancellation()
        let state = ProcessRunState()
        process.terminationHandler = { finished in
            state.finishOnExit(status: finished.terminationStatus)
        }
        let timeoutItem = DispatchWorkItem {
            if state.requestStop(.timedOut) {
                Self.terminateProcess(process, state: state, reason: .timedOut)
            }
        }
        workQueue.asyncAfter(deadline: .now() + dispatchInterval(for: timeout), execute: timeoutItem)
        defer { timeoutItem.cancel() }

        let outcome: ProcessRunState.Outcome = await withTaskCancellationHandler {
            await withCheckedContinuation { continuation in
                state.attach(continuation)
                workQueue.async {
                    if let stop = state.shouldLaunch() {
                        state.finish(stop)
                        return
                    }
                    do {
                        try process.run()
                    } catch {
                        state.finish(.launchFailed(error))
                        return
                    }
                    if let stop = state.markStarted() {
                        Self.terminateProcess(process, state: state, reason: stop)
                    }
                }
            }
        } onCancel: {
            if state.requestStop(.cancelled) {
                Self.terminateProcess(process, state: state, reason: .cancelled)
            }
        }

        switch outcome {
        case .exited(let status):
            return status
        case .cancelled:
            throw CancellationError()
        case .timedOut:
            throw InstallError.timedOut(label)
        case .launchFailed(let error):
            throw error
        }
    }

    enum InstallError: Error {
        case download(String, String)
        case checksum(String)
        case unpack(String, Int32)
        case layout(String)
        case packageInstall(String)
        case timedOut(String)
    }

    private static func userMessage(for error: Error) -> String {
        switch error {
        case InstallError.download(let name, let detail):
            return "Couldn't download \(name) (\(detail)). Check your connection and try again."
        case InstallError.checksum(let name):
            return "The downloaded \(name) failed its checksum and was discarded. Try again; if it keeps failing, the release may have been tampered with."
        case InstallError.unpack(let file, let code):
            return "Couldn't unpack \(file) (exit \(code))."
        case InstallError.layout(let detail):
            return "Agent setup couldn't find the expected files: \(detail)."
        case InstallError.packageInstall(let detail):
            return "Couldn't install pi from the public package registry. Check your connection and try again.\n\(detail)"
        case InstallError.timedOut(let detail):
            return "Agent setup timed out during \(detail). Check your connection and try again."
        default:
            return "Setup failed: \(error.localizedDescription)"
        }
    }
}
