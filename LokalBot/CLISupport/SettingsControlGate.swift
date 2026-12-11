import Foundation

enum SettingsControlError: LocalizedError {
    case disabled

    var errorDescription: String? {
        switch self {
        case .disabled:
            SettingsControlGate.disabledMessage
        }
    }
}

struct SettingsControlGate {
    static let markerName = "settings-control-enabled"

    static let disabledMessage =
        "External settings access is off. Enable it in LokalBot → Settings → External Agents → " +
        "\"Allow external agents to change LokalBot settings\"."

    var root: URL

    init(root: URL = SessionLookup.storageRootURL) {
        self.root = root
    }

    var controlDirectory: URL {
        root.appendingPathComponent("control", isDirectory: true)
    }

    var markerURL: URL {
        controlDirectory.appendingPathComponent(Self.markerName)
    }

    var isEnabled: Bool {
        FileManager.default.fileExists(atPath: markerURL.path)
    }

    func requireAuthorized() throws {
        guard isEnabled else { throw SettingsControlError.disabled }
    }

    func enable() throws {
        try PrivateFileWriter.writeAtomically(
            Data(UUID().uuidString.utf8),
            to: markerURL,
            ensurePrivateParent: true)
    }

    func disable() {
        try? FileManager.default.removeItem(at: markerURL)
    }
}
