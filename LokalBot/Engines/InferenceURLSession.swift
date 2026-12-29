import Foundation

enum InferenceURLSession {
    private static let onDevice = make(requestTimeout: 45, resourceTimeout: 90, allowSameOriginRedirects: false, direct: true)
    static let loopbackHealth = make(requestTimeout: 5, resourceTimeout: 10, allowSameOriginRedirects: false, direct: true)
    static let loopbackCompletion = make(requestTimeout: 12, resourceTimeout: 15, allowSameOriginRedirects: false, direct: true)
    static let loopbackTranscription = make(requestTimeout: 180, resourceTimeout: 600, allowSameOriginRedirects: false, direct: true)
    static let loopbackInference = make(requestTimeout: 600, resourceTimeout: 900, allowSameOriginRedirects: false, direct: true)

    static func select(for url: URL?, direct: URLSession, proxied: URLSession) -> URLSession {
        guard let url, InferenceEndpointPolicy.isLoopback(url) else { return proxied }
        return direct
    }

    static func local(for request: URLRequest, base: URL) throws -> URLSession {
        guard let target = request.url,
              base.scheme == "http", base.host == "127.0.0.1", let port = base.port, (1...65535).contains(port),
              target.scheme == base.scheme, target.host == base.host, target.port == port,
              target.user == nil, target.password == nil else {
            throw TextEngineError.unavailable("Local inference requires the built-in server.")
        }
        return onDevice
    }

    static func make(
        requestTimeout: TimeInterval,
        resourceTimeout: TimeInterval,
        allowSameOriginRedirects: Bool = true,
        direct: Bool = false
    ) -> URLSession {
        let configuration = URLSessionConfiguration.ephemeral
        if direct {
            configuration.connectionProxyDictionary = [:]
            configuration.httpShouldSetCookies = false
            configuration.urlCache = nil
        }
        configuration.timeoutIntervalForRequest = requestTimeout
        configuration.timeoutIntervalForResource = resourceTimeout
        return URLSession(
            configuration: configuration,
            delegate: RedirectBoundary(allowSameOriginRedirects: allowSameOriginRedirects),
            delegateQueue: nil)
    }

    static func allowsRedirect(from original: URL?, to destination: URL?) -> Bool {
        guard let original, let destination,
              destination.user == nil, destination.password == nil,
              let origin = InferenceEndpointPolicy.origin(for: original),
              let destinationOrigin = InferenceEndpointPolicy.origin(for: destination) else { return false }
        return origin == destinationOrigin
    }

    private final class RedirectBoundary: NSObject, URLSessionTaskDelegate {
        let allowSameOriginRedirects: Bool

        init(allowSameOriginRedirects: Bool) {
            self.allowSameOriginRedirects = allowSameOriginRedirects
        }

        func urlSession(
            _ session: URLSession,
            task: URLSessionTask,
            willPerformHTTPRedirection response: HTTPURLResponse,
            newRequest request: URLRequest,
            completionHandler: @escaping (URLRequest?) -> Void
        ) {
            guard allowSameOriginRedirects else {
                completionHandler(nil)
                return
            }
            completionHandler(InferenceURLSession.allowsRedirect(
                from: task.originalRequest?.url, to: request.url) ? request : nil)
        }
    }
}
