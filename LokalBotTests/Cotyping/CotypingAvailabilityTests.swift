import AppKit
import XCTest
@testable import LokalBot

final class CotypingAvailabilityTests: XCTestCase {
    private func focus(app: String = "Slack", bundle: String? = "com.tinyspeck.slackmacgap",
                       capability: CotypingCapability = .supported) -> CotypingFocus {
        CotypingFocus(appName: app, bundleID: bundle, capability: capability, field: nil)
    }

    func testDisabledWhenOff() {
        XCTAssertEqual(
            CotypingAvailability.disabledReason(enabled: false, excludedApps: [], selfBundleID: nil, focus: focus()),
            "Cotyping is off.")
    }

    func testExcludedApp() {
        let reason = CotypingAvailability.disabledReason(
            enabled: true, excludedApps: ["Slack"], selfBundleID: nil, focus: focus())
        XCTAssertEqual(reason, "Disabled in Slack.")
    }

    func testOffInsideSelf() {
        let reason = CotypingAvailability.disabledReason(
            enabled: true, excludedApps: [], selfBundleID: "me.dotenv.LokalBot",
            focus: focus(app: "LokalBot", bundle: "me.dotenv.LokalBot"))
        XCTAssertEqual(reason, "Off in LokalBot.")
    }

    func testBlockedCapabilityReason() {
        let reason = CotypingAvailability.disabledReason(
            enabled: true, excludedApps: [], selfBundleID: nil,
            focus: focus(capability: .blocked("Secure field — never read.")))
        XCTAssertEqual(reason, "Secure field — never read.")
    }

    func testSupportedNotExcludedAllows() {
        XCTAssertNil(CotypingAvailability.disabledReason(
            enabled: true, excludedApps: ["Terminal"], selfBundleID: "me.dotenv.LokalBot", focus: focus()))
    }

    func testTerminalAppsAreBlockedByDefault() {
        let reason = CotypingAvailability.disabledReason(
            enabled: true,
            excludedApps: [],
            selfBundleID: nil,
            focus: focus(app: "Terminal", bundle: "com.apple.Terminal"))
        XCTAssertEqual(reason, "Not available in terminal apps.")
    }

    func testIntegratedTerminalsAreBlockedByDefault() {
        var field = CotypingField(
            appName: "Code", bundleID: "com.microsoft.VSCode", processID: 1,
            role: "AXTextField", precedingText: "npm", trailingText: "",
            selectionLength: 0, caretRect: .zero, isSecure: false,
            isIntegratedTerminal: true, caretIsExact: true)
        let reason = CotypingAvailability.disabledReason(
            enabled: true,
            excludedApps: [],
            selfBundleID: nil,
            focus: CotypingFocus(
                appName: "Code",
                bundleID: "com.microsoft.VSCode",
                capability: .supported,
                field: field))
        XCTAssertEqual(reason, "Not available in the integrated terminal.")

        XCTAssertNil(CotypingAvailability.disabledReason(
            enabled: true,
            excludedApps: [],
            suggestInIntegratedTerminals: true,
            selfBundleID: nil,
            focus: CotypingFocus(
                appName: "Code",
                bundleID: "com.microsoft.VSCode",
                capability: .supported,
                field: field)))

        field.isIntegratedTerminal = false
        XCTAssertNil(CotypingAvailability.disabledReason(
            enabled: true,
            excludedApps: [],
            selfBundleID: nil,
            focus: CotypingFocus(
                appName: "Code",
                bundleID: "com.microsoft.VSCode",
                capability: .supported,
                field: field)))
    }

    func testPrivateWindowBlocksEvenWhenAppContextWindowTitleIsOmitted() {
        let fieldWithoutTitle = CotypingField(
            appName: "Safari", bundleID: "com.apple.Safari", processID: 1,
            role: "AXTextArea", precedingText: "hello", trailingText: "",
            selectionLength: 0, caretRect: .zero, isSecure: false,
            caretIsExact: true, windowTitle: nil)
        let focus = CotypingFocus(
            appName: "Safari",
            bundleID: "com.apple.Safari",
            capability: .supported,
            field: fieldWithoutTitle,
            isPrivateWindow: true)
        XCTAssertEqual(
            CotypingAvailability.disabledReason(
                enabled: true,
                excludedApps: [],
                selfBundleID: nil,
                focus: focus),
            "Disabled in private browser windows.")
    }
}

final class CotypingSecureFieldDetectorTests: XCTestCase {
    func testPlainTextFieldIsNotSecure() {
        XCTAssertFalse(CotypingSecureFieldDetector.isSecure(
            role: "AXTextField",
            subrole: nil,
            roleDescription: "text field",
            title: "Email",
            descriptionLabel: nil))
    }

    func testSecureTextFieldRoleDescriptionBlocksBeforeValueRead() {
        XCTAssertTrue(CotypingSecureFieldDetector.isSecure(
            role: "AXTextField",
            subrole: nil,
            roleDescription: "secure text field",
            title: nil,
            descriptionLabel: nil))
    }

    func testNativeSecureSubroleStillBlocks() {
        XCTAssertTrue(CotypingSecureFieldDetector.isSecure(
            role: "AXTextField",
            subrole: kAXSecureTextFieldSubrole as String,
            roleDescription: nil,
            title: nil,
            descriptionLabel: nil))
    }

    func testNonPasswordSecretLabelsBlock() {
        for label in [
            "CVV", "Security code", "Verification code", "One-time code", "Card number",
            "API key", "Secret Access Key", "Access token", "Private key", "Recovery phrase",
            "Seed phrase", "SSN",
        ] {
            XCTAssertTrue(
                CotypingSecureFieldDetector.isSecure(
                    role: "AXTextField",
                    subrole: nil,
                    roleDescription: nil,
                    title: label,
                    descriptionLabel: nil),
                "Expected \(label) to be treated as sensitive")
        }
    }

    func testLocalizedPasswordLabelsBlockWithoutOvermatchingOrdinaryWords() {
        for label in [
            "Passwort", "Mot de passe", "Contraseña", "Digite sua senha", "Wachtwoord",
            "Lösenord", "Adgangskode", "Passord", "Hasło", "Şifre", "Parola",
            "Lozinka", "Лозинка", "Пароль", "パスワード", "密码", "密碼", "비밀번호",
            "كلمة المرور", "סיסמה",
        ] {
            XCTAssertTrue(
                CotypingSecureFieldDetector.hasSecureLabel(
                    roleDescription: nil, title: label, descriptionLabel: nil),
                "Expected localized password label \(label) to block")
        }
        XCTAssertFalse(CotypingSecureFieldDetector.hasSecureLabel(
            roleDescription: nil, title: "Escreva uma resenha", descriptionLabel: nil))
        XCTAssertTrue(CotypingSecureFieldDetector.hasSecureLabel(
            roleDescription: "text area",
            title: nil,
            descriptionLabel: nil,
            extraLabels: ["Recovery phrase"]))
        XCTAssertTrue(CotypingSecureFieldDetector.hasSecureLabel(
            roleDescription: "text area",
            title: nil,
            descriptionLabel: nil,
            extraLabels: [nil, "Enter your 12-word seed phrase"]))
    }

    func testSearchFieldIsNotOvermatched() {
        XCTAssertFalse(CotypingSecureFieldDetector.isSecure(
            role: "AXTextField",
            subrole: nil,
            roleDescription: "text field",
            title: "Search",
            descriptionLabel: "Type to search"))
    }
}

final class CotypingFieldFilterDetectorTests: XCTestCase {
    func testCredentialFieldDetectionCoversLabelsDomIdsAndAddressEntry() {
        XCTAssertTrue(CotypingCredentialFieldDetector.isCredentialField(
            role: "AXTextField", labels: ["Work email"], domIdentifier: nil, text: nil))
        XCTAssertTrue(CotypingCredentialFieldDetector.isCredentialField(
            role: "AXTextField", labels: ["Username or phone"], domIdentifier: nil, text: nil))
        XCTAssertTrue(CotypingCredentialFieldDetector.isCredentialField(
            role: "AXTextField", labels: [nil], domIdentifier: "identifierId", text: nil))
        XCTAssertTrue(CotypingCredentialFieldDetector.isCredentialField(
            role: "AXTextField", labels: [nil], domIdentifier: "login_email_input", text: nil))
        XCTAssertTrue(CotypingCredentialFieldDetector.isCredentialField(
            role: "AXTextField", labels: [nil], domIdentifier: nil, text: "ada@example"))

        XCTAssertFalse(CotypingCredentialFieldDetector.isCredentialField(
            role: "AXTextField", labels: ["Email subject"], domIdentifier: nil, text: nil))
        XCTAssertFalse(CotypingCredentialFieldDetector.isCredentialField(
            role: "AXTextField", labels: ["Reply to email"], domIdentifier: nil, text: nil))
        XCTAssertFalse(CotypingCredentialFieldDetector.isCredentialField(
            role: "AXTextArea", labels: ["Email"], domIdentifier: "login_email", text: "ada@example.com"))
        XCTAssertFalse(CotypingCredentialFieldDetector.isCredentialField(
            role: "AXTextField", labels: [nil], domIdentifier: "composer-message", text: "Hello team"))
    }

    func testSearchFieldDetectionRespectsAddressBarAndWebContext() {
        XCTAssertEqual(
            CotypingSearchFieldDetector.signal(
                role: "AXSearchField", subrole: nil, labels: [nil], domIdentifier: nil),
            .searchRole)
        XCTAssertEqual(
            CotypingSearchFieldDetector.signal(
                role: "AXTextField", subrole: nil, labels: ["Search messages"], domIdentifier: nil),
            .searchLabel)
        XCTAssertEqual(
            CotypingSearchFieldDetector.signal(
                role: "AXTextField", subrole: nil, labels: ["Filter issues"], domIdentifier: nil),
            .searchLabel)
        XCTAssertEqual(
            CotypingSearchFieldDetector.signal(
                role: "AXTextField", subrole: nil, labels: [nil], domIdentifier: "global-search-box"),
            .searchLabel)
        XCTAssertNil(
            CotypingSearchFieldDetector.signal(
                role: "AXTextField", subrole: nil, labels: ["Search or enter website address"], domIdentifier: nil))

        XCTAssertTrue(CotypingSearchFieldDetector.isSearchField(
            signal: .searchRole, isBrowser: false, isInWebPage: { false }))
        XCTAssertFalse(CotypingSearchFieldDetector.isSearchField(
            signal: .searchRole, isBrowser: true, isInWebPage: { false }))
        XCTAssertTrue(CotypingSearchFieldDetector.isSearchField(
            signal: .searchRole, isBrowser: true, isInWebPage: { true }))
        XCTAssertFalse(CotypingSearchFieldDetector.isSearchField(
            signal: .searchLabel, isBrowser: true, isInWebPage: { false }))
        XCTAssertTrue(CotypingSearchFieldDetector.isSearchField(
            signal: .searchLabel, isBrowser: true, isInWebPage: { true }))
    }
}

final class CotypingCodeFieldDetectorTests: XCTestCase {
    func testCodeFieldNamesAreRecognized() {
        let labels = [
            "Code", "Enter code", "Enter the 6-digit code", "Code sent by SMS",
            "SMS code", "Login code", "Two-factor authentication", "2-Step Verification",
            "One-time password", "OTP", "Authenticator app code", "PIN", "Backup code",
            "otpInput", "SMSCode", "verification-code", "mfa_code", "one-time-code",
            "Unesite kod", "Verifikacioni kod", "Kod za potvrdu", "Jednokratna lozinka",
            "Унесите код", "Код за потврду",
        ]
        for label in labels {
            XCTAssertTrue(CotypingCodeFieldDetector.isCodeField(labels: [nil, label]), label)
        }
    }

    func testOrdinaryFieldsAreNotCodeFields() {
        let labels = [
            "Message #general", "Reply to Claude…", "Pinned notes", "Opinion", "Spinner",
            "Write a code review comment", "Source Control Input", "iMessage",
            "Text Message • SMS", "Subject", "Add a comment", "Shipping address", "",
        ]
        for label in labels {
            XCTAssertFalse(CotypingCodeFieldDetector.isCodeField(labels: [label]), label)
        }
        XCTAssertFalse(CotypingCodeFieldDetector.isCodeField(labels: [nil, nil]))
    }

    func testWordsSplitIdsAndHumps() {
        XCTAssertEqual(CotypingCodeFieldDetector.words(in: "SMSCode"), ["sms", "code"])
        XCTAssertEqual(CotypingCodeFieldDetector.words(in: "otpInput-2"), ["otp", "input", "2"])
        XCTAssertEqual(CotypingCodeFieldDetector.words(in: "2FA"), ["2fa"])
        XCTAssertEqual(CotypingCodeFieldDetector.words(in: "Унесите код"), ["унесите", "код"])
    }
}

final class CotypingAppReadPolicyTests: XCTestCase {
    func testExclusionsBlockTextReaderBeforeContentIsCollected() {
        let policy = CotypingAppReadPolicy(enabled: true, excludedApps: ["mail", "secret"], selfBundleID: "me.dotenv.LokalBot")
        for (name, bundle) in [("Mail", "com.apple.mail"), ("Notes", "com.secret.app"),
                               ("LokalBot", "me.dotenv.LokalBot"), ("", "")] {
            var reads = 0
            let text = policy.readIfAllowed(appName: name, bundleID: bundle) { reads += 1; return "private" }
            XCTAssertNil(text)
            XCTAssertEqual(reads, 0)
        }
        XCTAssertEqual(policy.readIfAllowed(appName: "TextEdit", bundleID: "com.apple.TextEdit") { "allowed" }, "allowed")
        XCTAssertNil(CotypingAppReadPolicy().readIfAllowed(appName: "TextEdit", bundleID: "com.apple.TextEdit") { "private" })
    }
}
