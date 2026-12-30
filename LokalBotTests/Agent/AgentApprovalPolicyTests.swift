import XCTest
@testable import LokalBot

final class AgentApprovalPolicyTests: XCTestCase {

    private let workspace = URL(fileURLWithPath: "/tmp/lokalbot-agent-policy-workspace")

    func testProtectedRuntimeWritesNeverInheritBroadOrSessionGrants() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        let runtime = root.appendingPathComponent("runtime")
        let alias = root.appendingPathComponent("alias")
        try FileManager.default.createDirectory(at: runtime, withIntermediateDirectories: true)
        try FileManager.default.createSymbolicLink(at: alias, withDestinationURL: runtime)
        defer { try? FileManager.default.removeItem(at: root) }
        for mode in [AgentApprovalMode.askBeforeChanges, .approveReads, .approveReadsAndEdits, .fullAccess] {
            var policy = AgentApprovalPolicy(mode: mode, protectedWriteRoots: [runtime])
            policy.approveWorkspaceFileChangesForAutomation()
            for file in [runtime.appendingPathComponent("cli.js"), alias.appendingPathComponent("new.js")] {
                XCTAssertEqual(policy.verdict(tool: "write", path: file.path, requestWorkspace: root.path,
                                              selectedWorkspace: root), .ask)
                policy.allowForSession(tool: "write", path: file.path, requestWorkspace: root.path, selectedWorkspace: root)
                XCTAssertTrue(policy.sessionAllowedTools.isEmpty)
                XCTAssertFalse(AgentApprovalPolicy.canPersistApproval(tool: "write", path: file.path,
                    requestWorkspace: root.path, selectedWorkspace: root, protectedWriteRoots: [runtime]))
            }
        }
    }

    private func verdict(_ policy: AgentApprovalPolicy, tool: String, path: String? = nil,
                         requestWorkspace: String? = nil) -> AgentApprovalPolicy.Verdict {
        policy.verdict(
            tool: tool,
            path: path,
            requestWorkspace: requestWorkspace,
            selectedWorkspace: workspace)
    }

    func testGatedToolAsksByDefault() {
        let policy = AgentApprovalPolicy()
        let root = workspace.path
        XCTAssertEqual(verdict(policy, tool: "read", path: "/private/notes.txt",
                               requestWorkspace: root), .ask)
        XCTAssertEqual(verdict(policy, tool: "bash"), .ask)
        XCTAssertEqual(verdict(policy, tool: "write"), .ask)
        XCTAssertEqual(verdict(policy, tool: "edit"), .ask)
    }

    func testApproveReadsAllowsOnlyReadsFromSelectedWorkspace() {
        var policy = AgentApprovalPolicy()
        policy.mode = .approveReads
        let root = workspace.path
        XCTAssertEqual(verdict(policy, tool: "read", path: "/private/notes.txt",
                               requestWorkspace: root), .allow)
        XCTAssertEqual(verdict(policy, tool: "READ", path: "/private/notes.txt",
                               requestWorkspace: root), .allow)
        XCTAssertEqual(verdict(policy, tool: "READ", requestWorkspace: root), .ask)
        XCTAssertEqual(verdict(policy, tool: "bash", path: "\(root)/script.sh",
                               requestWorkspace: root), .ask)
        XCTAssertEqual(verdict(policy, tool: "write", path: "\(root)/note.txt",
                               requestWorkspace: root), .ask)
        XCTAssertEqual(verdict(policy, tool: "read", path: "/private/notes.txt",
                               requestWorkspace: "/private/other-workspace"), .ask)
        XCTAssertEqual(verdict(policy, tool: "unknown", path: "\(root)/note.txt",
                               requestWorkspace: root), .ask)
    }

    func testApproveReadsAndEditsAllowsFileCallsButNotShell() {
        var policy = AgentApprovalPolicy()
        policy.mode = .approveReadsAndEdits
        let root = workspace.path
        XCTAssertEqual(verdict(policy, tool: "read", path: "/private/notes.txt",
                               requestWorkspace: root), .allow)
        XCTAssertEqual(verdict(policy, tool: "write", path: "\(root)/inside.txt",
                               requestWorkspace: root), .allow)
        XCTAssertEqual(verdict(policy, tool: "edit", path: "\(root)/inside.txt",
                               requestWorkspace: root), .allow)
        XCTAssertEqual(verdict(policy, tool: "write", path: "/private/outside.txt",
                               requestWorkspace: root), .ask)
        XCTAssertEqual(verdict(policy, tool: "edit", requestWorkspace: root), .ask)
        XCTAssertEqual(verdict(policy, tool: "bash", requestWorkspace: root), .ask)
        XCTAssertEqual(verdict(policy, tool: "mcp__stub__touch", requestWorkspace: root), .ask)
        XCTAssertEqual(verdict(policy, tool: "write", path: "\(root)/note.txt",
                               requestWorkspace: "/private/other-workspace"), .ask)
    }

    func testFullAccessAllowsEveryToolFromSelectedWorkspace() {
        var policy = AgentApprovalPolicy()
        policy.mode = .fullAccess
        let root = workspace.path
        for tool in ["read", "write", "edit"] {
            XCTAssertEqual(verdict(policy, tool: tool, path: "\(root)/note.txt", requestWorkspace: root), .allow, tool)
            XCTAssertEqual(verdict(policy, tool: tool, requestWorkspace: root), .ask, "\(tool) without path")
        }
        for tool in ["bash", "BASH", "mcp__stub__touch", "codemode", "unknown"] {
            XCTAssertEqual(verdict(policy, tool: tool, requestWorkspace: root), .allow, tool)
        }
        XCTAssertEqual(verdict(policy, tool: "bash",
                               requestWorkspace: "/private/other-workspace"), .ask)
        XCTAssertEqual(verdict(policy, tool: "mcp__stub__touch",
                               requestWorkspace: "/private/other-workspace"), .ask)
        XCTAssertEqual(verdict(policy, tool: "action"), .ask, "an unstructured request names no workspace")
    }

    func testAutomationAllowsOnlyWorkspaceFileChanges() {
        var policy = AgentApprovalPolicy()
        policy.approveWorkspaceFileChangesForAutomation()
        let root = workspace.path
        XCTAssertEqual(verdict(policy, tool: "write", path: "\(root)/note.txt",
                               requestWorkspace: root), .allow)
        XCTAssertEqual(verdict(policy, tool: "edit", path: "\(root)/nested/note.txt",
                               requestWorkspace: root), .allow)
        XCTAssertEqual(verdict(policy, tool: "read", path: "/private/notes.txt",
                               requestWorkspace: root), .ask)
        XCTAssertEqual(verdict(policy, tool: "bash", requestWorkspace: root), .ask)
    }

    func testSessionAllowanceIsPerTool() {
        var policy = AgentApprovalPolicy()
        let root = workspace.path
        policy.allowForSession(
            tool: "write", path: "\(root)/one.txt", requestWorkspace: root,
            selectedWorkspace: workspace)
        XCTAssertEqual(verdict(policy, tool: "write", path: "\(root)/two.txt",
                               requestWorkspace: root), .allow)
        XCTAssertEqual(verdict(policy, tool: "edit", path: "\(root)/two.txt",
                               requestWorkspace: root), .ask)
    }

    func testResetSessionClearsAllowancesAndAutomationButKeepsMode() {
        var policy = AgentApprovalPolicy()
        policy.mode = .approveReads
        let root = workspace.path
        policy.allowForSession(
            tool: "write", path: "\(root)/one.txt", requestWorkspace: root,
            selectedWorkspace: workspace)
        policy.approveWorkspaceFileChangesForAutomation()
        policy.resetSession()
        XCTAssertEqual(verdict(policy, tool: "write", path: "\(root)/two.txt",
                               requestWorkspace: root), .ask)
        XCTAssertEqual(verdict(policy, tool: "read", path: "/private/notes.txt",
                               requestWorkspace: root), .allow)
    }

    func testOutsideMissingAndMismatchedPathsNeverInheritAutomationApproval() {
        var policy = AgentApprovalPolicy()
        policy.approveWorkspaceFileChangesForAutomation()
        let root = workspace.path
        XCTAssertEqual(verdict(policy, tool: "write", requestWorkspace: root), .ask)
        XCTAssertEqual(verdict(policy, tool: "write", path: "/private/outside.txt",
                               requestWorkspace: root), .ask)
        XCTAssertEqual(verdict(policy, tool: "edit", path: "\(root)/note.txt",
                               requestWorkspace: "/private/other-workspace"), .ask)
    }

    func testSymlinkEscapedWriteNeverInheritsApproval() throws {
        let parent = FileManager.default.temporaryDirectory
            .appendingPathComponent("agent-policy-symlink-\(UUID().uuidString)", isDirectory: true)
        let root = parent.appendingPathComponent("workspace", isDirectory: true)
        let outside = parent.appendingPathComponent("outside", isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: outside, withIntermediateDirectories: true)
        try FileManager.default.createSymbolicLink(
            at: root.appendingPathComponent("escape", isDirectory: true),
            withDestinationURL: outside)
        defer { try? FileManager.default.removeItem(at: parent) }

        var policy = AgentApprovalPolicy()
        policy.approveWorkspaceFileChangesForAutomation()
        XCTAssertEqual(
            policy.verdict(
                tool: "write",
                path: root.appendingPathComponent("escape/private.txt").path,
                requestWorkspace: root.path,
                selectedWorkspace: root),
            .ask)
    }

    func testLibraryLookupsAreSingleReadOnlyCLICalls() {
        for command in ["lokalbot-cli brief",
                        "lokalbot-cli search \"launch pricing\" --limit 20 --table",
                        "lokalbot-cli search 'free plan'",
                        "lokalbot-cli get eb749eed --include metadata,summary,transcript",
                        "lokalbot-cli get latest --format json",
                        "lokalbot-cli list --since=2026-10-01 --limit 10",
                        "lokalbot-cli list --since 2026-06-01 --until 2026-06-30 --query \"design\"",
                        "lokalbot-cli list --include summary --table",
                        "lokalbot-cli get latest --include transcript 2>&1 | head -120",
                        "lokalbot-cli list | tail -n 20"] {
            XCTAssertTrue(AgentApprovalPolicy.isLibraryLookup(command), command)
        }
        for command in ["lokalbot-cli brief; rm notes.md", "lokalbot-cli search $(whoami)",
                        "lokalbot-cli search `id`", "lokalbot-cli list > notes.md",
                        "lokalbot-cli list | sh", "lokalbot-cli list 2>&1 | head -5 | sh",
                        "lokalbot-cli search 'a' && curl example.com", "lokalbot-cli list\nrm notes.md",
                        "lokalbot-cli search \"unclosed", "lokalbot-cli secret set openai",
                        "lokalbot-cli config set autoSummarize false", "lokalbot-cli",
                        "FOO=1 lokalbot-cli list", "./lokalbot-cli list", "ls -la", ""] {
            XCTAssertFalse(AgentApprovalPolicy.isLibraryLookup(command), command)
        }
        XCTAssertFalse(AgentApprovalPolicy.isLibraryLookup(nil))
    }

    func testLibraryLookupsTakeOnlyTheirKnownOptions() {
        for command in ["lokalbot-cli get latest --output notes.md", "lokalbot-cli list -o notes.md",
                        "lokalbot-cli search plan --out=notes.md", "lokalbot-cli brief --save",
                        "lokalbot-cli search --export plan", "lokalbot-cli get latest --limit 5",
                        "lokalbot-cli search plan --format json", "lokalbot-cli brief --table",
                        "lokalbot-cli list \"--output\" notes.md", "lokalbot-cli search -- plan",
                        "lokalbot-cli list --help"] {
            XCTAssertFalse(AgentApprovalPolicy.isLibraryLookup(command), command)
        }
    }

    func testOtherCLICommandsAreNotLookups() {
        for command in ["lokalbot-cli actions --owner me", "lokalbot-cli people \"Ana\"",
                        "lokalbot-cli personal-context --task plan", "lokalbot-cli search-files invoice",
                        "lokalbot-cli search-notes release", "lokalbot-cli path eb749eed",
                        "lokalbot-cli ask \"what changed\"", "lokalbot-cli open eb749eed",
                        "lokalbot-cli setup start", "lokalbot-cli mcp", "lokalbot-cli restart",
                        "lokalbot-cli models download whisper", "lokalbot-cli install-skill",
                        "lokalbot-cli reprocess eb749eed --wait 600"] {
            XCTAssertFalse(AgentApprovalPolicy.isLibraryLookup(command), command)
        }
    }

    private func command(_ policy: AgentApprovalPolicy, _ command: String, tool: String = "bash",
                         requestWorkspace: String? = nil) -> AgentApprovalPolicy.Verdict {
        policy.verdict(tool: tool, path: nil, command: command,
                       requestWorkspace: requestWorkspace ?? workspace.path, selectedWorkspace: workspace)
    }

    private func localModelPolicy(_ mode: AgentApprovalMode = .askBeforeChanges) -> AgentApprovalPolicy {
        var policy = AgentApprovalPolicy(mode: mode)
        policy.modelRunsOnThisMac = true
        return policy
    }

    private let lookups = ["lokalbot-cli brief", "lokalbot-cli list --limit 10",
                           "lokalbot-cli get latest --include metadata,summary",
                           "lokalbot-cli search \"design review\" --limit 20",
                           "lokalbot-cli get eb749eed --include transcript 2>&1 | head -200"]

    func testEachLibraryLookupRunsWithoutAskingAtTheDefaultLevelWithALocalModel() {
        let policy = localModelPolicy()
        XCTAssertEqual(policy.mode, .askBeforeChanges)
        for lookup in lookups {
            XCTAssertEqual(command(policy, lookup), .allow, lookup)
            for mode in AgentApprovalMode.allCases {
                XCTAssertEqual(command(localModelPolicy(mode), lookup), .allow, "\(mode) \(lookup)")
            }
        }
    }

    func testTheSameLookupsAskWhenTheModelIsNotOnThisMac() {
        XCTAssertFalse(AgentApprovalPolicy().modelRunsOnThisMac, "not known means not on this Mac")
        for lookup in lookups {
            for mode in [AgentApprovalMode.askBeforeChanges, .approveReads, .approveReadsAndEdits] {
                XCTAssertEqual(command(AgentApprovalPolicy(mode: mode), lookup), .ask, "\(mode) \(lookup)")
            }
            XCTAssertEqual(command(AgentApprovalPolicy(mode: .fullAccess), lookup), .allow, lookup)
        }
        var policy = localModelPolicy()
        XCTAssertEqual(command(policy, "lokalbot-cli brief"), .allow)
        policy.modelRunsOnThisMac = false
        XCTAssertEqual(command(policy, "lokalbot-cli brief"), .ask)
        policy.modelRunsOnThisMac = true
        policy.resetSession()
        XCTAssertEqual(command(policy, "lokalbot-cli brief"), .allow, "a session reset does not change where the model runs")
    }

    func testHandedOffTasksRunLibraryLookupsInReadModes() {
        var policy = AgentApprovalPolicy(mode: .approveReads)
        XCTAssertEqual(command(policy, "lokalbot-cli brief"), .ask)
        policy.allowsLibraryLookups = true
        for mode in [AgentApprovalMode.approveReads, .approveReadsAndEdits, .fullAccess] {
            policy.mode = mode
            XCTAssertEqual(command(policy, "lokalbot-cli brief"), .allow)
        }
        policy.mode = .approveReads
        XCTAssertEqual(command(policy, "lokalbot-cli list > notes.md"), .ask)
        XCTAssertEqual(command(policy, "lokalbot-cli brief", requestWorkspace: "/private/other-workspace"), .ask)
        policy.mode = .askBeforeChanges
        XCTAssertEqual(command(policy, "lokalbot-cli brief"), .ask)
        policy.modelRunsOnThisMac = true
        XCTAssertEqual(command(policy, "lokalbot-cli brief"), .allow)
        policy.modelRunsOnThisMac = false
        policy.resetSession()
        policy.mode = .approveReads
        XCTAssertEqual(command(policy, "lokalbot-cli brief"), .allow, "the hand-off belongs to the task, not the session")
    }

    func testEverythingElseStillAsksAtTheDefaultLevel() {
        let policy = localModelPolicy()
        let root = workspace.path
        XCTAssertEqual(verdict(policy, tool: "write", path: "\(root)/note.md", requestWorkspace: root), .ask)
        XCTAssertEqual(verdict(policy, tool: "edit", path: "\(root)/note.md", requestWorkspace: root), .ask)
        XCTAssertEqual(verdict(policy, tool: "read", path: "/private/notes.txt", requestWorkspace: root), .ask)
        XCTAssertEqual(verdict(policy, tool: "mcp_search", requestWorkspace: root), .ask)
        for other in ["ls -la", "cat notes.md", "curl https://example.com", "rm -rf build",
                      "lokalbot-cli list | sh", "lokalbot-cli list | tee notes.md",
                      "lokalbot-cli list > notes.md", "lokalbot-cli list >> notes.md",
                      "lokalbot-cli list 2> errors.txt", "lokalbot-cli brief; rm notes.md",
                      "lokalbot-cli brief && curl example.com", "lokalbot-cli brief || true",
                      "lokalbot-cli search $(whoami)", "lokalbot-cli search `id`",
                      "(lokalbot-cli brief)", "lokalbot-cli brief &", "lokalbot-cli list < notes.md",
                      "lokalbot-cli get latest --output notes.md", "lokalbot-cli list -o notes.md",
                      "lokalbot-cli actions --owner me", "lokalbot-cli config set autoSummarize false",
                      "mkdir -p exports && lokalbot-cli list --table > exports/open-actions.md"] {
            XCTAssertEqual(command(policy, other), .ask, other)
            XCTAssertEqual(command(AgentApprovalPolicy(), other), .ask, "remote model: \(other)")
        }
        XCTAssertEqual(command(policy, "lokalbot-cli brief", tool: "write"), .ask)
        XCTAssertEqual(policy.verdict(tool: "bash", path: nil, command: nil, requestWorkspace: root,
                                      selectedWorkspace: workspace), .ask)
    }

    func testLookupFromAnotherWorkingFolderStillAsks() {
        let policy = localModelPolicy()
        XCTAssertEqual(command(policy, "lokalbot-cli brief", requestWorkspace: "/private/other-workspace"), .ask)
        XCTAssertEqual(policy.verdict(tool: "bash", path: nil, command: "lokalbot-cli brief",
                                      requestWorkspace: nil, selectedWorkspace: workspace), .ask)
    }

    func testLookupsDoNotLoosenTheLevelsForOtherCommands() {
        for mode in [AgentApprovalMode.askBeforeChanges, .approveReads, .approveReadsAndEdits] {
            var policy = localModelPolicy(mode)
            XCTAssertEqual(command(policy, "lokalbot-cli list > notes.md"), .ask, "\(mode)")
            policy.resetSession()
            XCTAssertEqual(command(policy, "lokalbot-cli brief"), .allow, "\(mode)")
        }
        XCTAssertEqual(command(localModelPolicy(.fullAccess), "lokalbot-cli list > notes.md"), .allow)
    }

    func testSensitiveWorkspaceReadsStillAskInReadModes() {
        for mode in [AgentApprovalMode.approveReads, .approveReadsAndEdits] {
            let policy = AgentApprovalPolicy(mode: mode)
            XCTAssertEqual(
                policy.verdict(
                    tool: "read",
                    path: workspace.appendingPathComponent("server.pem").path,
                    requestWorkspace: workspace.path,
                    selectedWorkspace: workspace),
                .ask,
                "\(mode)")
            XCTAssertEqual(
                policy.verdict(
                    tool: "read",
                    path: workspace.appendingPathComponent("credentials.json").path,
                    requestWorkspace: workspace.path,
                    selectedWorkspace: workspace),
                .ask,
                "\(mode)")
            XCTAssertEqual(
                policy.verdict(
                    tool: "read",
                    path: workspace.appendingPathComponent(".env").path,
                    requestWorkspace: workspace.path,
                    selectedWorkspace: workspace),
                .ask,
                "\(mode)")
            for sensitive in [
                ".env.local",
                "login.keychain-db",
                ".credentials.json",
                ".git-credentials",
                ".kube/config",
                ".docker/config.json",
                "id_rsa_prod",
                "id_ed25519_work",
                "id_ecdsa_ci",
                "id_dsa_legacy",
                "secrets.d/token.txt",
                "credentials.bak/api",
                "app.keychain/data",
                "app.keystore/data",
            ] {
                XCTAssertEqual(
                    policy.verdict(
                        tool: "read",
                        path: workspace.appendingPathComponent(sensitive).path,
                        requestWorkspace: workspace.path,
                        selectedWorkspace: workspace),
                    .ask,
                    "\(mode) \(sensitive)")
            }
        }
    }

    func testDanglingSymlinksFailClosedAcrossModesAndProtectedRoots() throws {
        let parent = FileManager.default.temporaryDirectory
            .appendingPathComponent("agent-policy-dangling-\(UUID().uuidString)", isDirectory: true)
        let root = parent.appendingPathComponent("workspace", isDirectory: true)
        let outside = parent.appendingPathComponent("outside", isDirectory: true)
        let protected = parent.appendingPathComponent("protected", isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: outside, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: protected, withIntermediateDirectories: true)
        let outsideLink = root.appendingPathComponent("dangling-outside")
        let protectedLink = root.appendingPathComponent("dangling-protected")
        try FileManager.default.createSymbolicLink(
            at: outsideLink,
            withDestinationURL: outside.appendingPathComponent("missing"))
        try FileManager.default.createSymbolicLink(
            at: protectedLink,
            withDestinationURL: protected.appendingPathComponent("missing"))
        defer { try? FileManager.default.removeItem(at: parent) }

        let targets = [
            outsideLink.path,
            outsideLink.appendingPathComponent("new.txt").path,
            protectedLink.path,
            protectedLink.appendingPathComponent("new.txt").path,
        ]

        for target in targets {
            XCTAssertNil(AgentApprovalPolicy.canonicalFileURL(URL(fileURLWithPath: target)), target)
            for roots in [[], [protected]] {
                for mode in [AgentApprovalMode.approveReads, .approveReadsAndEdits, .fullAccess] {
                    var policy = AgentApprovalPolicy(mode: mode, protectedWriteRoots: roots)
                    policy.approveWorkspaceFileChangesForAutomation()
                    for tool in ["read", "write", "edit"] {
                        XCTAssertEqual(
                            policy.verdict(
                                tool: tool,
                                path: target,
                                requestWorkspace: root.path,
                                selectedWorkspace: root),
                            .ask,
                            "\(mode) \(tool) \(target) roots=\(roots.count)")
                    }
                    XCTAssertFalse(
                        AgentApprovalPolicy.canPersistApproval(
                            tool: "write",
                            path: target,
                            requestWorkspace: root.path,
                            selectedWorkspace: root,
                            protectedWriteRoots: roots),
                        target)
                }
            }
        }
    }

    func testSensitiveWorkspaceWritesAndEditsStillAsk() throws {
        let parent = FileManager.default.temporaryDirectory
            .appendingPathComponent("agent-policy-sensitive-\(UUID().uuidString)", isDirectory: true)
        let root = parent.appendingPathComponent("workspace", isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        let plain = root.appendingPathComponent("plain.txt")
        try Data("ok".utf8).write(to: plain)
        let linkedCreds = root.appendingPathComponent("credentials.json")
        try FileManager.default.createSymbolicLink(at: linkedCreds, withDestinationURL: plain)
        defer { try? FileManager.default.removeItem(at: parent) }

        let sensitivePaths = [
            root.appendingPathComponent("server.pem").path,
            root.appendingPathComponent("id_rsa").path,
            root.appendingPathComponent(".ssh/authorized_keys").path,
            root.appendingPathComponent("secrets.yaml").path,
            root.appendingPathComponent(".env").path,
            root.appendingPathComponent(".env.production").path,
            root.appendingPathComponent(".credentials.json").path,
            root.appendingPathComponent(".git-credentials").path,
            root.appendingPathComponent(".kube/config").path,
            root.appendingPathComponent(".docker/config.json").path,
            root.appendingPathComponent("id_ed25519_work").path,
            root.appendingPathComponent("secrets.d/token.txt").path,
            root.appendingPathComponent("app.keychain-db").path,
            linkedCreds.path,
        ]

        var modePolicy = AgentApprovalPolicy(mode: .approveReadsAndEdits)
        modePolicy.allowForSession(
            tool: "write",
            path: root.appendingPathComponent("inside.txt").path,
            requestWorkspace: root.path,
            selectedWorkspace: root)
        modePolicy.allowForSession(
            tool: "edit",
            path: root.appendingPathComponent("inside.txt").path,
            requestWorkspace: root.path,
            selectedWorkspace: root)
        modePolicy.approveWorkspaceFileChangesForAutomation()

        var sessionOnly = AgentApprovalPolicy(mode: .askBeforeChanges)
        sessionOnly.allowForSession(
            tool: "write",
            path: root.appendingPathComponent("inside.txt").path,
            requestWorkspace: root.path,
            selectedWorkspace: root)
        sessionOnly.approveWorkspaceFileChangesForAutomation()

        for path in sensitivePaths {
            for tool in ["write", "edit"] {
                XCTAssertEqual(
                    modePolicy.verdict(tool: tool, path: path, requestWorkspace: root.path, selectedWorkspace: root),
                    .ask,
                    "approveReadsAndEdits \(tool) \(path)")
                XCTAssertEqual(
                    sessionOnly.verdict(tool: tool, path: path, requestWorkspace: root.path, selectedWorkspace: root),
                    .ask,
                    "session/automation \(tool) \(path)")
                XCTAssertFalse(
                    AgentApprovalPolicy.canPersistApproval(
                        tool: tool,
                        path: path,
                        requestWorkspace: root.path,
                        selectedWorkspace: root),
                    "\(tool) \(path)")
            }
        }

        for ordinary in [root.appendingPathComponent("inside.txt").path] {
            for tool in ["write", "edit"] {
                XCTAssertEqual(
                    modePolicy.verdict(tool: tool, path: ordinary, requestWorkspace: root.path, selectedWorkspace: root),
                    .allow,
                    "\(tool) \(ordinary)")
            }
        }
    }

    func testMissingPathOnFileToolsFailsClosedEvenWithEmptyProtectedRoots() {
        let root = workspace.path
        for mode in [AgentApprovalMode.approveReads, .approveReadsAndEdits, .fullAccess] {
            var policy = AgentApprovalPolicy(mode: mode, protectedWriteRoots: [])
            policy.approveWorkspaceFileChangesForAutomation()
            for tool in ["read", "write", "edit"] {
                for missing in [nil, ""] as [String?] {
                    XCTAssertEqual(
                        policy.verdict(
                            tool: tool,
                            path: missing,
                            requestWorkspace: root,
                            selectedWorkspace: workspace),
                        .ask,
                        "\(mode) \(tool) \(String(describing: missing))")
                }
            }
        }
    }

    func testSensitiveSymlinkParentTraversalStillAsks() throws {
        let parent = FileManager.default.temporaryDirectory
            .appendingPathComponent("agent-policy-sensitive-dotdot-\(UUID().uuidString)", isDirectory: true)
        let root = parent.appendingPathComponent("workspace", isDirectory: true)
        let sshSub = root.appendingPathComponent(".ssh/sub", isDirectory: true)
        try FileManager.default.createDirectory(at: sshSub, withIntermediateDirectories: true)
        let link = root.appendingPathComponent("link")
        try FileManager.default.createSymbolicLink(at: link, withDestinationURL: sshSub)
        defer { try? FileManager.default.removeItem(at: parent) }

        let traversed = "\(root.path)/link/../authorized_keys"
        XCTAssertTrue(AgentApprovalPolicy.isSensitiveWorkspacePath(traversed, relativeTo: root))
        XCTAssertTrue(AgentApprovalPolicy.isSensitiveWorkspacePath("link/../authorized_keys", relativeTo: root))

        let approveReads = AgentApprovalPolicy(mode: .approveReads)
        XCTAssertEqual(
            approveReads.verdict(tool: "read", path: traversed, requestWorkspace: root.path, selectedWorkspace: root),
            .ask)

        var approveReadsAndEdits = AgentApprovalPolicy(mode: .approveReadsAndEdits)
        approveReadsAndEdits.allowForSession(
            tool: "write",
            path: root.appendingPathComponent("inside.txt").path,
            requestWorkspace: root.path,
            selectedWorkspace: root)
        approveReadsAndEdits.approveWorkspaceFileChangesForAutomation()
        for tool in ["read", "write", "edit"] {
            XCTAssertEqual(
                approveReadsAndEdits.verdict(
                    tool: tool,
                    path: traversed,
                    requestWorkspace: root.path,
                    selectedWorkspace: root),
                .ask,
                "\(tool) \(traversed)")
        }
    }

    func testSensitiveNameLinkedToAnOrdinaryFileOutsideTheWorkspaceStillAsks() throws {
        let parent = FileManager.default.temporaryDirectory
            .appendingPathComponent("agent-policy-sensitive-outside-\(UUID().uuidString)", isDirectory: true)
        let root = parent.appendingPathComponent("workspace", isDirectory: true)
        let outside = parent.appendingPathComponent("outside", isDirectory: true)
        let protected = parent.appendingPathComponent("protected", isDirectory: true)
        for folder in [root, outside, protected] {
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        }
        let plain = outside.appendingPathComponent("plain.txt")
        try Data("ok".utf8).write(to: plain)
        let link = root.appendingPathComponent("credentials.json")
        try FileManager.default.createSymbolicLink(at: link, withDestinationURL: plain)
        defer { try? FileManager.default.removeItem(at: parent) }

        let approveReads = AgentApprovalPolicy(mode: .approveReads, protectedWriteRoots: [protected])
        XCTAssertEqual(
            approveReads.verdict(tool: "read", path: plain.path, requestWorkspace: root.path, selectedWorkspace: root),
            .allow)
        XCTAssertEqual(
            approveReads.verdict(tool: "read", path: link.path, requestWorkspace: root.path, selectedWorkspace: root),
            .ask)

        var approveReadsAndEdits = AgentApprovalPolicy(mode: .approveReadsAndEdits, protectedWriteRoots: [protected])
        approveReadsAndEdits.approveWorkspaceFileChangesForAutomation()
        for tool in ["read", "write", "edit"] {
            XCTAssertEqual(
                approveReadsAndEdits.verdict(
                    tool: tool,
                    path: link.path,
                    requestWorkspace: root.path,
                    selectedWorkspace: root),
                .ask,
                tool)
            XCTAssertFalse(
                AgentApprovalPolicy.canPersistApproval(
                    tool: tool,
                    path: link.path,
                    requestWorkspace: root.path,
                    selectedWorkspace: root,
                    protectedWriteRoots: [protected]),
                tool)
        }
    }
}
