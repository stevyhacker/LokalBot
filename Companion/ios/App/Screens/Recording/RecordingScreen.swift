import LokalBotCompanionKit
import SwiftUI
import UIKit

struct RecordingScreen: View {
    @Environment(RecordingModel.self) private var recording
    @Environment(CompanionSession.self) private var session
    @State private var confirmingDiscard = false

    var body: some View {
        NavigationStack {
            Group {
                if recording.microphoneDenied {
                    microphoneDenied
                } else {
                    content
                }
            }
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                if !recording.isActive {
                    ToolbarItem(placement: .cancellationAction) {
                        Button("Close") { recording.isPresented = false }
                    }
                }
            }
        }
        .interactiveDismissDisabled(recording.isActive)
        .task { await QueuedAnswerNotification.requestPermission() }
    }

    private var microphoneDenied: some View {
        ContentUnavailableView {
            Label("Microphone access is off", systemImage: "mic.slash")
        } description: {
            Text("LokalBot needs the microphone to record meetings. Turn it on in Settings.")
        } actions: {
            if let url = URL(string: UIApplication.openSettingsURLString) {
                Link("Open settings", destination: url).primaryActionButton()
            }
        }
    }

    private var content: some View {
        @Bindable var recording = recording
        return ScrollView {
            VStack(spacing: 24) {
                statusLine
                TimelineView(.periodic(from: .now, by: 0.1)) { _ in
                    VStack(spacing: 18) {
                        Text(LBFormat.stamp(recording.elapsed))
                            .font(.system(size: 64, weight: .light, design: .rounded).monospacedDigit())
                            .accessibilityLabel("Recorded \(LBFormat.meetingDuration(recording.elapsed))")
                        LevelMeter(level: recording.phase == .recording ? recording.level : 0)
                            .frame(height: 44)
                            .accessibilityHidden(true)
                    }
                }
                TextField("Name this recording (optional)", text: $recording.title)
                    .textFieldStyle(.roundedBorder)
                    .submitLabel(.done)
                VStack(spacing: 8) {
                    Text("Let everyone know you're recording.")
                    if session.mode != .paired {
                        Text("Recordings stay on this device until you pair.")
                    } else if let manifest = session.manifest, manifest.recordingsEnabled != true {
                        Text("\(session.macName) isn't set to accept recordings yet. This one stays on this device until it is.")
                    }
                    if let message = recording.errorMessage {
                        Text(message).foregroundStyle(LBTokens.Palette.attentionText)
                    }
                }
                .font(LBTokens.Typography.secondary)
                .foregroundStyle(LBTokens.Palette.supporting)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
                actions
            }
            .padding(24)
            .frame(maxWidth: 480)
            .frame(maxWidth: .infinity)
        }
        .confirmationDialog("Discard this recording?", isPresented: $confirmingDiscard, titleVisibility: .visible) {
            Button("Discard recording", role: .destructive) { Task { await recording.discard() } }
        } message: {
            Text("It hasn't been sent anywhere, so it can't be recovered.")
        }
    }

    @ViewBuilder private var statusLine: some View {
        switch recording.phase {
        case .recording:
            Label("Recording", systemImage: "circle.fill")
                .foregroundStyle(LBTokens.Palette.recordingText)
                .font(LBTokens.Typography.body.weight(.semibold))
        case .interrupted:
            Label("Paused while another app uses the microphone", systemImage: "pause.circle")
                .foregroundStyle(LBTokens.Palette.attentionText)
                .font(LBTokens.Typography.secondary.weight(.semibold))
                .multilineTextAlignment(.center)
        case .idle:
            EmptyView()
        }
    }

    @ViewBuilder private var actions: some View {
        VStack(spacing: 12) {
            if recording.phase == .interrupted {
                Button {
                    recording.resume()
                } label: {
                    Label("Resume", systemImage: "mic").frame(maxWidth: .infinity)
                }
                .primaryActionButton()
                .controlSize(.large)
            }
            if recording.isActive {
                Button {
                    Task { await recording.stop() }
                } label: {
                    Label(session.mode == .paired ? "Stop and send" : "Stop and save", systemImage: "stop.fill").frame(maxWidth: .infinity)
                }
                .buttonStyle(.borderedProminent)
                .tint(LBTokens.Palette.recordingFill)
                .controlSize(.large)
                Button(role: .destructive) {
                    confirmingDiscard = true
                } label: {
                    Text("Discard").foregroundStyle(LBTokens.Palette.recordingText).frame(minWidth: 88, minHeight: 44)
                }
                .padding(.top, 20)
            }
        }
    }
}

private struct LevelMeter: View {
    let level: Float
    private let bars = 24

    var body: some View {
        GeometryReader { proxy in
            HStack(alignment: .center, spacing: 4) {
                ForEach(0..<bars, id: \.self) { index in
                    let edge = 1 - abs(Double(index) - Double(bars - 1) / 2) / (Double(bars) / 2)
                    let height = max(4, proxy.size.height * Double(level) * (0.35 + 0.65 * edge))
                    RoundedRectangle(cornerRadius: 2)
                        .fill(level > 0 ? Brand.tealFill : LBTokens.Palette.supporting.opacity(0.3))
                        .frame(height: height)
                        .frame(maxWidth: .infinity)
                }
            }
            .frame(maxHeight: .infinity)
            .animation(.linear(duration: 0.1), value: level)
        }
    }
}

struct RecordToolbarItem: ToolbarContent {
    @Environment(CompanionSession.self) private var session
    @Environment(RecordingModel.self) private var recording

    var body: some ToolbarContent {
        ToolbarItem(placement: .primaryAction) {
            if session.mode != .loading {
                Button {
                    Task { await recording.begin() }
                } label: {
                    Label(recording.isActive ? "Recording" : "Record",
                          systemImage: recording.isActive ? "record.circle.fill" : "mic")
                }
                .tint(recording.isActive ? LBTokens.Palette.recording : nil)
            }
        }
    }
}

struct HeldRecordingsNotice: View {
    @Environment(CompanionSession.self) private var session
    @State private var confirmingDeleteAll = false
    @State private var deletingItem: RecordingItem?

    private let format = LBFormat.current

    var body: some View {
        let held = session.recordings.filter(\.isOnlyCopy)
        if !held.isEmpty {
            VStack(alignment: .leading, spacing: 10) {
                Text("\(held.count) recordings on this device")
                    .font(LBTokens.Typography.body.weight(.semibold))
                Text("Recordings stay on this device until you pair.")
                    .font(LBTokens.Typography.secondary)
                    .workspaceSupportingForeground()
                    .fixedSize(horizontal: false, vertical: true)
                VStack(spacing: 8) {
                    ForEach(held) { item in
                        HStack(alignment: .center, spacing: 10) {
                            Image(systemName: "waveform.circle")
                                .foregroundStyle(LBTokens.Palette.supporting)
                                .accessibilityHidden(true)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(item.displayTitle)
                                    .font(LBTokens.Typography.secondary.weight(.semibold))
                                    .lineLimit(1)
                                Text(metadata(for: item))
                                    .font(LBTokens.Typography.caption)
                                    .workspaceSupportingForeground()
                                    .lineLimit(1)
                            }
                            Spacer(minLength: 8)
                            if item.state != .recording {
                                Button(role: .destructive) {
                                    deletingItem = item
                                } label: {
                                    Image(systemName: "trash")
                                        .font(LBTokens.Typography.secondary)
                                }
                                .buttonStyle(.borderless)
                                .accessibilityLabel("Delete \(item.displayTitle)")
                            }
                        }
                        if item.canTranscribe {
                            PhoneTranscriptButton(recording: item)
                        }
                        if item.id != held.last?.id {
                            Divider()
                        }
                    }
                }
                .padding(.top, 2)
                if held.count > 1 {
                    Button("Delete all", role: .destructive) { confirmingDeleteAll = true }
                        .font(LBTokens.Typography.secondary)
                }
            }
            .padding(14)
            .frame(maxWidth: .infinity, alignment: .leading)
            .lbGroupedSurface()
            .confirmationDialog("Delete this recording?",
                                isPresented: Binding(get: { deletingItem != nil }, set: { if !$0 { deletingItem = nil } }),
                                titleVisibility: .visible, presenting: deletingItem) { item in
                Button("Delete recording", role: .destructive) {
                    Task { await session.discardRecording(id: item.id) }
                }
            } message: { _ in
                Text("It hasn't reached a computer, so it can't be recovered.")
            }
            .confirmationDialog("Delete all \(held.count) recordings?",
                                isPresented: $confirmingDeleteAll, titleVisibility: .visible) {
                Button("Delete all", role: .destructive) {
                    Task { for item in held where item.state != .recording { await session.discardRecording(id: item.id) } }
                }
            } message: {
                Text("They haven't reached a computer, so they can't be recovered.")
            }
        }
    }

    private func metadata(for item: RecordingItem) -> String {
        let day = DayKey(item.startedAt)
        let dayPart = format.dayTitle(day, today: session.today)
        let timePart = format.time(item.startedAt)
        let durationPart = item.durationSeconds.map(LBFormat.meetingDuration)
        return [dayPart, timePart, durationPart].compactMap { $0 }.joined(separator: " · ")
    }
}

private extension RecordingItem {
    var canTranscribe: Bool { (state == .waiting || state == .failed) && !filePath.isEmpty }

    var displayTitle: String { title.isEmpty ? String(localized: "recording.noun", defaultValue: "Recording") : title }
}

struct DeviceRecordingsSection: View {
    @Environment(CompanionSession.self) private var session
    @State private var discarding: RecordingItem?
    @State private var renaming: RecordingItem?
    @State private var name = ""

    var body: some View {
        if !session.recordings.isEmpty {
            Section {
                ForEach(session.recordings) { item in
                    RecordingRow(item: item, progress: item.state == .waiting ? session.uploadProgress[item.id] : nil)
                        .swipeActions(edge: .trailing) {
                            if item.state != .recording {
                                Button(role: .destructive) {
                                    discarding = item
                                } label: {
                                    Label("Delete", systemImage: "trash")
                                }
                            }
                        }
                        .contextMenu { menu(for: item) }
                    if item.canTranscribe && session.uploadProgress[item.id] == nil {
                        PhoneTranscriptButton(recording: item)
                    }
                }
            } header: {
                SectionHeader("From this device")
            }
            .confirmationDialog("Delete this recording?", isPresented: Binding(get: { discarding != nil }, set: { if !$0 { discarding = nil } }),
                                titleVisibility: .visible, presenting: discarding) { item in
                Button("Delete recording", role: .destructive) { Task { await session.discardRecording(id: item.id) } }
            } message: { item in
                if session.mode != .paired {
                    Text("It hasn't reached a computer, so deleting it can't be undone.")
                } else {
                    Text(item.isOnlyCopy ? "It hasn't reached \(session.macName), so it can't be recovered."
                         : "\(session.macName) keeps its copy.")
                }
            }
            .alert("Name this recording", isPresented: Binding(get: { renaming != nil }, set: { if !$0 { renaming = nil } }),
                   presenting: renaming) { item in
                TextField("Name", text: $name)
                Button("Save") {
                    Task {
                        try? await session.store.setRecordingTitle(id: item.id, title: name)
                        await session.recordingsDidChange()
                    }
                }
                Button("Cancel", role: .cancel) {}
            }
        }
    }

    @ViewBuilder private func menu(for item: RecordingItem) -> some View {
        if item.state == .waiting || item.state == .failed {
            Button {
                name = item.title
                renaming = item
            } label: {
                Label("Rename", systemImage: "pencil")
            }
        }
        if item.state == .failed {
            Button {
                Task { await session.retryRecording(id: item.id) }
            } label: {
                Label("Try again", systemImage: "arrow.clockwise")
            }
        }
        if item.state != .recording {
            Button(role: .destructive) {
                discarding = item
            } label: {
                Label("Delete", systemImage: "trash")
            }
        }
    }
}

struct RecordingRow: View {
    @Environment(CompanionSession.self) private var session
    @Environment(RecordingModel.self) private var recording
    let item: RecordingItem
    let progress: Double?

    private var needsAttention: Bool {
        item.state == .failed || (item.state == .waiting && progress == nil && session.mode == .paired && item.message != nil)
    }

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            Image(systemName: icon)
                .foregroundStyle(needsAttention ? LBTokens.Palette.attentionText
                                 : item.state == .recording ? LBTokens.Palette.recording : LBTokens.Palette.supporting)
                .frame(width: 20)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 3) {
                Text(item.displayTitle)
                    .font(LBTokens.Typography.body.weight(.semibold))
                    .lineLimit(2)
                Text(detail)
                    .font(LBTokens.Typography.secondary)
                    .foregroundStyle(LBTokens.Palette.supporting)
                    .lineLimit(1)
                Text(stateText)
                    .font(LBTokens.Typography.caption)
                    .foregroundStyle(needsAttention ? LBTokens.Palette.attentionText : LBTokens.Palette.supporting)
                    .fixedSize(horizontal: false, vertical: true)
                if let progress {
                    ProgressView(value: progress).tint(Brand.tealFill)
                }
                if item.state == .failed {
                    Button("Try again") { Task { await session.retryRecording(id: item.id) } }
                        .font(LBTokens.Typography.secondary)
                        .buttonStyle(.workspaceLink)
                        .padding(.vertical, 6)
                }
            }
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .combine)
    }

    private var icon: String {
        switch item.state {
        case .recording: "record.circle"
        case .waiting: needsAttention ? "exclamationmark.triangle" : "clock"
        case .failed: "exclamationmark.triangle"
        case .uploaded: "checkmark.circle"
        }
    }

    private var detail: String {
        let format = LBFormat.current
        return ([format.time(item.startedAt), item.durationSeconds.map(LBFormat.meetingDuration)]
            .compactMap { $0 }).joined(separator: " · ")
    }

    private var stateText: String {
        switch item.state {
        case .recording:
            return String(localized: "Recording")
        case .waiting:
            if session.mode != .paired {
                return String(localized: "Recordings stay on this device until you pair.")
            }
            if let progress { return String(localized: "Sending… \(progress.formatted(.percent.precision(.fractionLength(0))))") }
            return item.message ?? String(localized: "Waiting for \(session.macName)")
        case .failed:
            return item.message ?? String(localized: "\(session.macName) couldn't use this recording.")
        case .uploaded:
            return String(localized: "Processing on \(session.macName)")
        }
    }
}
