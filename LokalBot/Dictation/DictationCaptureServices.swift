import Foundation

struct DictationCaptureServices {
    var requestMicrophone: () async -> Bool
    var pauseMedia: (_ reason: String) async -> MediaPlaybackController.PauseSession
    var resumeMedia: (_ session: MediaPlaybackController.PauseSession, _ reason: String) async -> Void
    var transcriptionEngine: (AppSettings) -> TranscriptionEngine

    static let live = DictationCaptureServices(
        requestMicrophone: { await MicRecorder.requestPermission() },
        pauseMedia: { await MediaPlaybackController.pauseActiveMediaPlayers(reason: $0) },
        resumeMedia: { await MediaPlaybackController.resume($0, reason: $1) },
        transcriptionEngine: { $0.transcriptionEngine() })
}
