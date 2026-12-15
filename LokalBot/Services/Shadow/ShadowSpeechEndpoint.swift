import Foundation

struct ShadowSpeechEndpoint {
    enum Event {
        case began
        case candidate([Float])
        case resumed
        case utterance
        case rejected
    }

    private static let size = 320
    private static let decode = 8
    private static let release = 18
    private var pending: [Float] = []
    private var leading: [Float] = []
    private var audio: [Float] = []
    private var floor: Float = 0
    private var active = 0
    private var silence = 0
    private var overflow = false

    mutating func feed(_ samples: [Float]) -> [Event] {
        pending.append(contentsOf: samples.map { $0.isFinite ? min(1, max(-1, $0)) : 0 })
        var events: [Event] = []
        var position = 0
        while position + Self.size <= pending.count {
            let frame = pending[position ..< position + Self.size]
            if let event = advance(frame) { events.append(event) }
            position += Self.size
        }
        pending.removeFirst(position)
        return events
    }

    private mutating func advance(_ frame: ArraySlice<Float>) -> Event? {
        let rms = (frame.reduce(Float.zero) { $0 + $1 * $1 } / Float(Self.size)).squareRoot()
        let talking = rms >= min(0.045, max(0.006, floor * 3 + 0.003))
        if audio.isEmpty && !overflow {
            leading.append(contentsOf: frame)
            if leading.count > 10 * Self.size { leading.removeFirst(Self.size) }
            guard talking else {
                floor += (rms - floor) * 0.035
                active = 0
                return nil
            }
            active += 1
            guard active == 3 else { return nil }
            audio = leading
            leading = []
            return .began
        }
        let resumed = talking && silence >= Self.decode
        if talking {
            active += 1
            silence = 0
        } else {
            silence += 1
        }
        if !overflow {
            if audio.count + Self.size > 16_000 * 15 {
                overflow = true
                audio = []
            } else {
                audio.append(contentsOf: frame)
            }
        }
        if resumed { return .resumed }
        if silence == Self.decode, active >= 6, !overflow {
            return .candidate(Array(audio.dropLast((Self.decode - 5) * Self.size)))
        }
        guard silence >= Self.release else { return nil }
        defer {
            active = 0
            silence = 0
            overflow = false
            audio = []
        }
        guard !overflow, active >= 6 else { return .rejected }
        return .utterance
    }
}
