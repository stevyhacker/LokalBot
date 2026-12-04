import Foundation
import XCTest
@testable import LokalBot

final class ReviewDeskAccessTests: XCTestCase {
    private var root: URL!
    private var store: ReviewDeskStore!
    private var readGate: ReviewDeskAccessGate!
    private var submitGate: ReviewDeskSubmitGate!

    override func setUpWithError() throws {
        root = FileManager.default.temporaryDirectory
            .appendingPathComponent("review-desk-access-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        try ReviewDeskFeatureState(root: root).setEnabled(true)
        store = ReviewDeskStore(root: root)
        readGate = ReviewDeskAccessGate(root: root)
        submitGate = ReviewDeskSubmitGate(root: root)
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: root)
        submitGate = nil
        readGate = nil
        store = nil
        root = nil
    }

    private func makeProvider() -> FileLibraryToolProvider {
        FileLibraryToolProvider(gate: AgentAccessGate(root: root), ask: { _ in .text("unused") })
    }

    func testReadToolsAreGatedOffByDefaultAndReturnTextPlusPNGWhenEnabled() async throws {
        let outcome = try store.upsertMarkdownDocument(
            title: "Plan: Cache invalidation",
            markdown: "# Plan: Cache invalidation\n\nInvalidate cache keys on revision change.",
            kind: .plan,
            sourceKind: .agentPlan,
            sourceID: "claude-code:cache",
            sourceLabel: "Claude Code")
        _ = try store.upsertAnnotation(ReviewAnnotation(
            documentID: outcome.document.id,
            revisionHash: outcome.revision.revisionHash,
            pageIndex: 0,
            kind: .typedNote,
            rect: ReviewNormalizedRect(x: 0.15, y: 0.2, width: 0.5, height: 0.05),
            excerpt: "Invalidate cache keys on revision change.",
            typedText: "Also clear iPad optimistic overlay."))
        let now = Date()
        _ = try store.upsertFollowUps([
            ReviewFollowUp(
                id: UUID().uuidString.lowercased(),
                dedupKey: ReviewFollowUp.makeDedupKey(sourceID: outcome.document.id, kind: .missed, claim: "Confirm TTL"),
                sourceKind: .plan,
                sourceID: outcome.document.id,
                sourceHash: outcome.revision.revisionHash,
                sourceLabel: "Plan: Cache invalidation",
                sourceDeepLink: nil,
                kind: .missed,
                title: "Confirm TTL",
                reason: "TTL was left unspecified.",
                excerpt: "Invalidate cache keys",
                confidence: 0.85,
                status: .open,
                dismissedSourceHash: nil,
                handedOffTo: nil,
                handedOffAt: nil,
                note: nil,
                createdAt: now,
                updatedAt: now)
        ])

        let provider = makeProvider()
        XCTAssertFalse(readGate.isEnabled)
        for name in ["list_review_docs", "get_review_doc", "get_review_annotations", "list_follow_ups", "get_follow_up"] {
            let args: JSONValue = name.hasPrefix("get_") ? .object(["id": .string(outcome.document.id)]) : .object([:])
            let result = await provider.call(name: name, arguments: args)
            XCTAssertTrue(result.isError, "\(name) should be blocked when read gate is off")
            XCTAssertTrue(result.text.contains("[review_desk_access_disabled]"), result.text)
        }

        try readGate.enable()
        XCTAssertTrue(readGate.isEnabled)

        let listResult = await provider.call(name: "list_review_docs", arguments: .object([:]))
        XCTAssertFalse(listResult.isError)
        XCTAssertTrue(listResult.text.contains("Plan: Cache invalidation"))

        let docResult = await provider.call(
            name: "get_review_doc",
            arguments: .object(["id": .string(outcome.document.id)]))
        XCTAssertFalse(docResult.isError)
        XCTAssertTrue(docResult.text.contains(outcome.revision.revisionHash))

        let annResult = await provider.call(
            name: "get_review_annotations",
            arguments: .object(["id": .string(outcome.document.id), "include_images": .bool(true)]))
        XCTAssertFalse(annResult.isError)
        XCTAssertTrue(annResult.text.contains("Also clear iPad optimistic overlay."))
        XCTAssertEqual(annResult.images.count, 1)
        XCTAssertEqual(annResult.images[0].mimeType, "image/png")
        let pngData = try XCTUnwrap(Data(base64Encoded: annResult.images[0].data))
        XCTAssertEqual(Array(pngData.prefix(4)), [0x89, 0x50, 0x4E, 0x47])

        let followUpsResult = await provider.call(name: "list_follow_ups", arguments: .object([:]))
        XCTAssertFalse(followUpsResult.isError)
        XCTAssertTrue(followUpsResult.text.contains("Confirm TTL"))
    }

    func testSubmitGateIsSeparatePerAgentLogsAttemptsAndDeduplicates() async throws {
        try readGate.enable()
        let provider = makeProvider()

        let blocked = await provider.call(
            name: "submit_review_doc",
            arguments: .object([
                "kind": .string("plan"),
                "title": .string("Draft"),
                "markdown": .string("# Draft\n\nBody"),
            ]),
            client: MCPClientIdentity(name: "claude-code", version: "1.0"))
        XCTAssertTrue(blocked.isError)
        XCTAssertTrue(blocked.text.contains("[review_submit_disabled]"))

        try submitGate.setEnabled(true)
        let unauthorized = await provider.call(
            name: "submit_review_doc",
            arguments: .object([
                "kind": .string("plan"),
                "title": .string("Draft"),
                "markdown": .string("# Draft\n\nBody"),
            ]),
            client: MCPClientIdentity(name: "custom-agent", version: "0.1"))
        XCTAssertTrue(unauthorized.isError)
        XCTAssertTrue(unauthorized.text.contains("[review_submit_unauthorized]"))
        XCTAssertTrue(submitGate.loadPolicy().agents.contains { $0.id == "custom-agent" && !$0.allowed })

        try submitGate.setAgentGrant(id: "custom-agent", label: "Custom Agent", allowed: true)
        let first = await provider.call(
            name: "submit_review_doc",
            arguments: .object([
                "kind": .string("plan"),
                "title": .string("Draft"),
                "markdown": .string("# Draft\n\nStep 1"),
            ]),
            client: MCPClientIdentity(name: "custom-agent", version: "0.1"))
        XCTAssertFalse(first.isError, first.text)
        XCTAssertTrue(first.text.contains("\"deduplicated\" : false") || first.text.contains("\"deduplicated\":false"))

        let second = await provider.call(
            name: "submit_review_doc",
            arguments: .object([
                "kind": .string("plan"),
                "title": .string("Draft"),
                "markdown": .string("# Draft\n\nStep 1"),
            ]),
            client: MCPClientIdentity(name: "custom-agent", version: "0.1"))
        XCTAssertFalse(second.isError, second.text)
        XCTAssertTrue(second.text.contains("\"deduplicated\" : true") || second.text.contains("\"deduplicated\":true"))

        let logs = try store.listSubmitLog(limit: 20)
        XCTAssertGreaterThanOrEqual(logs.count, 3)
        XCTAssertTrue(logs.contains { $0.outcome == .rejected && $0.rejectionReason == "review_submit_unauthorized" })
        XCTAssertTrue(logs.contains { $0.outcome == .accepted && $0.agentID == "custom-agent" })
    }

    func testMCPDispatcherCapturesInitializeClientInfoForSubmit() async throws {
        try submitGate.setEnabled(true)
        try submitGate.setAgentGrant(id: "claude-code", label: "Claude Code", allowed: true)

        let dispatcher = MCPDispatcher(provider: makeProvider(), serverVersion: "0.14.2")
        let initReq = """
        {"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","clientInfo":{"name":"Claude Code","version":"2.0"}}}
        """
        let rawInitResp = await dispatcher.handle(line: initReq)
        let initResp = try XCTUnwrap(rawInitResp)
        XCTAssertTrue(initResp.contains("\"protocolVersion\""))
        XCTAssertEqual(dispatcher.clientIdentity?.name, "Claude Code")

        let submitReq = """
        {"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"submit_review_doc","arguments":{"kind":"plan","title":"MCP Plan","markdown":"# MCP Plan\\n\\nOne page."}}}
        """
        let rawSubmitResp = await dispatcher.handle(line: submitReq)
        let submitResp = try XCTUnwrap(rawSubmitResp)
        XCTAssertFalse(submitResp.contains("\"isError\":true"), submitResp)
        XCTAssertTrue(submitResp.contains("MCP Plan"))
    }

    @MainActor
    func testTurningReviewDeskOffRevokesExternalReadAndSubmitAccess() throws {
        var featureOn = true
        let readGate = ReviewDeskAccessGate(root: root)
        let submitGate = ReviewDeskSubmitGate(root: root)
        let readManager = ReviewDeskAccessManager(gate: readGate, featureEnabled: { featureOn })
        let submitManager = ReviewDeskSubmitAccessManager(gate: submitGate, featureEnabled: { featureOn })

        readManager.setEnabled(true)
        submitManager.setEnabled(true)
        try submitGate.setAgentGrant(id: "claude-code", label: "Claude Code", allowed: true)
        XCTAssertTrue(readGate.isEnabled)
        XCTAssertTrue(submitGate.isEnabled)

        let store = ReviewDeskStore(root: root)
        let outcome = try store.upsertMarkdownDocument(
            title: "Sensitive Plan",
            markdown: "# Sensitive Plan\n\nPrivate details.",
            kind: .plan,
            sourceKind: .agentPlan,
            sourceID: "claude-code:sensitive",
            sourceLabel: "Claude Code")
        let allowedRead = ReviewDeskTools.getDoc(root: root, id: outcome.document.id)
        XCTAssertFalse(allowedRead.isError)

        featureOn = false
        readManager.setEnabled(false)
        submitManager.setEnabled(false)
        XCTAssertFalse(readGate.isEnabled)
        XCTAssertFalse(submitGate.isEnabled)

        let blockedRead = ReviewDeskTools.getDoc(root: root, id: outcome.document.id)
        XCTAssertTrue(blockedRead.isError)
        XCTAssertTrue(blockedRead.text.contains("review_desk_access_disabled"))

        let blockedSubmit = ReviewDeskTools.submitDoc(
            root: root,
            rawAgentID: "claude-code",
            markdown: "# Another plan\n\nBody.")
        XCTAssertTrue(blockedSubmit.isError)
        XCTAssertTrue(blockedSubmit.text.contains("review_submit_disabled"))

        readManager.setEnabled(true)
        submitManager.setEnabled(true)
        XCTAssertFalse(readGate.isEnabled)
        XCTAssertFalse(submitGate.isEnabled)

        try readGate.enable()
        try submitGate.setEnabled(true)
        readManager.start()
        submitManager.start()
        XCTAssertFalse(readGate.isEnabled)
        XCTAssertFalse(submitGate.isEnabled)
    }

    func testFeatureStateDisabledBlocksReadsAndSubmitsEvenWhenControlFilesRemainEnabled() async throws {
        try readGate.enable()
        try submitGate.setEnabled(true)
        try submitGate.setAgentGrant(id: "claude-code", label: "Claude Code", allowed: true)
        let outcome = try store.upsertMarkdownDocument(
            title: "Gated Plan",
            markdown: "# Gated Plan\n\nSecret content.",
            kind: .plan,
            sourceKind: .agentPlan,
            sourceID: "claude-code:gated",
            sourceLabel: "Claude Code")

        try ReviewDeskFeatureState(root: root).setEnabled(false)
        XCTAssertTrue(readGate.hasAccessMarker)
        XCTAssertTrue(submitGate.loadPolicy().enabled)
        XCTAssertFalse(readGate.isEnabled)
        XCTAssertFalse(submitGate.isEnabled)

        let blockedRead = ReviewDeskTools.getDoc(root: root, id: outcome.document.id)
        XCTAssertTrue(blockedRead.isError)
        XCTAssertTrue(blockedRead.text.contains("review_desk_access_disabled"))

        let blockedSubmit = ReviewDeskTools.submitDoc(
            root: root,
            rawAgentID: "claude-code",
            markdown: "# Blocked\n\nBody.")
        XCTAssertTrue(blockedSubmit.isError)
        XCTAssertTrue(blockedSubmit.text.contains("review_submit_disabled"))

        try ReviewDeskFeatureState(root: root).setEnabled(true)
        let disabledProvider = FileLibraryToolProvider(
            gate: AgentAccessGate(root: root),
            reviewDeskEnabled: { false },
            ask: { _ in .text("unused") })
        let providerRead = await disabledProvider.call(
            name: "get_review_doc",
            arguments: .object(["id": .string(outcome.document.id)]))
        XCTAssertTrue(providerRead.isError)
        XCTAssertTrue(providerRead.text.contains("review_desk_access_disabled"))

        let providerSubmit = await disabledProvider.call(
            name: "submit_review_doc",
            arguments: .object([
                "kind": .string("plan"),
                "title": .string("Blocked"),
                "markdown": .string("# Blocked\n\nBody."),
            ]),
            client: MCPClientIdentity(name: "claude-code", version: "1.0"))
        XCTAssertTrue(providerSubmit.isError)
        XCTAssertTrue(providerSubmit.text.contains("review_submit_disabled"))
    }

    @MainActor
    func testFailedRevocationReportsErrorAndReflectsDiskState() throws {
        try readGate.enable()
        try submitGate.setEnabled(true)

        var readErrors: [String] = []
        var submitErrors: [String] = []
        let readManager = ReviewDeskAccessManager(
            gate: readGate,
            featureEnabled: { false },
            onError: { readErrors.append($0) })
        let submitManager = ReviewDeskSubmitAccessManager(
            gate: submitGate,
            featureEnabled: { false },
            onError: { submitErrors.append($0) })
        submitManager.reload()

        try FileManager.default.setAttributes([.immutable: true], ofItemAtPath: readGate.accessMarkerURL.path)
        try FileManager.default.setAttributes([.immutable: true], ofItemAtPath: submitGate.policyURL.path)
        defer {
            try? FileManager.default.setAttributes([.immutable: false], ofItemAtPath: readGate.accessMarkerURL.path)
            try? FileManager.default.setAttributes([.immutable: false], ofItemAtPath: submitGate.policyURL.path)
        }

        readManager.setEnabled(false)
        submitManager.setEnabled(false)

        XCTAssertFalse(readErrors.isEmpty)
        XCTAssertFalse(submitErrors.isEmpty)
        XCTAssertTrue(readManager.isEnabled)
        XCTAssertTrue(submitManager.isEnabled)
    }

    func testFeatureStateFailsClosedOnCustomRootAndAnnotationsOmitImagesByDefault() async throws {
        let freshRoot = FileManager.default.temporaryDirectory
            .appendingPathComponent("review-desk-closed-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: freshRoot, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: freshRoot) }
        XCTAssertFalse(ReviewDeskFeatureState.isEnabled(root: freshRoot))

        try readGate.enable()
        let outcome = try store.upsertMarkdownDocument(
            title: "Plan: Image default",
            markdown: "# Plan: Image default\n\nBody.",
            kind: .plan,
            sourceKind: .agentPlan,
            sourceID: "claude-code:img-default",
            sourceLabel: "Claude Code")
        _ = try store.upsertAnnotation(ReviewAnnotation(
            documentID: outcome.document.id,
            revisionHash: outcome.revision.revisionHash,
            pageIndex: 0,
            kind: .typedNote,
            rect: ReviewNormalizedRect(x: 0.1, y: 0.2, width: 0.4, height: 0.05),
            excerpt: "Body.",
            typedText: "Keep images off by default."))

        let result = await makeProvider().call(
            name: "get_review_annotations",
            arguments: .object(["id": .string(outcome.document.id)]))
        XCTAssertFalse(result.isError, result.text)
        XCTAssertTrue(result.images.isEmpty)
        let exportsDir = root.appendingPathComponent("review-desk/exports", isDirectory: true)
        XCTAssertFalse(FileManager.default.fileExists(atPath: exportsDir.path))
    }
}
