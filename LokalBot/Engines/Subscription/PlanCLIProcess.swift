import Darwin
import Foundation

enum PlanCLIProcess {
    static let providerSecretEnvironmentKeys: Set<String> = [
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_AUTH_TOKEN",
        "OPENAI_API_KEY",
        "GEMINI_API_KEY",
        "GOOGLE_API_KEY",
        "GOOGLE_CLOUD_API_KEY",
        "OPENROUTER_API_KEY",
        "DEEPSEEK_API_KEY",
        "GROQ_API_KEY",
        "XAI_API_KEY",
        "VERCEL_AI_GATEWAY_API_KEY",
    ]

    static func strippingProviderSecrets(_ base: [String: String]) -> [String: String] {
        base.filter { !providerSecretEnvironmentKeys.contains($0.key) }
    }

    static func isTrustedExecutable(atPath path: String) -> Bool {
        guard path.hasPrefix("/"), FileManager.default.isExecutableFile(atPath: path) else { return false }
        let uid = geteuid()
        func safeEntry(_ target: String) -> Bool {
            var info = stat()
            guard stat(target, &info) == 0 else { return false }
            let ownerOK = info.st_uid == 0 || info.st_uid == uid
            let notWorldWritable = (info.st_mode & S_IWOTH) == 0
            return ownerOK && notWorldWritable
        }
        let parent = URL(fileURLWithPath: path).deletingLastPathComponent().path
        let resolved = URL(fileURLWithPath: path).resolvingSymlinksInPath().path
        let resolvedParent = URL(fileURLWithPath: resolved).deletingLastPathComponent().path
        return safeEntry(parent) && safeEntry(resolved) && safeEntry(resolvedParent)
    }
    struct Output: Sendable {
        var status: Int32
        var stdout: Data
        var stderrTail: String
    }

    static func run(
        executable: URL,
        arguments: [String],
        environment: [String: String],
        workingDirectory: URL? = nil,
        input: Data = Data(),
        timeout: Duration = .seconds(900),
        postExitDrain: Duration = .milliseconds(500),
        programName: String,
        notInstalledError: @autoclosure () -> Error,
        failedError: (String) -> Error,
        onLine: (@Sendable (String) -> Void)? = nil
    ) async throws -> Output {
        guard FileManager.default.isExecutableFile(atPath: executable.path) else {
            throw notInstalledError()
        }
        let process = Process()
        process.executableURL = executable
        process.arguments = arguments
        process.environment = environment
        if let workingDirectory { process.currentDirectoryURL = workingDirectory }
        let stdin = Pipe()
        let stdout = Pipe()
        let stderr = Pipe()
        process.standardInput = stdin
        process.standardOutput = stdout
        process.standardError = stderr
        let collector = OutputCollector(onLine: onLine)
        let processExited = BoundedSignal()
        let stdoutEOF = BoundedSignal()
        let stderrEOF = BoundedSignal()
        let stopper = ProcessStopper(process)
        stdout.fileHandleForReading.readabilityHandler = { handle in
            let data = handle.availableData
            if data.isEmpty {
                handle.readabilityHandler = nil
                collector.finishStdout()
                stdoutEOF.signal()
            } else {
                collector.appendStdout(data)
            }
        }
        stderr.fileHandleForReading.readabilityHandler = { handle in
            let data = handle.availableData
            if data.isEmpty {
                handle.readabilityHandler = nil
                stderrEOF.signal()
            } else {
                collector.appendStderr(data)
            }
        }
        defer {
            process.terminationHandler = nil
            stdout.fileHandleForReading.readabilityHandler = nil
            stderr.fileHandleForReading.readabilityHandler = nil
        }
        process.terminationHandler = { [weak stopper] _ in
            stopper?.markExited()
            processExited.signal()
        }

        let writer = stdin.fileHandleForWriting
        _ = fcntl(writer.fileDescriptor, F_SETNOSIGPIPE, 1)
        do {
            try process.run()
        } catch {
            process.terminationHandler = nil
            stdout.fileHandleForReading.readabilityHandler = nil
            stderr.fileHandleForReading.readabilityHandler = nil
            throw failedError("\(programName) couldn't start: \(error.localizedDescription)")
        }
        DispatchQueue.global(qos: .userInitiated).async {
            try? writer.write(contentsOf: input)
            try? writer.close()
        }
        let timeoutTask = Task {
            try? await Task.sleep(for: timeout)
            if !Task.isCancelled { stopper.stop(reason: "timed out") }
        }
        defer { timeoutTask.cancel() }
        await withTaskCancellationHandler {
            await processExited.wait()
        } onCancel: {
            stopper.stop(reason: "cancelled")
        }
        timeoutTask.cancel()
        if !Task.isCancelled && stopper.reason == nil {
            let drainMs = Self.drainMilliseconds(from: postExitDrain)
            await withTaskCancellationHandler {
                async let drainStdout: Void = stdoutEOF.wait(timeoutMilliseconds: drainMs)
                async let drainStderr: Void = stderrEOF.wait(timeoutMilliseconds: drainMs)
                _ = await (drainStdout, drainStderr)
            } onCancel: {
                stdoutEOF.signal()
                stderrEOF.signal()
            }
        }
        stdout.fileHandleForReading.readabilityHandler = nil
        stderr.fileHandleForReading.readabilityHandler = nil
        collector.finishStdout()
        if Task.isCancelled { throw CancellationError() }
        if stopper.reason == "timed out" {
            let seconds = timeout.components.seconds
            let limit = seconds < 60 ? "\(seconds) seconds"
                : seconds < 120 ? "1 minute" : "\(seconds / 60) minutes"
            throw failedError("\(programName) didn't finish within \(limit).")
        }
        return Output(status: process.terminationStatus, stdout: collector.stdout, stderrTail: collector.stderrTail)
    }

    private static func drainMilliseconds(from duration: Duration) -> Int {
        let (seconds, attoseconds) = duration.components
        let millis = seconds.multipliedReportingOverflow(by: 1_000)
        if millis.overflow { return Int.max }
        let total = millis.partialValue + attoseconds / 1_000_000_000_000_000
        return Int(max(0, min(Int64(Int.max), total)))
    }

    static func withPrivateDirectory<T>(
        prefix: String,
        files: [String: Data],
        failedError: (String) -> Error,
        body: (URL) async throws -> T
    ) async throws -> T {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("\(prefix)-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: false,
                                                attributes: [.posixPermissions: 0o700])
        defer { try? FileManager.default.removeItem(at: directory) }
        for (name, data) in files {
            let url = directory.appendingPathComponent(name)
            let parent = url.deletingLastPathComponent()
            if parent.path != directory.path {
                try FileManager.default.createDirectory(at: parent, withIntermediateDirectories: true,
                                                        attributes: [.posixPermissions: 0o700])
            }
            guard FileManager.default.createFile(atPath: url.path, contents: data,
                                                 attributes: [.posixPermissions: 0o600]) else {
                throw failedError("LokalBot couldn't prepare the request.")
            }
        }
        return try await body(directory)
    }

    static func locateWithLoginShell(
        command: String,
        environment: [String: String] = ProcessInfo.processInfo.environment
    ) async -> URL? {
        let shell = environment["SHELL"].flatMap { $0.hasPrefix("/") ? $0 : nil } ?? "/bin/zsh"
        guard isTrustedExecutable(atPath: shell),
              let output = try? await run(
                executable: URL(fileURLWithPath: shell),
                arguments: ["-lc", "command -v \(command)"],
                environment: strippingProviderSecrets(environment),
                timeout: .seconds(5),
                programName: command,
                notInstalledError: CancellationError(),
                failedError: { _ in CancellationError() }) else { return nil }
        let path = String(decoding: output.stdout, as: UTF8.self)
            .split(separator: "\n").last.map { $0.trimmingCharacters(in: .whitespaces) } ?? ""
        guard isTrustedExecutable(atPath: path) else { return nil }
        return URL(fileURLWithPath: path)
    }

    private final class OutputCollector: @unchecked Sendable {
        private let lock = NSLock()
        private let onLine: (@Sendable (String) -> Void)?
        private var stdoutData = Data()
        private var pendingLine = Data()
        private var stderrData = Data()

        init(onLine: (@Sendable (String) -> Void)?) {
            self.onLine = onLine
        }

        var stdout: Data { lock.withLock { stdoutData } }
        var stderrTail: String { lock.withLock { String(decoding: stderrData, as: UTF8.self) } }

        func appendStdout(_ data: Data) {
            var lines: [String] = []
            lock.withLock {
                stdoutData.append(data)
                guard onLine != nil else { return }
                pendingLine.append(data)
                while let newline = pendingLine.firstIndex(of: 0x0A) {
                    lines.append(String(decoding: pendingLine[pendingLine.startIndex..<newline], as: UTF8.self))
                    pendingLine.removeSubrange(pendingLine.startIndex...newline)
                }
            }
            lines.forEach { onLine?($0) }
        }

        func finishStdout() {
            let last: String? = lock.withLock {
                guard onLine != nil, !pendingLine.isEmpty else { return nil }
                defer { pendingLine.removeAll() }
                return String(decoding: pendingLine, as: UTF8.self)
            }
            if let last { onLine?(last) }
        }

        func appendStderr(_ data: Data) {
            lock.withLock {
                stderrData.append(data)
                if stderrData.count > 16_384 { stderrData = stderrData.suffix(16_384) }
            }
        }
    }

    private final class ProcessStopper: @unchecked Sendable {
        private let process: Process
        private let lock = NSLock()
        private var stopReason: String?
        private var exited = false

        init(_ process: Process) {
            self.process = process
        }

        var reason: String? { lock.withLock { stopReason } }

        func markExited() {
            lock.withLock { exited = true }
        }

        func stop(reason: String) {
            let first: Bool = lock.withLock {
                guard stopReason == nil, !exited else { return false }
                stopReason = reason
                return true
            }
            guard first, process.isRunning else { return }
            process.terminate()
            let process = process
            DispatchQueue.global().asyncAfter(deadline: .now() + 2) {
                if process.isRunning { kill(process.processIdentifier, SIGKILL) }
            }
        }
    }

    private final class BoundedSignal: @unchecked Sendable {
        private let lock = NSLock()
        private var signaled = false
        private var resumed = false
        private var continuation: CheckedContinuation<Void, Never>?

        func signal() {
            let pending: CheckedContinuation<Void, Never>? = lock.withLock {
                guard !signaled else { return nil }
                signaled = true
                guard !resumed, let cont = continuation else { return nil }
                resumed = true
                continuation = nil
                return cont
            }
            pending?.resume()
        }

        func wait(timeoutMilliseconds: Int? = nil) async {
            await withCheckedContinuation { (cont: CheckedContinuation<Void, Never>) in
                let ready: Bool = lock.withLock {
                    if signaled {
                        resumed = true
                        return true
                    }
                    continuation = cont
                    return false
                }
                if ready {
                    cont.resume()
                    return
                }
                guard let timeoutMilliseconds else { return }
                let delay = DispatchTimeInterval.milliseconds(max(0, timeoutMilliseconds))
                DispatchQueue.global().asyncAfter(deadline: .now() + delay) {
                    let pending: CheckedContinuation<Void, Never>? = self.lock.withLock {
                        guard !self.resumed, let stored = self.continuation else { return nil }
                        self.resumed = true
                        self.continuation = nil
                        return stored
                    }
                    pending?.resume()
                }
            }
        }
    }

    static func matchedHTTPStatus(_ lowered: String, codes: [Int]) -> Int? {
        codes.first { containsHTTPStatus(lowered, code: $0) }
    }

    static func containsHTTPStatus(_ lowered: String, code: Int) -> Bool {
        let reasons = [
            "unauthorized",
            "unauthenticated",
            "too many requests",
            "rate limit",
            "internal server error",
            "internal error",
            "bad gateway",
            "service unavailable",
            "service temporarily unavailable",
            "temporarily unavailable",
            "gateway timeout",
            "overloaded",
            "server error",
        ]
        let keywords: Set<String> = [
            "http", "status", "status_code", "statuscode", "code", "error", "err", "returned", "got",
        ]
        let needle = String(code)
        if lowered.trimmingCharacters(in: .whitespacesAndNewlines) == needle {
            return true
        }
        func isWordByte(_ byte: UInt8) -> Bool {
            (byte >= 0x30 && byte <= 0x39)
                || (byte >= 0x41 && byte <= 0x5A)
                || (byte >= 0x61 && byte <= 0x7A)
                || byte == 0x5F
        }
        let utf8 = Array(lowered.utf8)
        let needleBytes = Array(needle.utf8)
        guard !needleBytes.isEmpty, utf8.count >= needleBytes.count else { return false }
        var index = 0
        while index + needleBytes.count <= utf8.count {
            var matched = true
            for offset in 0..<needleBytes.count where utf8[index + offset] != needleBytes[offset] {
                matched = false
                break
            }
            if !matched {
                index += 1
                continue
            }
            let start = index
            let end = index + needleBytes.count
            index = end
            let before = start > 0 ? utf8[start - 1] : nil
            let after = end < utf8.count ? utf8[end] : nil
            if let before, isWordByte(before) { continue }
            if let after, isWordByte(after) { continue }
            if (before == 0x28 && after == 0x29) || (before == 0x5B && after == 0x5D) {
                return true
            }
            let prefixString = String(decoding: utf8[0..<start], as: UTF8.self)
            let restString = String(decoding: utf8[end..<utf8.count], as: UTF8.self)
            let linePrefix = prefixString.split(separator: "\n", omittingEmptySubsequences: false).last.map(String.init) ?? ""
            if linePrefix.trimmingCharacters(in: .whitespaces).isEmpty
                && (restString.isEmpty
                    || restString.hasPrefix(":")
                    || restString.hasPrefix(" - ")
                    || restString.hasPrefix(" — ")) {
                return true
            }
            if restString.hasPrefix(" ") || restString.hasPrefix("\t") {
                let afterWS = String(restString.drop(while: { $0 == " " || $0 == "\t" || $0 == ":" || $0 == "-" }))
                if reasons.contains(where: { afterWS.hasPrefix($0) }) {
                    return true
                }
            }
            let trimmedPrefix = String(prefixString.reversed()
                .drop(while: { $0 == " " || $0 == "\t" || $0 == ":" || $0 == "=" || $0 == "(" || $0 == "[" })
                .reversed())
            let tokenChars = trimmedPrefix.reversed().prefix(while: {
                $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "_" || $0 == "/" || $0 == ".")
            })
            let keyword = String(tokenChars.reversed())
            let priorEnd = trimmedPrefix.index(trimmedPrefix.endIndex, offsetBy: -keyword.count)
            let priorTrimmed = trimmedPrefix[..<priorEnd].trimmingCharacters(in: .whitespaces)
            let priorToken = String(priorTrimmed.reversed().prefix(while: {
                $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "_")
            }).reversed())
            if priorToken != "exit", keywords.contains(keyword) || keyword.hasPrefix("http/") {
                return true
            }
        }
        return false
    }
}
