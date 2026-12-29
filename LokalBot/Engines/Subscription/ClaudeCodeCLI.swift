import Foundation

enum ClaudeCodeCLI {
    static func candidatePaths(home: String) -> [String] {
        [
            "\(home)/.local/bin/claude",
            "\(home)/.claude/local/claude",
            "/opt/homebrew/bin/claude",
            "/usr/local/bin/claude",
            "\(home)/.npm-global/bin/claude",
            "\(home)/.bun/bin/claude",
            "\(home)/.volta/bin/claude",
        ]
    }

    static func locate(environment: [String: String] = ProcessInfo.processInfo.environment,
                       home: String = NSHomeDirectory(),
                       isExecutable: (String) -> Bool = { PlanCLIProcess.isTrustedExecutable(atPath: $0) }) -> URL? {
        let pathDirectories = (environment["PATH"] ?? "").split(separator: ":").map(String.init)
        var seen: Set<String> = []
        for path in pathDirectories.map({ "\($0)/claude" }) + candidatePaths(home: home)
        where seen.insert(path).inserted && path.hasPrefix("/") && isExecutable(path) {
            return URL(fileURLWithPath: path)
        }
        return nil
    }

    static func locateWithLoginShell(environment: [String: String] = ProcessInfo.processInfo.environment) async -> URL? {
        let shell = environment["SHELL"].flatMap { $0.hasPrefix("/") ? $0 : nil } ?? "/bin/zsh"
        guard PlanCLIProcess.isTrustedExecutable(atPath: shell),
              let output = try? await ClaudeCodeProcess.run(
                executable: URL(fileURLWithPath: shell),
                arguments: ["-lc", "command -v claude"],
                environment: PlanCLIProcess.strippingProviderSecrets(environment),
                timeout: .seconds(5)) else { return nil }
        let path = String(decoding: output.stdout, as: UTF8.self)
            .split(separator: "\n").last.map { $0.trimmingCharacters(in: .whitespaces) } ?? ""
        guard PlanCLIProcess.isTrustedExecutable(atPath: path) else { return nil }
        return URL(fileURLWithPath: path)
    }

    static func environment(for executable: URL,
                            base: [String: String] = ProcessInfo.processInfo.environment) -> [String: String] {
        var environment = PlanCLIProcess.strippingProviderSecrets(base)
        environment.removeValue(forKey: "CLAUDECODE")
        var path = [executable.deletingLastPathComponent().path]
        path += (base["PATH"] ?? "").split(separator: ":").map(String.init)
        path += ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"]
        var seen: Set<String> = []
        environment["PATH"] = path.filter { !$0.isEmpty && seen.insert($0).inserted }.joined(separator: ":")
        return environment
    }

    struct AuthStatus: Equatable, Sendable {
        var loggedIn: Bool
        var authMethod: String?
        var email: String?
        var subscriptionType: String?

        init(loggedIn: Bool, authMethod: String? = nil, email: String? = nil, subscriptionType: String? = nil) {
            self.loggedIn = loggedIn
            self.authMethod = authMethod
            self.email = email
            self.subscriptionType = subscriptionType
        }

        init?(json data: Data) {
            guard let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                  let loggedIn = json["loggedIn"] as? Bool else { return nil }
            self.loggedIn = loggedIn
            authMethod = json["authMethod"] as? String
            email = json["email"] as? String
            subscriptionType = json["subscriptionType"] as? String
        }

        var usesSubscription: Bool { authMethod == "claude.ai" }

        var planName: String? {
            guard let subscriptionType, !subscriptionType.isEmpty else { return nil }
            return subscriptionType.prefix(1).uppercased() + subscriptionType.dropFirst()
        }
    }

    struct ModelEntry: Equatable, Identifiable, Sendable {
        var slug: String
        var resolvedModel: String
        var displayName: String
        var modelLabel: String
        var overflow: Bool = false
        var effortLevels: [ThinkReasoningLevel] = []
        var supportsThinkingOff: Bool?

        var id: String { slug }
    }

    static let fallbackModels: [ModelEntry] = [
        .init(slug: "", resolvedModel: "", displayName: "Claude Code default", modelLabel: ""),
        .init(slug: "fable", resolvedModel: "", displayName: "Fable", modelLabel: "Fable"),
        .init(slug: "opus", resolvedModel: "", displayName: "Opus", modelLabel: "Opus"),
        .init(slug: "sonnet", resolvedModel: "", displayName: "Sonnet", modelLabel: "Sonnet"),
        .init(slug: "haiku", resolvedModel: "", displayName: "Haiku", modelLabel: "Haiku"),
    ]

    static let initializeModelsArguments: [String] = [
        "-p",
        "--input-format", "stream-json",
        "--output-format", "stream-json",
        "--verbose",
        "--no-session-persistence",
        "--safe-mode",
        "--tools", "",
        "--strict-mcp-config", "--mcp-config", #"{"mcpServers":{}}"#,
        "--disable-slash-commands",
        "--setting-sources", "",
    ]

    static let initializeModelsInput = Data(
        (#"{"type":"control_request","request_id":"lokalbot-models","request":{"subtype":"initialize"}}"# + "\n").utf8
    )

    static func formatModelID(_ id: String) -> String? {
        let trimmed = id.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        let (base, has1M) = splitContextSuffix(trimmed)
        let parts = base.lowercased().split(separator: "-").map(String.init)
        guard parts.count >= 3, parts[0] == "claude" else { return nil }
        let suffix = has1M ? " (1M)" : ""
        if isASCIIWord(parts[1]), parts[2].count <= 2, let major = Int(parts[2]) {
            let minor = parts.count > 3 && parts[3].count <= 2 ? Int(parts[3]) : nil
            let family = parts[1].prefix(1).uppercased() + parts[1].dropFirst()
            let version = minor.map { "\(major).\($0)" } ?? "\(major)"
            return "\(family) \(version)\(suffix)"
        }
        if parts[1].count <= 2, let major = Int(parts[1]) {
            if parts.count >= 4, parts[2].count <= 2, let minor = Int(parts[2]), isASCIIWord(parts[3]) {
                let family = parts[3].prefix(1).uppercased() + parts[3].dropFirst()
                return "\(family) \(major).\(minor)\(suffix)"
            }
            if isASCIIWord(parts[2]) {
                let family = parts[2].prefix(1).uppercased() + parts[2].dropFirst()
                return "\(family) \(major)\(suffix)"
            }
        }
        return nil
    }

    static func parseModelsOutput(_ data: Data) -> [ModelEntry] {
        let text = String(decoding: data, as: UTF8.self)
        for rawLine in text.split(whereSeparator: \.isNewline) {
            let line = rawLine.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !line.isEmpty,
                  let json = try? JSONSerialization.jsonObject(with: Data(line.utf8)) as? [String: Any],
                  json["type"] as? String == "control_response",
                  let envelope = json["response"] as? [String: Any],
                  envelope["subtype"] as? String == "success",
                  let payload = envelope["response"] as? [String: Any],
                  let list = payload["models"] as? [[String: Any]] else { continue }
            let parsed = parseModelList(list)
            if !parsed.isEmpty { return parsed }
        }
        return []
    }

    private static func parseModelList(_ list: [[String: Any]]) -> [ModelEntry] {
        var seen: Set<String> = []
        var entries: [ModelEntry] = []
        for item in list {
            let rawValue = (item["value"] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            guard !rawValue.isEmpty else { continue }
            let slug = rawValue.lowercased() == "default" ? "" : rawValue
            guard seen.insert(slug.lowercased()).inserted else { continue }
            var resolvedModel = (item["resolvedModel"] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            if resolvedModel.isEmpty, !slug.isEmpty { resolvedModel = slug }
            let rawDisplayName = (item["displayName"] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            let description = (item["description"] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            let modelLabel: String
            let displayName: String
            if slug.isEmpty {
                let resolvedLabel = formatModelID(resolvedModel)
                    ?? descriptionLead(description)
                    ?? ""
                modelLabel = resolvedLabel
                displayName = resolvedLabel.isEmpty
                    ? "Claude Code default"
                    : "Claude Code default (\(resolvedLabel))"
            } else {
                let resolvedLabel: String
                if !rawDisplayName.isEmpty, rawDisplayName.contains(where: \.isNumber) {
                    resolvedLabel = rawDisplayName
                } else if let formatted = formatModelID(resolvedModel) ?? formatModelID(slug) {
                    resolvedLabel = formatted
                } else if !rawDisplayName.isEmpty {
                    resolvedLabel = rawDisplayName
                } else {
                    resolvedLabel = slug
                }
                modelLabel = resolvedLabel
                displayName = resolvedLabel
            }
            let overflow = item["overflow"] as? Bool ?? false
            let effortLevels = parseEffortLevels(item["supportedEffortLevels"] as? [String] ?? [])
            let supportsThinkingOff = item["supportsThinkingOff"] as? Bool
            entries.append(ModelEntry(
                slug: slug,
                resolvedModel: resolvedModel,
                displayName: displayName,
                modelLabel: modelLabel,
                overflow: overflow,
                effortLevels: effortLevels,
                supportsThinkingOff: supportsThinkingOff))
        }
        return entries
    }

    private static func descriptionLead(_ description: String) -> String? {
        guard let range = description.range(of: " · ") else { return nil }
        let lead = description[..<range.lowerBound].trimmingCharacters(in: .whitespacesAndNewlines)
        return lead.isEmpty ? nil : lead
    }

    private static func parseEffortLevels(_ raw: [String]) -> [ThinkReasoningLevel] {
        var seen: Set<ThinkReasoningLevel> = []
        var levels: [ThinkReasoningLevel] = []
        for token in raw {
            let level: ThinkReasoningLevel? = switch token.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
            case "low": .low
            case "medium": .medium
            case "high": .high
            case "xhigh": .xhigh
            case "max": .max
            default: nil
            }
            if let level, seen.insert(level).inserted { levels.append(level) }
        }
        return levels
    }

    private static func splitContextSuffix(_ value: String) -> (base: String, has1M: Bool) {
        if value.lowercased().hasSuffix("[1m]") {
            return (String(value.dropLast(4)), true)
        }
        return (value, false)
    }

    private static func isASCIIWord(_ value: String) -> Bool {
        !value.isEmpty && value.allSatisfy { $0.isASCII && $0.isLetter }
    }

    static func pickerChoices(models: [ModelEntry], selection: String,
                              defaultTitle: String = "Claude Code default") -> [ChatGPTPlanModel] {
        let source = models.isEmpty ? fallbackModels : models
        var list = source.map { entry -> ChatGPTPlanModel in
            if entry.slug.isEmpty {
                let label = entry.modelLabel.isEmpty ? defaultTitle : "\(defaultTitle) (\(entry.modelLabel))"
                return ChatGPTPlanModel(slug: "", displayName: label)
            }
            return ChatGPTPlanModel(slug: entry.slug, displayName: entry.displayName)
        }
        if !list.contains(where: { $0.slug.isEmpty }) {
            list.insert(ChatGPTPlanModel(slug: "", displayName: defaultTitle), at: 0)
        }
        let trimmed = selection.trimmingCharacters(in: .whitespacesAndNewlines)
        if !trimmed.isEmpty, !list.contains(where: { $0.slug == trimmed }) {
            list.append(ChatGPTPlanModel(slug: trimmed, displayName: formatModelID(trimmed) ?? trimmed))
        }
        return list
    }

    private static func labelForResolvedID(_ resolved: String, in models: [ModelEntry]) -> String {
        if let entry = models.first(where: {
            (!($0.resolvedModel.isEmpty) && $0.resolvedModel.caseInsensitiveCompare(resolved) == .orderedSame)
                || (!($0.slug.isEmpty) && $0.slug.caseInsensitiveCompare(resolved) == .orderedSame)
        }), !entry.modelLabel.isEmpty {
            return entry.modelLabel
        }
        return formatModelID(resolved) ?? resolved
    }

    static func displayName(for model: String, in models: [ModelEntry],
                            observed: [String: String] = [:]) -> String? {
        let trimmed = model.trimmingCharacters(in: .whitespacesAndNewlines)
        let (base, has1M) = splitContextSuffix(trimmed)
        let suffix = has1M ? " (1M)" : ""
        let key = base.lowercased()
        if base.isEmpty {
            if let resolved = observed[""], !resolved.isEmpty {
                let label = labelForResolvedID(resolved, in: models)
                return "\(label) (default)"
            }
            if let entry = models.first(where: { $0.slug.isEmpty }), !entry.modelLabel.isEmpty {
                return "\(entry.modelLabel) (default)"
            }
            return nil
        }
        if let resolved = observed[key], !resolved.isEmpty {
            let label = labelForResolvedID(resolved, in: models)
            return label + suffix
        }
        if let entry = models.first(where: {
            $0.slug.lowercased() == key || $0.resolvedModel.lowercased() == key
        }), !entry.modelLabel.isEmpty {
            return entry.modelLabel + suffix
        }
        return formatModelID(trimmed) ?? trimmed
    }

    static func models(executable: URL) async -> [ModelEntry]? {
        guard let output = try? await PlanCLIProcess.withPrivateDirectory(
            prefix: "LokalBot-claude-models",
            files: [:],
            failedError: ClaudePlanError.failed,
            body: { directory in
                try await ClaudeCodeProcess.run(
                    executable: executable,
                    arguments: initializeModelsArguments,
                    environment: environment(for: executable),
                    workingDirectory: directory,
                    input: initializeModelsInput,
                    timeout: .seconds(20))
            }),
              output.status == 0 else { return nil }
        let parsed = parseModelsOutput(output.stdout)
        return parsed.isEmpty ? nil : parsed
    }

    static func authStatus(executable: URL) async throws -> AuthStatus {
        let output = try await ClaudeCodeProcess.run(
            executable: executable, arguments: ["auth", "status"],
            environment: environment(for: executable), timeout: .seconds(20))
        guard let status = AuthStatus(json: output.stdout) else {
            throw ClaudePlanError.failed("Claude Code didn't report its sign-in status. Update Claude Code and try again.")
        }
        return status
    }

    static func version(executable: URL) async -> String? {
        guard let output = try? await ClaudeCodeProcess.run(
            executable: executable, arguments: ["--version"],
            environment: environment(for: executable), timeout: .seconds(20)) else { return nil }
        let text = String(decoding: output.stdout, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
        return text.isEmpty ? nil : String(text.prefix(80))
    }
}

@MainActor
final class ClaudeCodeModelCatalog: ObservableObject {
    static let shared = ClaudeCodeModelCatalog()

    @Published private(set) var models: [ClaudeCodeCLI.ModelEntry] = []
    @Published private(set) var revision: Int = 0

    private var inFlight: Task<Void, Never>?
    private var loaded = false

    private final class Store: @unchecked Sendable {
        static let shared = Store()
        private let lock = NSLock()
        private var models: [ClaudeCodeCLI.ModelEntry] = []
        private var observed: [String: String] = [:]

        func snapshot() -> (models: [ClaudeCodeCLI.ModelEntry], observed: [String: String]) {
            lock.withLock { (models, observed) }
        }

        func setModels(_ next: [ClaudeCodeCLI.ModelEntry]) {
            lock.withLock {
                models = next
                observed = [:]
            }
        }

        func recordObserved(requested: String, resolved: String) -> Bool {
            let key = requested.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            let clean = resolved.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !clean.isEmpty else { return false }
            return lock.withLock {
                if observed[key] == clean { return false }
                observed[key] = clean
                return true
            }
        }

        func reset() {
            lock.withLock {
                models = []
                observed = [:]
            }
        }
    }

    nonisolated static func cachedModels() -> [ClaudeCodeCLI.ModelEntry] {
        Store.shared.snapshot().models
    }

    nonisolated static func entry(for model: String) -> ClaudeCodeCLI.ModelEntry? {
        let trimmed = model.trimmingCharacters(in: .whitespacesAndNewlines)
        let base = trimmed.lowercased().hasSuffix("[1m]")
            ? String(trimmed.dropLast(4)).lowercased() : trimmed.lowercased()
        let models = Store.shared.snapshot().models
        return models.first {
            $0.slug.lowercased() == base || (!base.isEmpty && $0.resolvedModel.lowercased() == base)
        }
    }

    nonisolated static func displayName(for model: String) -> String? {
        let snapshot = Store.shared.snapshot()
        return ClaudeCodeCLI.displayName(for: model, in: snapshot.models, observed: snapshot.observed)
    }

    nonisolated static func recordResolvedModel(requested: String, resolved: String) {
        guard Store.shared.recordObserved(requested: requested, resolved: resolved) else { return }
        Task { @MainActor in
            ClaudeCodeModelCatalog.shared.revision &+= 1
        }
    }

    func refreshIfNeeded() async {
        guard !UITestRuntime.isUnitTesting, !loaded else { return }
        await refresh(executable: nil, force: false)
    }

    func refresh(executable: URL? = nil, force: Bool = false) async {
        if !force, loaded, !models.isEmpty { return }
        if let existing = inFlight {
            await existing.value
            if !force { return }
        }
        let task = Task { @MainActor [weak self] in
            guard let self else { return }
            let target: URL?
            if let executable {
                target = executable
            } else {
                target = await ClaudeCodeLocator.shared.executable(refresh: force)
            }
            guard let target, let discovered = await ClaudeCodeCLI.models(executable: target) else {
                self.loaded = true
                return
            }
            Store.shared.setModels(discovered)
            self.models = discovered
            self.loaded = true
            self.revision &+= 1
        }
        inFlight = task
        await task.value
        if inFlight == task { inFlight = nil }
    }

    static func setModelsForTesting(_ models: [ClaudeCodeCLI.ModelEntry]) {
        Store.shared.setModels(models)
        shared.models = models
        shared.loaded = !models.isEmpty
        shared.revision &+= 1
    }

    static func resetForTesting() {
        Store.shared.reset()
        shared.models = []
        shared.loaded = false
        shared.revision &+= 1
    }
}

actor ClaudeCodeLocator {
    static let shared = ClaudeCodeLocator()
    private var cached: URL?

    func executable(refresh: Bool = false) async -> URL? {
        if !refresh, let cached, FileManager.default.isExecutableFile(atPath: cached.path) { return cached }
        var found = ClaudeCodeCLI.locate()
        if found == nil { found = await ClaudeCodeCLI.locateWithLoginShell() }
        cached = found
        return found
    }
}

enum ClaudePlanError: LocalizedError, Equatable, Sendable {
    case notInstalled
    case signInRequired
    case usageLimitReached(String)
    case failed(String)

    var errorDescription: String? {
        switch self {
        case .notInstalled:
            "Claude Code isn't installed on this Mac. Install it, sign in by running claude in Terminal, then choose Claude plan again under Settings → Models → Think."
        case .signInRequired:
            "Claude Code isn't signed in. Open Terminal, run claude, and sign in with your Claude account. LokalBot never sees your Claude sign-in."
        case .usageLimitReached(let detail):
            "Your Claude plan's usage limit was reached. \(detail)".trimmingCharacters(in: .whitespaces)
        case .failed(let detail):
            detail
        }
    }
}

enum ClaudeCodeProcess {
    typealias Output = PlanCLIProcess.Output

    static func run(executable: URL, arguments: [String], environment: [String: String],
                    workingDirectory: URL? = nil, input: Data = Data(),
                    timeout: Duration = .seconds(900),
                    onLine: (@Sendable (String) -> Void)? = nil) async throws -> Output {
        try await PlanCLIProcess.run(
            executable: executable,
            arguments: arguments,
            environment: environment,
            workingDirectory: workingDirectory,
            input: input,
            timeout: timeout,
            programName: "Claude Code",
            notInstalledError: ClaudePlanError.notInstalled,
            failedError: ClaudePlanError.failed,
            onLine: onLine)
    }
}
