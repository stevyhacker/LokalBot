import AudioToolbox
import AVFoundation

enum AudioChannelMapping {
    static func configureDiscreteInput(on converter: AVAudioConverter, from format: AVAudioFormat) {
        guard format.channelCount > 1,
              let tag = format.channelLayout?.layoutTag,
              tag == (kAudioChannelLayoutTag_DiscreteInOrder | format.channelCount) else { return }
        let outChannels = Int(max(1, converter.outputFormat.channelCount))
        let inMax = Int(format.channelCount) - 1
        converter.channelMap = (0..<outChannels).map { NSNumber(value: min($0, inMax)) }
    }
}

enum AudioTimelinePadding {
    static func write(frames: Int64, format: AVAudioFormat,
                      consume: (AVAudioPCMBuffer) throws -> Void) throws {
        guard frames > 0 else { return }
        let capacity = AVAudioFrameCount(min(frames, 32_768))
        guard let silence = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: capacity) else {
            throw CocoaError(.fileWriteUnknown)
        }
        silence.frameLength = capacity
        for buffer in UnsafeMutableAudioBufferListPointer(silence.mutableAudioBufferList) {
            if let data = buffer.mData { memset(data, 0, Int(buffer.mDataByteSize)) }
        }
        var remaining = frames
        while remaining > 0 {
            silence.frameLength = AVAudioFrameCount(min(remaining, Int64(capacity)))
            try consume(silence)
            remaining -= Int64(silence.frameLength)
        }
    }
}

final class AudioPreviewTee {

    static let micFileName = "mic.live.caf"
    static let systemFileName = "system.live.caf"

    private var file: AVAudioFile?
    private var converter: AVAudioConverter?
    private let teeFormat: AVAudioFormat
    private var journal: AudioRecoveryJournal?
    private var writeFailure: String?
    private var lastInputWasPadding = false
    var failureDescription: String? { writeFailure ?? journal?.failureDescription }

    init?(url: URL, sourceFormat: AVAudioFormat) {
        guard let teeFormat = AVAudioFormat(commonFormat: .pcmFormatFloat32,
                                            sampleRate: 16_000,
                                            channels: 1,
                                            interleaved: false),
              let converter = AVAudioConverter(from: sourceFormat, to: teeFormat) else {
            return nil
        }
        AudioChannelMapping.configureDiscreteInput(on: converter, from: sourceFormat)
        self.teeFormat = teeFormat
        self.converter = converter
        do { journal = try AudioRecoveryJournal(previewURL: url, format: teeFormat) } catch {
            writeFailure = "Recovery checkpoints unavailable: \(error.localizedDescription)"
        }
        let settings: [String: Any] = [
            AVFormatIDKey: kAudioFormatLinearPCM,
            AVSampleRateKey: teeFormat.sampleRate,
            AVNumberOfChannelsKey: 1,
            AVLinearPCMBitDepthKey: 32,
            AVLinearPCMIsFloatKey: true,
            AVLinearPCMIsBigEndianKey: false,
            AVLinearPCMIsNonInterleaved: true,
        ]
        do {
            try? FileManager.default.removeItem(at: url)
            file = try AVAudioFile(forWriting: url,
                                   settings: settings,
                                   commonFormat: teeFormat.commonFormat,
                                   interleaved: teeFormat.isInterleaved)
        } catch {
            NSLog("AudioPreviewTee setup failed: \(error.localizedDescription)")
            writeFailure = error.localizedDescription
            if journal == nil { return nil }
        }
    }

    @discardableResult
    func write(_ buffer: AVAudioPCMBuffer, isPadding: Bool = false) -> Bool {
        guard let converter, buffer.frameLength > 0 else { return false }
        lastInputWasPadding = isPadding
        let ratio = teeFormat.sampleRate / buffer.format.sampleRate
        let capacity = AVAudioFrameCount(Double(buffer.frameLength) * ratio) + 16
        guard let output = AVAudioPCMBuffer(pcmFormat: teeFormat, frameCapacity: capacity) else {
            writeFailure = "Recovery conversion buffer unavailable"
            self.converter = nil
            return false
        }
        var didProvideInput = false
        var conversionError: NSError?
        let status = converter.convert(to: output, error: &conversionError) { _, outStatus in
            if didProvideInput {
                outStatus.pointee = .noDataNow
                return nil
            }
            didProvideInput = true
            outStatus.pointee = .haveData
            return buffer
        }
        guard status != .error else {
            NSLog("AudioPreviewTee convert failed: \(conversionError?.localizedDescription ?? "unknown")")
            writeFailure = conversionError?.localizedDescription ?? "PCM conversion failed"
            self.converter = nil
            return false
        }
        guard output.frameLength > 0 else { return true }
        return writePCM(output, isPadding: isPadding)
    }

    private func writePCM(_ output: AVAudioPCMBuffer, isPadding: Bool) -> Bool {
        var saved = false
        if let journal {
            do { try journal.append(output, isPadding: isPadding); saved = true } catch { writeFailure = error.localizedDescription }
        }
        if let file {
            do { try file.write(from: output); saved = true } catch {
                writeFailure = error.localizedDescription
                self.file = nil
            }
        }
        return saved
    }

    func close() {
        if let converter {
            for _ in 0..<8 {
                guard let tail = AVAudioPCMBuffer(pcmFormat: teeFormat, frameCapacity: 4_096) else { break }
                var error: NSError?
                let status = converter.convert(to: tail, error: &error) { _, outputStatus in
                    outputStatus.pointee = .endOfStream
                    return nil
                }
                if tail.frameLength > 0 {
                    if !writePCM(tail, isPadding: lastInputWasPadding) { break }
                }
                if status == .error || status == .endOfStream || tail.frameLength == 0 { break }
            }
        }
        file?.close()
        file = nil
        journal?.close()
        converter = nil
    }
}
