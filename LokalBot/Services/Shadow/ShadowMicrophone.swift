import AVFoundation
import Foundation

final class ShadowAudioBuffer: @unchecked Sendable {
    private let lock = NSLock()
    private let converter: AVAudioConverter
    private var audio: [Float] = []
    private var failed = false
    private var closed = false

    init(format: AVAudioFormat) throws {
        guard format.sampleRate > 0, format.channelCount > 0,
              let output = AVAudioFormat(standardFormatWithSampleRate: 16_000, channels: 1),
              let converter = AVAudioConverter(from: format, to: output) else {
            throw ShadowControlError.microphone
        }
        AudioChannelMapping.configureDiscreteInput(on: converter, from: format)
        self.converter = converter
        audio.reserveCapacity(16_000 * 15)
    }

    func append(_ frames: AVAudioPCMBuffer) {
        lock.lock()
        defer { lock.unlock() }
        guard !closed, !failed, frames.frameLength > 0 else { return }
        if frames.format == converter.inputFormat, frames.format.sampleRate == 16_000,
           frames.format.channelCount == 1, let samples = frames.floatChannelData?[0] {
            guard audio.count + Int(frames.frameLength) <= 16_000 * 15 else {
                failed = true
                return
            }
            audio.append(contentsOf: UnsafeBufferPointer(start: samples, count: Int(frames.frameLength)))
            return
        }
        let ratio = 16_000 / converter.inputFormat.sampleRate
        let capacity = AVAudioFrameCount(Double(frames.frameLength) * ratio) + 16
        guard frames.format == converter.inputFormat,
              let output = AVAudioPCMBuffer(pcmFormat: converter.outputFormat, frameCapacity: capacity) else {
            failed = true
            return
        }
        var delivered = false
        let status = converter.convert(to: output, error: nil) { _, status in
            guard !delivered else {
                status.pointee = .noDataNow
                return nil
            }
            delivered = true
            status.pointee = .haveData
            return frames
        }
        guard status != .error, let samples = output.floatChannelData?[0],
              audio.count + Int(output.frameLength) <= 16_000 * 15 else {
            failed = true
            return
        }
        audio.append(contentsOf: UnsafeBufferPointer(start: samples, count: Int(output.frameLength)))
    }

    func hasAudio() -> Bool {
        lock.withLock { !audio.isEmpty }
    }

    func takePending() throws -> [Float] {
        try lock.withLock {
            guard !failed, !closed, audio.count <= 32_000 else { throw ShadowControlError.microphone }
            defer { audio = [] }
            return audio
        }
    }

    func finish() throws -> [Float] {
        try lock.withLock {
            defer {
                closed = true
                audio = []
            }
            guard !failed, !closed, audio.count >= 3200,
                  audio.contains(where: { abs($0) >= 0.01 }) else { throw ShadowControlError.microphone }
            return audio
        }
    }
}

@MainActor
final class ShadowMicrophone {
    private let input: MicrophoneInput
    private let buffer: ShadowAudioBuffer
    private var stopped = false

    init(input: MicrophoneInput) throws {
        self.input = input
        buffer = try ShadowAudioBuffer(format: input.inputFormat)
        input.installTap(bufferSize: 1024) { [buffer] frames, _ in buffer.append(frames) }
        do {
            try input.start()
        } catch {
            cancel()
            throw ShadowControlError.microphone
        }
    }

    func hasAudio() -> Bool {
        buffer.hasAudio()
    }

    func takePending() throws -> [Float] {
        try buffer.takePending()
    }

    func cancel() {
        guard !stopped else { return }
        stopped = true
        input.stop()
        input.removeTap()
    }

    func finish() throws -> [Float] {
        cancel()
        return try buffer.finish()
    }
}
