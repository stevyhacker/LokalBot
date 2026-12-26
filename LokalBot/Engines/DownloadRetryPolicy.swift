import Foundation

struct DownloadRetryPolicy: Sendable {
    var idleTimeout: TimeInterval = 20
    var wholeFileIdleTimeout: TimeInterval = 60
    var triesWithoutProgress = 8
    var probeTries = 3
    var wholeFileTries = 3
    var versionChanges = 3
    var firstDelay: TimeInterval = 0.5
    var longestDelay: TimeInterval = 16
    var longestServerDelay: TimeInterval = 60
    var offlineRecheck: TimeInterval = 3

    struct Postponed: Error {
        let error: Error
        let retryAfter: TimeInterval?
    }

    private static let transientCodes: Set<URLError.Code> = [
        .networkConnectionLost, .timedOut, .cannotConnectToHost, .notConnectedToInternet,
        .dnsLookupFailed, .cannotFindHost, .secureConnectionFailed,
    ]

    static func isTransient(_ error: Error) -> Bool {
        if error is Postponed { return true }
        guard let code = (error as? URLError)?.code else { return false }
        return transientCodes.contains(code)
    }

    static func isOffline(_ error: Error) -> Bool {
        (error as? URLError)?.code == .notConnectedToInternet
    }

    static func isTransientStatus(_ status: Int) -> Bool {
        [408, 429, 502, 503, 504].contains(status)
    }

    static func underlying(_ error: Error) -> Error {
        (error as? Postponed)?.error ?? error
    }

    static func retryAfter(_ response: HTTPURLResponse, now: Date = Date()) -> TimeInterval? {
        guard let header = response.value(forHTTPHeaderField: "Retry-After")?
            .trimmingCharacters(in: .whitespaces) else { return nil }
        if let seconds = TimeInterval(header) {
            return seconds.isFinite ? max(0, seconds) : nil
        }
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.timeZone = TimeZone(identifier: "GMT")
        formatter.dateFormat = "EEE, dd MMM yyyy HH:mm:ss zzz"
        return formatter.date(from: header).map { max(0, $0.timeIntervalSince(now)) }
    }

    func delay(fruitlessTries: Int, after error: Error,
               jitter: Double = .random(in: 0.8...1.2)) -> TimeInterval {
        let exponential = min(longestDelay, firstDelay * pow(2, Double(max(0, fruitlessTries - 1)))) * jitter
        guard let asked = (error as? Postponed)?.retryAfter else { return exponential }
        return max(exponential, min(longestServerDelay, asked))
    }
}
