import LokalBotCompanionKit
import SwiftUI

struct WelcomeScreen: View {
    @Environment(CompanionSession.self) private var session
    @Environment(AppNavigator.self) private var navigator
    @Environment(RecordingModel.self) private var recording
    @State private var showingPairing = false
    @State private var error: String?

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 26) {
                HeldRecordingsNotice()
                Image("LokalBotMark")
                    .resizable()
                    .frame(width: 72, height: 72)
                    .clipShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 10) {
                    Text("Your work memory, on the go")
                        .font(LBTokens.Typography.pageTitle)
                        .fixedSize(horizontal: false, vertical: true)
                    Text("Record meetings privately right away, or pair with LokalBot on Mac, Windows, or Linux to read your meetings, action items, Timeline, and Day Digests.")
                        .font(LBTokens.Typography.body)
                        .fixedSize(horizontal: false, vertical: true)
                }
                VStack(alignment: .leading, spacing: 14) {
                    point("mic", "Record offline right now",
                          "Recordings stay on this device until you pair.")
                    point("lock.shield", "Only between your devices",
                          "Your computer sends its shared library straight to this device, end-to-end encrypted. LokalBot runs no server.")
                    point("wifi", "On your Wi-Fi or Tailscale",
                          "Syncs when both are on the same network, or from anywhere with Tailscale on both.")
                }
                VStack(spacing: 10) {
                    Button {
                        Task { await recording.begin() }
                    } label: {
                        Label(recording.isActive ? "Return to recording" : "Record a meeting",
                              systemImage: recording.isActive ? "record.circle.fill" : "mic")
                            .frame(maxWidth: .infinity)
                    }
                    .primaryActionButton()
                    .controlSize(.large)
                    Button {
                        showingPairing = true
                    } label: {
                        Label("Pair with your computer", systemImage: "qrcode.viewfinder")
                            .frame(maxWidth: .infinity)
                    }
                    .buttonStyle(.bordered)
                    .controlSize(.large)
                    Button {
                        Task {
                            do {
                                try await session.showSampleLibrary()
                            } catch {
                                self.error = error.localizedDescription
                            }
                        }
                    } label: {
                        Text("Try it without a computer").frame(maxWidth: .infinity)
                    }
                    .buttonStyle(.bordered)
                    .controlSize(.large)
                    DictationButton()
                    PhoneTranscriptButton()
                    if let error {
                        Text(error).workspaceTextRole(.warning)
                    }
                }
                Text("On Mac, Windows, or Linux, open LokalBot Settings > Phones & tablets > Add a device to show the pairing code.")
                    .font(LBTokens.Typography.caption)
                    .workspaceSupportingForeground()
            }
            .padding(28)
            .frame(maxWidth: 520, alignment: .leading)
            .frame(maxWidth: .infinity)
            .padding(.top, 24)
        }
        .sheet(isPresented: $showingPairing) { PairingScreen(initialLink: navigator.demoPairingLink) }
        .task(id: navigator.demoPairingLink) { if navigator.demoPairingLink != nil { showingPairing = true } }
    }

    private func point(_ icon: String, _ title: LocalizedStringKey, _ detail: LocalizedStringKey) -> some View {
        HStack(alignment: .top, spacing: 12) {
            IconTile(systemImage: icon, size: 34)
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(LBTokens.Typography.body.weight(.semibold))
                Text(detail).font(LBTokens.Typography.secondary).workspaceSupportingForeground()
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .accessibilityElement(children: .combine)
    }
}
