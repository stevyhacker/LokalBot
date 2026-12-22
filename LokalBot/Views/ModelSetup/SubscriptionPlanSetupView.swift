import AppKit
import SwiftUI

struct SubscriptionPlanSetupView: View {
    @ObservedObject var app: AppState
    let plan: SubscriptionPlan
    @Binding var model: String
    @Binding var consent: Bool
    @Binding var ready: Bool
    var chatGPTAccount: ChatGPTPlanAccount = .shared

    var body: some View {
        VStack(alignment: .leading, spacing: 18) {
            switch plan {
            case .chatGPT:
                ChatGPTPlanAccountSection(app: app, model: $model, ready: $ready, account: chatGPTAccount)
            case .claude:
                ClaudePlanAccountSection(model: $model, ready: $ready)
            case .antigravity:
                AntigravityPlanAccountSection(model: $model, ready: $ready)
            case .gemini:
                GeminiPlanAccountSection(model: $model, ready: $ready)
            }
            SubscriptionPlanConsentSection(plan: plan, consent: $consent)
        }
    }
}

private struct PlanRow<Content: View>: View {
    let title: LocalizedStringKey
    @ViewBuilder var content: Content

    var body: some View {
        GridRow(alignment: .firstTextBaseline) {
            Text(title)
                .font(AppFont.scaled(.body))
                .settingsSecondary()
                .gridColumnAlignment(.leading)
            content
                .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

struct SubscriptionPlanModelPicker: View {
    let plan: SubscriptionPlan
    @Binding var selection: String
    var account: ChatGPTPlanAccount = .shared
    var accountKey: String = ""

    @State private var models: [ChatGPTPlanModel] = []
    @State private var loading = false
    @State private var loadError: String?
    @State private var signedOut = false

    private var choices: [ChatGPTPlanModel] {
        guard !selection.isEmpty, !models.contains(where: { $0.slug == selection }) else { return models }
        return models + [.init(slug: selection, displayName: selection)]
    }

    var body: some View {
        HStack(spacing: 8) {
            Picker("Model", selection: $selection) {
                if plan == .chatGPT, selection.isEmpty {
                    Text(loading ? "Loading models…" : "Choose a model").tag("")
                }
                ForEach(choices) { Text($0.displayName).tag($0.slug) }
            }
            .labelsHidden()
            .fixedSize()
            .disabled(plan == .chatGPT && choices.isEmpty)
            .accessibilityIdentifier("models.plan.model")
            if loading {
                ProgressView().controlSize(.small)
            } else if signedOut {
                Text("Sign in to choose a model.").font(AppFont.scaled(.callout)).settingsSecondary()
            } else if let loadError {
                Text(loadError).font(AppFont.scaled(.callout)).settingsSecondary()
                    .lineLimit(2)
                Button("Try again") { Task { await load(refresh: true) } }
                    .buttonStyle(.workspaceLink)
            }
        }
        .task(id: accountKey) {
            if plan == .chatGPT { await load(refresh: false) }
        }
    }

    private func load(refresh: Bool) async {
        loading = true
        loadError = nil
        signedOut = false
        defer { loading = false }
        do {
            models = try await account.models(refresh: refresh)
            if models.isEmpty { loadError = "Your plan offered no models." }
            if selection.isEmpty, let first = models.first { selection = first.slug }
        } catch ChatGPTPlanError.signedOut {
            models = []
            signedOut = true
        } catch is CancellationError {
        } catch {
            models = []
            loadError = "Couldn't load your plan's models."
        }
    }
}

private struct ChatGPTPlanAccountSection: View {
    @ObservedObject var app: AppState
    @Binding var model: String
    @Binding var ready: Bool
    let account: ChatGPTPlanAccount
    @State private var status: ChatGPTPlanStatus?
    @State private var signingIn = false
    @State private var signInTask: Task<Void, Never>?
    @State private var accountError: String?
    @State private var showingNotice = false
    @State private var revocationUnconfirmed = false

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            switch status {
            case nil:
                ProgressView().controlSize(.small)
            case .signedOut(let previousEmail)?:
                signedOut(previousEmail: previousEmail)
            case .signedIn(let email, let planUsage)?:
                signedIn(email: email, planUsage: planUsage)
            }
            if let accountError {
                Label(accountError, systemImage: "exclamationmark.triangle").workspaceTextRole(.warning)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if revocationUnconfirmed {
                Text("Signed out here, but OpenAI didn't confirm it. You can also disconnect LokalBot in ChatGPT settings.")
                    .workspaceTextRole(.supporting)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .task { status = await account.status() }
        .onChange(of: status) { ready = status?.allowsPlanUsage == true }
        .onDisappear {
            signInTask?.cancel()
            Task { await account.cancelSignIn() }
        }
        .alert("You're using your ChatGPT plan", isPresented: $showingNotice) {
            Button("Got it") { app.settings.chatGPTPlanNoticeAcknowledged = true }
            Button("Manage usage") {
                app.settings.chatGPTPlanNoticeAcknowledged = true
                NSWorkspace.shared.open(SubscriptionPlan.chatGPT.manageUsageURL)
            }
        } message: {
            Text("Eligible requests from LokalBot now use your ChatGPT plan. Manage usage and app access in ChatGPT settings. LokalBot has no charges of its own.")
        }
    }

    private func signedOut(previousEmail: String?) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("Use your ChatGPT plan for Think instead of an API key.")
                .workspaceTextRole(.supporting)
            HStack(spacing: 12) {
                Button(signingIn ? "Waiting for your browser…" : "Continue with ChatGPT") {
                    startSignIn(newRegistration: false)
                }
                .primaryActionButton()
                .disabled(signingIn)
                .accessibilityIdentifier("models.chatGPTPlan.signIn")
                if signingIn {
                    Button("Cancel") { cancelSignIn() }
                } else if previousEmail != nil {
                    Button("Use a different account") { startSignIn(newRegistration: true) }
                        .buttonStyle(.workspaceLink)
                }
            }
            if signingIn {
                Text("Finish signing in in your browser, then return here.").workspaceTextRole(.supporting)
            } else if let previousEmail {
                Text("Last signed in as \(previousEmail).").workspaceTextRole(.supporting)
            }
        }
    }

    private func signedIn(email: String?, planUsage: Bool) -> some View {
        Grid(alignment: .leading, horizontalSpacing: 16, verticalSpacing: 12) {
            PlanRow(title: "Account") {
                HStack(spacing: 8) {
                    Label(email ?? "Signed in", systemImage: "checkmark.circle.fill")
                        .font(AppFont.scaled(.body))
                        .lineLimit(1).truncationMode(.middle)
                        .accessibilityIdentifier("models.chatGPTPlan.connected")
                    Spacer(minLength: 8)
                    Button("Sign out") { signOut() }
                        .buttonStyle(.workspaceLink)
                        .disabled(signingIn)
                }
            }
            if planUsage {
                PlanRow(title: "Model") {
                    SubscriptionPlanModelPicker(plan: .chatGPT, selection: $model, account: account,
                                                accountKey: email ?? "signed-in")
                }
                PlanRow(title: "Usage") {
                    HStack(spacing: 6) {
                        Text("Using ChatGPT plan").font(AppFont.scaled(.body))
                        Text("·").settingsSecondary()
                        Link("Manage usage", destination: SubscriptionPlan.chatGPT.manageUsageURL)
                    }
                }
            } else {
                PlanRow(title: "Usage") {
                    VStack(alignment: .leading, spacing: 8) {
                        Text("This sign-in doesn't allow requests on your plan.")
                            .workspaceTextRole(.warning)
                            .fixedSize(horizontal: false, vertical: true)
                        Button(signingIn ? "Waiting for your browser…" : "Allow plan usage…") {
                            startSignIn(newRegistration: false)
                        }
                        .disabled(signingIn)
                    }
                }
            }
        }
    }

    private func startSignIn(newRegistration: Bool) {
        signInTask?.cancel()
        accountError = nil
        revocationUnconfirmed = false
        signingIn = true
        signInTask = Task {
            defer { signingIn = false }
            do {
                if newRegistration { await account.forgetRegistration() }
                let result = try await account.signIn(newRegistration: newRegistration) { url in
                    await MainActor.run { NSWorkspace.shared.open(url) }
                }
                status = result
                app.modelChecks.invalidate(for: app.settings)
                if result.allowsPlanUsage, !app.settings.chatGPTPlanNoticeAcknowledged { showingNotice = true }
            } catch is CancellationError {
                status = await account.status()
            } catch {
                accountError = error.localizedDescription
                status = await account.status()
            }
        }
    }

    private func cancelSignIn() {
        signInTask?.cancel()
        Task { await account.cancelSignIn() }
    }

    private func signOut() {
        accountError = nil
        signingIn = true
        Task {
            defer { signingIn = false }
            revocationUnconfirmed = !(await account.signOut())
            status = await account.status()
            app.modelChecks.invalidate(for: app.settings)
        }
    }
}

private struct ClaudePlanAccountSection: View {
    @Binding var model: String
    @Binding var ready: Bool
    @ObservedObject private var catalog = ClaudeCodeModelCatalog.shared
    @State private var executable: URL?
    @State private var authStatus: ClaudeCodeCLI.AuthStatus?
    @State private var version: String?
    @State private var checking = true
    @State private var statusError: String?

    static let setupURL = URL(string: "https://code.claude.com/docs/en/setup")!

    private var modelChoices: [ChatGPTPlanModel] {
        ClaudeCodeCLI.pickerChoices(
            models: catalog.models,
            selection: model,
            defaultTitle: String(localized: "Claude Code default"))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Runs your own Claude Code with its tools turned off. You sign in to Claude Code yourself; LokalBot never sees your Claude sign-in.")
                .workspaceTextRole(.supporting)
                .fixedSize(horizontal: false, vertical: true)
            Grid(alignment: .leading, horizontalSpacing: 16, verticalSpacing: 12) {
                PlanRow(title: "Account") { accountStatus }
                if authStatus?.loggedIn == true {
                    PlanRow(title: "Model") {
                        Picker("Model", selection: $model) {
                            ForEach(modelChoices) { Text(verbatim: $0.displayName).tag($0.slug) }
                        }
                        .labelsHidden()
                        .fixedSize()
                        .accessibilityIdentifier("models.plan.model")
                    }
                }
            }
        }
        .task { await check(refresh: false) }
        .onChange(of: authStatus) { ready = authStatus?.loggedIn == true }
    }

    @ViewBuilder
    private var accountStatus: some View {
        if checking {
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text("Looking for Claude Code…").workspaceTextRole(.supporting)
            }
        } else if executable == nil {
            VStack(alignment: .leading, spacing: 8) {
                Label("Claude Code isn't installed on this Mac.", systemImage: "exclamationmark.triangle")
                    .workspaceTextRole(.warning)
                HStack(spacing: 12) {
                    Link("How to install Claude Code", destination: Self.setupURL)
                    Button("Check again") { Task { await check(refresh: true) } }
                }
            }
        } else if let authStatus, authStatus.loggedIn {
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 8) {
                    Label(signedInText(authStatus), systemImage: "checkmark.circle.fill")
                        .font(AppFont.scaled(.body))
                        .lineLimit(1).truncationMode(.middle)
                        .help([executable?.path, version].compactMap { $0 }.joined(separator: " · "))
                        .accessibilityIdentifier("models.claudePlan.connected")
                    Spacer(minLength: 8)
                    Link("Manage usage", destination: SubscriptionPlan.claude.manageUsageURL)
                }
                if !authStatus.usesSubscription {
                    Text("Claude Code signs in with \(authStatus.authMethod ?? "another method") rather than a Claude plan, so requests are billed that way.")
                        .workspaceTextRole(.warning)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        } else {
            VStack(alignment: .leading, spacing: 8) {
                Label("Claude Code isn't signed in.", systemImage: "exclamationmark.triangle")
                    .workspaceTextRole(.warning)
                Text("Open Terminal, run claude, and sign in with your Claude account. Then check again.")
                    .workspaceTextRole(.supporting)
                    .fixedSize(horizontal: false, vertical: true)
                HStack(spacing: 12) {
                    Button("Open Terminal") { openTerminal() }
                    Button("Check again") { Task { await check(refresh: true) } }
                }
            }
        }
        if let statusError {
            Text(statusError).workspaceTextRole(.warning).fixedSize(horizontal: false, vertical: true)
        }
    }

    private func signedInText(_ status: ClaudeCodeCLI.AuthStatus) -> String {
        var parts: [String] = []
        if let email = status.email { parts.append(email) }
        if let plan = status.planName { parts.append("\(plan) plan") }
        return parts.isEmpty ? "Signed in" : parts.joined(separator: " · ")
    }

    private func check(refresh: Bool) async {
        checking = true
        statusError = nil
        defer { checking = false }
        executable = await ClaudeCodeLocator.shared.executable(refresh: refresh)
        guard let executable else {
            authStatus = nil
            return
        }
        version = await ClaudeCodeCLI.version(executable: executable)
        do {
            let status = try await ClaudeCodeCLI.authStatus(executable: executable)
            authStatus = status
            if status.loggedIn {
                await catalog.refresh(executable: executable, force: refresh)
            }
        } catch {
            authStatus = nil
            statusError = error.localizedDescription
        }
    }

    private func openTerminal() {
        openTerminalApp()
    }
}

private func openTerminalApp() {
    guard let terminal = NSWorkspace.shared.urlForApplication(withBundleIdentifier: "com.apple.Terminal") else {
        return
    }
    NSWorkspace.shared.openApplication(at: terminal, configuration: NSWorkspace.OpenConfiguration())
}

private struct AntigravityPlanAccountSection: View {
    @Binding var model: String
    @Binding var ready: Bool
    @State private var executable: URL?
    @State private var authStatus: AntigravityCLI.AuthStatus?
    @State private var version: String?
    @State private var checking = true
    @State private var statusError: String?

    private var modelChoices: [ChatGPTPlanModel] {
        var list = [ChatGPTPlanModel(slug: "", displayName: "Antigravity default")]
        list += (authStatus?.models ?? []).map { ChatGPTPlanModel(slug: $0.slug, displayName: $0.displayName) }
        if !model.isEmpty, !list.contains(where: { $0.slug == model }) {
            list.append(ChatGPTPlanModel(slug: model, displayName: model))
        }
        return list
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Runs your own Antigravity CLI (agy) with its tools turned off. You sign in to agy yourself; LokalBot never sees your Google sign-in.")
                .workspaceTextRole(.supporting)
                .fixedSize(horizontal: false, vertical: true)
            Grid(alignment: .leading, horizontalSpacing: 16, verticalSpacing: 12) {
                PlanRow(title: "Account") { accountStatus }
                if authStatus?.loggedIn == true {
                    PlanRow(title: "Model") {
                        Picker("Model", selection: $model) {
                            ForEach(modelChoices) { Text(verbatim: $0.displayName).tag($0.slug) }
                        }
                        .labelsHidden()
                        .fixedSize()
                        .accessibilityIdentifier("models.plan.model")
                    }
                }
            }
        }
        .task { await check(refresh: false) }
        .onChange(of: authStatus) { ready = authStatus?.loggedIn == true }
    }

    @ViewBuilder
    private var accountStatus: some View {
        if checking {
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text("Looking for Antigravity CLI…").workspaceTextRole(.supporting)
            }
        } else if executable == nil {
            VStack(alignment: .leading, spacing: 8) {
                Label("Antigravity CLI isn't installed on this Mac.", systemImage: "exclamationmark.triangle")
                    .workspaceTextRole(.warning)
                HStack(spacing: 12) {
                    Link("How to install Antigravity CLI", destination: AntigravityCLI.setupURL)
                    Button("Check again") { Task { await check(refresh: true) } }
                }
            }
        } else if let authStatus, authStatus.loggedIn {
            HStack(spacing: 8) {
                Label("Signed in", systemImage: "checkmark.circle.fill")
                    .font(AppFont.scaled(.body))
                    .lineLimit(1).truncationMode(.middle)
                    .help([executable?.path, version].compactMap { $0 }.joined(separator: " · "))
                    .accessibilityIdentifier("models.antigravityPlan.connected")
                Spacer(minLength: 8)
                Link("Manage usage", destination: SubscriptionPlan.antigravity.manageUsageURL)
            }
        } else {
            VStack(alignment: .leading, spacing: 8) {
                Label("Antigravity CLI isn't signed in.", systemImage: "exclamationmark.triangle")
                    .workspaceTextRole(.warning)
                Text("Open Terminal, run agy, and sign in with your Google account. Then check again.")
                    .workspaceTextRole(.supporting)
                    .fixedSize(horizontal: false, vertical: true)
                HStack(spacing: 12) {
                    Button("Open Terminal") { openTerminalApp() }
                    Button("Check again") { Task { await check(refresh: true) } }
                }
            }
        }
        if let statusError {
            Text(verbatim: statusError).workspaceTextRole(.warning).fixedSize(horizontal: false, vertical: true)
        }
    }

    private func check(refresh: Bool) async {
        checking = true
        statusError = nil
        defer { checking = false }
        executable = await AntigravityLocator.shared.executable(refresh: refresh)
        guard let executable else {
            authStatus = nil
            return
        }
        version = await AntigravityCLI.version(executable: executable)
        do {
            authStatus = try await AntigravityCLI.authStatus(executable: executable)
        } catch {
            authStatus = nil
            statusError = error.localizedDescription
        }
    }
}

private struct GeminiPlanAccountSection: View {
    @Binding var model: String
    @Binding var ready: Bool
    @State private var executable: URL?
    @State private var models: [GeminiCLI.ModelEntry] = GeminiCLI.fallbackModels
    @State private var version: String?
    @State private var checking = true

    private var modelChoices: [ChatGPTPlanModel] {
        var list = models.map { ChatGPTPlanModel(slug: $0.slug, displayName: $0.displayName) }
        if !list.contains(where: { $0.slug.isEmpty }) {
            list.insert(ChatGPTPlanModel(slug: "", displayName: "Gemini CLI default"), at: 0)
        }
        if !model.isEmpty, !list.contains(where: { $0.slug == model }) {
            list.append(ChatGPTPlanModel(slug: model, displayName: model))
        }
        return list
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Runs your own Gemini CLI with its tools turned off. Sign in to gemini in Terminal first; LokalBot never sees your Google sign-in.")
                .workspaceTextRole(.supporting)
                .fixedSize(horizontal: false, vertical: true)
            Grid(alignment: .leading, horizontalSpacing: 16, verticalSpacing: 12) {
                PlanRow(title: "Account") { accountStatus }
                if executable != nil {
                    PlanRow(title: "Model") {
                        Picker("Model", selection: $model) {
                            ForEach(modelChoices) { Text(verbatim: $0.displayName).tag($0.slug) }
                        }
                        .labelsHidden()
                        .fixedSize()
                        .accessibilityIdentifier("models.plan.model")
                    }
                }
            }
        }
        .task { await check(refresh: false) }
        .onChange(of: executable) { ready = executable != nil }
    }

    @ViewBuilder
    private var accountStatus: some View {
        if checking {
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text("Looking for Gemini CLI…").workspaceTextRole(.supporting)
            }
        } else if executable == nil {
            VStack(alignment: .leading, spacing: 8) {
                Label("Gemini CLI isn't installed on this Mac.", systemImage: "exclamationmark.triangle")
                    .workspaceTextRole(.warning)
                HStack(spacing: 12) {
                    Link("How to install Gemini CLI", destination: GeminiCLI.setupURL)
                    Button("Check again") { Task { await check(refresh: true) } }
                }
            }
        } else {
            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 8) {
                    Label("Gemini CLI installed", systemImage: "checkmark.circle.fill")
                        .font(AppFont.scaled(.body))
                        .lineLimit(1).truncationMode(.middle)
                        .help([executable?.path, version].compactMap { $0 }.joined(separator: " · "))
                        .accessibilityIdentifier("models.geminiPlan.connected")
                    Spacer(minLength: 8)
                    Link("Manage usage", destination: SubscriptionPlan.gemini.manageUsageURL)
                }
                Text("Open Terminal, run gemini, and sign in with your Google account if you haven't already.")
                    .workspaceTextRole(.supporting)
                    .fixedSize(horizontal: false, vertical: true)
                HStack(spacing: 12) {
                    Button("Open Terminal") { openTerminalApp() }
                    Button("Check again") { Task { await check(refresh: true) } }
                }
            }
        }
    }

    private func check(refresh: Bool) async {
        checking = true
        defer { checking = false }
        executable = await GeminiCLILocator.shared.executable(refresh: refresh)
        guard let executable else {
            ready = false
            return
        }
        ready = true
        version = await GeminiCLI.version(executable: executable)
        models = await GeminiCLI.models(executable: executable)
    }
}

private struct SubscriptionPlanConsentSection: View {
    let plan: SubscriptionPlan
    @Binding var consent: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Toggle("Allow sending context to \(plan.providerName) with my \(plan.title)", isOn: $consent)
                .font(AppFont.scaled(.body).weight(.medium))
                .accessibilityIdentifier("models.planConsent")
            Text("Think sends meeting transcripts, screen text, and dictation requests to "
                 + "\(plan.providerName) when you use those features. Scheduled daily summaries and "
                 + "overnight review also run there without asking each time, including activity titles, "
                 + "meeting evidence, and retained Dream memory. \(plan.providerName)'s terms for your "
                 + "account apply.")
                .workspaceTextRole(.trust)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.quaternary.opacity(0.3), in: RoundedRectangle(cornerRadius: Brand.Radius.row))
    }
}
