import AppKit
import SwiftUI
import UniformTypeIdentifiers

enum ReviewReaderTool: String, CaseIterable, Identifiable {
    case pan
    case text
    case pen
    case highlighter

    var id: String { rawValue }

    var symbol: String {
        switch self {
        case .pan: "hand.raised"
        case .text: "textformat"
        case .pen: "pencil.tip"
        case .highlighter: "highlighter"
        }
    }
}

struct ReviewDeskReaderView: View {
    @EnvironmentObject private var app: AppState
    @Environment(\.colorScheme) private var colorScheme
    @AppStorage("reviewDesk.preferLightPaper") private var preferLightPaper = false
    let record: ReviewDocumentRecord
    @Binding var selectedRevisionHash: String?

    @State private var pageIndex: Int = 0
    @State private var tool: ReviewReaderTool = .pan
    @State private var inkColor: ReviewInkColor = .ink
    @State private var zoomScale: Double = 1.0
    @State private var showsNotesPanel: Bool = true
    @State private var highlightedAnnotationID: String?
    @State private var undoStack: [ReviewAnnotation] = []
    @State private var redoStack: [ReviewAnnotation] = []
    @State private var pendingNoteAnchor: PendingNoteAnchor?
    @State private var pendingNoteText: String = ""
    @State private var showingExportSheet: Bool = false

    private var usesDarkPaper: Bool { colorScheme == .dark && !preferLightPaper }

    private var deskBackdropColor: Color {
        if usesDarkPaper {
            return Color(red: 0.095, green: 0.092, blue: 0.088)
        }
        return colorScheme == .dark
            ? Color(red: 0.115, green: 0.112, blue: 0.108)
            : Color(red: 0.925, green: 0.912, blue: 0.888)
    }

    private struct PendingNoteAnchor: Identifiable {
        let id = UUID()
        let pageIndex: Int
        let rect: ReviewNormalizedRect
        let textRange: ReviewTextRange?
        let excerpt: String?
    }

    private var activeRevision: ReviewRevision {
        if let hash = selectedRevisionHash,
           let rev = app.reviewDesk.revision(documentID: record.document.id, hash: hash) {
            return rev
        }
        return record.currentRevision
    }

    private var activeAnnotations: [ReviewAnnotation] {
        app.reviewDesk.annotations(
            documentID: record.document.id,
            revisionHash: activeRevision.revisionHash)
    }

    private var pageAnnotations: [ReviewAnnotation] {
        activeAnnotations.filter { $0.pageIndex == clampedPageIndex }
    }

    private var clampedPageIndex: Int {
        min(max(0, pageIndex), max(0, activeRevision.pages.count - 1))
    }

    private var pdfSourceData: Data? {
        app.reviewDesk.store.loadPDFBlob(relativePath: activeRevision.pdfRelativePath)
    }

    var body: some View {
        VStack(spacing: 0) {
            headerBar
            if activeRevision.overOnePageWarning || activeRevision.truncated {
                budgetWarningBanner
            }
            Divider()
            HStack(spacing: 0) {
                readerCanvasColumn
                if showsNotesPanel {
                    Divider()
                    notesPanel
                        .frame(width: 280)
                }
            }
        }
        .onChange(of: record.document.id) {
            pageIndex = 0
            undoStack.removeAll()
            redoStack.removeAll()
        }
        .onChange(of: selectedRevisionHash) {
            pageIndex = 0
            undoStack.removeAll()
            redoStack.removeAll()
        }
        .sheet(item: $pendingNoteAnchor) { anchor in
            typedNoteSheet(anchor: anchor)
        }
        .sheet(isPresented: $showingExportSheet) {
            ReviewDeskExportSheet(
                document: record.document,
                revision: activeRevision)
            .environmentObject(app)
        }
    }

    private var headerBar: some View {
        HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 6) {
                    Text(verbatim: record.document.kind.badgeLabel)
                        .font(.scaled(.caption2).weight(.bold))
                        .foregroundStyle(Brand.teal)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(Brand.teal.opacity(0.14), in: Capsule())
                    Text(verbatim: record.document.title)
                        .font(.scaled(.headline))
                        .lineLimit(1)
                }
                HStack(spacing: 8) {
                    Text(verbatim: record.document.status.displayName)
                        .font(.scaled(.caption))
                        .foregroundStyle(.secondary)
                    Text(verbatim: "·")
                        .foregroundStyle(.secondary)
                    Button {
                        app.openReviewDeskSource(
                            deepLink: record.document.sourceDeepLink,
                            sourceKind: record.document.sourceKind,
                            sourceID: record.document.sourceID)
                    } label: {
                        Text(verbatim: record.document.sourceLabel)
                            .font(.scaled(.caption))
                            .foregroundStyle(Brand.teal)
                    }
                    .buttonStyle(.plain)
                }
            }

            Spacer(minLength: 8)

            Menu {
                ForEach(record.revisionSummaries) { rev in
                    Button {
                        selectedRevisionHash = rev.revisionHash
                    } label: {
                        let currentTag = rev.revisionHash == record.document.currentRevisionHash ? " (current)" : ""
                        let notesTag = rev.annotationCount > 0 ? " · \(rev.annotationCount)" : ""
                        Text(verbatim: "\(rev.shortHash)\(currentTag)\(notesTag)")
                    }
                }
            } label: {
                Label(activeRevision.shortHash, systemImage: "clock.arrow.circlepath")
                    .font(.scaled(.caption).monospaced())
            }
            .menuStyle(.borderedButton)
            .controlSize(.small)

            Button {
                let next: ReviewDocumentStatus = record.document.status == .reviewed ? .ready : .reviewed
                app.reviewDesk.setStatus(documentID: record.document.id, status: next)
            } label: {
                Text(record.document.status == .reviewed ? "Mark Ready" : "Mark Reviewed")
            }
            .buttonStyle(.bordered)
            .controlSize(.small)

            Button {
                let next: ReviewDocumentStatus = record.document.status == .archived ? .ready : .archived
                app.reviewDesk.setStatus(documentID: record.document.id, status: next)
            } label: {
                Text(record.document.status == .archived ? "Unarchive" : "Archive")
            }
            .buttonStyle(.bordered)
            .controlSize(.small)

            Button("Copy Feedback") {
                app.reviewDesk.copyFeedback(
                    documentID: record.document.id,
                    revisionHash: activeRevision.revisionHash,
                    includeImages: true)
            }
            .buttonStyle(.borderedProminent)
            .tint(Brand.teal)
            .controlSize(.small)

            Button("Export PDF") {
                showingExportSheet = true
            }
            .buttonStyle(.bordered)
            .controlSize(.small)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
    }

    private var budgetWarningBanner: some View {
        HStack(spacing: 8) {
            Image(systemName: "exclamationmark.triangle.fill")
                .foregroundStyle(LBTokens.Palette.attentionText)
            if activeRevision.truncated, let rem = activeRevision.remainderHash {
                Text("Plan exceeded the two-page cap (\(activeRevision.laidOutPageCount) pages laid out) and was truncated (remainder \(rem)).")
                    .font(.scaled(.caption))
            } else {
                Text("Plan laid out to \(activeRevision.laidOutPageCount) pages; single-page plans are recommended.")
                    .font(.scaled(.caption))
            }
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 6)
        .background(LBTokens.Palette.attention.opacity(LBTokens.Palette.statusFillOpacity))
    }

    private var readerCanvasColumn: some View {
        VStack(spacing: 0) {
            readerToolbar
            Divider()
            ScrollView([.horizontal, .vertical]) {
                if let page = activeRevision.pages[safe: clampedPageIndex] {
                    ReviewDeskInteractivePageView(
                        revision: activeRevision,
                        page: page,
                        annotations: pageAnnotations,
                        pdfSourceData: pdfSourceData,
                        tool: tool,
                        inkColor: inkColor,
                        zoomScale: zoomScale,
                        darkAppearance: usesDarkPaper,
                        highlightedAnnotationID: highlightedAnnotationID,
                        onCommitStroke: { stroke in
                            commitStroke(stroke, on: page)
                        },
                        onTapForNote: { point in
                            let hit = ReviewDeskPaginator.hitTest(page: page, point: point)
                            pendingNoteText = ""
                            pendingNoteAnchor = PendingNoteAnchor(
                                pageIndex: page.pageIndex,
                                rect: ReviewNormalizedRect(
                                    x: point.x,
                                    y: point.y,
                                    width: 0.04,
                                    height: 0.03).clamped,
                                textRange: hit?.range,
                                excerpt: hit?.excerpt)
                        })
                    .padding(28)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(deskBackdropColor)
            Divider()
            footerPageNav
        }
    }

    private var readerToolbar: some View {
        HStack(spacing: 8) {
            ForEach(ReviewReaderTool.allCases) { item in
                Button {
                    tool = item
                } label: {
                    Image(systemName: item.symbol)
                        .frame(width: 24, height: 22)
                }
                .buttonStyle(.bordered)
                .tint(tool == item ? Brand.teal : .secondary)
                .controlSize(.small)
                .accessibilityIdentifier("reviewDesk.tool.\(item.rawValue)")
            }

            if tool == .pen || tool == .highlighter {
                Divider().frame(height: 16)
                ForEach(ReviewInkColor.allCases) { color in
                    let rgb = color.rgbComponents
                    Button {
                        inkColor = color
                    } label: {
                        Circle()
                            .fill(Color(red: rgb.r, green: rgb.g, blue: rgb.b))
                            .frame(width: 14, height: 14)
                            .overlay(
                                Circle()
                                    .stroke(inkColor == color ? Brand.teal : Color.clear, lineWidth: 2)
                                    .padding(-2))
                    }
                    .buttonStyle(.plain)
                }
            }

            Divider().frame(height: 16)

            Button {
                performUndo()
            } label: {
                Image(systemName: "arrow.uturn.backward")
            }
            .buttonStyle(.bordered)
            .controlSize(.small)
            .disabled(undoStack.isEmpty)

            Button {
                performRedo()
            } label: {
                Image(systemName: "arrow.uturn.forward")
            }
            .buttonStyle(.bordered)
            .controlSize(.small)
            .disabled(redoStack.isEmpty)

            Spacer(minLength: 0)

            if colorScheme == .dark {
                Button {
                    preferLightPaper.toggle()
                } label: {
                    Image(systemName: preferLightPaper ? "moon.stars" : "sun.max")
                        .font(.scaled(.caption))
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
                .help(preferLightPaper ? "Match Dark Appearance" : "Use Light Paper")
            }

            Button {
                showsNotesPanel.toggle()
            } label: {
                Label("Notes (\(activeAnnotations.count))", systemImage: "sidebar.right")
                    .font(.scaled(.caption))
            }
            .buttonStyle(.bordered)
            .controlSize(.small)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 8)
    }

    private var footerPageNav: some View {
        HStack(spacing: 12) {
            Button {
                pageIndex = max(0, clampedPageIndex - 1)
            } label: {
                Image(systemName: "chevron.left")
            }
            .buttonStyle(.bordered)
            .controlSize(.small)
            .disabled(clampedPageIndex <= 0)

            Text(verbatim: "\(clampedPageIndex + 1) / \(max(1, activeRevision.pageCount)) · \(activeRevision.shortHash)")
                .font(.scaled(.caption).monospacedDigit())
                .foregroundStyle(.secondary)

            Button {
                pageIndex = min(activeRevision.pageCount - 1, clampedPageIndex + 1)
            } label: {
                Image(systemName: "chevron.right")
            }
            .buttonStyle(.bordered)
            .controlSize(.small)
            .disabled(clampedPageIndex >= activeRevision.pageCount - 1)

            Spacer(minLength: 0)

            Button {
                zoomScale = max(0.7, zoomScale - 0.15)
            } label: {
                Image(systemName: "minus.magnifyingglass")
            }
            .buttonStyle(.borderless)
            Text(verbatim: "\(Int((zoomScale * 100).rounded()))%")
                .font(.scaled(.caption).monospacedDigit())
                .frame(width: 40)
            Button {
                zoomScale = min(2.0, zoomScale + 0.15)
            } label: {
                Image(systemName: "plus.magnifyingglass")
            }
            .buttonStyle(.borderless)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 8)
    }

    private var notesPanel: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                Text("Review notes")
                    .font(.scaled(.subheadline).weight(.semibold))
                Spacer(minLength: 0)
                Button {
                    pendingNoteText = ""
                    pendingNoteAnchor = PendingNoteAnchor(
                        pageIndex: clampedPageIndex,
                        rect: ReviewNormalizedRect(x: 0.86, y: 0.18, width: 0.04, height: 0.03),
                        textRange: nil,
                        excerpt: nil)
                } label: {
                    Image(systemName: "plus")
                }
                .buttonStyle(.borderless)
                .help("Add note on this page")
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 10)
            Divider()
            if activeAnnotations.isEmpty {
                VStack(spacing: 8) {
                    Text("No notes on this revision")
                        .font(.scaled(.callout).weight(.medium))
                    Text("Use A, Pen, or Highlighter on the page, or click + to add a margin note.")
                        .font(.scaled(.caption))
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.center)
                }
                .padding(20)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 10) {
                        ForEach(activeAnnotations) { ann in
                            noteRow(ann)
                        }
                    }
                    .padding(12)
                }
            }
        }
    }

    private func noteRow(_ ann: ReviewAnnotation) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                Text(verbatim: "p.\(ann.pageIndex + 1)")
                    .font(.scaled(.caption2).monospacedDigit().weight(.semibold))
                    .padding(.horizontal, 5)
                    .padding(.vertical, 2)
                    .background(Brand.teal.opacity(0.14), in: Capsule())
                    .foregroundStyle(Brand.teal)
                Text(verbatim: ann.kind.rawValue)
                    .font(.scaled(.caption2))
                    .foregroundStyle(.secondary)
                Spacer(minLength: 0)
                if !ann.strokes.isEmpty, let page = activeRevision.pages[safe: ann.pageIndex] {
                    Button("Transcribe") {
                        Task {
                            await app.reviewDesk.transcribeAnnotationOnDevice(ann, page: page)
                        }
                    }
                    .buttonStyle(.borderless)
                    .font(.scaled(.caption2))
                }
                Button {
                    app.reviewDesk.deleteAnnotation(id: ann.id)
                } label: {
                    Image(systemName: "trash")
                        .font(.system(size: 11))
                        .foregroundStyle(.secondary)
                }
                .buttonStyle(.borderless)
            }

            if let excerpt = ann.excerpt, !excerpt.isEmpty {
                HStack(alignment: .top, spacing: 7) {
                    RoundedRectangle(cornerRadius: 1.5)
                        .fill(Brand.teal.opacity(0.45))
                        .frame(width: 2.5)
                    Text(verbatim: "“\(excerpt)”")
                        .font(.scaled(.caption))
                        .foregroundStyle(.secondary)
                        .lineLimit(3)
                }
                .fixedSize(horizontal: false, vertical: true)
            }

            if let note = ann.effectiveNoteText {
                Text(verbatim: note)
                    .font(.scaled(.callout))
                    .textSelection(.enabled)
            } else if !ann.strokes.isEmpty {
                Text("Handwritten margin ink")
                    .font(.scaled(.caption))
                    .foregroundStyle(.secondary)
            }
        }
        .padding(11)
        .frame(maxWidth: .infinity, alignment: .leading)
        .lbGroupedSurface()
        .overlay {
            if highlightedAnnotationID == ann.id {
                RoundedRectangle(cornerRadius: LBTokens.Metric.groupRadius, style: .continuous)
                    .strokeBorder(Brand.teal.opacity(0.55), lineWidth: 1.5)
                    .allowsHitTesting(false)
            }
        }
        .onTapGesture {
            pageIndex = ann.pageIndex
            highlightedAnnotationID = ann.id
        }
    }

    private func typedNoteSheet(anchor: PendingNoteAnchor) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Add margin note (page \(anchor.pageIndex + 1))")
                .font(.scaled(.headline))
            if let excerpt = anchor.excerpt, !excerpt.isEmpty {
                Text(verbatim: "“\(excerpt)”")
                    .font(.scaled(.caption))
                    .foregroundStyle(.secondary)
                    .lineLimit(3)
            }
            TextEditor(text: $pendingNoteText)
                .font(.scaled(.body))
                .frame(minHeight: 90)
                .padding(4)
                .overlay(RoundedRectangle(cornerRadius: 6).stroke(Color.secondary.opacity(0.3)))
            HStack {
                Spacer(minLength: 0)
                Button("Cancel") {
                    pendingNoteAnchor = nil
                }
                Button("Add Note") {
                    let trimmed = pendingNoteText.trimmingCharacters(in: .whitespacesAndNewlines)
                    if !trimmed.isEmpty {
                        let ann = ReviewAnnotation(
                            documentID: record.document.id,
                            revisionHash: activeRevision.revisionHash,
                            pageIndex: anchor.pageIndex,
                            kind: .typedNote,
                            rect: anchor.rect,
                            textRange: anchor.textRange,
                            excerpt: anchor.excerpt,
                            typedText: trimmed,
                            sourceDevice: "mac")
                        app.reviewDesk.saveAnnotation(ann)
                        undoStack.append(ann)
                        redoStack.removeAll()
                    }
                    pendingNoteAnchor = nil
                }
                .buttonStyle(.borderedProminent)
                .tint(Brand.teal)
            }
        }
        .padding(20)
        .frame(width: 400)
    }

    private func commitStroke(_ stroke: ReviewInkStroke, on page: ReviewRenderedPage) {
        let bounds = stroke.boundingRect
        let hit = bounds.flatMap { ReviewDeskPaginator.hitTest(page: page, rect: $0) }
        let kind: ReviewAnnotationKind = stroke.tool == .highlighter ? .highlight : .ink
        let ann = ReviewAnnotation(
            documentID: record.document.id,
            revisionHash: activeRevision.revisionHash,
            pageIndex: page.pageIndex,
            kind: kind,
            rect: bounds,
            strokes: [stroke],
            textRange: hit?.range,
            excerpt: hit?.excerpt,
            sourceDevice: "mac")
        app.reviewDesk.saveAnnotation(ann)
        undoStack.append(ann)
        redoStack.removeAll()
    }

    private func performUndo() {
        guard let last = undoStack.popLast() else { return }
        app.reviewDesk.deleteAnnotation(id: last.id)
        redoStack.append(last)
    }

    private func performRedo() {
        guard let next = redoStack.popLast() else { return }
        app.reviewDesk.saveAnnotation(next)
        undoStack.append(next)
    }
}

private struct ReviewDeskInteractivePageView: View {
    let revision: ReviewRevision
    let page: ReviewRenderedPage
    let annotations: [ReviewAnnotation]
    let pdfSourceData: Data?
    let tool: ReviewReaderTool
    let inkColor: ReviewInkColor
    let zoomScale: Double
    let darkAppearance: Bool
    let highlightedAnnotationID: String?
    let onCommitStroke: (ReviewInkStroke) -> Void
    let onTapForNote: (ReviewNormalizedPoint) -> Void

    @State private var activePoints: [ReviewNormalizedPoint] = []

    private var renderedImage: NSImage? {
        guard let data = ReviewDeskPageRenderer.renderPagePNG(
            revision: revision,
            pageIndex: page.pageIndex,
            annotations: annotations,
            style: .screen,
            scale: 2.0,
            pdfSourceData: pdfSourceData,
            darkAppearance: darkAppearance) else { return nil }
        return NSImage(data: data)
    }

    var body: some View {
        let width = page.widthPoints * zoomScale * 1.25
        let height = page.heightPoints * zoomScale * 1.25
        let sheetShape = RoundedRectangle(cornerRadius: 8, style: .continuous)

        ZStack(alignment: .topLeading) {
            if let image = renderedImage {
                Image(nsImage: image)
                    .resizable()
                    .interpolation(.high)
                    .frame(width: width, height: height)
            } else {
                Rectangle()
                    .fill(darkAppearance
                          ? Color(red: 0.137, green: 0.131, blue: 0.124)
                          : Color(red: 0.976, green: 0.965, blue: 0.937))
                    .frame(width: width, height: height)
            }

            if let highlightedID = highlightedAnnotationID,
               let ann = annotations.first(where: { $0.id == highlightedID }),
               let bounds = ann.effectiveBounds {
                RoundedRectangle(cornerRadius: 4)
                    .stroke(Brand.teal, lineWidth: 2)
                    .frame(
                        width: max(18, bounds.width * width),
                        height: max(18, bounds.height * height))
                    .offset(x: bounds.x * width, y: bounds.y * height)
                    .allowsHitTesting(false)
            }

            if activePoints.count >= 2 {
                Canvas { ctx, size in
                    var path = Path()
                    for (idx, pt) in activePoints.enumerated() {
                        let p = CGPoint(x: pt.x * size.width, y: pt.y * size.height)
                        if idx == 0 { path.move(to: p) } else { path.addLine(to: p) }
                    }
                    let rgb = (tool == .highlighter ? ReviewInkColor.amber : inkColor).rgbComponents
                    let strokeColor: Color = if darkAppearance && !page.isPDFBacked && tool != .highlighter && inkColor == .ink {
                        Color(red: 0.90, green: 0.87, blue: 0.82).opacity(0.92)
                    } else {
                        Color(red: rgb.r, green: rgb.g, blue: rgb.b)
                            .opacity(tool == .highlighter ? 0.28 : 0.92)
                    }
                    ctx.stroke(
                        path,
                        with: .color(strokeColor),
                        style: StrokeStyle(
                            lineWidth: tool == .highlighter ? 14 : 2.2,
                            lineCap: .round,
                            lineJoin: .round))
                }
                .frame(width: width, height: height)
                .allowsHitTesting(false)
            }
        }
        .frame(width: width, height: height)
        .clipShape(sheetShape)
        .overlay {
            sheetShape
                .strokeBorder(darkAppearance ? Color.white.opacity(0.08) : Color.black.opacity(0.08), lineWidth: 1)
                .allowsHitTesting(false)
        }
        .shadow(color: Color.black.opacity(darkAppearance ? 0.36 : 0.11), radius: 16, x: 0, y: 6)
        .gesture(
            DragGesture(minimumDistance: 0)
                .onChanged { value in
                    let norm = ReviewNormalizedPoint(
                        x: value.location.x / max(1.0, width),
                        y: value.location.y / max(1.0, height)).clamped
                    if tool == .pen || tool == .highlighter {
                        activePoints.append(norm)
                    }
                }
                .onEnded { value in
                    let norm = ReviewNormalizedPoint(
                        x: value.location.x / max(1.0, width),
                        y: value.location.y / max(1.0, height)).clamped
                    if tool == .text {
                        onTapForNote(norm)
                    } else if tool == .pen || tool == .highlighter, activePoints.count >= 2 {
                        let stroke = ReviewInkStroke(
                            tool: tool == .highlighter ? .highlighter : .pen,
                            color: tool == .highlighter ? .amber : inkColor,
                            widthNormalized: tool == .highlighter ? 0.025 : 0.0045,
                            points: activePoints)
                        onCommitStroke(stroke)
                    }
                    activePoints = []
                })
    }
}

private struct ReviewDeskExportSheet: View {
    @EnvironmentObject private var app: AppState
    @Environment(\.dismiss) private var dismiss
    let document: ReviewDocument
    let revision: ReviewRevision

    @State private var preset: ReviewPagePreset = .a5
    @State private var style: ReviewExportStyle = .screen
    @State private var inkMode: ReviewInkExportMode = .flattened

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Export PDF")
                .font(.scaled(.headline))

            Picker("Page size", selection: $preset) {
                ForEach(ReviewPagePreset.allCases) { p in
                    Text(verbatim: p.displayName).tag(p)
                }
            }

            Picker("Style", selection: $style) {
                ForEach(ReviewExportStyle.allCases) { s in
                    Text(verbatim: s.displayName).tag(s)
                }
            }

            Picker("Ink & highlights", selection: $inkMode) {
                ForEach(ReviewInkExportMode.allCases) { m in
                    Text(verbatim: m.displayName).tag(m)
                }
            }

            if !app.settings.reviewDeskExportFolder.isEmpty {
                HStack {
                    Text(verbatim: app.settings.reviewDeskExportFolder)
                        .font(.scaled(.caption))
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                    Spacer(minLength: 0)
                    Button("Export to Folder") {
                        let folderURL = URL(fileURLWithPath: app.settings.reviewDeskExportFolder, isDirectory: true)
                        _ = app.reviewDesk.exportPDF(
                            documentID: document.id,
                            revisionHash: revision.revisionHash,
                            preset: preset,
                            style: style,
                            inkMode: inkMode,
                            folderURL: folderURL)
                        dismiss()
                    }
                    .buttonStyle(.bordered)
                }
            }

            HStack {
                Spacer(minLength: 0)
                Button("Cancel") { dismiss() }
                Button("Save PDF…") {
                    let panel = NSSavePanel()
                    panel.allowedContentTypes = [.pdf]
                    panel.nameFieldStringValue = "\(document.title)-\(revision.shortHash).pdf"
                    if panel.runModal() == .OK, let url = panel.url {
                        _ = app.reviewDesk.exportPDF(
                            documentID: document.id,
                            revisionHash: revision.revisionHash,
                            preset: preset,
                            style: style,
                            inkMode: inkMode,
                            destinationURL: url)
                        dismiss()
                    }
                }
                .buttonStyle(.borderedProminent)
                .tint(Brand.teal)
            }
        }
        .padding(20)
        .frame(width: 420)
        .onAppear {
            preset = app.settings.reviewDeskExportPreset
        }
    }
}

private extension Array {
    subscript(safe index: Int) -> Element? {
        indices.contains(index) ? self[index] : nil
    }
}
