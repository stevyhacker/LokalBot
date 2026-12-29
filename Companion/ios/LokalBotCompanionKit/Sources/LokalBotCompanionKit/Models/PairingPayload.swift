import CryptoKit
import Darwin
import Foundation

public struct PairingPayload: Sendable, Hashable {
    public var version: Int
    public var macName: String
    public var macKey: String
    public var addresses: [String]
    public var port: UInt16
    public var expiresAt: Date

    public init(version: Int = 1, macName: String, macKey: String, addresses: [String], port: UInt16, expiresAt: Date) {
        self.version = version
        self.macName = macName
        self.macKey = macKey
        self.addresses = addresses
        self.port = port
        self.expiresAt = expiresAt
    }

    public enum ParseError: Error, Equatable, LocalizedError {
        case notAPairingLink
        case unreadable
        case unsupportedVersion(Int)
        case disallowedAddress

        public var errorDescription: String? {
            switch self {
            case .notAPairingLink: String(localized: "This isn't a LokalBot pairing link. On your computer, open Settings → Phones & tablets → Add a device.")
            case .unreadable: String(localized: "The pairing link is incomplete. Scan the code on your computer again.")
            case .unsupportedVersion: String(localized: "This pairing link needs a newer version of LokalBot on this device.")
            case .disallowedAddress: String(localized: "This pairing code contains an address outside your local network or Tailscale.")
            }
        }
    }

    private struct Body: Decodable {
        let v: Int
        let macName: String
        let macKey: String
        let addrs: [String]
        let port: UInt16
        let pid: String
        let psk: String
        let exp: Double
    }

    private static let linkPrefix = "lokalbot://pair?"

    static let expiryGrace: TimeInterval = 120

    public static func link(in text: String) -> String? {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let start = trimmed.range(of: linkPrefix, options: .caseInsensitive) else { return nil }
        return linkPrefix + trimmed[start.upperBound...].prefix { !$0.isWhitespace }
    }

    public static func parse(_ text: String) throws -> PairingPayload {
        guard let link = Self.link(in: text) else {
            throw ParseError.notAPairingLink
        }
        guard let components = URLComponents(string: link),
              let encoded = components.queryItems?.first(where: { $0.name == "d" })?.value,
              let data = Base64URL.decode(encoded),
              let body = try? JSONDecoder().decode(Body.self, from: data) else {
            throw ParseError.unreadable
        }
        guard body.v == 1 else { throw ParseError.unsupportedVersion(body.v) }
        guard Base64URL.decode(body.macKey)?.count == 32,
              Base64URL.decode(body.psk)?.count == 32,
              Base64URL.decode(body.pid)?.count == 16 else {
            throw ParseError.unreadable
        }
        guard body.addrs.allSatisfy(Self.isAllowedAddress) else {
            throw ParseError.disallowedAddress
        }
        return PairingPayload(
            version: body.v, macName: body.macName, macKey: body.macKey, addresses: body.addrs,
            port: body.port, expiresAt: Date(timeIntervalSince1970: body.exp))
    }

    public static func isAllowedAddress(_ address: String) -> Bool {
        guard let host = extractHost(address) else { return false }
        let bare = host.hasSuffix(".") ? String(host.dropLast()) : host
        guard !bare.isEmpty, !bare.hasSuffix(".") else { return false }
        if let v4 = parseIPv4(bare) {
            return isAllowedIPv4(v4)
        }
        if let v6 = parseIPv6(bare) {
            return isAllowedIPv6(v6)
        }
        return isAllowedLocalHostname(bare)
    }

    private static func extractHost(_ address: String) -> String? {
        let trimmed = address.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        if trimmed.hasPrefix("[") {
            guard let close = trimmed.firstIndex(of: "]") else { return nil }
            let host = String(trimmed[trimmed.index(after: trimmed.startIndex)..<close])
            guard parseIPv6(host) != nil else { return nil }
            let rest = trimmed[trimmed.index(after: close)...]
            if !rest.isEmpty {
                guard rest.hasPrefix(":"), UInt16(rest.dropFirst()) != nil else { return nil }
            }
            return host
        }
        if parseIPv4(trimmed) != nil || parseIPv6(trimmed) != nil {
            return trimmed
        }
        if let colon = trimmed.lastIndex(of: ":") {
            let host = String(trimmed[..<colon])
            let port = trimmed[trimmed.index(after: colon)...]
            guard !host.isEmpty, !host.contains(":"), UInt16(port) != nil else { return nil }
            return host
        }
        return trimmed
    }

    private static func parseIPv4(_ host: String) -> [UInt8]? {
        var addr = in_addr()
        guard host.withCString({ inet_pton(AF_INET, $0, &addr) }) == 1 else { return nil }
        let value = UInt32(bigEndian: addr.s_addr)
        return [
            UInt8((value >> 24) & 0xff),
            UInt8((value >> 16) & 0xff),
            UInt8((value >> 8) & 0xff),
            UInt8(value & 0xff),
        ]
    }

    private static func parseIPv6(_ host: String) -> [UInt8]? {
        var addr = in6_addr()
        guard host.withCString({ inet_pton(AF_INET6, $0, &addr) }) == 1 else { return nil }
        return withUnsafeBytes(of: &addr) { Array($0) }
    }

    private static func isAllowedIPv4(_ octets: [UInt8]) -> Bool {
        let a = octets[0]
        let b = octets[1]
        if a == 127 { return true }
        if a == 10 { return true }
        if a == 172 && (16...31).contains(b) { return true }
        if a == 192 && b == 168 { return true }
        if a == 169 && b == 254 { return true }
        if a == 100 && (b & 0xc0) == 64 { return true }
        return false
    }

    private static func isAllowedIPv6(_ bytes: [UInt8]) -> Bool {
        if bytes.prefix(10).allSatisfy({ $0 == 0 }) && bytes[10] == 0xff && bytes[11] == 0xff {
            return isAllowedIPv4(Array(bytes[12..<16]))
        }
        if bytes.prefix(15).allSatisfy({ $0 == 0 }) && bytes[15] == 1 { return true }
        let firstWord = (UInt16(bytes[0]) << 8) | UInt16(bytes[1])
        if (firstWord & 0xffc0) == 0xfe80 { return true }
        if (firstWord & 0xfe00) == 0xfc00 { return true }
        return false
    }

    private static func isValidDNSLabel(_ label: Substring) -> Bool {
        guard !label.isEmpty, label.count <= 63,
              !label.hasPrefix("-"), !label.hasSuffix("-") else { return false }
        return label.utf8.allSatisfy { byte in
            (byte >= 48 && byte <= 57) || (byte >= 65 && byte <= 90) || (byte >= 97 && byte <= 122) || byte == 45
        }
    }

    private static func isAllowedLocalHostname(_ host: String) -> Bool {
        guard host.count <= 253 else { return false }
        let lower = host.lowercased()
        if lower == "localhost" { return true }
        let prefix: Substring?
        if lower.hasSuffix(".local") {
            prefix = lower.dropLast(".local".count)
        } else if lower.hasSuffix(".ts.net") {
            prefix = lower.dropLast(".ts.net".count)
        } else if lower.hasSuffix(".home.arpa") {
            prefix = lower.dropLast(".home.arpa".count)
        } else {
            prefix = nil
        }
        guard let prefix, !prefix.isEmpty else { return false }
        return prefix.split(separator: ".", omittingEmptySubsequences: false).allSatisfy(isValidDNSLabel)
    }

    public func isExpired(at now: Date = Date()) -> Bool {
        now > expiresAt.addingTimeInterval(Self.expiryGrace)
    }
}

public enum KeyFingerprint {
    public static func fingerprint(publicKey: Data) -> String {
        SHA256.hash(data: publicKey).map { String(format: "%02x", $0) }.joined().prefix(16).lowercased()
    }

    public static func fingerprint(base64Key: String) -> String? {
        Base64URL.decode(base64Key).map { fingerprint(publicKey: $0) }
    }
}

public enum Base64URL {
    public static func decode(_ text: String) -> Data? {
        var base64 = text.replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
        base64 = base64.trimmingCharacters(in: CharacterSet(charactersIn: "="))
        base64 += String(repeating: "=", count: (4 - base64.count % 4) % 4)
        return Data(base64Encoded: base64)
    }

    public static func encode(_ data: Data) -> String {
        data.base64EncodedString()
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
            .trimmingCharacters(in: CharacterSet(charactersIn: "="))
    }
}
