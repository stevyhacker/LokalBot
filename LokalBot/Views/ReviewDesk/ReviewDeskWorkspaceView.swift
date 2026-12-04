import AppKit
import SwiftUI
import UniformTypeIdentifiers

enum ReviewDeskQueueTab: String, CaseIterable, Identifiable {
    case all
    case plans
    case results
    case followUps
    case archive

    var id: String { rawValue }

    var label: String {
        switch self {
        case .all: "All"
        case .plans: "Plans"
        case .results: "Results"
        case .followUps: "Follow-ups"
        case .archive: "Archive"
        }
    }
}

struct ReviewDeskWorkspaceView: View {
    @EnvironmentObject private var app: AppState
    @State private var tab: ReviewDeskQueueTab = .all
    @State private var query: String = ""
    @State private var showingSubmitLog: Bool = false

    private var desk: ReviewDeskController { app.reviewDesk }

    private var filteredDocuments: [ReviewDocumentRecord] {
        let q = query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return desk.documents.filter { rec in
            switch tab {
            case .all:
                if rec.document.status == .archived { return false }
            case .plans:
                if rec.document.status == .archived || rec.document.kind != .plan { return false }
            case .results:
                if rec.document.status == .archived || rec.document.kind != .result { return false }
            case .followUps:
                return false
            case .archive:
                if rec.document.status != .archived { return false }
            }
            guard !q.isEmpty else { return true }
            return rec.document.title.lowercased().contains(q)
                || rec.document.sourceLabel.lowercased().contains(q)
                || rec.currentRevision.shortHash.lowercased().contains(q)
        }
    }

    static func visibleFollowUps(
        _ items: [ReviewFollowUp],
        tab: ReviewDeskQueueTab,
        query: String
    ) -> [ReviewFollowUp] {
        let q = query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return items.filter { item in
            switch tab {
            case .all, .followUps:
                guard item.status != .dismissed else { return false }
            case .archive:
                guard item.status == .dismissed else { return false }
            case .plans, .results:
                return false
            }
            guard !q.isEmpty else { return true }
            return item.title.lowercased().contains(q)
                || item.reason.lowercased().contains(q)
                || item.sourceLabel.lowercased().contains(q)
                || item.excerpt.lowercased().contains(q)
        }
    }

    private var filteredFollowUps: [ReviewFollowUp] {
        Self.visibleFollowUps(desk.followUps, tab: tab, query: query)
    }

    private var selectedDocument: ReviewDocumentRecord? {
        guard let id = desk.selectedDocumentID else { return nil }
        return desk.documents.first { $0.document.id == id }
    }

    private var selectedFollowUp: ReviewFollowUp? {
        guard let id = desk.selectedFollowUpID else { return nil }
        return desk.followUps.first { $0.id == id }
    }

    var body: some View {
        VStack(spacing: 0) {
            summaryHeader
            Divider()
            HSplitView {
                queuePane
                    .frame(minWidth: 280, idealWidth: 320, maxWidth: 400)
                    .splitPaneAccessibilityLabel("Review queue", autosaveName: "LokalBot.reviewDesk", initialWidth: 320)
                detailPane
                    .frame(minWidth: 440, maxWidth: .infinity, maxHeight: .infinity)
                    .splitPaneAccessibilityLabel("Review reader")
            }
            .detailSplitMinimumWidth([280, 440])
        }
        .onAppear { desk.reload() }
        .sheet(isPresented: $showingSubmitLog) {
            submitLogSheet
        }
    }

    private var summaryHeader: some View {
        HStack(spacing: 14) {
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 8) {
                    Text("Review Desk")
                        .font(.scaled(.title3).weight(.semibold))
                    Text("Experimental")
                        .font(.scaled(.caption2).weight(.semibold))
                        .foregroundStyle(Brand.teal)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(Brand.teal.opacity(0.14), in: Capsule())
                }
                Text("Plans awaiting sign-off, results to check, and open follow-ups.")
                    .font(.scaled(.caption))
                    .foregroundStyle(.secondary)
            }

            Spacer(minLength: 8)

            summaryCounter(count: desk.summaryCounts.plansAwaitingSignOff, label: "Plans") {
                tab = .plans
            }
            summaryCounter(count: desk.summaryCounts.resultsToCheck, label: "Results") {
                tab = .results
            }
            summaryCounter(count: desk.summaryCounts.openFollowUps, label: "Follow-ups") {
                tab = .followUps
            }

            Divider().frame(height: 22)

            Button {
                importFileFromPanel()
            } label: {
                Label("Import File", systemImage: "doc.badge.plus")
            }
            .buttonStyle(.bordered)
            .controlSize(.small)

            Button {
                importAnnotatedPDFFromPanel()
            } label: {
                Label("Import Marked PDF", systemImage: "square.and.arrow.down")
            }
            .buttonStyle(.bordered)
            .controlSize(.small)

            Button {
                app.scanReviewDeskFollowUps()
            } label: {
                if desk.isScanningFollowUps {
                    ProgressView().controlSize(.small)
                } else {
                    Label("Scan Follow-ups", systemImage: "sparkle.magnifyingglass")
                }
            }
            .buttonStyle(.bordered)
            .controlSize(.small)
            .disabled(desk.isScanningFollowUps)

            Button {
                showingSubmitLog = true
            } label: {
                Image(systemName: "list.bullet.rectangle")
            }
            .buttonStyle(.bordered)
            .controlSize(.small)
            .help("Agent submission log")
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
    }

    private func summaryCounter(count: Int, label: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 5) {
                Text(count, format: .number)
                    .font(.scaled(.callout).monospacedDigit().weight(.bold))
                    .foregroundStyle(count > 0 ? Brand.teal : .secondary)
                Text(LocalizedStringKey(label))
                    .font(.scaled(.caption))
                    .foregroundStyle(.secondary)
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 4)
            .background(Color.secondary.opacity(0.08), in: Capsule())
        }
        .buttonStyle(.plain)
    }

    private var queuePane: some View {
        VStack(spacing: 0) {
            VStack(spacing: 8) {
                HStack(spacing: 6) {
                    Image(systemName: "magnifyingglass")
                        .foregroundStyle(.secondary)
                    TextField("Find a plan, result, or follow-up", text: $query)
                        .textFieldStyle(.plain)
                        .font(.scaled(.body))
                        .accessibilityIdentifier("reviewDesk.search")
                    if !query.isEmpty {
                        Button { query = "" } label: {
                            Image(systemName: "xmark.circle.fill").foregroundStyle(.secondary)
                        }
                        .buttonStyle(.plain)
                    }
                }
                .padding(.horizontal, 8)
                .padding(.vertical, 6)
                .background(Color.secondary.opacity(0.09), in: RoundedRectangle(cornerRadius: 7))

                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 4) {
                        ForEach(ReviewDeskQueueTab.allCases) { item in
                            Button {
                                tab = item
                            } label: {
                                Text(LocalizedStringKey(item.label))
                                    .font(.scaled(.caption).weight(tab == item ? .semibold : .regular))
                                    .foregroundStyle(tab == item ? Color.white : Color.primary)
                                    .padding(.horizontal, 9)
                                    .padding(.vertical, 4)
                                    .background(
                                        tab == item ? LBTokens.Palette.accentFill : LBTokens.Palette.quietFill,
                                        in: Capsule())
                            }
                            .buttonStyle(.plain)
                            .accessibilityIdentifier("reviewDesk.tab.\(item.rawValue)")
                        }
                    }
                }
            }
            .padding(10)
            Divider()

            if let notice = desk.lastActionNotice {
                HStack {
                    Text(verbatim: notice)
                        .font(.scaled(.caption))
                        .foregroundStyle(.secondary)
                    Spacer(minLength: 0)
                    Button {
                        desk.lastActionNotice = nil
                    } label: {
                        Image(systemName: "xmark").font(.system(size: 10))
                    }
                    .buttonStyle(.plain)
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 6)
                .background(Brand.teal.opacity(0.08))
                Divider()
            }

            List {
                if tab == .followUps {
                    ForEach(filteredFollowUps) { item in
                        followUpRow(item)
                            .contentShape(Rectangle())
                            .onTapGesture {
                                desk.selectedFollowUpID = item.id
                                desk.selectedDocumentID = nil
                                desk.selectedRevisionHash = nil
                            }
                            .listRowBackground(
                                desk.selectedFollowUpID == item.id
                                    ? Brand.teal.opacity(0.14)
                                    : Color.clear)
                    }
                } else {
                    ForEach(filteredDocuments) { rec in
                        documentRow(rec)
                            .contentShape(Rectangle())
                            .onTapGesture {
                                desk.selectedDocumentID = rec.document.id
                                desk.selectedRevisionHash = rec.document.currentRevisionHash
                                desk.selectedFollowUpID = nil
                            }
                            .listRowBackground(
                                desk.selectedDocumentID == rec.document.id
                                    ? Brand.teal.opacity(0.14)
                                    : Color.clear)
                    }
                    if tab == .all || tab == .archive {
                        ForEach(filteredFollowUps) { item in
                            followUpRow(item)
                                .contentShape(Rectangle())
                                .onTapGesture {
                                    desk.selectedFollowUpID = item.id
                                    desk.selectedDocumentID = nil
                                    desk.selectedRevisionHash = nil
                                }
                                .listRowBackground(
                                    desk.selectedFollowUpID == item.id
                                        ? Brand.teal.opacity(0.14)
                                        : Color.clear)
                        }
                    }
                }
            }
            .listStyle(.inset)
            .onDrop(of: [.fileURL], isTargeted: nil) { providers in
                handleFileDrop(providers)
            }
        }
    }

    private func documentRow(_ rec: ReviewDocumentRecord) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            HStack(spacing: 6) {
                Text(verbatim: rec.document.kind.badgeLabel)
                    .font(.scaled(.caption2).weight(.bold))
                    .foregroundStyle(Brand.teal)
                    .padding(.horizontal, 5)
                    .padding(.vertical, 1)
                    .background(Brand.teal.opacity(0.14), in: Capsule())
                Text(verbatim: rec.currentRevision.shortHash)
                    .font(.scaled(.caption2).monospaced())
                    .foregroundStyle(.secondary)
                Spacer(minLength: 0)
                if rec.annotationCount > 0 {
                    Label("\(rec.annotationCount)", systemImage: "note.text")
                        .font(.scaled(.caption2).monospacedDigit())
                        .foregroundStyle(.secondary)
                }
            }
            Text(verbatim: rec.document.title)
                .font(.scaled(.callout).weight(.semibold))
                .lineLimit(2)
            HStack(spacing: 6) {
                Text(verbatim: rec.document.sourceLabel)
                    .font(.scaled(.caption))
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                Spacer(minLength: 0)
                Text(verbatim: rec.document.status.displayName)
                    .font(.scaled(.caption2))
                    .foregroundStyle(.secondary)
            }
        }
        .padding(.vertical, 4)
    }

    private func followUpRow(_ item: ReviewFollowUp) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 6) {
                Text(verbatim: item.kind.displayName.uppercased())
                    .font(.scaled(.caption2).weight(.bold))
                    .foregroundStyle(
                        item.kind == .contradiction
                            ? LBTokens.Palette.recordingText
                            : item.kind == .missed ? Brand.teal : LBTokens.Palette.attentionText)
                Text(verbatim: "\(Int((item.confidence * 100).rounded()))%")
                    .font(.scaled(.caption2).monospacedDigit())
                    .foregroundStyle(.secondary)
                Spacer(minLength: 0)
                Text(verbatim: item.status.displayName)
                    .font(.scaled(.caption2))
                    .foregroundStyle(.secondary)
            }
            Text(verbatim: item.title)
                .font(.scaled(.callout).weight(.semibold))
                .lineLimit(2)
            Text(verbatim: item.sourceLabel)
                .font(.scaled(.caption))
                .foregroundStyle(.secondary)
                .lineLimit(1)
        }
        .padding(.vertical, 4)
    }

    @ViewBuilder private var detailPane: some View {
        if let doc = selectedDocument {
            ReviewDeskReaderView(
                record: doc,
                selectedRevisionHash: Binding(
                    get: { desk.selectedRevisionHash },
                    set: { desk.selectedRevisionHash = $0 }))
        } else if let item = selectedFollowUp {
            ReviewDeskFollowUpDetailView(item: item)
        } else {
            VStack(spacing: 12) {
                Image(systemName: "doc.text.magnifyingglass")
                    .font(.system(size: 36))
                    .foregroundStyle(Brand.teal.opacity(0.75))
                Text("Select a plan, result, or follow-up")
                    .font(.scaled(.headline))
                Text("Drop a Markdown or PDF file onto the queue, send a meeting or project note to Review Desk, or let an authorized agent submit a one-page plan.")
                    .font(.scaled(.callout))
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
                    .frame(maxWidth: 380)
                Button("Import Markdown or PDF") {
                    importFileFromPanel()
                }
                .buttonStyle(.borderedProminent)
                .tint(LBTokens.Palette.accentFill)
            }
            .padding(28)
            .lbGroupedSurface()
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .padding(24)
        }
    }

    private var submitLogSheet: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text("Agent submission log")
                    .font(.scaled(.headline))
                Spacer(minLength: 0)
                Button("Done") { showingSubmitLog = false }
            }
            if desk.submitLog.isEmpty {
                Text("No agent submissions recorded yet.")
                    .font(.scaled(.callout))
                    .foregroundStyle(.secondary)
                    .padding(.vertical, 20)
            } else {
                List(desk.submitLog) { entry in
                    VStack(alignment: .leading, spacing: 3) {
                        HStack {
                            Text(verbatim: entry.title)
                                .font(.scaled(.callout).weight(.semibold))
                            Spacer(minLength: 0)
                            Text(verbatim: entry.outcome.rawValue)
                                .font(.scaled(.caption2).weight(.semibold))
                                .foregroundStyle(entry.outcome == .rejected ? LBTokens.Palette.recordingText : Brand.teal)
                        }
                        HStack(spacing: 8) {
                            Text(verbatim: "\(entry.agentLabel) (\(entry.agentID))")
                            Text(verbatim: "·")
                            Text(verbatim: entry.kind.rawValue)
                            if entry.laidOutPageCount > 0 {
                                Text(verbatim: "· \(entry.laidOutPageCount)p")
                            }
                            if !entry.contentHash.isEmpty {
                                Text(verbatim: "· \(String(entry.contentHash.prefix(7)))")
                            }
                        }
                        .font(.scaled(.caption))
                        .foregroundStyle(.secondary)
                        if let reason = entry.rejectionReason {
                            Text(verbatim: reason)
                                .font(.scaled(.caption2))
                                .foregroundStyle(LBTokens.Palette.recordingText)
                        }
                    }
                    .padding(.vertical, 2)
                }
            }
        }
        .padding(20)
        .frame(width: 520, height: 380)
    }

    private func importFileFromPanel() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = true
        panel.allowedContentTypes = [.pdf, .plainText, UTType(filenameExtension: "md") ?? .plainText]
        guard panel.runModal() == .OK else { return }
        for url in panel.urls {
            _ = desk.importDroppedFile(url: url, preset: app.settings.reviewDeskExportPreset)
        }
    }

    private func importAnnotatedPDFFromPanel() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        panel.allowedContentTypes = [.pdf]
        guard panel.runModal() == .OK, let url = panel.url else { return }
        desk.importAnnotatedPDF(url: url)
    }

    private func handleFileDrop(_ providers: [NSItemProvider]) -> Bool {
        var accepted = false
        for provider in providers where provider.hasItemConformingToTypeIdentifier(UTType.fileURL.identifier) {
            accepted = true
            provider.loadItem(forTypeIdentifier: UTType.fileURL.identifier, options: nil) { item, _ in
                guard let data = item as? Data,
                      let url = URL(dataRepresentation: data, relativeTo: nil) else { return }
                Task { @MainActor in
                    _ = desk.importDroppedFile(url: url, preset: app.settings.reviewDeskExportPreset)
                }
            }
        }
        return accepted
    }
}
