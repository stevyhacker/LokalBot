import Darwin
import XCTest
@testable import LokalBot

final class SpeechTextSanitizerTests: XCTestCase {
    func testPlainTextRemovesMarkdownAndCitations() {
        let markdown = """
        # Summary

        - **Decision:** Ship [LokalBot](https://www.lokalbot.com). [meeting:123@00:01:02]
        - `Next step`: review _Kokoro_ output.
        """

        let text = SpeechTextSanitizer.plainText(fromMarkdown: markdown)

        XCTAssertEqual(text, "Summary Decision: Ship LokalBot. Next step: review Kokoro output.")
    }

    func testPlainTextDropsFencedCode() {
        let markdown = """
        Read this.
        ```
        do not read this aloud
        ```
        Then this.
        """

        let text = SpeechTextSanitizer.plainText(fromMarkdown: markdown)

        XCTAssertEqual(text, "Read this. Then this.")
    }
}

final class SpeechTemporaryOutputCleanupTests: XCTestCase {
    func testCleanupStopsPlaybackBeforeRemovingPlaintextOutput() throws {
        let output = FileManager.default.temporaryDirectory
            .appendingPathComponent("lokalbot-speech-cleanup-\(UUID().uuidString).wav")
        defer { try? FileManager.default.removeItem(at: output) }
        try Data("private summary".utf8).write(to: output)
        var playbackStopped = false

        SpeechTemporaryOutputCleanup.cleanup(output) {
            XCTAssertTrue(FileManager.default.fileExists(atPath: output.path))
            playbackStopped = true
        }

        XCTAssertTrue(playbackStopped)
        XCTAssertFalse(FileManager.default.fileExists(atPath: output.path))
    }
}

final class KokoroSpeechEngineTests: XCTestCase {
    func testSynthesisArgumentsSeparateLeadingDashTextWithDoubleDash() {
        for text in ["--output-filename=/tmp/evil.wav", "-5 degrees", "--help", "Hello world"] {
            let args = KokoroSpeechEngine.synthesisArguments(
                modelPath: "/m/model.onnx",
                voicesPath: "/m/voices.bin",
                tokensPath: "/m/tokens.txt",
                dataDirPath: "/m/espeak-ng-data",
                lexicon: "/m/lexicon.txt",
                speakerID: 3,
                lengthScale: 1.0,
                outputPath: "/tmp/out.wav",
                text: text)
            XCTAssertEqual(Array(args.suffix(2)), ["--", text])
        }
    }

    func testRunDrainsLargeStderrAndStdoutConcurrentlyWithoutDeadlocking() async throws {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("kokoro-pipe-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let modelURL = dir.appendingPathComponent("model.onnx")
        try Data("x".utf8).write(to: modelURL)
        let scriptURL = dir.appendingPathComponent("fake-kokoro")
        let script = """
        #!/usr/bin/env python3
        import sys
        sys.stderr.write("e" * (256 * 1024))
        sys.stderr.flush()
        sys.stdout.write("o" * (64 * 1024))
        sys.stdout.flush()
        """
        try Data(script.utf8).write(to: scriptURL)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: scriptURL.path)

        let started = Date()
        try await KokoroSpeechEngine.run(
            runtime: (binary: scriptURL, libDir: dir),
            args: ["--", "--not-a-flag"],
            modelAt: modelURL)
        XCTAssertLessThan(Date().timeIntervalSince(started), 5)
    }

    func testRunEscalatesSIGTERMToSIGKILLWhenProcessIgnoresSIGTERM() async throws {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("kokoro-kill-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let modelURL = dir.appendingPathComponent("model.onnx")
        try Data("x".utf8).write(to: modelURL)
        let readyURL = dir.appendingPathComponent("ready.pid")
        let scriptURL = dir.appendingPathComponent("stubborn-kokoro")
        let script = """
        #!/usr/bin/env python3
        import os, signal, sys, time
        signal.signal(signal.SIGTERM, signal.SIG_IGN)
        with open(sys.argv[1], "w", encoding="utf-8") as fh:
            fh.write(str(os.getpid()))
        time.sleep(30)
        """
        try Data(script.utf8).write(to: scriptURL)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: scriptURL.path)

        let task = Task {
            try await KokoroSpeechEngine.run(
                runtime: (binary: scriptURL, libDir: dir),
                args: [readyURL.path],
                modelAt: modelURL,
                killGracePeriod: 0.15)
        }

        let readyDeadline = Date().addingTimeInterval(5)
        while !FileManager.default.fileExists(atPath: readyURL.path), Date() < readyDeadline {
            try await Task.sleep(for: .milliseconds(20))
        }
        let pidText = try String(contentsOf: readyURL, encoding: .utf8).trimmingCharacters(in: .whitespacesAndNewlines)
        let childPID = try XCTUnwrap(pid_t(pidText))

        let cancelledAt = Date()
        task.cancel()
        do {
            try await task.value
            XCTFail("Expected cancellation error")
        } catch is CancellationError {}

        XCTAssertLessThan(Date().timeIntervalSince(cancelledAt), 5)
        XCTAssertNotEqual(kill(childPID, 0), 0)
    }
}
