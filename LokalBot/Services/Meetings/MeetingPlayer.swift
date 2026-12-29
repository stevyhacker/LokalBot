import Foundation
import AVFoundation

@MainActor
final class MeetingPlaybackClock: ObservableObject {
    @Published private(set) var currentTime: TimeInterval = 0

    func update(to time: TimeInterval) {
        guard currentTime != time else { return }
        currentTime = time
    }
}

@MainActor
final class MeetingPlayer: NSObject, ObservableObject {

    @Published private(set) var isPlaying = false
    let clock = MeetingPlaybackClock()
    private(set) var currentTime: TimeInterval {
        get { clock.currentTime }
        set { clock.update(to: newValue) }
    }
    @Published private(set) var duration: TimeInterval = 0
    @Published private(set) var windowStart: TimeInterval = 0
    @Published private(set) var windowEnd: TimeInterval = 0
    @Published private(set) var isLoaded = false
    @Published var speed: Float = 1.0 { didSet { applySpeed() } }

    private(set) var rawDuration: TimeInterval = 0
    private var players: [AVAudioPlayer] = []
    private var ticker: Timer?
    @Published private var excerpt: Excerpt?
    private var loadGeneration = 0

    var playingExcerptID: String? { excerpt?.id }

    var waveformSources: [WaveformAnalysis.Source] {
        players.compactMap { player in
            player.url.map { WaveformAnalysis.Source(url: $0, gain: player.volume) }
        }
    }

    private var timelinePlayer: AVAudioPlayer? {
        players.max { $0.duration < $1.duration }
    }

    func load(folder: URL, hasSystemTrack: Bool, contentRange: Meeting.ContentRange? = nil) {
        stop()
        players = MeetingAudioAsset.playbackSources(folder: folder, hasSystemTrack: hasSystemTrack)
            .compactMap { source -> AVAudioPlayer? in
                guard let player = try? AVAudioPlayer(contentsOf: source.url) else { return nil }
                player.delegate = self
                player.enableRate = true
                player.volume = source.gain
                player.prepareToPlay()
                return player
            }
        applySpeed()
        rawDuration = players.map(\.duration).max() ?? 0
        duration = rawDuration
        setPlaybackRange(contentRange)
        currentTime = windowStart
        setPlayheads(to: windowStart)
        isLoaded = !players.isEmpty
    }

    private struct PreparedPlayers: @unchecked Sendable { let values: [AVAudioPlayer] }

    func loadInBackground(folder: URL, hasSystemTrack: Bool, contentRange: Meeting.ContentRange? = nil) async {
        stop()
        let generation = loadGeneration
        let prepared = await Task.detached(priority: .userInitiated) {
            PreparedPlayers(values: MeetingAudioAsset.playbackSources(folder: folder, hasSystemTrack: hasSystemTrack)
                .compactMap { source in
                    guard let player = try? AVAudioPlayer(contentsOf: source.url) else { return nil }
                    player.enableRate = true
                    player.volume = source.gain
                    player.prepareToPlay()
                    return player
                })
        }.value
        guard !Task.isCancelled, generation == loadGeneration else { return }
        players = prepared.values
        for player in players { player.delegate = self }
        applySpeed()
        rawDuration = players.map(\.duration).max() ?? 0
        duration = rawDuration
        setPlaybackRange(contentRange)
        currentTime = windowStart
        setPlayheads(to: windowStart)
        isLoaded = !players.isEmpty
    }

    func setPlaybackRange(_ range: Meeting.ContentRange?) {
        if excerpt != nil { pause() }
        if let range, range.isValid, rawDuration > 0, range.start < rawDuration {
            windowStart = max(0, range.start)
            windowEnd = min(rawDuration, max(windowStart + 0.05, range.end))
        } else {
            windowStart = 0
            windowEnd = rawDuration
        }
        if currentTime < windowStart || currentTime > windowEnd {
            if isPlaying && currentTime >= windowEnd {
                pause()
            }
            let clamped = min(max(windowStart, currentTime), windowEnd)
            setPlayheads(to: clamped)
            currentTime = clamped
        }
    }

    private var activeRange: (start: TimeInterval, end: TimeInterval) {
        let upper = windowEnd > windowStart ? windowEnd : duration
        let lower = upper > windowStart ? windowStart : 0
        return (lower, upper)
    }

    func playPause() {
        if isPlaying { pause() } else { play() }
    }

    func play(at time: TimeInterval? = nil) {
        if excerpt != nil { pause() }
        guard !players.isEmpty else { return }
        let bounds = activeRange
        let outOfBounds = currentTime >= bounds.end || currentTime < bounds.start
        if let time {
            let clamped = min(max(bounds.start, time), bounds.end)
            setPlayheads(to: clamped)
            currentTime = clamped
        } else if bounds.end > bounds.start, outOfBounds {
            setPlayheads(to: bounds.start)
            currentTime = bounds.start
        }
        let anchor = (players.first?.deviceCurrentTime ?? 0) + 0.05
        for player in players {
            player.enableRate = true
            player.rate = speed
            player.play(atTime: anchor)
        }
        isPlaying = true
        startTicker()
    }

    struct ExcerptTrack {
        let file: AVAudioFile
        let first: AVAudioFramePosition
        let count: AVAudioFrameCount
        let gain: Float

        var duration: TimeInterval { Double(count) / file.processingFormat.sampleRate }
    }

    func excerptRange(from start: TimeInterval, to end: TimeInterval) -> Range<TimeInterval>? {
        guard isLoaded, start.isFinite, end.isFinite, start >= 0 else { return nil }
        let lower = max(start, activeRange.start)
        let upper = min(end, activeRange.end)
        return upper > lower ? lower..<upper : nil
    }

    func excerptTracks(in range: Range<TimeInterval>) -> [ExcerptTrack] {
        return players.compactMap { player in
            guard let url = player.url, let file = try? AVAudioFile(forReading: url) else { return nil }
            let rate = file.processingFormat.sampleRate
            guard let first = AVAudioFramePosition(exactly: (range.lowerBound * rate).rounded(.up)),
                  let limit = AVAudioFramePosition(exactly: (range.upperBound * rate).rounded(.down)),
                  let count = AVAudioFrameCount(exactly: min(file.length, limit) - first), count > 0 else { return nil }
            return ExcerptTrack(file: file, first: first, count: count, gain: player.volume)
        }
    }

    func playExcerpt(from start: TimeInterval, to end: TimeInterval, id: String? = nil) {
        guard let range = excerptRange(from: start, to: end) else { return }
        let tracks = excerptTracks(in: range)
        guard !tracks.isEmpty else { return }
        pause()
        let clip = Excerpt(id: id, start: range.lowerBound, end: range.upperBound)
        clip.pitch.rate = speed
        for track in tracks.sorted(by: { $0.duration > $1.duration }) {
            clip.schedule(track) { [weak self, weak clip] in
                guard let self, let clip, self.excerpt === clip else { return }
                self.pause()
            }
        }
        do {
            try clip.play()
        } catch {
            return
        }
        excerpt = clip
        currentTime = clip.start
        isPlaying = true
        startTicker()
    }

    private func applySpeed() {
        excerpt?.pitch.rate = speed
        for player in players where player.enableRate { player.rate = speed }
    }

    func pause() {
        for player in players { player.pause() }
        if let clip = excerpt {
            excerpt = nil
            currentTime = clip.time
            clip.engine.stop()
            setPlayheads(to: currentTime)
        }
        isPlaying = false
        stopTicker()
    }

    func seek(to time: TimeInterval) {
        let wasPlaying = isPlaying
        pause()
        let bounds = activeRange
        let clamped = max(bounds.start, min(time, bounds.end))
        setPlayheads(to: clamped)
        currentTime = clamped
        if wasPlaying { play() }
    }

    func stop() {
        excerpt?.engine.stop()
        excerpt = nil
        loadGeneration &+= 1
        for player in players { player.stop() }
        players = []
        isPlaying = false
        isLoaded = false
        currentTime = 0
        duration = 0
        rawDuration = 0
        windowStart = 0
        windowEnd = 0
        stopTicker()
    }

    private func setPlayheads(to time: TimeInterval) {
        for player in players { player.currentTime = min(max(0, time), player.duration) }
    }

    private func startTicker() {
        stopTicker()
        ticker = Timer.scheduledTimer(withTimeInterval: 0.25, repeats: true) { [weak self] _ in
            Task { @MainActor [weak self] in
                guard let self, self.isPlaying else { return }
                if let clip = self.excerpt {
                    self.currentTime = clip.time
                    return
                }
                guard let timelinePlayer = self.timelinePlayer else { return }
                let bounds = self.activeRange
                self.currentTime = min(max(bounds.start, timelinePlayer.currentTime), bounds.end)
                if bounds.end > bounds.start, timelinePlayer.currentTime >= bounds.end {
                    self.pause()
                    self.setPlayheads(to: bounds.end)
                    self.currentTime = bounds.end
                }
            }
        }
    }

    private func stopTicker() {
        ticker?.invalidate()
        ticker = nil
    }
}

extension MeetingPlayer: AVAudioPlayerDelegate {
    nonisolated func audioPlayerDidFinishPlaying(_ player: AVAudioPlayer, successfully flag: Bool) {
        Task { @MainActor in
            if excerpt == nil, isPlaying, players.allSatisfy({ !$0.isPlaying }) {
                isPlaying = false
                currentTime = activeRange.end
                stopTicker()
            }
        }
    }
}

@MainActor
private final class Excerpt {
    let id: String?
    let start: TimeInterval
    let end: TimeInterval
    let engine = AVAudioEngine()
    let pitch = AVAudioUnitTimePitch()
    private let mixer = AVAudioMixerNode()
    private var nodes: [AVAudioPlayerNode] = []
    private var remaining = 0

    init(id: String?, start: TimeInterval, end: TimeInterval) {
        self.id = id
        self.start = start
        self.end = end
        engine.attach(mixer)
        engine.attach(pitch)
        let format = AVAudioFormat(standardFormatWithSampleRate: 48_000, channels: 2)
        engine.connect(mixer, to: pitch, format: format)
        engine.connect(pitch, to: engine.mainMixerNode, format: format)
    }

    var time: TimeInterval {
        if remaining == 0 { return end }
        guard let node = nodes.first, let render = node.lastRenderTime,
              let time = node.playerTime(forNodeTime: render), time.sampleRate > 0 else { return start }
        return min(end, start + max(0, Double(time.sampleTime) / time.sampleRate))
    }

    func schedule(_ track: MeetingPlayer.ExcerptTrack, finished: @escaping @MainActor @Sendable () -> Void) {
        let node = AVAudioPlayerNode()
        nodes.append(node)
        engine.attach(node)
        engine.connect(node, to: mixer, format: track.file.processingFormat)
        node.volume = track.gain
        remaining += 1
        node.scheduleSegment(track.file, startingFrame: track.first, frameCount: track.count,
                             at: nil, completionCallbackType: .dataPlayedBack) { [weak self] _ in
            Task { @MainActor [weak self] in
                guard let self else { return }
                self.remaining -= 1
                if self.remaining == 0 { finished() }
            }
        }
    }

    func play() throws {
        try engine.start()
        let anchor = AVAudioTime(hostTime: mach_absolute_time() + AVAudioTime.hostTime(forSeconds: 0.05))
        for node in nodes { node.play(at: anchor) }
    }
}
