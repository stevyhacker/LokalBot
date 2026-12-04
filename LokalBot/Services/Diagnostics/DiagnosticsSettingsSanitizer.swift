import Foundation

enum DiagnosticsSettingsSanitizer {
    private static let secretKeyFragments = ["apikey", "token", "secret", "password", "credential", "authorization"]

    static func sanitize(_ data: Data) throws -> Data {
        let object = try JSONSerialization.jsonObject(with: data)
        return try JSONSerialization.data(
            withJSONObject: sanitize(object, key: nil),
            options: [.prettyPrinted, .sortedKeys])
    }

    static func isSecret(key: String) -> Bool {
        let normalized = key.lowercased().filter { $0.isLetter || $0.isNumber }
        return secretKeyFragments.contains { normalized.contains($0) }
    }

    private static func sanitize(_ value: Any, key: String?) -> Any {
        if let key, isSecret(key: key) { return "<removed>" }
        switch value {
        case let dictionary as [String: Any]:
            return dictionary.reduce(into: [String: Any]()) { result, entry in
                result[entry.key] = sanitize(entry.value, key: entry.key)
            }
        case let array as [Any]:
            return array.map { sanitize($0, key: nil) }
        case let string as String:
            return ScreenContextPrivacy.redact(redactEmbeddedURLs(in: string)).text
        default:
            return value
        }
    }

    private static let embeddedURLPattern = try? NSRegularExpression(
        pattern: #"[A-Za-z][A-Za-z0-9+.-]*://[^\s\"'<>]+"#)

    static func redactEmbeddedURLs(in string: String) -> String {
        guard string.contains("://") else { return string }
        let whole = redactURL(string)
        if whole != string { return whole }
        guard let regex = embeddedURLPattern else { return string }
        let range = NSRange(string.startIndex..<string.endIndex, in: string)
        let matches = regex.matches(in: string, range: range)
        guard !matches.isEmpty else { return string }
        let result = NSMutableString(string: string)
        for match in matches.reversed() {
            guard let swiftRange = Range(match.range, in: string) else { continue }
            let raw = String(string[swiftRange])
            result.replaceCharacters(in: match.range, with: redactURL(raw))
        }
        return result as String
    }

    static func redactURL(_ string: String) -> String {
        guard string.contains("://"), var components = URLComponents(string: string),
              components.scheme != nil, components.host != nil else { return string }
        components.user = nil
        components.password = nil
        components.query = nil
        components.fragment = nil
        return components.string ?? string
    }
}
