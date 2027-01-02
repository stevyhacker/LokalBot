import AVFoundation
import LokalBotSync
import Observation
import UIKit

@MainActor
@Observable
final class DictationCapture {
    enum State { case idle, starting, listening, finishing }

    private(set) var state: State = .idle
    private(set) var preview = ""
    var text = ""
    var error: String?
    var denied = false
    private var engine: AVAudioEngine?
    private var installedTap = false
    private var session: PhoneDictation?
    private var work: Task<Void, Never>?

    func start(directory: URL, language: String, vocabulary: String) {
        guard state == .idle else { return }
        state = .starting
        error = nil
        denied = false
        work = Task {
            let allowed = await AVAudioApplication.requestRecordPermission()
            guard !Task.isCancelled else { return }
            guard allowed else {
                denied = true
                state = .idle
                return
            }
            do {
                let job = try await Task.detached(priority: .userInitiated) {
                    try PhoneDictation(directory: directory.path, language: language, vocabulary: vocabulary)
                }.value
                guard !Task.isCancelled else { job.cancel(); return }
                guard UIApplication.shared.applicationState == .active else {
                    job.cancel()
                    interrupt()
                    return
                }
                session = job
                let audio = AVAudioSession.sharedInstance()
                try audio.setCategory(.record, mode: .default, options: [.allowBluetoothHFP])
                try audio.setActive(true)
                let engine = AVAudioEngine()
                self.engine = engine
                let node = engine.inputNode
                let format = node.outputFormat(forBus: 0)
                guard format.channelCount > 0, format.sampleRate > 0,
                      format.commonFormat == .pcmFormatFloat32, !format.isInterleaved else {
                    throw CaptureError.unavailable
                }
                Self.install(node: node, job: job) { [weak self] in
                    Task { @MainActor in
                        guard let self, self.session === job else { return }
                        self.interrupt()
                    }
                }
                installedTap = true
                try engine.start()
                state = .listening
                while !Task.isCancelled {
                    try await Task.sleep(for: .milliseconds(100))
                    guard !Task.isCancelled else { return }
                    preview = job.preview()
                }
            } catch {
                guard !Task.isCancelled else { return }
                self.error = session == nil ? String(localized: "Couldn’t finish. Try again.") :
                    String(localized: "The microphone didn't start. Another app may be using it.")
                cancel()
            }
        }
    }

    func stop() {
        guard state == .listening, let session else { return }
        state = .finishing
        work?.cancel()
        releaseMicrophone()
        work = Task {
            do {
                let final = try await Task.detached(priority: .userInitiated) { try session.finish() }.value
                guard !Task.isCancelled else { return }
                if final.isEmpty {
                    self.error = String(localized: "No speech detected.")
                } else {
                    text = [text, final].filter { !$0.isEmpty }.joined(separator: " ")
                }
            } catch {
                guard !Task.isCancelled else { return }
                self.error = String(localized: "Couldn’t finish. Try again.")
            }
            self.session = nil
            preview = ""
            state = .idle
        }
    }

    func interrupt() {
        guard state == .listening || state == .starting else { return }
        error = String(localized: "Couldn’t finish. Try again.")
        cancel()
    }

    func cancel() {
        work?.cancel()
        work = nil
        releaseMicrophone()
        session?.cancel()
        session = nil
        preview = ""
        state = .idle
    }

    private func releaseMicrophone() {
        guard let engine else { return }
        engine.stop()
        if installedTap {
            engine.inputNode.removeTap(onBus: 0)
            installedTap = false
        }
        self.engine = nil
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }

    private enum CaptureError: Error { case unavailable }

    private nonisolated static func install(node: AVAudioInputNode, job: PhoneDictation,
                                            failed: @escaping @Sendable () -> Void) {
        node.installTap(onBus: 0, bufferSize: 2048, format: nil) { buffer, _ in
            guard buffer.frameLength > 0 else { return }
            guard let channel = buffer.floatChannelData?[0] else { failed(); return }
            let bytes = Data(bytes: channel, count: Int(buffer.frameLength) * MemoryLayout<Float>.size)
            if !job.pushFloat32(data: bytes, rate: UInt32(buffer.format.sampleRate)) { failed() }
        }
    }
}
