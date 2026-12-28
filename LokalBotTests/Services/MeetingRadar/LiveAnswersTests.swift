import Combine
import CoreGraphics
import CoreText
import ImageIO
import UniformTypeIdentifiers
import XCTest
@testable import LokalBot

@MainActor
private final class StubAnswerEnvironment: LiveAnswerEnvironment {
    var contextItems: [LiveAnswerContext] = []
    var placeList: [LiveAnswerPlace] = []
    var specs: [ChatToolSpec] = []
    var toolOutputs: [String: LiveAnswerToolOutput] = [:]
    var captures: [Int64: RadarScreenCapture] = [:]
    func context(for question: String, meeting: LiveAnswerMeeting) async -> [LiveAnswerContext] { contextItems }
    func places() async -> [LiveAnswerPlace] { placeList }
    var libraryToolSpecs: [ChatToolSpec] { specs }
    func runLibraryTool(_ call: ChatToolCall) async -> LiveAnswerToolOutput {
        toolOutputs[call.name] ?? .message("none")
    }
    func screenCapture(id: Int64) async -> RadarScreenCapture? { captures[id] }
}

@MainActor
private final class CountingScreenSource: RadarScreenSource {
    var calls = 0
    func captures(for question: String, before: Date, limit: Int) async -> [RadarScreenCapture] {
        calls += 1
        return []
    }
}

@MainActor
private final class StillFeed: RadarLineFeed {
    let subject = CurrentValueSubject<[LiveMeetingTranscriber.Line], Never>([])
    var isRunning = false
    var deliversTurns = true
    var linesPublisher: AnyPublisher<[LiveMeetingTranscriber.Line], Never> { subject.eraseToAnyPublisher() }
    var currentLines: [LiveMeetingTranscriber.Line] { subject.value }
    func activatePreview() { isRunning = true }
}

@MainActor
private final class NoEvidence: RadarEvidenceSource {
    func evidence(for text: String, meeting: Meeting, limit: Int) async -> [RadarEvidence] { [] }
}

private func toolReply(_ name: String, _ arguments: [String: Any], id: String = "call_1") -> MuseChatClient.Reply {
    let json = (try? JSONSerialization.data(withJSONObject: arguments)).map { String(decoding: $0, as: UTF8.self) } ?? "{}"
    return MuseChatClient.Reply(content: "", toolCalls: [.init(id: id, name: name, arguments: json)],
                                usage: .init(inputTokens: 900, outputTokens: 80), finishReason: "tool_calls")
}

final class LiveAnswersTests: XCTestCase {
    private var folder: URL!

    override func setUpWithError() throws {
        folder = FileManager.default.temporaryDirectory.appendingPathComponent("live-answers-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws {
        try? FileManager.default.removeItem(at: folder)
    }

    private func makeRepository() async throws -> LiveAnswerPlace {
        let repo = folder.appendingPathComponent("Widget", isDirectory: true)
        try FileManager.default.createDirectory(at: repo, withIntermediateDirectories: true)
        try "struct Panel {\n    let hiddenFromSharing = true\n}\n".write(to: repo.appendingPathComponent("Panel.swift"),
                                                                           atomically: true, encoding: .utf8)
        try "let secretPlan = 1\n".write(to: repo.appendingPathComponent("Scratch.swift"), atomically: true, encoding: .utf8)
        _ = try await LiveAnswerTools.git(["init", "-q"], in: repo)
        _ = try await LiveAnswerTools.git(["add", "Panel.swift"], in: repo)
        _ = try await LiveAnswerTools.git(["-c", "user.name=Test", "-c", "user.email=test@example.com",
                                           "commit", "-q", "-m", "Hide the panel from sharing"], in: repo)
        let places = await LiveAnswerPlace.load([repo.path])
        return try XCTUnwrap(places.first)
    }

    func testSpreadsheetXMLReadsSharedAndInlineStrings() {
        let strings = XLSX.sharedStrings(#"<sst><si><t>Plan</t></si><si><t>Team &amp; Co</t></si></sst>"#)
        XCTAssertEqual(strings, ["Plan", "Team & Co"])
        let rows = XLSX.rows(#"<sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1"><v>12</v></c></row><row r="2"><c r="A2" t="s"><v>1</v></c><c r="B2" t="inlineStr"><is><t>per seat</t></is></c></row></sheetData>"#,
                             strings: strings)
        XCTAssertEqual(rows, ["Plan | 12", "Team & Co | per seat"])
    }

    func testDemoSheetAndBriefAreReadable() async throws {
        let bundle = Bundle(for: Self.self)
        let sheetURL = try XCTUnwrap(bundle.url(forResource: "Northwind pricing v2", withExtension: "xlsx"))
        let sheet = try await LiveAnswerTools.documentText(sheetURL)
        XCTAssertTrue(sheet.contains("Team | $12 per seat"), sheet)
        let briefURL = try XCTUnwrap(bundle.url(forResource: "Northwind launch brief", withExtension: "pdf"))
        let brief = try await LiveAnswerTools.documentText(briefURL)
        XCTAssertTrue(brief.contains("400 paying teams"), brief)
    }

    func testExcerptKeepsTheLinesAroundTheQuery() {
        let text = (1...200).map { "line \($0) filler" }.joined(separator: "\n") + "\nTeam plan costs twelve dollars\n"
        let excerpt = LiveAnswerTools.excerpt(of: text, query: "Team plan price")
        XCTAssertTrue(excerpt.contains("Team plan costs twelve dollars"))
        XCTAssertFalse(excerpt.contains("line 1 filler\n"))
    }

    func testDocumentNamesRankByTheQuerysWords() async throws {
        let docs = folder.appendingPathComponent("Northwind", isDirectory: true)
        try FileManager.default.createDirectory(at: docs, withIntermediateDirectories: true)
        for name in ["Northwind pricing v2.xlsx", "Northwind launch brief.pdf", "notes.md"] {
            try "x".write(to: docs.appendingPathComponent(name), atomically: true, encoding: .utf8)
        }
        let words = PersonalContextSelection.contentWords("Team plan price")
        XCTAssertEqual(LiveAnswerTools.nameScore("Northwind pricing v2", words: words), 1, "price finds pricing")
        XCTAssertEqual(LiveAnswerTools.nameScore("notes", words: words), 0)
        let place = LiveAnswerPlace(name: "Northwind", url: docs, isRepository: false)
        let result = await LiveAnswerTools.searchDocuments("Q1 target in the launch brief", places: [place])
        XCTAssertTrue(result.text.hasPrefix("Northwind/Northwind launch brief.pdf"), result.text)
    }

    func testOnlyReadableFilesInsideApprovedFolders() throws {
        let docs = folder.appendingPathComponent("Docs", isDirectory: true)
        try FileManager.default.createDirectory(at: docs.appendingPathComponent(".private"), withIntermediateDirectories: true)
        let place = LiveAnswerPlace(name: "Docs", url: docs, isRepository: false)
        for name in ["notes.md", ".private/notes.md", ".env", "keys.pem"] {
            try "x".write(to: docs.appendingPathComponent(name), atomically: true, encoding: .utf8)
        }
        XCTAssertTrue(LiveAnswerTools.isReadable(docs.appendingPathComponent("notes.md"), places: [place]))
        XCTAssertFalse(LiveAnswerTools.isReadable(docs.appendingPathComponent(".private/notes.md"), places: [place]))
        XCTAssertFalse(LiveAnswerTools.isReadable(docs.appendingPathComponent(".env"), places: [place]))
        XCTAssertFalse(LiveAnswerTools.isReadable(docs.appendingPathComponent("keys.pem"), places: [place]))
        XCTAssertFalse(LiveAnswerTools.isReadable(folder.appendingPathComponent("outside.md"), places: [place]))
        XCTAssertFalse(LiveAnswerTools.isReadable(docs.appendingPathComponent("../outside.md"), places: [place]))
        XCTAssertEqual(LiveAnswerTools.resolve("Docs/notes.md", places: [place])?.lastPathComponent, "notes.md")
    }

    func testGitHubRemotesAreRecognized() {
        XCTAssertEqual(LiveAnswerPlace.gitHubRepository(fromRemote: "https://github.com/stevyhacker/LokalBot.git"), "stevyhacker/LokalBot")
        XCTAssertEqual(LiveAnswerPlace.gitHubRepository(fromRemote: "git@github.com:stevyhacker/LokalBot.git"), "stevyhacker/LokalBot")
        XCTAssertNil(LiveAnswerPlace.gitHubRepository(fromRemote: "https://gitlab.com/a/b.git"))
    }

    func testCodeToolsReadOnlyTrackedFiles() async throws {
        let place = try await makeRepository()
        XCTAssertTrue(place.isRepository)
        let search = try await LiveAnswerTools.searchCode("hiddenFromSharing", in: place)
        XCTAssertEqual(search.lines.first?.title, "Panel.swift:2")
        let tracked = try await LiveAnswerTools.readFile("Panel.swift", from: 1, to: 3, in: place)
        XCTAssertTrue(tracked.text.contains("let hiddenFromSharing = true"))
        let untracked = try await LiveAnswerTools.readFile("Scratch.swift", from: 1, to: 3, in: place)
        XCTAssertNil(untracked.kind, "an untracked file is never read")
        XCTAssertFalse(untracked.text.contains("secretPlan"))
        let commits = try await LiveAnswerTools.recentCommits(query: "", path: "", in: place)
        XCTAssertTrue(commits.text.contains("Hide the panel from sharing"))
    }

    func testCodeToolsLeaveOutHiddenVendoredAndSecretFilesGitTracks() async throws {
        let place = try await makeRepository()
        let repo = place.url
        let withheld = [".env", ".npmrc", ".github/workflows/ci.yml", "node_modules/pkg/index.js",
                        "Sources/node_modules/pkg/index.js", "keys/id_rsa", "keys/server.PEM",
                        "config/credentials.json"]
        for path in withheld {
            let url = repo.appendingPathComponent(path)
            try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
            try "let hiddenFromSharing = \"withheld \(path)\"\n".write(to: url, atomically: true, encoding: .utf8)
        }
        try FileManager.default.createSymbolicLink(
            atPath: repo.appendingPathComponent("Settings.swift").path, withDestinationPath: ".env")
        try "let tokenLine = \"API_KEY=supersecretvalue123\"\n".write(
            to: repo.appendingPathComponent("Config.swift"), atomically: true, encoding: .utf8)
        _ = try await LiveAnswerTools.git(["add", "-f", "--"] + withheld + ["Settings.swift", "Config.swift"], in: repo)
        _ = try await LiveAnswerTools.git(["-c", "user.name=Test", "-c", "user.email=test@example.com",
                                           "commit", "-q", "-m", "Track files the tools must not read"], in: repo)

        let search = try await LiveAnswerTools.searchCode("hiddenFromSharing", in: place)
        XCTAssertEqual(search.lines.map(\.title), ["Panel.swift:2"], search.text)
        XCTAssertFalse(search.text.contains("withheld"), search.text)

        for path in withheld + ["Settings.swift", "Sources/../.env"] {
            let read = try await LiveAnswerTools.readFile(path, from: 1, to: 3, in: place)
            XCTAssertNil(read.kind, "\(path) is never read")
            XCTAssertFalse(read.text.contains("withheld"), read.text)
        }
        let redacted = try await LiveAnswerTools.readFile("Config.swift", from: 1, to: 3, in: place)
        XCTAssertFalse(redacted.text.contains("supersecretvalue123"))
        XCTAssertTrue(redacted.text.contains("[REDACTED]"))
        let tracked = try await LiveAnswerTools.readFile("Panel.swift", from: 1, to: 3, in: place)
        XCTAssertTrue(tracked.text.contains("let hiddenFromSharing = true"))
    }

    func testAnswersKeepOnlySourcesThatContainTheirQuote() {
        let output = LiveAnswerToolOutput(
            text: "Panel.swift:2:    let hiddenFromSharing = true", kind: .code, title: "Widget",
            lines: [LiveAnswerLine(text: "Panel.swift:2:    let hiddenFromSharing = true", title: "Panel.swift:2", link: "https://x/L2")])
        let answer = LiveAnswerSession.ground(
            ["text": "Yes, it's hidden.",
             "sources": [["id": "R1", "quote": "let hiddenFromSharing = true"],
                         ["id": "R1", "quote": "let hiddenFromSharing = false"],
                         ["id": "R9", "quote": "anything"]]],
            references: ["R1": output], model: "m", steps: [])
        XCTAssertEqual(answer?.sources.count, 1)
        XCTAssertEqual(answer?.sources.first?.title, "Panel.swift:2", "a quote found on one line cites that line")
        XCTAssertEqual(answer?.sources.first?.link, "https://x/L2")
        XCTAssertNil(LiveAnswerSession.ground(["text": "Yes.", "sources": [["id": "R1", "quote": "invented"]]],
                                              references: ["R1": output], model: "m", steps: []),
                     "an answer without one grounded source is dropped")
    }

    @MainActor
    func testMemoryCanAnswerWithoutAnyLookup() async throws {
        let environment = StubAnswerEnvironment()
        environment.contextItems = [LiveAnswerContext(kind: .action, title: "Open actions",
                                                      text: "- Review the onboarding emails. Owner: Marko.")]
        var calls = 0
        let outcome = try await LiveAnswerSession.run(
            question: "Who reviews the onboarding emails?", quote: "", meeting: .init(title: "Sync", date: Date(), recentLines: []),
            environment: environment, model: "m",
            call: { messages, _, _ in
                calls += 1
                XCTAssertTrue((messages[1]["content"] as? String ?? "").contains("[C1] Open actions"))
                return toolReply("answer", ["text": "Marko.", "sources": [["id": "C1", "quote": "Owner: Marko"]]])
            },
            progress: { _ in })
        XCTAssertEqual(calls, 1)
        XCTAssertEqual(outcome.answer?.text, "Marko.")
        XCTAssertEqual(outcome.answer?.sources.first?.kind, .action)
    }

    @MainActor
    func testLookupsThenAGroundedAnswer() async throws {
        let place = try await makeRepository()
        let environment = StubAnswerEnvironment()
        environment.placeList = [place]
        var steps: [String] = []
        var turn = 0
        let outcome = try await LiveAnswerSession.run(
            question: "Is the panel hidden when sharing?", quote: "", meeting: .init(title: "Sync", date: Date(), recentLines: []),
            environment: environment, model: "m",
            call: { messages, tools, _ in
                turn += 1
                if turn == 1 {
                    XCTAssertTrue(tools.contains { ($0["function"] as? [String: Any])?["name"] as? String == "search_code" })
                    return toolReply("search_code", ["repository": "Widget", "query": "hiddenFromSharing"])
                }
                let result = messages.last?["content"] as? String ?? ""
                XCTAssertTrue(result.hasPrefix("[R1]"), result)
                return toolReply("answer", ["text": "Yes, it's hidden from sharing.",
                                            "sources": [["id": "R1", "quote": "let hiddenFromSharing = true"]]], id: "call_2")
            },
            progress: { steps.append($0) })
        XCTAssertEqual(outcome.answer?.sources.first?.title, "Panel.swift:2")
        XCTAssertEqual(outcome.turns, 2)
        XCTAssertTrue(steps.contains { $0.contains("hiddenFromSharing") })
    }

    @MainActor
    func testTheThinkModelLooksUpAndAnswers() async throws {
        let place = try await makeRepository()
        let environment = StubAnswerEnvironment()
        environment.placeList = [place]
        let engine = RadarThinkEngine(replies: [
            #"{"call": {"tool": "search_code", "arguments": {"repository": "Widget", "query": "hiddenFromSharing"}}}"#,
            #"Found it. {"call": {"tool": "answer", "arguments": {"text": "Yes, it is hidden.", "#
                + #""sources": [{"id": "R1", "quote": "let hiddenFromSharing = true"}]}}}"#,
        ])
        let outcome = try await LiveAnswerSession.run(
            question: "Is the panel hidden when sharing?", quote: "", meeting: .init(title: "Sync", date: Date(), recentLines: []),
            environment: environment, model: "Think",
            call: { messages, tools, _ in
                try await ThinkChat.toolCall(from: engine, messages: messages, tools: tools,
                                             options: MeetingRadar.answerOptions)
            },
            progress: { _ in })
        XCTAssertEqual(outcome.answer?.text, "Yes, it is hidden.")
        XCTAssertEqual(outcome.answer?.sources.first?.title, "Panel.swift:2")
        XCTAssertEqual(outcome.turns, 2)

        XCTAssertEqual(engine.requests.count, 2)
        XCTAssertTrue(engine.requests[0].system.hasPrefix(LiveAnswerSession.system))
        XCTAssertTrue(engine.requests[0].system.contains("search_code: "))
        XCTAssertEqual(engine.requests[0].prompt, ThinkChat.nextCall)
        XCTAssertEqual(engine.requests[0].context.count, 1)
        XCTAssertTrue(engine.requests[0].context[0].contains("QUESTION: Is the panel hidden when sharing?"))
        XCTAssertEqual(engine.requests[0].options?.maxTokens, MeetingRadar.answerOptions.maxTokens)
        XCTAssertEqual(engine.requests[0].options?.reasoning, MeetingRadar.answerOptions.reasoning)
        XCTAssertEqual(engine.requests[0].options?.temperature, MeetingRadar.answerOptions.temperature)
        let firstPrefix = try XCTUnwrap(engine.requests[0].options?.localPrefix)
        let secondPrefix = try XCTUnwrap(engine.requests[1].options?.localPrefix)
        XCTAssertEqual(firstPrefix.id, secondPrefix.id)
        XCTAssertEqual(firstPrefix.userBytes, engine.requests[0].context.joined(separator: "\n\n").utf8.count)
        XCTAssertEqual(secondPrefix.userBytes, engine.requests[1].context.joined(separator: "\n\n").utf8.count)
        XCTAssertGreaterThan(secondPrefix.userBytes, firstPrefix.userBytes)
        XCTAssertEqual(engine.requests[1].context.count, 3)
        XCTAssertTrue(engine.requests[1].context[1].hasPrefix(#"Assistant: {"call":"#), engine.requests[1].context[1])
        XCTAssertTrue(engine.requests[1].context[2].hasPrefix("Observation: [R1]"), engine.requests[1].context[2])
        XCTAssertTrue(engine.requests[1].context[2].contains("Panel.swift:2"))
    }

    @MainActor
    func testNoAnswerIsAcceptedWithoutGuessing() async throws {
        let outcome = try await LiveAnswerSession.run(
            question: "What should we name it?", quote: "", meeting: .init(title: "Sync", date: Date(), recentLines: []),
            environment: StubAnswerEnvironment(), model: "m",
            call: { _, _, _ in toolReply("no_answer", ["reason": "an opinion"]) }, progress: { _ in })
        XCTAssertNil(outcome.answer)
        XCTAssertEqual(outcome.reason, "an opinion")
    }

    @MainActor
    func testRadarAttachesALiveAnswerToACaughtQuestion() async throws {
        var settings = AppSettings()
        settings.approvedRemoteInferenceOrigins = ["https://api.meta.ai"]
        settings.liveAnswersEnabled = true
        let environment = StubAnswerEnvironment()
        environment.contextItems = [LiveAnswerContext(kind: .project, title: "Project Launch",
                                                      text: "The launch is Monday, November 3.")]
        let feed = StillFeed()
        let radar = MeetingRadar(
            transcriber: feed, evidenceSource: NoEvidence(), answerEnvironment: environment,
            answerCall: { _, _, _ in
                toolReply("answer", ["text": "Monday, November 3.",
                                     "sources": [["id": "C1", "quote": "The launch is Monday, November 3."]]])
            },
            settings: { settings },
            call: { _, _, _ in
                let items: [[String: String]] = [["kind": "question", "text": "When is the launch?", "owner": "", "due": "",
                                                  "line": "L1", "quote": "When is the launch again?", "evidence": ""]]
                let content = (try? JSONSerialization.data(withJSONObject: ["items": items, "answered": [String]()]))
                    .map { String(decoding: $0, as: UTF8.self) } ?? ""
                return MuseChatClient.Reply(content: content, toolCalls: [], usage: .init(), finishReason: "stop")
            },
            availability: { _ in nil },
            timing: .init(minimumInterval: .seconds(60), turnInterval: .milliseconds(1), idlePoll: .milliseconds(5)))
        radar.start(meeting: Meeting(id: UUID(), title: "Sync", appName: "Meet", startedAt: Date(), relativePath: "m"),
                    folder: folder)
        feed.subject.send([.init(time: 4, speaker: "them", text: "When is the launch again?")])
        let deadline = Date().addingTimeInterval(5)
        while radar.items.first?.answer == nil, Date() < deadline { try await Task.sleep(for: .milliseconds(20)) }
        XCTAssertEqual(radar.items.first?.answer?.text, "Monday, November 3.")
        XCTAssertEqual(radar.spotlightID, radar.items.first?.id)
        XCTAssertTrue(radar.answerSteps.isEmpty)
        await radar.finish()
        XCTAssertEqual(MeetingRadarRecord.load(from: folder)?.answerRequests?.count, 1)
    }

    @MainActor
    func testAnAnswerKeepsTheSpotlightOverTheNextItem() async throws {
        var settings = AppSettings()
        settings.approvedRemoteInferenceOrigins = ["https://api.meta.ai"]
        settings.liveAnswersEnabled = true
        let environment = StubAnswerEnvironment()
        environment.contextItems = [LiveAnswerContext(kind: .project, title: "Project Launch",
                                                      text: "The launch is Monday, November 3.")]
        let feed = StillFeed()
        let radar = MeetingRadar(
            transcriber: feed, evidenceSource: NoEvidence(), answerEnvironment: environment,
            answerCall: { _, _, _ in
                toolReply("answer", ["text": "Monday, November 3.",
                                     "sources": [["id": "C1", "quote": "The launch is Monday, November 3."]]])
            },
            settings: { settings },
            call: { messages, _, _ in
                let fresh = (messages.last?["content"] as? String ?? "").components(separatedBy: "NEW LINES:").last ?? ""
                let item: [String: String] = fresh.contains("launch again")
                    ? ["kind": "question", "text": "When is the launch?", "owner": "", "due": "",
                       "line": "L1", "quote": "When is the launch again?", "evidence": ""]
                    : ["kind": "commitment", "text": "Send the deck", "owner": "Me", "due": "",
                       "line": "L2", "quote": "I'll send the deck tomorrow", "evidence": ""]
                let content = (try? JSONSerialization.data(withJSONObject: ["items": [item], "answered": [String]()]))
                    .map { String(decoding: $0, as: UTF8.self) } ?? ""
                return MuseChatClient.Reply(content: content, toolCalls: [], usage: .init(), finishReason: "stop")
            },
            availability: { _ in nil },
            timing: .init(minimumInterval: .seconds(60), turnInterval: .milliseconds(1), idlePoll: .milliseconds(5)))
        radar.start(meeting: Meeting(id: UUID(), title: "Sync", appName: "Meet", startedAt: Date(), relativePath: "m"),
                    folder: folder)
        let question = LiveMeetingTranscriber.Line(time: 4, speaker: "them", text: "When is the launch again?")
        feed.subject.send([question])
        var deadline = Date().addingTimeInterval(5)
        while radar.items.first?.answer == nil, Date() < deadline { try await Task.sleep(for: .milliseconds(20)) }
        let questionID = try XCTUnwrap(radar.items.first?.id)
        feed.subject.send([question, .init(time: 9, speaker: "local", text: "I'll send the deck tomorrow.")])
        deadline = Date().addingTimeInterval(5)
        while radar.items.count < 2, Date() < deadline { try await Task.sleep(for: .milliseconds(20)) }
        XCTAssertEqual(radar.items.count, 2)
        XCTAssertEqual(radar.spotlightID, questionID, "a fresh answer stays in the spotlight over the next commitment")
        await radar.finish()
    }

    func testScreenLinesParserExtractsSnapshotIDAndWindowTitle() {
        let output = """
        Screen-text matches (from on-device screen captures):
        - [screen:42] [Safari · Growth dashboard] Oct 29, 2026: Trial to paid, September 4.1%
        - [screen:77] [Notion] Oct 28, 2026: Launch Monday, November 3
        """
        let lines = AppLiveAnswerEnvironment.screenLines(from: output)
        XCTAssertEqual(lines.count, 2)
        XCTAssertEqual(lines[0].snapshotID, 42)
        XCTAssertEqual(lines[0].title, "Safari · Growth dashboard")
        XCTAssertEqual(lines[1].snapshotID, 77)
        XCTAssertEqual(lines[1].title, "Notion")
    }

    @MainActor
    func testUnifiedPipelineRunsOnlyLiveAnswersAndAttachesScreenThumbnail() async throws {
        var settings = AppSettings()
        settings.liveRadarEnabled = true
        settings.liveAnswersEnabled = true
        settings.museScreenAnswersEnabled = true

        let image = try makeScreenDashboardPNG()
        let screenText = "- [screen:42] [Safari · Growth dashboard] Oct 29, 2026: Trial to paid, September 4.1%"
        let environment = StubAnswerEnvironment()
        environment.specs = MeetingChatTools.baseSpecs.filter { $0.name == "search_screen" }
        environment.toolOutputs["search_screen"] = LiveAnswerToolOutput(
            text: screenText, kind: .screen, title: "What you saw on screen",
            lines: AppLiveAnswerEnvironment.screenLines(from: screenText), snapshotID: 42)
        environment.captures[42] = RadarScreenCapture(
            snapshotID: 42, capturedAt: Date(), app: "Safari", windowTitle: "Growth dashboard",
            imageData: { image })

        let separateScreenSource = CountingScreenSource()
        let feed = StillFeed()
        var answerTurn = 0
        let radar = MeetingRadar(
            transcriber: feed, evidenceSource: NoEvidence(), screenSource: separateScreenSource,
            answerEnvironment: environment,
            answerCall: { _, _, _ in
                answerTurn += 1
                if answerTurn == 1 {
                    return toolReply("search_screen", ["query": "trial to paid conversion"])
                }
                return toolReply("answer", [
                    "text": "4.1% in September.",
                    "sources": [["id": "R1", "quote": "Trial to paid, September 4.1%"]],
                ], id: "call_2")
            },
            settings: { settings },
            call: { _, _, _ in
                let items: [[String: String]] = [["kind": "question", "text": "What was trial-to-paid conversion?",
                                                  "owner": "", "due": "", "line": "L1",
                                                  "quote": "What was trial-to-paid conversion?", "evidence": ""]]
                let content = (try? JSONSerialization.data(withJSONObject: ["items": items, "answered": [String]()]))
                    .map { String(decoding: $0, as: UTF8.self) } ?? ""
                return MuseChatClient.Reply(content: content, toolCalls: [], usage: .init(), finishReason: "stop")
            },
            availability: { _ in nil },
            timing: .init(minimumInterval: .seconds(60), turnInterval: .milliseconds(1), idlePoll: .milliseconds(5)))

        radar.start(meeting: Meeting(id: UUID(), title: "Sync", appName: "Meet", startedAt: Date(), relativePath: "m"),
                    folder: folder)
        feed.subject.send([.init(time: 4, speaker: "them", text: "What was trial-to-paid conversion?")])
        let deadline = Date().addingTimeInterval(10)
        while radar.items.first?.answer == nil, Date() < deadline { try await Task.sleep(for: .milliseconds(20)) }
        await radar.finish()

        XCTAssertEqual(separateScreenSource.calls, 0, "live answers handles screen search in one loop without racing screen answers")
        XCTAssertNil(radar.items.first?.screenAnswer)
        let source = try XCTUnwrap(radar.items.first?.answer?.sources.first)
        XCTAssertEqual(source.kind, .screen)
        XCTAssertEqual(source.snapshotID, 42)
        XCTAssertEqual(source.title, "Safari · Growth dashboard")
        let cropPath = try XCTUnwrap(source.image)
        XCTAssertTrue(FileManager.default.fileExists(atPath: folder.appendingPathComponent(cropPath).path))
    }

    @MainActor
    func testManualLookupAnswersAnUnansweredQuestionOnDemand() async throws {
        var settings = AppSettings()
        settings.liveRadarEnabled = true
        settings.liveAnswersEnabled = true
        let environment = StubAnswerEnvironment()
        environment.contextItems = [LiveAnswerContext(kind: .project, title: "Pricing",
                                                      text: "Team plan is $12 per seat.")]
        let feed = StillFeed()
        var attempts = 0
        let radar = MeetingRadar(
            transcriber: feed, evidenceSource: NoEvidence(), answerEnvironment: environment,
            answerCall: { _, _, _ in
                attempts += 1
                if attempts == 1 {
                    return toolReply("no_answer", ["reason": "not ready"])
                }
                return toolReply("answer", [
                    "text": "$12 per seat.",
                    "sources": [["id": "C1", "quote": "Team plan is $12 per seat."]],
                ], id: "call_2")
            },
            settings: { settings },
            call: { _, _, _ in
                let items: [[String: String]] = [["kind": "question", "text": "What is the Team plan price?",
                                                  "owner": "", "due": "", "line": "L1",
                                                  "quote": "What is the Team plan price?", "evidence": ""]]
                let content = (try? JSONSerialization.data(withJSONObject: ["items": items, "answered": [String]()]))
                    .map { String(decoding: $0, as: UTF8.self) } ?? ""
                return MuseChatClient.Reply(content: content, toolCalls: [], usage: .init(), finishReason: "stop")
            },
            availability: { _ in nil },
            timing: .init(minimumInterval: .seconds(60), turnInterval: .milliseconds(1), idlePoll: .milliseconds(5)))

        radar.start(meeting: Meeting(id: UUID(), title: "Sync", appName: "Meet", startedAt: Date(), relativePath: "m"),
                    folder: folder)
        feed.subject.send([.init(time: 4, speaker: "them", text: "What is the Team plan price?")])
        var deadline = Date().addingTimeInterval(5)
        while attempts < 1 || radar.isLookingUp("r1"), Date() < deadline { try await Task.sleep(for: .milliseconds(20)) }
        XCTAssertNil(radar.items.first?.answer)

        let questionID = try XCTUnwrap(radar.items.first?.id)
        radar.lookupAnswer(for: questionID)
        deadline = Date().addingTimeInterval(5)
        while radar.items.first?.answer == nil, Date() < deadline { try await Task.sleep(for: .milliseconds(20)) }
        XCTAssertEqual(radar.items.first?.answer?.text, "$12 per seat.")
        await radar.finish()
    }

    private func makeScreenDashboardPNG() throws -> Data {
        let width = 1_200, height = 500
        let context = try XCTUnwrap(CGContext(
            data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
            space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
        context.setFillColor(CGColor(gray: 1, alpha: 1))
        context.fill(CGRect(x: 0, y: 0, width: width, height: height))
        let font = CTFontCreateWithName("Helvetica" as CFString, 32, nil)
        let line = CTLineCreateWithAttributedString(
            NSAttributedString(string: "Trial to paid, September 4.1%", attributes: [.font: font]))
        context.textPosition = CGPoint(x: 60, y: 240)
        CTLineDraw(line, context)
        let image = try XCTUnwrap(context.makeImage())
        let data = NSMutableData()
        let destination = try XCTUnwrap(CGImageDestinationCreateWithData(data, UTType.png.identifier as CFString, 1, nil))
        CGImageDestinationAddImage(destination, image, nil)
        XCTAssertTrue(CGImageDestinationFinalize(destination))
        return data as Data
    }

    func testIsReadableBlocksSymlinkToSecretWhileAllowingOrdinaryAlias() throws {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("live-answer-symlink-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let secret = dir.appendingPathComponent("credentials.json")
        let plain = dir.appendingPathComponent("readme.md")
        try Data("{\"token\":\"secret\"}".utf8).write(to: secret)
        try Data("hello".utf8).write(to: plain)
        let secretAlias = dir.appendingPathComponent("notes.md")
        let plainAlias = dir.appendingPathComponent("guide.md")
        try FileManager.default.createSymbolicLink(at: secretAlias, withDestinationURL: secret)
        try FileManager.default.createSymbolicLink(at: plainAlias, withDestinationURL: plain)

        let place = LiveAnswerPlace(name: "Docs", url: dir, isRepository: false, gitHub: nil)
        XCTAssertFalse(LiveAnswerTools.isReadable(secretAlias, places: [place]))
        XCTAssertTrue(LiveAnswerTools.isReadable(plainAlias, places: [place]))
    }

    func testReadFileRedactsMultilinePrivateKeysPreservingLineNumbers() async throws {
        let place = try await makeRepository()
        let configURL = place.url.appendingPathComponent("Config.swift")
        let content = [
            "let host = \"example.com\"",
            "-----BEGIN RSA PRIVATE KEY-----",
            "MIIEowIBAAKCAQEAnotearealkeybodyline1",
            "MIIEowIBAAKCAQEAnotearealkeybodyline2",
            "-----END RSA PRIVATE KEY-----",
            "let port = 443",
        ].joined(separator: "\n")
        try Data(content.utf8).write(to: configURL)
        let add = Process()
        add.executableURL = URL(fileURLWithPath: "/usr/bin/git")
        add.currentDirectoryURL = place.url
        add.arguments = ["add", "Config.swift"]
        try add.run()
        add.waitUntilExit()

        let output = try await LiveAnswerTools.readFile("Config.swift", from: 2, to: 6, in: place)
        XCTAssertFalse(output.text.contains("notearealkeybody"))
        XCTAssertTrue(output.text.contains("[REDACTED_PRIVATE_KEY]"))
        XCTAssertTrue(output.text.contains("    6| let port = 443"), output.text)
    }

    func testReadDocumentConvertsExtensionlessSymlinkUsingResolvedExtension() async throws {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("live-answer-doc-symlink-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let target = dir.appendingPathComponent("brief.html")
        try Data("<html><body><h1>Migration Brief</h1><p>Launch on Monday</p></body></html>".utf8).write(to: target)
        let alias = dir.appendingPathComponent("brief")
        try FileManager.default.createSymbolicLink(at: alias, withDestinationURL: target)

        let place = LiveAnswerPlace(name: "Docs", url: dir, isRepository: false, gitHub: nil)
        let output = try await LiveAnswerTools.readDocument("Docs/brief", query: "Launch", places: [place])
        XCTAssertTrue(output.text.contains("Docs/brief"), output.text)
        XCTAssertTrue(output.text.contains("Launch on Monday"), output.text)
        XCTAssertFalse(output.text.contains("<h1>"), output.text)
    }
}
