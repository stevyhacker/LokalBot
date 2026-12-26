import LokalBotCompanionKit
import LokalBotSync
import SwiftUI

struct MeetingDetailScreen: View {
    let meetingID: String
    let focus: Double?

    @Environment(CompanionSession.self) private var session
    @Environment(AppNavigator.self) private var navigator
    @Environment(\.openWindow) private var openWindow
    @Environment(\.supportsMultipleWindows) private var supportsMultipleWindows
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.horizontalSizeClass) private var sizeClass
    @State private var model: MeetingDetailModel
    @State private var appliedFocus = false
    @State private var renaming = false
    @State private var sharing = false
    @State private var titleDraft = ""
    @State private var headerScrolledAway = false

    init(meetingID: String, focus: Double?) {
        self.meetingID = meetingID
        self.focus = focus
        _model = State(initialValue: MeetingDetailModel(meetingID: meetingID))
    }

    var body: some View {
        @Bindable var model = model
        ScrollViewReader { proxy in
            ScrollView {
                if let meeting = model.meeting {
                    VStack(alignment: .leading, spacing: 18) {
                        MeetingHeader(meeting: meeting)
                        if sizeClass == .compact {
                            tabs.frame(maxWidth: 380, alignment: .leading)
                        }
                        switch model.tab {
                        case .summary: summary(meeting)
                        case .transcript: transcript
                        case .notes: notes(meeting)
                        }
                    }
                    .pageColumn(maxWidth: 860)
                } else if model.loaded {
                    ContentUnavailableView("Meeting not on this device", systemImage: "waveform.circle",
                                           description: Text("It may have been deleted or merged on your computer."))
                        .padding(.top, 80)
                }
            }
            .onScrollGeometryChange(for: Bool.self) { $0.contentOffset.y + $0.contentInsets.top > 48 } action: { _, away in
                headerScrolledAway = away
            }
            .task(id: model.focusedSegment) {
                guard let index = model.focusedSegment else { return }
                try? await Task.sleep(for: .milliseconds(80))
                withAnimation(WorkspaceMotion.animation(.autoScroll, reduceMotion: reduceMotion)) {
                    proxy.scrollTo(Self.segmentID(index), anchor: .center)
                }
            }
        }
        .navigationTitle(headerScrolledAway ? model.meeting?.title ?? "" : "")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar { toolbar }
        .alert("Rename meeting", isPresented: $renaming) {
            TextField("Title", text: $titleDraft)
            Button("Save") {
                let title = titleDraft
                Task {
                    do {
                        try await session.renameMeeting(meetingID, to: title)
                    } catch {
                        session.notice = error.localizedDescription
                    }
                }
            }
            .disabled(titleDraft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || titleDraft == model.meeting?.title)
            Button("Cancel", role: .cancel) {}
        }
        .refreshable { await session.pullToRefresh() }
        .task(id: session.revision) {
            await model.load(session)
            applyFocusOnce()
        }
        .sheet(isPresented: $sharing) {
            if let meeting = model.meeting, meeting.id == meetingID {
                let source = meeting.shareInput(transcript: model.transcript)
                MeetingShareSheet(source: source)
                    .id(source)
                    .presentationDragIndicator(.visible)
            }
        }
        .onChange(of: model.meeting?.id) {
            if model.meeting?.id != meetingID { sharing = false }
        }
        .sheet(item: $model.focusedExcerpt) { citation in
            ExcerptSheet(citation: citation, meeting: model.meeting)
                .presentationDetents([.medium])
        }
    }

    private func applyFocusOnce() {
        guard !appliedFocus else { return }
        appliedFocus = true
        if let focus {
            model.focus(at: focus, citation: model.meeting.flatMap { meeting in
                (meeting.actions.flatMap(\.citations) + meeting.decisions.flatMap(\.citations))
                    .first { $0.start == focus }
            })
        }
        if let tab = navigator.demoMeetingTab.flatMap({ MeetingDetailModel.Tab(rawValue: $0.lowercased()) }) {
            model.tab = tab
            navigator.demoMeetingTab = nil
        }
    }

    private var tabs: some View {
        @Bindable var model = model
        return ToolbarTabs(label: "Meeting content", tabs: MeetingDetailModel.Tab.allCases,
                           selection: $model.tab, title: \.title)
    }

    @ToolbarContentBuilder private var toolbar: some ToolbarContent {
        if sizeClass == .regular, model.meeting != nil {
            ToolbarItem(placement: .principal) { tabs.fixedSize() }
        }
        ToolbarItemGroup(placement: .primaryAction) {
            if let meeting = model.meeting {
                Button {
                    titleDraft = meeting.title
                    renaming = true
                } label: {
                    Label("Rename meeting", systemImage: "pencil")
                }
                .accessibilityIdentifier("meeting.rename")
                Button {
                    sharing = true
                } label: {
                    Label("Share meeting", systemImage: "square.and.arrow.up")
                }
                .disabled(!meeting.canShare(transcript: model.transcript))
                .accessibilityIdentifier("meeting.share")
            }
            if supportsMultipleWindows {
                Button {
                    openWindow(id: MeetingWindow.id, value: meetingID)
                } label: {
                    Label("Open in new window", systemImage: "macwindow.badge.plus")
                }
            }
            Button {
                navigator.ask(about: .init(meetingId: meetingID))
            } label: {
                Label("Ask about this meeting", systemImage: "sparkle.magnifyingglass")
            }
        }
    }

    @ViewBuilder private func summary(_ meeting: Meeting) -> some View {
        VStack(alignment: .leading, spacing: LBTokens.Spacing.sectionSpacing) {
            if let recap = SummaryPresentation.recap(meeting.summaryMarkdown) {
                WorkspaceSection("Recap") {
                    MarkdownText(recap).padding(.vertical, 6)
                }
            }
            WorkspaceSection("Action items") {
                if meeting.actions.isEmpty {
                    EmptyWorkspaceRow("No action items were extracted from this meeting.")
                } else {
                    VStack(spacing: 0) {
                        ForEach(meeting.actions) { action in
                            ActionRowView(action: action, meetingID: meeting.id,
                                          pending: model.pendingActionIDs.contains(action.id), note: action.syncNote,
                                          today: session.today,
                                          evidence: .handle { model.focus(at: $0.start, citation: $0) }) {
                                Task { await model.setStatus(action.status == .done ? .open : .done, for: action, session: session) }
                            }
                            if action.id != meeting.actions.last?.id { Divider() }
                        }
                    }
                }
                if let error = model.actionError {
                    Text(error).workspaceTextRole(.warning).padding(.bottom, 6)
                }
            }
            if !meeting.decisions.isEmpty {
                WorkspaceSection("Decisions") {
                    outcomes(meeting.decisions, icon: "checkmark.circle", tint: LBTokens.Palette.successText)
                }
            }
            if !meeting.openQuestions.isEmpty {
                WorkspaceSection("Open questions") {
                    outcomes(meeting.openQuestions, icon: "questionmark.circle", tint: LBTokens.Palette.attentionText)
                }
            }
        }
    }

    private func outcomes(_ items: [MeetingOutcome], icon: String, tint: Color) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            ForEach(items) { item in
                HStack(alignment: .firstTextBaseline, spacing: 10) {
                    Image(systemName: icon).foregroundStyle(tint).accessibilityHidden(true)
                    Text(item.text)
                        .font(LBTokens.Typography.body)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .fixedSize(horizontal: false, vertical: true)
                    if let citation = item.citations.first {
                        EvidencePill(citation: citation) { model.focus(at: citation.start, citation: citation) }
                    }
                }
                .padding(.vertical, 6)
            }
        }
    }

    static func segmentID(_ index: Int) -> String { "segment-\(index)" }

    @ViewBuilder private var transcript: some View {
        if let transcript = model.transcript, !transcript.segments.isEmpty {
            TranscriptList(transcript: transcript, focused: model.focusedSegment)
        } else {
            WorkspaceSection("Transcript") {
                EmptyWorkspaceRow(model.meeting?.hasTranscript == true
                                  ? "The transcript hasn't synced yet."
                                  : "This meeting's transcript isn't shared with this device.")
            }
        }
    }

    @ViewBuilder private func notes(_ meeting: Meeting) -> some View {
        WorkspaceSection("Your notes") {
            if let notes = meeting.notesMarkdown, !notes.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                MarkdownText(notes).padding(.vertical, 6)
            } else {
                EmptyWorkspaceRow("No notes. Notes you write on your computer show here.")
            }
        }
    }
}

struct MeetingHeader: View {
    let meeting: Meeting

    var body: some View {
        let format = LBFormat.current
        VStack(alignment: .leading, spacing: 8) {
            Text(meeting.title)
                .font(LBTokens.Typography.detailTitle)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityAddTraits(.isHeader)
            Text([format.meetingDate(meeting), LBFormat.meetingDuration(meeting.durationSeconds), meeting.appName]
                .compactMap { $0 }.joined(separator: " · "))
                .font(LBTokens.Typography.secondary)
                .workspaceSupportingForeground()
            if meeting.titlePending == true {
                Label("Waiting for your computer", systemImage: "clock")
                    .font(LBTokens.Typography.secondary)
            } else if meeting.titleSyncFailed == true {
                Text("Your computer couldn’t save the new title. Try renaming the meeting again.")
                    .workspaceTextRole(.warning)
            }
            if !meeting.people.isEmpty || !meeting.projects.isEmpty {
                FlowLayout(spacing: 8, lineSpacing: 12) {
                    ForEach(meeting.people) { person in
                        NavigationLink(value: PersonRoute(id: person.id)) { SubjectChip(person.displayName, kind: .person) }
                    }
                    ForEach(meeting.projects) { project in
                        NavigationLink(value: ProjectRoute(id: project.id)) { SubjectChip(project.name, kind: .project) }
                    }
                }
                .buttonStyle(.plain)
                .padding(.top, 2)
            }
        }
    }
}

struct TranscriptList: View {
    let transcript: Transcript
    let focused: Int?
    @Environment(\.horizontalSizeClass) private var sizeClass
    @ScaledMetric(relativeTo: .subheadline) private var shortStampWidth: CGFloat = 44
    @ScaledMetric(relativeTo: .subheadline) private var longStampWidth: CGFloat = 60

    private var stampWidth: CGFloat {
        (transcript.segments.last?.start ?? 0) >= 3600 ? longStampWidth : shortStampWidth
    }

    var body: some View {
        LazyVStack(alignment: .leading, spacing: 2) {
            ForEach(Array(transcript.segments.enumerated()), id: \.offset) { index, segment in
                let beginsTurn = index == 0 || transcript.segments[index - 1].speaker != segment.speaker
                row(segment, beginsTurn: beginsTurn)
                    .padding(.top, beginsTurn ? 12 : 2)
                    .padding(.bottom, 4)
                    .padding(.horizontal, 6)
                    .background {
                        RoundedRectangle(cornerRadius: 6, style: .continuous)
                            .fill(focused == index ? LBTokens.Palette.accentWash : Color.clear)
                    }
                    .id(MeetingDetailScreen.segmentID(index))
                    .accessibilityElement(children: .combine)
                    .accessibilityLabel(Text(verbatim: "\(segment.speaker), \(LBFormat.stamp(segment.start)): \(segment.text)"))
            }
        }
    }

    @ViewBuilder private func row(_ segment: TranscriptSegment, beginsTurn: Bool) -> some View {
        if sizeClass == .regular {
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                stamp(segment)
                Group {
                    if beginsTurn { speaker(segment) } else { Color.clear }
                }
                .frame(width: 140, alignment: .leading)
                text(segment)
            }
        } else {
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                stamp(segment)
                VStack(alignment: .leading, spacing: 3) {
                    if beginsTurn { speaker(segment) }
                    text(segment)
                }
            }
        }
    }

    private func stamp(_ segment: TranscriptSegment) -> some View {
        Text(LBFormat.stamp(segment.start))
            .font(LBTokens.Typography.timestamp)
            .workspaceSupportingForeground()
            .lineLimit(1)
            .minimumScaleFactor(0.5)
            .frame(width: stampWidth, alignment: .trailing)
    }

    private func speaker(_ segment: TranscriptSegment) -> some View {
        HStack(spacing: 6) {
            Circle().fill(LBTokens.Palette.speaker(at: segment.colorIndex)).frame(width: 7, height: 7)
            Text(segment.speaker)
                .font(LBTokens.Typography.secondary.weight(.semibold))
                .lineLimit(1)
        }
    }

    private func text(_ segment: TranscriptSegment) -> some View {
        Text(segment.text)
            .readingText()
            .frame(maxWidth: .infinity, alignment: .leading)
            .fixedSize(horizontal: false, vertical: true)
            .textSelection(.enabled)
    }
}

struct ExcerptSheet: View {
    let citation: Citation
    let meeting: Meeting?
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            VStack(alignment: .leading, spacing: 14) {
                HStack(spacing: 8) {
                    if let speaker = citation.speaker {
                        Text(speaker).font(LBTokens.Typography.secondary.weight(.semibold))
                    }
                    Text(meeting.map { LBFormat.current.time(in: $0, at: citation.start) } ?? LBFormat.stamp(citation.start))
                        .font(LBTokens.Typography.timestamp)
                        .foregroundStyle(Brand.teal)
                }
                HStack(alignment: .top, spacing: 10) {
                    Capsule().fill(Brand.teal.opacity(0.5)).frame(width: 3)
                    Text("“\(citation.excerpt)”").readingText().fixedSize(horizontal: false, vertical: true)
                }
                Text("This meeting's transcript isn't shared with this device, so only the quoted words are here.")
                    .font(LBTokens.Typography.caption)
                    .workspaceSupportingForeground()
                Spacer(minLength: 0)
            }
            .padding(20)
            .navigationTitle("Evidence")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
            }
        }
    }
}

extension Meeting {
    func canShare(transcript: Transcript?) -> Bool {
        let hasText = [summaryMarkdown, notesMarkdown].contains {
            $0?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
        }
        return hasText || !actions.isEmpty || !decisions.isEmpty || !openQuestions.isEmpty
            || (hasTranscript && transcript?.meetingId == id && transcript?.segments.isEmpty == false)
    }

    func shareInput(transcript: Transcript?) -> MeetingShare {
        let turns = hasTranscript && transcript?.meetingId == id ? transcript?.segments ?? [] : []
        return MeetingShare(
            title: title,
            date: LBFormat.current.meetingDate(self),
            duration: LBFormat.meetingDuration(durationSeconds),
            appName: appName,
            summary: summaryMarkdown,
            decisions: decisions.map(\.text),
            actions: actions.map { action in
                let status: ShareStatus = switch action.status {
                case .open: .open
                case .done: .done
                case .deferred: .deferred
                }
                let owner = action.ownerUnclear ? nil : action.owner
                return ShareAction(text: action.text, owner: action.ownerIsUser ? "Me" : owner,
                                   due: action.dueDate ?? action.dueText, status: status)
            },
            openQuestions: openQuestions.map(\.text),
            notes: notesMarkdown,
            transcript: turns.map { ShareTurn(start: $0.start, speaker: $0.speaker, text: $0.text) })
    }
}
