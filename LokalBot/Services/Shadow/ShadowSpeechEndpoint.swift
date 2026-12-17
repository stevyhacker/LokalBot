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
    private static let noiseEscapeFrames = 38
    private static let noiseEscapeRatio: Float = 0.3162
    private static let noiseSteadyRatio: Float = 2.0
    private var pending: [Float] = []
    private var leading: [Float] = []
    private var audio: [Float] = []
    private var floor: Float = 0
    private var peak: Float = 0
    private var steady = 0
    private var steadyLo: Float = 0
    private var steadyHi: Float = 0
    private var active = 0
    private var silence = 0
    private var candidateSent = false
    private var overflow = false

    mutating func feed(_ samples: [Float]) -> [Event] {
        pending.append(contentsOf: samples.map { $0.isFinite ? min(1, max(-1, $0)) : 0 })
        var events: [Event] = []
        var position = 0
        while position + Self.size <= pending.count {
            let frame = pending[position ..< position + Self.size]
            advance(frame, into: &events)
            position += Self.size
        }
        pending.removeFirst(position)
        return events
    }

    private mutating func resetUtterance() {
        active = 0
        silence = 0
        peak = 0
        steady = 0
        steadyLo = 0
        steadyHi = 0
        candidateSent = false
        overflow = false
        audio = []
    }

    private mutating func trackSteady(_ rms: Float) {
        guard peak > 0, rms <= peak * Self.noiseEscapeRatio else {
            steady = 0
            return
        }
        if steady > 0 {
            let lo = min(steadyLo, rms)
            let hi = max(steadyHi, rms)
            if hi <= max(lo * Self.noiseSteadyRatio, lo + 0.002) {
                steadyLo = lo
                steadyHi = hi
                steady += 1
                return
            }
        }
        steadyLo = rms
        steadyHi = rms
        steady = 1
    }

    private mutating func advance(_ frame: ArraySlice<Float>, into events: inout [Event]) {
        let rms = (frame.reduce(Float.zero) { $0 + $1 * $1 } / Float(Self.size)).squareRoot()
        let onset = max(0.006, floor * 3 + 0.003)
        let resume = max(0.004, floor * 2 + 0.002)
        let talking = rms >= onset
        if audio.isEmpty && !overflow {
            leading.append(contentsOf: frame)
            if leading.count > 10 * Self.size { leading.removeFirst(Self.size) }
            guard talking else {
                floor += (rms - floor) * 0.035
                active = 0
                peak = 0
                return
            }
            active += 1
            peak = max(peak, rms)
            guard active == 3 else { return }
            audio = leading
            leading = []
            steady = 0
            candidateSent = false
            events.append(.began)
            return
        }
        let resumed = silence >= Self.decode && rms >= resume
        let voiced = talking || resumed
        if voiced {
            active += 1
            silence = 0
            peak = max(peak, rms)
            trackSteady(rms)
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
        if resumed {
            candidateSent = false
            events.append(.resumed)
            return
        }
        if voiced, steady >= Self.noiseEscapeFrames {
            floor = max(floor, steadyHi)
            let dropFrames = max(0, steady - 5)
            let keepSamples = max(0, audio.count - dropFrames * Self.size)
            let usable = !overflow && active >= 6 && keepSamples > 0
            let snapshot = usable ? Array(audio.prefix(keepSamples)) : []
            let alreadySent = candidateSent
            resetUtterance()
            guard usable else {
                events.append(.rejected)
                return
            }
            if !alreadySent { events.append(.candidate(snapshot)) }
            events.append(.utterance)
            return
        }
        if silence == Self.decode, active >= 6, !overflow {
            candidateSent = true
            events.append(.candidate(Array(audio.dropLast((Self.decode - 5) * Self.size))))
            return
        }
        guard silence >= Self.release else { return }
        let usable = !overflow && active >= 6
        resetUtterance()
        events.append(usable ? .utterance : .rejected)
    }
}
