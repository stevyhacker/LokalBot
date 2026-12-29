import XCTest
@testable import LokalBot

final class InferencePresentationTests: XCTestCase {
    func testLocalRemoteAndBlockedAreDistinct() {
        var settings = AppSettings()
        XCTAssertEqual(InferencePresentation(settings: settings), .onDevice)
        settings.summarizerBackend = .openAICompatible
        settings.openAIBaseURL = "https://models.example.test/v1"
        XCTAssertTrue(InferencePresentation(settings: settings).isBlocked)
        settings.approvedRemoteInferenceOrigins = ["https://models.example.test"]
        XCTAssertEqual(InferencePresentation(settings: settings), .remote(host: "models.example.test"))
        settings.openAIBaseURL = "http://models.example.test/v1"
        XCTAssertTrue(InferencePresentation(settings: settings).isBlocked)
        settings.openAIBaseURL = "http://127.0.0.1:1234/v1"
        XCTAssertEqual(InferencePresentation(settings: settings), .onDevice)
        settings.openAIBaseURL = "not a server"
        XCTAssertTrue(InferencePresentation(settings: settings).isBlocked)
    }

    func testRemoteAIHostsIncludesMetaMuseWhenEnabledAndApproved() {
        var settings = AppSettings()
        XCTAssertEqual(settings.remoteAIHosts, [])

        settings.museLiveTextEnabled = true
        XCTAssertEqual(settings.remoteAIHosts, [])

        settings.approvedRemoteInferenceOrigins = [MetaModelAPI.origin]
        XCTAssertEqual(settings.remoteAIHosts, ["api.meta.ai"])

        let status = SettingsStatus(.init(settings: settings))
        XCTAssertFalse(status.everythingStaysHere)
        XCTAssertEqual(status.remoteHosts, ["api.meta.ai"])

        settings.museLiveTextEnabled = false
        XCTAssertEqual(settings.remoteAIHosts, [])
    }

    @MainActor
    func testCotypingLifecycleChangedIncludesRemoteAutocompleteSettings() {
        let base = AppSettings()

        var originChanged = base
        originChanged.approvedRemoteAutocompleteOrigins = ["https://auto.example.test"]
        XCTAssertTrue(AppState.cotypingLifecycleChanged(from: base, to: originChanged))

        var backendChanged = base
        backendChanged.cotypingBackend = .server
        XCTAssertTrue(AppState.cotypingLifecycleChanged(from: base, to: backendChanged))

        var urlChanged = base
        urlChanged.cotypingServerBaseURL = "https://auto.example.test/v1"
        XCTAssertTrue(AppState.cotypingLifecycleChanged(from: base, to: urlChanged))
    }

    @MainActor
    func testEmailSettingsSummaryDoesNotClaimAskReadsGmail() {
        let summary = AppState.SettingsTab.email.summary
        XCTAssertFalse(summary.contains("Ask"))
        XCTAssertEqual(summary, "Read-only Gmail, so briefs know the thread.")
    }
}
