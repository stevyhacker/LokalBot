import AVFoundation
import Combine
import CoreAudio
import Synchronization

enum VirtualMeetingSpeaker {
    static let deviceUID = "LokalBot Speaker_UID"

    static let microphoneUID = "LokalBot Microphone_UID"

    enum Direction {
        case speaker, microphone

        var virtualUID: String { self == .speaker ? VirtualMeetingSpeaker.deviceUID : VirtualMeetingSpeaker.microphoneUID }
        var scope: AudioObjectPropertyScope {
            self == .speaker ? kAudioObjectPropertyScopeOutput : kAudioObjectPropertyScopeInput
        }
        var defaultSelector: AudioObjectPropertySelector {
            self == .speaker ? kAudioHardwarePropertyDefaultOutputDevice : kAudioHardwarePropertyDefaultInputDevice
        }
    }

    struct DeviceOption: Identifiable {
        let id: String
        let name: String
    }

    static func inputDevice() -> AudioDeviceID? { device(for: deviceUID) }

    static func device(for identifier: String) -> AudioDeviceID? {
        var address = property(kAudioHardwarePropertyTranslateUIDToDevice)
        var uid: CFString = identifier as CFString
        var device = AudioDeviceID(kAudioObjectUnknown)
        var size = UInt32(MemoryLayout<AudioDeviceID>.size)
        let result = withUnsafePointer(to: &uid) {
            AudioObjectGetPropertyData(AudioObjectID(kAudioObjectSystemObject), &address,
                                       UInt32(MemoryLayout<CFString>.size), $0, &size, &device)
        }
        return result == noErr && device != kAudioObjectUnknown ? device : nil
    }

    private static func defaultDevice(_ direction: Direction) -> AudioDeviceID? {
        var address = property(direction.defaultSelector)
        var device = AudioDeviceID(kAudioObjectUnknown)
        var size = UInt32(MemoryLayout<AudioDeviceID>.size)
        let result = AudioObjectGetPropertyData(AudioObjectID(kAudioObjectSystemObject),
                                                &address, 0, nil, &size, &device)
        return result == noErr && device != kAudioObjectUnknown ? device : nil
    }

    static func hardwareDevice(_ direction: Direction, preferredUID: String) -> AudioDeviceID? {
        let virtualDevices = [device(for: deviceUID), device(for: microphoneUID)].compactMap { $0 }
        if !preferredUID.isEmpty, let selected = device(for: preferredUID),
           !virtualDevices.contains(selected), hasStreams(selected, direction: direction) { return selected }
        guard let fallback = defaultDevice(direction), !virtualDevices.contains(fallback) else { return nil }
        return fallback
    }

    static func availableDevices(_ direction: Direction) -> [DeviceOption] {
        let system = AudioObjectID(kAudioObjectSystemObject)
        var address = property(kAudioHardwarePropertyDevices)
        var size: UInt32 = 0
        guard AudioObjectGetPropertyDataSize(system, &address, 0, nil, &size) == noErr else { return [] }
        var devices = [AudioDeviceID](repeating: 0, count: Int(size) / MemoryLayout<AudioDeviceID>.size)
        guard !devices.isEmpty else { return [] }
        let result = devices.withUnsafeMutableBytes {
            AudioObjectGetPropertyData(system, &address, 0, nil, &size, $0.baseAddress!)
        }
        guard result == noErr else { return [] }
        return devices.compactMap { device -> DeviceOption? in
            guard hasStreams(device, direction: direction),
                  let uid = stringProperty(kAudioDevicePropertyDeviceUID, on: device),
                  uid != deviceUID, uid != microphoneUID,
                  let name = stringProperty(kAudioObjectPropertyName, on: device) else { return nil }
            return DeviceOption(id: uid, name: name)
        }.sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
    }

    private static func hasStreams(_ device: AudioDeviceID, direction: Direction) -> Bool {
        var address = property(kAudioDevicePropertyStreams, scope: direction.scope)
        var size: UInt32 = 0
        return AudioObjectGetPropertyDataSize(device, &address, 0, nil, &size) == noErr && size > 0
    }

    private static func stringProperty(_ selector: AudioObjectPropertySelector, on device: AudioDeviceID) -> String? {
        var address = property(selector)
        var value: Unmanaged<CFString>?
        var size = UInt32(MemoryLayout<Unmanaged<CFString>?>.size)
        guard AudioObjectGetPropertyData(device, &address, 0, nil, &size, &value) == noErr else { return nil }
        return value?.takeRetainedValue() as String?
    }

    static func setDevice(_ id: AudioDeviceID, on unit: AudioUnit?) throws {
        guard let unit else { throw SystemAudioRecorder.RecorderError.virtualSpeakerUnavailable }
        var device = id
        let result = AudioUnitSetProperty(unit, kAudioOutputUnitProperty_CurrentDevice, kAudioUnitScope_Global,
                                          0, &device, UInt32(MemoryLayout<AudioDeviceID>.size))
        guard result == noErr else { throw SystemAudioRecorder.RecorderError.coreAudio("SelectAudioDevice", result) }
    }

    static func property(_ selector: AudioObjectPropertySelector,
                         scope: AudioObjectPropertyScope = kAudioObjectPropertyScopeGlobal)
        -> AudioObjectPropertyAddress {
        .init(mSelector: selector, mScope: scope, mElement: kAudioObjectPropertyElementMain)
    }
}

final class VirtualSpeakerInputTap: SystemAudioTap {
    private var device = AudioDeviceID(kAudioObjectUnknown)
    private var ioProc: AudioDeviceIOProcID?

    func resolves(processID: pid_t) -> Bool { VirtualMeetingSpeaker.inputDevice() != nil }

    func attach(processID: pid_t) throws -> AVAudioFormat {
        guard let input = VirtualMeetingSpeaker.inputDevice() else {
            throw SystemAudioRecorder.RecorderError.virtualSpeakerUnavailable
        }
        var stream = AudioStreamID(kAudioObjectUnknown)
        var streamSize = UInt32(MemoryLayout<AudioStreamID>.size)
        var streams = VirtualMeetingSpeaker.property(kAudioDevicePropertyStreams, scope: kAudioObjectPropertyScopeInput)
        try check(AudioObjectGetPropertyData(input, &streams, 0, nil, &streamSize, &stream), "ReadVirtualInput")
        var description = AudioStreamBasicDescription()
        var formatSize = UInt32(MemoryLayout<AudioStreamBasicDescription>.size)
        var formatAddress = VirtualMeetingSpeaker.property(kAudioStreamPropertyVirtualFormat)
        try check(AudioObjectGetPropertyData(stream, &formatAddress, 0, nil, &formatSize, &description),
                  "ReadVirtualInputFormat")
        guard let format = AVAudioFormat(streamDescription: &description),
              format.commonFormat == .pcmFormatFloat32, format.channelCount == 2, format.sampleRate > 0 else {
            throw SystemAudioRecorder.RecorderError.badTapFormat
        }
        device = input
        return format
    }

    func start(_ deliver: @escaping (UnsafePointer<AudioBufferList>, UnsafePointer<AudioTimeStamp>) -> Void) throws {
        try check(AudioDeviceCreateIOProcIDWithBlock(&ioProc, device, nil) { _, audio, time, _, _ in
            deliver(audio, time)
        }, "CreateVirtualInputIOProc")
        try check(AudioDeviceStart(device, ioProc), "StartVirtualInput")
    }

    func stopDelivery() {
        guard let ioProc else { return }
        AudioDeviceStop(device, ioProc)
        AudioDeviceDestroyIOProcID(device, ioProc)
        self.ioProc = nil
    }

    func destroy() {
        stopDelivery()
        device = AudioDeviceID(kAudioObjectUnknown)
    }

    private func check(_ result: OSStatus, _ operation: String) throws {
        guard result == noErr else { throw SystemAudioRecorder.RecorderError.coreAudio(operation, result) }
    }
}

final class VirtualSpeakerPlaybackBuffer: @unchecked Sendable {
    private static let capacity = 8192
    private static let targetLatency = 1536
    private static let highWatermark = 3072

    private let samples = UnsafeMutablePointer<Float>.allocate(capacity: 2 * capacity)
    private let readFrame = Atomic<Int>(0)
    private let writeFrame = Atomic<Int>(0)

    deinit { samples.deallocate() }

    func write(_ source: UnsafePointer<Float>, frames: Int) {
        write(left: source, right: source.advanced(by: 1), stride: 2, frames: frames)
    }

    func write(left: UnsafePointer<Float>, right: UnsafePointer<Float>, stride: Int, frames: Int) {
        let start = writeFrame.load(ordering: .relaxed)
        let available = Self.capacity - (start - readFrame.load(ordering: .acquiring))
        let count = min(frames, available)
        for offset in 0..<count {
            let frame = ((start + offset) % Self.capacity) * 2
            samples[frame] = left[offset * stride]
            samples[frame + 1] = right[offset * stride]
        }
        writeFrame.store(start + count, ordering: .releasing)
    }

    func render(left: UnsafeMutablePointer<Float>, right: UnsafeMutablePointer<Float>, frames: Int) -> Bool {
        let end = writeFrame.load(ordering: .acquiring)
        let lastRead = readFrame.load(ordering: .relaxed)
        let backlog = end - lastRead
        let start = backlog > Self.highWatermark ? max(lastRead, end - max(Self.targetLatency, frames)) : lastRead
        let count = min(frames, end - start)
        for offset in 0..<frames {
            let frame = ((start + offset) % Self.capacity) * 2
            left[offset] = offset < count ? samples[frame] : 0
            right[offset] = offset < count ? samples[frame + 1] : 0
        }
        readFrame.store(start + count, ordering: .releasing)
        return count > 0
    }
}

@MainActor
final class VirtualSpeakerPlayback: ObservableObject {
    enum Status: Equatable {
        case disabled, missingDevice, invalidOutput, waitingForPermission, forwarding, failure
    }

    @Published private(set) var status: Status = .disabled
    private let direction: VirtualMeetingSpeaker.Direction
    private var preferredDeviceUID = ""
    private var engine: AVAudioEngine?
    private var microphoneEngine: AVAudioEngine?
    private var inputTap: VirtualSpeakerInputTap?
    private var timer: Timer?
    private var input: AudioDeviceID?
    private var output: AudioDeviceID?
    private var retryAfter = Date.distantPast

    init(direction: VirtualMeetingSpeaker.Direction = .speaker) {
        self.direction = direction
    }

    func configure(enabled: Bool, preferredDeviceUID: String) {
        let changed = self.preferredDeviceUID != preferredDeviceUID
        self.preferredDeviceUID = preferredDeviceUID
        setEnabled(enabled)
        if enabled, changed {
            retryAfter = .distantPast
            refresh()
        }
    }

    func setEnabled(_ enabled: Bool) {
        guard enabled else {
            timer?.invalidate()
            timer = nil
            resetEngine()
            status = .disabled
            return
        }
        guard timer == nil else { return }
        refresh()
        timer = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in
            Task { @MainActor in
                guard let self, self.timer != nil else { return }
                self.refresh()
            }
        }
    }

    private func refresh() {
        guard let virtual = VirtualMeetingSpeaker.device(for: direction.virtualUID) else {
            resetEngine()
            status = .missingDevice
            return
        }
        guard let hardware = VirtualMeetingSpeaker.hardwareDevice(direction, preferredUID: preferredDeviceUID) else {
            resetEngine()
            status = .invalidOutput
            return
        }
        guard AVCaptureDevice.authorizationStatus(for: .audio) == .authorized else {
            resetEngine()
            status = .waitingForPermission
            return
        }
        let input = direction == .speaker ? virtual : hardware
        let output = direction == .speaker ? hardware : virtual
        if self.input == input, self.output == output, engine?.isRunning == true,
           direction == .speaker || microphoneEngine?.isRunning == true { return }
        guard Date() >= retryAfter else { return }
        resetEngine()
        let tap = direction == .speaker ? VirtualSpeakerInputTap() : nil
        let microphone = direction == .microphone ? AVAudioEngine() : nil
        var microphoneInstalled = false
        do {
            let inputFormat: AVAudioFormat
            if let tap {
                inputFormat = try tap.attach(processID: 0)
                guard inputFormat.isInterleaved else { throw SystemAudioRecorder.RecorderError.badTapFormat }
            } else if let microphone {
                try VirtualMeetingSpeaker.setDevice(input, on: microphone.inputNode.audioUnit)
                inputFormat = microphone.inputNode.outputFormat(forBus: 0)
            } else {
                throw SystemAudioRecorder.RecorderError.virtualSpeakerUnavailable
            }
            guard inputFormat.sampleRate > 0, inputFormat.channelCount > 0,
                  inputFormat.commonFormat == .pcmFormatFloat32,
                  let format = AVAudioFormat(standardFormatWithSampleRate: inputFormat.sampleRate, channels: 2) else {
                throw SystemAudioRecorder.RecorderError.badTapFormat
            }
            let buffer = VirtualSpeakerPlaybackBuffer()
            let source = AVAudioSourceNode(format: format) { silence, _, frames, list in
                let channels = UnsafeMutableAudioBufferListPointer(list)
                guard channels.count == 2,
                      let left = channels[0].mData?.assumingMemoryBound(to: Float.self),
                      let right = channels[1].mData?.assumingMemoryBound(to: Float.self) else {
                    return kAudio_ParamError
                }
                silence.pointee = ObjCBool(!buffer.render(left: left, right: right, frames: Int(frames)))
                return noErr
            }
            let engine = AVAudioEngine()
            try VirtualMeetingSpeaker.setDevice(output, on: engine.outputNode.audioUnit)
            engine.attach(source)
            engine.connect(source, to: engine.mainMixerNode, format: format)
            if let tap {
                try tap.start { list, _ in
                    let input = list.pointee.mBuffers
                    guard input.mNumberChannels == 2, let samples = input.mData?.assumingMemoryBound(to: Float.self) else {
                        return
                    }
                    buffer.write(samples, frames: Int(input.mDataByteSize) / (2 * MemoryLayout<Float>.size))
                }
            }
            if let microphone {
                microphone.inputNode.installTap(onBus: 0, bufferSize: 512, format: nil) { samples, _ in
                    guard let channels = samples.floatChannelData, samples.format.channelCount > 0 else { return }
                    let right = min(1, Int(samples.format.channelCount) - 1)
                    if samples.format.isInterleaved {
                        buffer.write(left: channels[0], right: channels[0].advanced(by: right),
                                     stride: Int(samples.format.channelCount), frames: Int(samples.frameLength))
                    } else {
                        buffer.write(left: channels[0], right: channels[right], stride: 1, frames: Int(samples.frameLength))
                    }
                }
                microphoneInstalled = true
                try microphone.start()
            }
            try engine.start()
            self.engine = engine
            microphoneEngine = microphone
            inputTap = tap
            self.input = input
            self.output = output
            status = .forwarding
        } catch {
            tap?.destroy()
            microphone?.stop()
            if microphoneInstalled { microphone?.inputNode.removeTap(onBus: 0) }
            retryAfter = Date().addingTimeInterval(3)
            status = .failure
            lokalbotLog("Virtual meeting audio route could not start: \(error.localizedDescription)")
        }
    }

    private func resetEngine() {
        engine?.stop()
        engine = nil
        if let microphoneEngine {
            microphoneEngine.stop()
            microphoneEngine.inputNode.removeTap(onBus: 0)
            self.microphoneEngine = nil
        }
        inputTap?.destroy()
        inputTap = nil
        input = nil
        output = nil
    }

}
