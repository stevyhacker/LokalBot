import Darwin
import Foundation

enum ApprovalScope: Equatable {
    case once, session
}

enum AgentApprovalMode: Int, CaseIterable, Identifiable, Equatable {
    case askBeforeChanges
    case approveReads
    case approveReadsAndEdits
    case fullAccess

    var id: Self { self }
}

struct AgentApprovalPolicy: Equatable {
    var mode: AgentApprovalMode = .askBeforeChanges
    var protectedWriteRoots: [URL] = []
    private(set) var sessionAllowedTools: Set<String> = []
#if LOKALBOT_TEST_HOOKS
    private(set) var automationApprovesWorkspaceFileChanges = false
#endif
    var modelRunsOnThisMac = false
    var allowsLibraryLookups = false

    enum Verdict: Equatable { case allow, ask }

    func verdict(
        tool: String,
        path: String?,
        command: String? = nil,
        requestWorkspace: String?,
        selectedWorkspace: URL
    ) -> Verdict {
        let normalizedTool = tool.lowercased()
        if Self.isFileChange(tool: normalizedTool) || normalizedTool == "read" {
            if Self.isProtected(path, roots: protectedWriteRoots) { return .ask }
            guard let path, !path.isEmpty,
                  Self.canonicalFileURL(URL(fileURLWithPath: path)) != nil else { return .ask }
        }

        if Self.requestMatchesSelectedWorkspace(
            requestWorkspace: requestWorkspace,
            selectedWorkspace: selectedWorkspace) {
            if normalizedTool == "bash", Self.isLibraryLookup(command),
               modelRunsOnThisMac || (allowsLibraryLookups && mode != .askBeforeChanges) { return .allow }
            switch mode {
            case .askBeforeChanges:
                break
            case .approveReads:
                if normalizedTool == "read",
                   !Self.isSensitiveWorkspacePath(path, relativeTo: selectedWorkspace) { return .allow }
            case .approveReadsAndEdits:
                if normalizedTool == "read",
                   !Self.isSensitiveWorkspacePath(path, relativeTo: selectedWorkspace) { return .allow }
                if Self.isFileChange(tool: normalizedTool),
                   Self.isInsideWorkspace(path: path, selectedWorkspace: selectedWorkspace),
                   !Self.isSensitiveWorkspacePath(path, relativeTo: selectedWorkspace) {
                    return .allow
                }
            case .fullAccess:
                return .allow
            }
        }

        guard Self.canPersistApproval(
            tool: tool,
            path: path,
            requestWorkspace: requestWorkspace,
            selectedWorkspace: selectedWorkspace,
            protectedWriteRoots: protectedWriteRoots) else { return .ask }
#if LOKALBOT_TEST_HOOKS
        if automationApprovesWorkspaceFileChanges { return .allow }
#endif
        if sessionAllowedTools.contains(normalizedTool) { return .allow }
        return .ask
    }

    mutating func allowForSession(
        tool: String,
        path: String?,
        requestWorkspace: String?,
        selectedWorkspace: URL
    ) {
        guard Self.canPersistApproval(
            tool: tool,
            path: path,
            requestWorkspace: requestWorkspace,
            selectedWorkspace: selectedWorkspace,
            protectedWriteRoots: protectedWriteRoots) else { return }
        sessionAllowedTools.insert(tool.lowercased())
    }

#if LOKALBOT_TEST_HOOKS
    mutating func approveWorkspaceFileChangesForAutomation() {
        automationApprovesWorkspaceFileChanges = true
    }
#endif

    static func canPersistApproval(
        tool: String,
        path: String?,
        requestWorkspace: String?,
        selectedWorkspace: URL,
        protectedWriteRoots: [URL] = []
    ) -> Bool {
        guard isFileChange(tool: tool),
              !isProtected(path, roots: protectedWriteRoots),
              !isSensitiveWorkspacePath(path, relativeTo: selectedWorkspace),
              let path, !path.isEmpty,
              let requestWorkspace, !requestWorkspace.isEmpty,
              let requestedRoot = canonicalFileURL(URL(fileURLWithPath: requestWorkspace)),
              let selectedRoot = canonicalFileURL(selectedWorkspace),
              requestedRoot.path == selectedRoot.path,
              let requestedFile = canonicalFileURL(URL(fileURLWithPath: path)) else {
            return false
        }
        let rootComponents = selectedRoot.pathComponents
        let fileComponents = requestedFile.pathComponents
        return fileComponents.count >= rootComponents.count
            && Array(fileComponents.prefix(rootComponents.count)) == rootComponents
    }

    private static func requestMatchesSelectedWorkspace(
        requestWorkspace: String?,
        selectedWorkspace: URL
    ) -> Bool {
        guard let requestWorkspace, !requestWorkspace.isEmpty,
              let requestedRoot = canonicalFileURL(URL(fileURLWithPath: requestWorkspace)),
              let selectedRoot = canonicalFileURL(selectedWorkspace) else { return false }
        return requestedRoot.path == selectedRoot.path
    }

    private static let lookupOptions: [String: Set<String>] = [
        "brief": [],
        "list": ["--since", "--until", "--query", "--limit", "--include", "--table"],
        "get": ["--include", "--format"],
        "search": ["--limit", "--table"],
    ]

    static func isLibraryLookup(_ command: String?) -> Bool {
        guard let words = plainCommandWords(command), words.count >= 2, words[0] == "lokalbot-cli",
              let options = lookupOptions[words[1]] else { return false }
        return words.dropFirst(2).allSatisfy { word in
            guard word.hasPrefix("-") else { return true }
            return options.contains(String(word.prefix { $0 != "=" }))
        }
    }

    static func plainCommandWords(_ command: String?) -> [String]? {
        guard let command = command?.replacingOccurrences(
            of: #"(\s+2>&1)?(\s*\|\s*(head|tail)(\s+-n\s+[0-9]+|\s+-[0-9]+))?\s*$"#,
            with: "", options: .regularExpression) else { return nil }
        let allowed = CharacterSet.alphanumerics.union(CharacterSet(charactersIn: " -_.,:=\"'"))
        guard command.unicodeScalars.allSatisfy(allowed.contains) else { return nil }
        var words: [String] = []
        var word: String?
        var quote: Character?
        for character in command {
            if let open = quote {
                if character == open { quote = nil } else { word?.append(character) }
            } else if character == "\"" || character == "'" {
                quote = character
                word = word ?? ""
            } else if character == " " {
                if let finished = word { words.append(finished) }
                word = nil
            } else {
                word = (word ?? "") + String(character)
            }
        }
        guard quote == nil else { return nil }
        if let finished = word { words.append(finished) }
        return words
    }

    private static let sensitiveReadNames: Set<String> = [
        ".netrc", ".npmrc", ".pypirc", ".env", ".credentials.json", ".git-credentials",
        "id_rsa", "id_ed25519", "id_ecdsa", "id_dsa",
        "credentials", "token.json", "auth.json", "kubeconfig",
    ]

    private static let sensitiveReadPrefixes = [
        ".env.", "credentials.", ".credentials.", "secrets.", ".secrets.",
        "id_rsa_", "id_ed25519_", "id_ecdsa_", "id_dsa_",
    ]

    private static let sensitiveReadSuffixes = [
        ".pem", ".key", ".p12", ".pfx", ".keychain", ".keychain-db", ".kdbx", ".jks", ".keystore",
    ]

    private static let sensitiveReadDirectories: Set<String> = [
        ".ssh", ".aws", ".gnupg",
    ]

    static func isSensitiveWorkspacePath(_ path: String?, relativeTo workspace: URL? = nil) -> Bool {
        guard let path, !path.isEmpty else { return false }
        let rawPath: String
        if path.hasPrefix("/") {
            rawPath = path
        } else if let workspace {
            let base = workspace.path.hasSuffix("/") ? String(workspace.path.dropLast()) : workspace.path
            rawPath = "\(base)/\(path)"
        } else {
            rawPath = path
        }
        let rawURL = URL(fileURLWithPath: rawPath)
        let candidates = [rawURL, rawURL.standardizedFileURL, canonicalFileURL(rawURL)].compactMap { $0 }
        return candidates.contains { url in
            let lowered = url.pathComponents.map { $0.lowercased() }
            for index in lowered.indices {
                let component = lowered[index]
                if sensitiveReadDirectories.contains(component) { return true }
                if index + 1 < lowered.count {
                    let next = lowered[index + 1]
                    if (component == ".kube" && next == "config")
                        || (component == ".docker" && next == "config.json") {
                        return true
                    }
                }
                if sensitiveReadNames.contains(component) { return true }
                if sensitiveReadPrefixes.contains(where: { component.hasPrefix($0) }) { return true }
                if sensitiveReadSuffixes.contains(where: { component.hasSuffix($0) }) { return true }
            }
            return false
        }
    }

    private static func isFileChange(tool: String) -> Bool {
        tool.lowercased() == "write" || tool.lowercased() == "edit"
    }

    private static func isInsideWorkspace(path: String?, selectedWorkspace: URL) -> Bool {
        guard let path, !path.isEmpty,
              let selectedRoot = canonicalFileURL(selectedWorkspace),
              let requestedFile = canonicalFileURL(URL(fileURLWithPath: path)) else {
            return false
        }
        return requestedFile.pathComponents.starts(with: selectedRoot.pathComponents)
    }

    private static func isProtected(_ path: String?, roots: [URL]) -> Bool {
        guard !roots.isEmpty else { return false }
        guard let path, !path.isEmpty,
              let file = canonicalFileURL(URL(fileURLWithPath: path)) else { return true }
        return roots.contains { root in
            guard let root = canonicalFileURL(root) else { return true }
            return file.pathComponents.starts(with: root.pathComponents)
        }
    }

    static func canonicalFileURL(_ url: URL) -> URL? {
        guard url.isFileURL else { return nil }
        let rawPath = url.path
        guard rawPath.hasPrefix("/"), !rawPath.contains("\0") else { return nil }
        var current = "/"
        var missing = false
        for component in url.pathComponents.dropFirst() {
            if component == "." || component == "/" { continue }
            if component == ".." {
                if missing { return nil }
                guard let resolved = realpathString(current == "/" ? "/.." : "\(current)/..") else {
                    return nil
                }
                current = resolved
                continue
            }
            let candidate = current == "/" ? "/\(component)" : "\(current)/\(component)"
            if missing {
                current = candidate
                continue
            }
            var info = stat()
            if lstat(candidate, &info) == 0 {
                guard let resolved = realpathString(candidate) else { return nil }
                current = resolved
            } else if errno == ENOENT {
                missing = true
                current = candidate
            } else {
                return nil
            }
        }
        return URL(fileURLWithPath: current)
    }

    private static func realpathString(_ path: String) -> String? {
        guard let pointer = realpath(path, nil) else { return nil }
        defer { free(pointer) }
        return String(cString: pointer)
    }

    mutating func resetSession() {
        sessionAllowedTools.removeAll()
#if LOKALBOT_TEST_HOOKS
        automationApprovesWorkspaceFileChanges = false
#endif
    }
}

struct AgentWorkspacePolicy {
    let privateRoots: [URL]

    func containsPrivateWorkspace(_ workspace: URL) -> Bool {
        guard let workspace = AgentApprovalPolicy.canonicalFileURL(workspace) else { return true }
        return privateRoots.contains { root in
            guard let root = AgentApprovalPolicy.canonicalFileURL(root) else { return true }
            return workspace.pathComponents.starts(with: root.pathComponents)
        }
    }

    static let privateWorkspaceNotice = "This task uses an older working folder inside LokalBot’s private data. Its saved history is still available, but it cannot run here. Choose a folder outside LokalBot’s private data to start a new task; attach specific sources or use the scoped library tools."
}
