import SwiftUI

struct LiveMeetingDetailView: View {
    @EnvironmentObject var app: AppState
    let meeting: Meeting
    @ObservedObject var transcriber: LiveMeetingTranscriber

    @State private var notes = ""
    @State private var followingLive = true
    @State private var userIsScrolling = false
    @State private var notesSaveState = "Saved on this Mac"
    @State private var notesLoaded = false
    @State private var saveTask: Task<Void, Never>?

    private var folder: URL { meeting.folderURL(in: app.storage) }
    private var usesMuse: Bool {
        transcriber.state == .off ? MuseLiveText.unavailableReason(app.settings) == nil : transcriber.engine == .muse
    }
    private var showsLiveRadar: Bool {
        app.settings.liveRadarEnabled
            || (app.meetingRadar.meetingID == meeting.id && (app.meetingRadar.isActive || !app.meetingRadar.items.isEmpty))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            header

            if showsLiveRadar {
                HSplitView {
                    MeetingRadarPanel(radar: app.meetingRadar, meeting: meeting)
                        .frame(minWidth: 420, idealWidth: 760, maxWidth: .infinity, maxHeight: .infinity)
                        .layoutPriority(1)
                        .splitPaneAccessibilityLabel("Live radar")
                    VSplitView {
                        transcriptColumn
                            .frame(minHeight: 180, maxHeight: .infinity)
                            .splitPaneAccessibilityLabel("Live transcript")
                        notesColumn
                            .frame(minHeight: 120, idealHeight: 200, maxHeight: .infinity)
                            .padding(.top, 10)
                            .splitPaneAccessibilityLabel("Meeting notes")
                    }
                    .padding(.leading, 12)
                    .frame(minWidth: 300, idealWidth: 400, maxWidth: 560, maxHeight: .infinity)
                }
                .splitStructureDirection()
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                HSplitView {
                    transcriptColumn
                        .frame(minWidth: 300, idealWidth: 480, maxWidth: .infinity, maxHeight: .infinity)
                        .padding(.trailing, 12)
                        .splitPaneAccessibilityLabel("Live transcript")
                    notesColumn
                        .frame(minWidth: 300, idealWidth: 440, maxWidth: .infinity, maxHeight: .infinity)
                        .padding(.leading, 12)
                        .splitPaneAccessibilityLabel("Meeting notes")
                }
                .splitStructureDirection()
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .padding(.horizontal, LBTokens.Metric.detailPadding)
        .padding(.top, 8)
        .padding(.bottom, 20)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .navigationTitle(meeting.displayTitle)
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                Button { app.stopRecording() } label: {
                    Label("Stop Recording", systemImage: "stop.circle.fill")
                        .labelStyle(.titleAndIcon)
                        .foregroundStyle(LBTokens.Palette.recordingText)
                }
                .tint(.red)
                .accessibilityIdentifier("live.stop")
            }
        }
        .onAppear {
            loadNotes()
        }
        .onDisappear {
            saveTask?.cancel()
            saveNotes()
        }
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text(meeting.title).font(.scaled(.largeTitle).bold())
                .accessibilityIdentifier("live.title")
            HStack(spacing: 6) {
                HStack(spacing: 6) {
                    StatusDot(color: Brand.recording, size: 7, pulses: true)
                    Text("Recording").font(.scaled(.callout))
                    LiveWaveform(barCount: 5, barWidth: 2.5, maxHeight: 10)
                    MeetingRecordingTimerText(recording: app.recording)
                        .font(.scaled(.caption).monospacedDigit())
                        .foregroundStyle(.secondary)
                }
                .padding(.horizontal, 10).padding(.vertical, 5)
                .lbStatusSurface(.red)
                BrandChip(icon: "calendar",
                          text: meeting.startedAt.formatted(date: .omitted, time: .shortened))
                BrandChip(icon: "video", text: meeting.appName)
                BrandChip(icon: meeting.hasSystemTrack ? "speaker.wave.2.fill" : "exclamationmark.triangle.fill",
                          text: meeting.hasSystemTrack ? "Mic + system" : "Mic only")
                    .help(meeting.hasSystemTrack ? "" : "Only your microphone is being recorded.")
            }
            RecordingHealthStrip(recording: app.recording)
        }
    }

    private var previewControls: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                switch transcriber.state {
                case .running:
                    Button("Pause Preview") { transcriber.pause() }
                        .accessibilityIdentifier("live.pausePreview")
                case .paused:
                    Button("Resume Preview") { transcriber.activate() }
                        .accessibilityIdentifier("live.resumePreview")
                case .failed:
                    Button("Retry Preview") { transcriber.activate() }
                        .accessibilityIdentifier("live.retryPreview")
                case .off:
                    Button("Start Live Transcript Preview") { transcriber.activate() }
                        .accessibilityIdentifier("live.startPreview")
                    if !usesMuse {
                        Button("From Beginning") { transcriber.activate(from: .beginning) }
                            .accessibilityIdentifier("live.previewFromBeginning")
                    }
                }
                if usesMuse {
                    BrandChip(icon: "waveform", text: MuseLiveText.displayName, size: .compact)
                        .help("Fast live text is on: meeting audio streams to api.meta.ai while the preview runs.")
                }
            }
            .buttonStyle(.bordered)
            if transcriber.state == .off {
                Text(usesMuse
                     ? "Preview streams meeting audio to Muse from now on. The full transcript is still made on this Mac after the meeting."
                     : "Preview starts with the latest 12 seconds. The full transcript covers the whole recording.")
                    .workspaceTextRole(.supporting)
            } else if transcriber.state == .paused {
                Text("Preview paused. Recording continues; resume picks up where you left off.")
                    .workspaceTextRole(.supporting)
            } else if let start = transcriber.previewStartTime, start > 0 {
                Text("Preview starts at \(Self.timestamp(start)). Earlier audio remains in the full recording.")
                    .workspaceTextRole(.supporting)
            }
        }
    }

    private var transcriptColumn: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("Live Transcript").font(.scaled(.headline))
            previewControls
            if let error = transcriber.errorMessage, !transcriber.lines.isEmpty {
                Label(error, systemImage: "exclamationmark.triangle")
                    .font(.scaled(.callout)).foregroundStyle(Brand.error)
                    .accessibilityIdentifier("live.previewError")
            }
            transcript
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .lbGroupedSurface()
            Text("Preview — the full transcript and summary arrive after the meeting.")
                .font(.scaled(.caption2))
                .foregroundStyle(.tertiary)
        }
    }

    private var transcript: some View {
        Group {
            if transcriber.lines.isEmpty && transcriber.partials.isEmpty {
                Group {
                    switch transcriber.state {
                    case .off:
                        ContentUnavailableView("Preview is off", systemImage: "text.bubble",
                                               description: Text("Start live transcript preview to read along. Recording continues independently."))
                    case .paused:
                        ContentUnavailableView("Preview paused", systemImage: "pause.circle",
                                               description: Text("Resume preview when you want to read along. Recording continues."))
                    case .failed(let message):
                        ContentUnavailableView("Preview interrupted", systemImage: "exclamationmark.triangle",
                                               description: Text(message))
                            .accessibilityIdentifier("live.previewError")
                    case .running:
                        LoadingStateLabel(
                            transcriber.statusMessage ?? "Listening…",
                            font: .scaled(.callout))
                    }
                }
                .multilineTextAlignment(.center)
                .padding(.horizontal)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                ScrollViewReader { proxy in
                    ScrollView {
                        LazyVStack(alignment: .leading, spacing: 6) {
                            ForEach(transcriber.lines) { line in
                                lineView(line).id(line.id)
                            }
                            ForEach(transcriber.partials) { line in
                                lineView(line).opacity(0.6)
                            }
                            Color.clear.frame(height: 1).id(Self.liveEdge)
                        }
                        .padding(12)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .onScrollGeometryChange(for: Bool.self) {
                        $0.contentSize.height - $0.visibleRect.maxY < 80
                    } action: { _, nearEnd in
                        if userIsScrolling { followingLive = nearEnd }
                    }
                    .onScrollPhaseChange { _, phase in
                        switch phase {
                        case .tracking, .interacting, .decelerating: userIsScrolling = true
                        default: userIsScrolling = false
                        }
                    }
                    .overlay(alignment: .bottomTrailing) {
                        if !followingLive {
                            Button("Follow Live") {
                                followingLive = true
                                if let last = transcriber.lines.last { proxy.scrollTo(last.id, anchor: .bottom) }
                            }.buttonStyle(.bordered).padding(8)
                        }
                    }
                    .onChange(of: transcriber.lines.last?.id) {
                        if followingLive { proxy.scrollTo(Self.liveEdge, anchor: .bottom) }
                    }
                    .onChange(of: transcriber.partials.map(\.text)) {
                        if followingLive { proxy.scrollTo(Self.liveEdge, anchor: .bottom) }
                    }
                    .onAppear {
                        if let last = transcriber.lines.last {
                            proxy.scrollTo(last.id, anchor: .bottom)
                        }
                    }
                }
            }
        }
    }

    private static let liveEdge = "live-edge"

    private func lineView(_ line: LiveMeetingTranscriber.Line) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            Text(Self.timestamp(line.time))
                .font(.scaled(.callout).monospacedDigit())
                .foregroundStyle(LBTokens.Palette.accentText)
            Text(line.speaker == "local" || line.speaker == "me" ? "Me" : "Remote speaker")
                .font(.scaled(.caption).weight(.semibold))
                .foregroundStyle(.secondary)
            Text(line.text)
                .font(LBTokens.Typography.reading)
                .textSelection(.enabled)
        }
    }

    private var notesColumn: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("Meeting Notes").font(.scaled(.headline))
            TextEditor(text: $notes)
                .font(.scaled(.callout))
                .scrollContentBackground(.hidden)
                .padding(6)
                .lbGroupedSurface()
                .accessibilityLabel("Live meeting notes")
                .accessibilityIdentifier("live.notes")
                .onChange(of: notes) { scheduleSave() }
            Text(notesSaveState)
                .font(AppFont.scaled(.callout))
                .foregroundStyle(notesSaveState.hasPrefix("Not saved:") ? Brand.error : .secondary)
        }
    }

    private static func timestamp(_ time: TimeInterval) -> String {
        let total = max(0, Int(time))
        return String(format: "%d:%02d", total / 60, total % 60)
    }

    private func loadNotes() {
        guard !notesLoaded else { return }
        notesLoaded = true
        notes = app.meetingNoteDrafts[meeting.id] ?? MeetingNotes.load(from: folder) ?? ""
    }

    private func scheduleSave() {
        notesSaveState = "Saving…"
        app.meetingNoteDrafts[meeting.id] = notes
        saveTask?.cancel()
        saveTask = Task {
            try? await Task.sleep(for: .milliseconds(600))
            guard !Task.isCancelled else { return }
            saveNotes()
        }
    }

    private func saveNotes() {
        guard notesLoaded else { return }
        do {
            try MeetingNotes.writeChecked(notes, to: folder)
            notesSaveState = "Saved on this Mac"
            app.meetingNoteDrafts.removeValue(forKey: meeting.id)
        } catch {
            notesSaveState = "Not saved: \(error.localizedDescription)"
        }
    }
}
