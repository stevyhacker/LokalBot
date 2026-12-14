import CryptoKit
import Foundation
import os

private let agentAccessGateLogger = Logger(
    subsystem: AppIdentifiers.appBundleID,
    category: "AgentAccessGate")

struct AgentAccessCapability: Equatable, Sendable {
    fileprivate let id: String
    let token: String
}

enum AgentAccessError: LocalizedError {
    case disabled

    var errorDescription: String? {
        switch self {
        case .disabled:
            FileLibraryToolProvider.accessDisabledMessage
        }
    }
}

struct AgentAccessGate {
    static let capabilityEnvironmentKey = "LOKALBOT_AGENT_CAPABILITY"

    var root: URL

    init(root: URL = SessionLookup.storageRootURL) {
        self.root = root
    }

    var controlDirectory: URL {
        root.appendingPathComponent("control", isDirectory: true)
    }

    var accessMarkerURL: URL {
        controlDirectory.appendingPathComponent("agent-access-enabled")
    }

    var wakeFileURL: URL {
        controlDirectory.appendingPathComponent("agent-wake")
    }

    var wakeErrorURL: URL {
        controlDirectory.appendingPathComponent("agent-wake-error")
    }

    var capabilityDirectory: URL {
        controlDirectory.appendingPathComponent("agent-capabilities", isDirectory: true)
    }

    var isEnabled: Bool {
        FileManager.default.fileExists(atPath: accessMarkerURL.path)
    }

    func isAuthorized(
        environment: [String: String] = ProcessInfo.processInfo.environment,
        now: Date = Date()
    ) -> Bool {
        authorizationID(environment: environment, now: now) != nil
    }

    func authorizationID(
        environment: [String: String] = ProcessInfo.processInfo.environment,
        now: Date = Date()
    ) -> String? {
        if let marker = try? Data(contentsOf: accessMarkerURL) {
            return "global:\(marker.base64EncodedString())"
        }
        guard let token = environment[Self.capabilityEnvironmentKey] else { return nil }
        return validateCapability(token, now: now) ? "capability:\(Self.digest(token))" : nil
    }

    func requireAuthorized(
        environment: [String: String] = ProcessInfo.processInfo.environment
    ) throws {
        guard isAuthorized(environment: environment) else { throw AgentAccessError.disabled }
    }

    func requireCommandAccess(
        environment: [String: String] = ProcessInfo.processInfo.environment
    ) throws {
        guard isAuthorized(environment: environment) else {
            throw CodedCommandError(code: .accessDisabled, message: FileLibraryToolProvider.accessDisabledMessage)
        }
    }

    func enable() throws {
        try PrivateFileWriter.writeAtomically(
            Data(UUID().uuidString.utf8),
            to: accessMarkerURL,
            ensurePrivateParent: true)
    }

    func disable() {
        try? FileManager.default.removeItem(at: accessMarkerURL)
    }

    func issueScopedCapability(validFor lifetime: TimeInterval = 24 * 60 * 60) throws
        -> AgentAccessCapability {
        let id = UUID().uuidString.lowercased()
        let secret = (UUID().uuidString + UUID().uuidString)
            .replacingOccurrences(of: "-", with: "")
            .lowercased()
        let record = CapabilityRecord(
            digest: Self.digest(secret),
            expiresAt: Date().addingTimeInterval(max(60, lifetime)))
        try PrivateFileWriter.ensurePrivateDirectory(at: controlDirectory)
        let url = capabilityURL(id: id)
        try PrivateFileWriter.writeAtomically(
            try JSONEncoder().encode(record),
            to: url,
            ensurePrivateParent: true)
        return AgentAccessCapability(id: id, token: "\(id).\(secret)")
    }

    func revoke(_ capability: AgentAccessCapability) {
        try? FileManager.default.removeItem(at: capabilityURL(id: capability.id))
    }

    func removeExpiredCapabilities(now: Date = Date()) {
        guard let files = try? FileManager.default.contentsOfDirectory(
            at: capabilityDirectory,
            includingPropertiesForKeys: nil,
            options: [.skipsHiddenFiles]) else { return }
        for file in files {
            guard let data = try? Data(contentsOf: file),
                  let record = try? JSONDecoder().decode(CapabilityRecord.self, from: data),
                  record.expiresAt > now else {
                try? FileManager.default.removeItem(at: file)
                continue
            }
        }
    }

    func touchWake() throws {
        try PrivateFileWriter.writeAtomically(
            Data(),
            to: wakeFileURL,
            ensurePrivateParent: true)
    }

    func consumeWake() -> Bool {
        guard FileManager.default.fileExists(atPath: wakeFileURL.path) else { return false }
        try? FileManager.default.removeItem(at: wakeFileURL)
        return true
    }

    var pendingWake: Bool {
        FileManager.default.fileExists(atPath: wakeFileURL.path)
    }

    func writeWakeError(_ message: String) {
        do {
            try PrivateFileWriter.writeAtomically(
                Data(message.utf8),
                to: wakeErrorURL,
                ensurePrivateParent: true)
        } catch {
            agentAccessGateLogger.error(
                "failed to write wake error: \(error.localizedDescription, privacy: .public)")
        }
    }

    func clearWakeError() {
        try? FileManager.default.removeItem(at: wakeErrorURL)
    }

    func readWakeError() -> String? {
        guard let data = try? Data(contentsOf: wakeErrorURL) else { return nil }
        let message = String(decoding: data, as: UTF8.self)
            .trimmingCharacters(in: .whitespacesAndNewlines)
        return message.isEmpty ? nil : message
    }

    private func validateCapability(_ token: String, now: Date) -> Bool {
        let parts = token.split(separator: ".", omittingEmptySubsequences: false)
        guard parts.count == 2 else { return false }
        let id = String(parts[0])
        let secret = String(parts[1])
        guard UUID(uuidString: id) != nil,
              secret.count == 64,
              secret.allSatisfy({ $0.isHexDigit }),
              let data = try? Data(contentsOf: capabilityURL(id: id)),
              let record = try? JSONDecoder().decode(CapabilityRecord.self, from: data),
              record.expiresAt > now else { return false }
        return record.digest == Self.digest(secret)
    }

    private func capabilityURL(id: String) -> URL {
        capabilityDirectory.appendingPathComponent("\(id.lowercased()).json")
    }

    private static func digest(_ secret: String) -> String {
        SHA256.hash(data: Data(secret.utf8))
            .map { String(format: "%02x", $0) }
            .joined()
    }

    private struct CapabilityRecord: Codable {
        let digest: String
        let expiresAt: Date
    }
}
