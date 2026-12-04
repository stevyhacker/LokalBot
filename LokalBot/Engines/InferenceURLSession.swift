import Foundation

enum InferenceURLSession {
    static func make(
        requestTimeout: TimeInterval,
        resourceTimeout: TimeInterval,
        allowSameOriginRedirects: Bool = true
    ) -> URLSession {
        let configuration = URLSessionConfiguration.ephemeral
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
