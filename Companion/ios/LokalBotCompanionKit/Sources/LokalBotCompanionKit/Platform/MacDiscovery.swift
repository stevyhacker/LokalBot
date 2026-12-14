import Foundation
import Network

public final class MacDiscovery: @unchecked Sendable {
    public static let serviceType = "_lokalbot._tcp"

    public struct Instance: Sendable, Hashable {
        public var name: String
        public var fingerprint: String?
        public var address: String
    }

    public enum Outcome: Sendable, Equatable {
        case found([Instance])
        case localNetworkDenied
    }

    private let queue = DispatchQueue(label: "me.dotenv.LokalBot.companion.discovery")

    public init() {}

    public func addresses(preferringFingerprint fingerprint: String?, browseSeconds: Double = 1.5) async -> [String] {
        guard case .found(let instances) = await discover(browseSeconds: browseSeconds) else { return [] }
        return Self.orderedAddresses(from: instances, preferringFingerprint: fingerprint)
    }

    public static func orderedAddresses(from instances: [Instance], preferringFingerprint fingerprint: String?) -> [String] {
        guard let fingerprint else { return instances.map(\.address) }
        let matching = instances.filter { $0.fingerprint == fingerprint }.map(\.address)
        let unlabeled = instances.filter { $0.fingerprint == nil }.map(\.address)
        return matching + unlabeled
    }

    public func discover(browseSeconds: Double = 1.5) async -> Outcome {
        guard !Task.isCancelled else { return .found([]) }
        let browse = await browse(seconds: browseSeconds)
        guard !Task.isCancelled else { return .found([]) }
        if browse.denied { return .localNetworkDenied }
        var instances: [Instance] = []
        for result in browse.results {
            guard !Task.isCancelled else { break }
            guard case .service(let name, _, _, _) = result.endpoint,
                  let address = await resolve(result.endpoint) else { continue }
            var fingerprint: String?
            if case .bonjour(let txt) = result.metadata { fingerprint = txt["k"]?.lowercased() }
            instances.append(Instance(name: name, fingerprint: fingerprint, address: address))
        }
        return .found(instances)
    }

    private func browse(seconds: Double) async -> (results: [NWBrowser.Result], denied: Bool) {
        guard !Task.isCancelled else { return ([], false) }
        let run = BrowseRun(queue: queue)
        return await withTaskCancellationHandler {
            await withCheckedContinuation { continuation in
                run.start(seconds: seconds, continuation: continuation)
            }
        } onCancel: {
            run.cancel()
        }
    }

    private func resolve(_ endpoint: NWEndpoint) async -> String? {
        guard !Task.isCancelled else { return nil }
        let run = ResolveRun(endpoint: endpoint, queue: queue)
        return await withTaskCancellationHandler {
            await withCheckedContinuation { continuation in
                run.start(timeout: 2, continuation: continuation)
            }
        } onCancel: {
            run.cancel()
        }
    }

    static func format(_ host: NWEndpoint.Host, _ port: NWEndpoint.Port) -> String? {
        switch host {
        case .ipv4(let address):
            return address.rawValue.map(String.init).joined(separator: ".") + ":\(port.rawValue)"
        case .ipv6(let address):
            let words = stride(from: 0, to: 16, by: 2).map { i in
                String(UInt16(address.rawValue[i]) << 8 | UInt16(address.rawValue[i + 1]), radix: 16)
            }
            return "[\(words.joined(separator: ":"))]:\(port.rawValue)"
        case .name(let name, _):
            return "\(name):\(port.rawValue)"
        @unknown default:
            return nil
        }
    }
}

private final class BrowseRun: @unchecked Sendable {
    private let queue: DispatchQueue
    private let browser = NWBrowser(for: .bonjourWithTXTRecord(type: MacDiscovery.serviceType, domain: nil), using: .tcp)
    private var continuation: CheckedContinuation<(results: [NWBrowser.Result], denied: Bool), Never>?
    private var results: [NWBrowser.Result] = []
    private var cancelled = false

    init(queue: DispatchQueue) {
        self.queue = queue
    }

    func start(seconds: Double, continuation: CheckedContinuation<(results: [NWBrowser.Result], denied: Bool), Never>) {
        queue.async { [self] in
            if cancelled {
                continuation.resume(returning: ([], false))
                return
            }
            self.continuation = continuation
            browser.browseResultsChangedHandler = { [self] results, _ in self.results = Array(results) }
            browser.stateUpdateHandler = { [self] state in
                switch state {
                case .waiting(.dns(-65570)), .failed(.dns(-65570)): finish(denied: true)
                case .failed: finish(denied: false)
                default: break
                }
            }
            browser.start(queue: queue)
            queue.asyncAfter(deadline: .now() + seconds) { [self] in finish(denied: false) }
        }
    }

    func cancel() {
        queue.async { [self] in
            cancelled = true
            finish(denied: false)
        }
    }

    private func finish(denied: Bool) {
        guard let continuation else { return }
        self.continuation = nil
        browser.browseResultsChangedHandler = nil
        browser.stateUpdateHandler = nil
        browser.cancel()
        continuation.resume(returning: (results, denied))
    }
}

private final class ResolveRun: @unchecked Sendable {
    private let queue: DispatchQueue
    private let connection: NWConnection
    private var continuation: CheckedContinuation<String?, Never>?
    private var cancelled = false

    init(endpoint: NWEndpoint, queue: DispatchQueue) {
        let parameters = NWParameters.tcp
        self.connection = NWConnection(to: endpoint, using: parameters)
        self.queue = queue
    }

    func start(timeout: Double, continuation: CheckedContinuation<String?, Never>) {
        queue.async { [self] in
            if cancelled {
                continuation.resume(returning: nil)
                return
            }
            self.continuation = continuation
            connection.stateUpdateHandler = { [self] state in
                switch state {
                case .ready:
                    if case .hostPort(let host, let port)? = connection.currentPath?.remoteEndpoint {
                        finish(MacDiscovery.format(host, port))
                    } else {
                        finish(nil)
                    }
                case .waiting, .failed, .cancelled: finish(nil)
                default: break
                }
            }
            connection.start(queue: queue)
            queue.asyncAfter(deadline: .now() + timeout) { [self] in finish(nil) }
        }
    }

    func cancel() {
        queue.async { [self] in
            cancelled = true
            finish(nil)
        }
    }

    private func finish(_ address: String?) {
        guard let continuation else { return }
        self.continuation = nil
        connection.stateUpdateHandler = nil
        connection.cancel()
        continuation.resume(returning: address)
    }
}
