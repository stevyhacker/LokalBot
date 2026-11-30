import AppKit
import Foundation

extension AppState {
    func applyShadowSetting() {
        guard isInteractiveLaunch else { return }
        shadow.applySettings()
    }

    func prepareShadowVisionProjector() {
        guard settings.summarizerBackend == .builtIn,
              let entry = ModelCatalog.entry(id: settings.builtInModelID, custom: settings.customBuiltInModels),
              let projector = entry.visionProjector else { return }
        ModelDownloadManager.shared.download(projector.catalogEntry, storage: storage)
    }

    func removeShadowVisionProjector() {
        guard settings.summarizerBackend == .builtIn,
              let entry = ModelCatalog.entry(id: settings.builtInModelID, custom: settings.customBuiltInModels),
              let projector = entry.visionProjector else { return }
        ModelDownloadManager.shared.delete(projector.catalogEntry, storage: storage)
    }

    func transcribeShadowAudio(_ audioURL: URL, config: AppSettings) async throws -> String {
        let spoken = try await DictationTranscriptionFallback.transcribe(
            settings: config,
            selected: {
                try await DictationCoordinator.transcribe(
                    audioURL,
                    config: config,
                    retriesWithoutVocabulary: true)
            },
            onThisMac: { local in
                try await local.transcriptionEngine().prepare()
                return try await DictationCoordinator.transcribe(
                    audioURL,
                    config: local,
                    retriesWithoutVocabulary: true)
            })
        return Transcript.normalizedText(
            spoken.transcript.segments.map(\.displayText).joined(separator: " "))
    }
}
