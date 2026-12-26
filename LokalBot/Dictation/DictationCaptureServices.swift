import AppKit
import Foundation

@MainActor
protocol DictationTextInserting: AnyObject {
    func insertViaPaste(
        _ text: String,
        fitToField: (@MainActor (String) async -> String)?,
        validateSource: @escaping @MainActor () async -> Bool,
        canPublish: @escaping @MainActor () -> Bool,
        revalidateAfterWaiting: @escaping @MainActor () async -> Bool
    ) async -> CotypingInserter.PasteOutcome
    func typeInChunks(_ text: String) -> Bool
}

extension CotypingInserter: DictationTextInserting {}

struct DictationCaptureServices {
    var requestMicrophone: () async -> Bool
    var pauseMedia: (_ reason: String) async -> MediaPlaybackController.PauseSession
    var resumeMedia: (_ session: MediaPlaybackController.PauseSession, _ reason: String) async -> Void
    var transcriptionEngine: (AppSettings) -> TranscriptionEngine
    var transcribe: (
        _ audio: URL, _ config: AppSettings, _ retriesWithoutVocabulary: Bool
    ) async throws -> DictationCoordinator.TranscriptionOutcome
    var makeInserter: @MainActor () -> DictationTextInserting
    var copyText: @MainActor (String) -> Bool

    static let live = DictationCaptureServices(
        requestMicrophone: { await MicRecorder.requestPermission() },
        pauseMedia: { await MediaPlaybackController.pauseActiveMediaPlayers(reason: $0) },
        resumeMedia: { await MediaPlaybackController.resume($0, reason: $1) },
        transcriptionEngine: { $0.transcriptionEngine() },
        transcribe: {
            try await DictationCoordinator.transcribeOutcome($0, config: $1, retriesWithoutVocabulary: $2)
        },
        makeInserter: { CotypingInserter() },
        copyText: {
            NSPasteboard.general.clearContents()
            return NSPasteboard.general.setString($0, forType: .string)
        })
}
