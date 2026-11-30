import LokalBotCompanionKit
import PencilKit
import SwiftUI
import UIKit
import Vision

enum ReaderTool: String, CaseIterable {
    case pan
    case note
    case pen
    case highlighter
}

struct ReviewDeskReaderScreen: View {
    let documentID: String
    let revisionHash: String?

    @Environment(CompanionSession.self) private var session
    @Environment(AppNavigator.self) private var navigator
    @State private var model: ReviewDocumentModel
    @State private var tool: ReaderTool = .pan
    @State private var showNotesPanel = true
    @State private var drawing = PKDrawing()
    @State private var undoStack: [PKDrawing] = []
    @State private var redoStack: [PKDrawing] = []
    @State private var showingNoteEditor = false
    @State private var draftNoteText = ""
    @State private var draftNotePoint = ReviewPoint(x: 0.2, y: 0.2)
    @State private var editingTranscriptionAnnotation: ReviewAnnotation?
    @State private var transcriptionDraft = ""
    @State private var isTranscribing = false
    @State private var canvasSize: CGSize = .zero
    @State private var loadedCanvasKey: String?

    init(documentID: String, revisionHash: String?) {
        self.documentID = documentID
        self.revisionHash = revisionHash
        _model = State(initialValue: ReviewDocumentModel(documentID: documentID, revisionHash: revisionHash))
    }

    var body: some View {
        Group {
            if let document = model.document, let revision = model.activeRevision {
                readerLayout(document: document, revision: revision)
            } else if model.loaded {
                ContentUnavailableView(
                    "Document not on this device",
                    systemImage: "doc.text.magnifyingglass",
                    description: Text("Sync with your Mac to view this document.")
                )
            } else {
                ProgressView()
            }
        }
        .navigationBarTitleDisplayMode(.inline)
        .toolbar { readerToolbar }
        .task(id: session.revision) {
            await model.load(session)
            reloadCanvasDrawing(resetHistory: false)
        }
        .onChange(of: model.selectedRevisionHash) { reloadCanvasDrawing(resetHistory: true) }
        .onChange(of: model.pageIndex) { reloadCanvasDrawing(resetHistory: true) }
        .sheet(isPresented: $showingNoteEditor) { noteEditorSheet }
        .sheet(item: $editingTranscriptionAnnotation) { ann in
            transcriptionSheet(annotation: ann)
        }
    }

    private func readerLayout(document: ReviewDocument, revision: ReviewRevision) -> some View {
        HStack(spacing: 0) {
            VStack(spacing: 0) {
                headerBar(document: document, revision: revision)
                if !model.failedOps.isEmpty {
                    Divider()
                    failedOpsBanner
                }
                Divider()
                readerToolBar(revision: revision)
                Divider()
                pageViewport(document: document, revision: revision)
            }
            if showNotesPanel {
                Divider()
                notesSidebar(revision: revision)
                    .frame(width: 280)
            }
        }
    }

    private func headerBar(document: ReviewDocument, revision: ReviewRevision) -> some View {
        HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                Text(document.title)
                    .font(LBTokens.Typography.body.weight(.semibold))
                    .lineLimit(1)
                HStack(spacing: 6) {
                    Text(document.sourceLabel)
                    Text("· #\(revision.shortHash)")
                        .monospaced()
                    if revision.revisionHash != document.currentRevisionHash {
                        Text("· Older revision")
                            .foregroundStyle(.orange)
                    }
                    if revision.truncated {
                        Text("· Truncated at 2 pages")
                            .foregroundStyle(.orange)
                    }
                }
                .font(LBTokens.Typography.caption)
                .foregroundStyle(LBTokens.Palette.supporting)
            }
            Spacer(minLength: 8)
            if document.revisions.count > 1 {
                Menu {
                    ForEach(document.revisions) { rev in
                        Button {
                            model.selectRevision(rev.revisionHash)
                        } label: {
                            let label = "#\(rev.shortHash)\(rev.revisionHash == document.currentRevisionHash ? " (Current)" : "")"
                            if rev.revisionHash == revision.revisionHash {
                                Label(label, systemImage: "checkmark")
                            } else {
                                Text(label)
                            }
                        }
                    }
                } label: {
                    Label("Revisions (\(document.revisions.count))", systemImage: "clock.arrow.circlepath")
                        .font(LBTokens.Typography.caption)
                }
            }
            if let meetingID = document.sourceMeetingId {
                NavigationLink(value: MeetingRoute(id: meetingID)) {
                    Label("Meeting", systemImage: "waveform.circle")
                        .font(LBTokens.Typography.caption)
                }
            } else if let projectID = document.sourceProjectId {
                NavigationLink(value: ProjectRoute(id: projectID)) {
                    Label("Project", systemImage: "folder")
                        .font(LBTokens.Typography.caption)
                }
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 8)
    }

    private func readerToolBar(revision: ReviewRevision) -> some View {
        HStack(spacing: 8) {
            toolButton(.pan, icon: "hand.point.up.left", label: "Pan")
            toolButton(.note, icon: "textformat", label: "Note")
            toolButton(.pen, icon: "pencil.tip", label: "Pen")
            toolButton(.highlighter, icon: "highlighter", label: "Highlight")
            Divider().frame(height: 18)
            Button {
                undoDrawing()
            } label: {
                Image(systemName: "arrow.uturn.backward")
            }
            .disabled(undoStack.isEmpty)
            Button {
                redoDrawing()
            } label: {
                Image(systemName: "arrow.uturn.forward")
            }
            .disabled(redoStack.isEmpty)
            Spacer(minLength: 8)
            if !drawing.strokes.isEmpty {
                Button {
                    Task { await transcribeCurrentPageInk(revision: revision) }
                } label: {
                    if isTranscribing {
                        ProgressView().controlSize(.small)
                    } else {
                        Label("Transcribe Ink", systemImage: "text.viewfinder")
                            .font(LBTokens.Typography.caption)
                    }
                }
                .disabled(isTranscribing)
            }
            Divider().frame(height: 18)
            Button {
                model.pageIndex = max(0, model.pageIndex - 1)
            } label: {
                Image(systemName: "chevron.left")
            }
            .disabled(model.pageIndex <= 0)
            Text("Page \(model.pageIndex + 1) / \(max(1, revision.pages.count))")
                .font(LBTokens.Typography.caption)
                .monospacedDigit()
            Button {
                model.pageIndex = min(max(0, revision.pages.count - 1), model.pageIndex + 1)
            } label: {
                Image(systemName: "chevron.right")
            }
            .disabled(model.pageIndex + 1 >= revision.pages.count)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 6)
    }

    private func toolButton(_ target: ReaderTool, icon: String, label: String) -> some View {
        Button {
            tool = target
        } label: {
            Image(systemName: icon)
                .padding(.horizontal, 8)
                .padding(.vertical, 5)
                .background(tool == target ? Brand.teal.opacity(0.18) : Color.clear, in: RoundedRectangle(cornerRadius: 6))
                .foregroundStyle(tool == target ? Brand.teal : .primary)
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
    }

    private func pageViewport(document: ReviewDocument, revision: ReviewRevision) -> some View {
        ScrollView([.vertical, .horizontal]) {
            if let page = model.activePage {
                GeometryReader { proxy in
                    let size = proxy.size
                    ZStack(alignment: .topLeading) {
                        ReviewPageTypographyView(
                            page: page,
                            revision: revision,
                            pageNumber: model.pageIndex + 1,
                            totalPages: max(1, revision.pages.count)
                        )
                        existingVectorInkOverlay(size: size)
                        notePinOverlay(size: size)
                        PencilKitPageOverlay(
                            drawing: $drawing,
                            tool: tool,
                            onCommit: { newDrawing in
                                commitPencilDrawing(newDrawing, size: size, revision: revision)
                            }
                        )
                        .allowsHitTesting(tool == .pen || tool == .highlighter)
                        if tool == .note {
                            Color.clear
                                .contentShape(Rectangle())
                                .gesture(
                                    SpatialTapGesture().onEnded { value in
                                        guard size.width > 0, size.height > 0 else { return }
                                        draftNotePoint = ReviewPoint(
                                            x: min(max(0.05, value.location.x / size.width), 0.92),
                                            y: min(max(0.05, value.location.y / size.height), 0.92)
                                        )
                                        draftNoteText = ""
                                        showingNoteEditor = true
                                    }
                                )
                        }
                    }
                    .onAppear {
                        canvasSize = size
                        reloadCanvasDrawing(resetHistory: false)
                    }
                    .onChange(of: size) { _, newSize in
                        canvasSize = newSize
                        reloadCanvasDrawing(resetHistory: false)
                    }
                }
                .aspectRatio(page.aspectRatio, contentMode: .fit)
                .frame(minWidth: 320, maxWidth: 620)
                .shadow(color: .black.opacity(0.12), radius: 10, y: 4)
                .padding(24)
                .frame(maxWidth: .infinity)
            }
        }
        .background(Color(uiColor: .secondarySystemBackground))
    }

    private func existingVectorInkOverlay(size: CGSize) -> some View {
        Canvas { context, canvasSize in
            for ann in model.currentPageAnnotations where ann.pencilKitDataBase64 == nil {
                for stroke in ann.strokes where stroke.points.count >= 2 {
                    var path = Path()
                    let first = stroke.points[0]
                    path.move(to: CGPoint(x: first.x * canvasSize.width, y: first.y * canvasSize.height))
                    for pt in stroke.points.dropFirst() {
                        path.addLine(to: CGPoint(x: pt.x * canvasSize.width, y: pt.y * canvasSize.height))
                    }
                    let lineWidth = max(1.5, stroke.widthNormalized * canvasSize.width)
                    let isHighlighter = stroke.tool == "highlighter"
                    let color = isHighlighter ? Color.yellow.opacity(0.35) : Color(red: 0.08, green: 0.35, blue: 0.34)
                    context.stroke(path, with: .color(color), style: StrokeStyle(lineWidth: lineWidth, lineCap: .round, lineJoin: .round))
                }
            }
        }
        .allowsHitTesting(false)
    }

    private func notePinOverlay(size: CGSize) -> some View {
        ForEach(model.currentPageAnnotations.filter { $0.kind == "typedNote" || $0.kind == "note" }) { ann in
            if let rect = ann.rect {
                Button {
                    editingTranscriptionAnnotation = ann
                    transcriptionDraft = ann.typedText ?? ""
                } label: {
                    Image(systemName: "note.text")
                        .font(.caption.weight(.semibold))
                        .padding(6)
                        .background(Brand.teal, in: Circle())
                        .foregroundStyle(.white)
                }
                .buttonStyle(.plain)
                .position(
                    x: rect.x * size.width,
                    y: rect.y * size.height
                )
            }
        }
    }

    private func notesSidebar(revision: ReviewRevision) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                Text("Review Notes")
                    .font(LBTokens.Typography.section)
                Spacer()
                Text("\(model.activeAnnotations.count)")
                    .font(LBTokens.Typography.caption)
                    .foregroundStyle(.secondary)
            }
            .padding(12)
            Divider()
            if model.activeAnnotations.isEmpty {
                VStack(spacing: 8) {
                    Text("No notes on #\(revision.shortHash)")
                        .font(LBTokens.Typography.secondary)
                        .foregroundStyle(.secondary)
                    Text("Use Pen, Highlighter, or A to mark up this page.")
                        .font(LBTokens.Typography.caption)
                        .foregroundStyle(.tertiary)
                        .multilineTextAlignment(.center)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .padding()
            } else {
                List {
                    ForEach(model.activeAnnotations) { ann in
                        VStack(alignment: .leading, spacing: 4) {
                            HStack {
                                Text("Page \(ann.pageIndex + 1)")
                                    .font(.caption2.weight(.semibold))
                                    .foregroundStyle(Brand.teal)
                                Text(ann.kind.capitalized)
                                    .font(.caption2)
                                    .foregroundStyle(.secondary)
                                Spacer()
                                Button {
                                    Task { await model.deleteAnnotation(id: ann.id, session: session) }
                                } label: {
                                    Image(systemName: "trash")
                                        .font(.caption2)
                                        .foregroundStyle(.secondary)
                                }
                                .buttonStyle(.plain)
                            }
                            if let excerpt = ann.excerpt, !excerpt.isEmpty {
                                Text("“\(excerpt)”")
                                    .font(.caption)
                                    .italic()
                                    .foregroundStyle(.secondary)
                                    .lineLimit(2)
                            }
                            Text(ann.displayNote)
                                .font(LBTokens.Typography.secondary)
                            if ann.kind == "ink" {
                                Button("Edit text") {
                                    editingTranscriptionAnnotation = ann
                                    transcriptionDraft = ann.transcribedText ?? ann.typedText ?? ""
                                }
                                .font(.caption)
                                .foregroundStyle(Brand.teal)
                            }
                        }
                        .padding(.vertical, 3)
                        .contentShape(Rectangle())
                        .onTapGesture {
                            model.pageIndex = ann.pageIndex
                        }
                    }
                }
                .listStyle(.plain)
            }
            if let error = model.errorMessage {
                Text(error)
                    .font(.caption)
                    .foregroundStyle(.red)
                    .padding(10)
            }
        }
    }

    @ToolbarContentBuilder
    private var readerToolbar: some ToolbarContent {
        ToolbarItemGroup(placement: .primaryAction) {
            Button {
                showNotesPanel.toggle()
            } label: {
                Label("Notes", systemImage: "sidebar.right")
            }
            if let doc = model.document {
                Menu {
                    Button {
                        Task { await model.setStatus("reviewed", session: session) }
                    } label: {
                        Label("Mark Reviewed", systemImage: "checkmark.circle")
                    }
                    Button {
                        Task { await model.setStatus("archived", session: session) }
                    } label: {
                        Label("Archive", systemImage: "archivebox")
                    }
                    if doc.status != "open" && doc.status != "ready" {
                        Button {
                            Task { await model.setStatus("ready", session: session) }
                        } label: {
                            Label("Reopen", systemImage: "arrow.uturn.left")
                        }
                    }
                } label: {
                    Label(doc.statusLabel, systemImage: "ellipsis.circle")
                }
            }
        }
    }

    private var noteEditorSheet: some View {
        NavigationStack {
            Form {
                TextField("Write a review note...", text: $draftNoteText, axis: .vertical)
                    .lineLimit(4...10)
            }
            .navigationTitle("Add Note")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { showingNoteEditor = false }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save") {
                        let text = draftNoteText.trimmingCharacters(in: .whitespacesAndNewlines)
                        guard !text.isEmpty, let rev = model.activeRevision else {
                            showingNoteEditor = false
                            return
                        }
                        let excerpt = nearestLineText(at: draftNotePoint)
                        let ann = ReviewAnnotation(
                            revisionHash: rev.revisionHash,
                            pageIndex: model.pageIndex,
                            kind: "typedNote",
                            rect: ReviewRect(x: draftNotePoint.x, y: draftNotePoint.y, width: 0.05, height: 0.04),
                            excerpt: excerpt,
                            typedText: text,
                            sourceDevice: UIDevice.current.userInterfaceIdiom == .pad ? "ipad" : "iphone"
                        )
                        showingNoteEditor = false
                        Task { await model.saveAnnotation(ann, session: session) }
                    }
                    .disabled(draftNoteText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }
        }
        .presentationDetents([.medium])
    }

    private func transcriptionSheet(annotation: ReviewAnnotation) -> some View {
        NavigationStack {
            Form {
                Section("Recognized / Typed Text") {
                    TextField("Edit text", text: $transcriptionDraft, axis: .vertical)
                        .lineLimit(4...10)
                }
                Section {
                    Text("Original ink stays intact on this revision.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
            .navigationTitle(annotation.kind == "ink" ? "Handwriting Text" : "Edit Note")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { editingTranscriptionAnnotation = nil }
                }
                ToolbarItem(placement: .destructiveAction) {
                    if annotation.kind == "ink" && annotation.transcribedText != nil {
                        Button("Discard Text", role: .destructive) {
                            var updated = annotation
                            updated.transcribedText = nil
                            updated.transcriptionAccepted = false
                            editingTranscriptionAnnotation = nil
                            Task { await model.saveAnnotation(updated, session: session) }
                        }
                    }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save") {
                        var updated = annotation
                        let trimmed = transcriptionDraft.trimmingCharacters(in: .whitespacesAndNewlines)
                        if annotation.kind == "ink" {
                            updated.transcribedText = trimmed.isEmpty ? nil : trimmed
                            updated.transcriptionAccepted = !trimmed.isEmpty
                        } else {
                            updated.typedText = trimmed
                        }
                        editingTranscriptionAnnotation = nil
                        Task { await model.saveAnnotation(updated, session: session) }
                    }
                }
            }
        }
        .presentationDetents([.medium])
    }

    private var failedOpsBanner: some View {
        VStack(alignment: .leading, spacing: 6) {
            ForEach(model.failedOps) { failure in
                HStack(alignment: .center, spacing: 8) {
                    Image(systemName: "exclamationmark.triangle.fill")
                        .foregroundStyle(.orange)
                    Text(failure.displayMessage)
                        .font(LBTokens.Typography.caption)
                        .foregroundStyle(.primary)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    Button("Retry") {
                        Task { await model.retryFailedOp(failure, session: session) }
                    }
                    .font(LBTokens.Typography.caption.weight(.semibold))
                    .buttonStyle(.bordered)
                    Button("Discard", role: .destructive) {
                        Task { await model.discardFailedOp(failure, session: session) }
                    }
                    .font(LBTokens.Typography.caption)
                    .buttonStyle(.bordered)
                }
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 8)
        .background(Color.orange.opacity(0.12))
    }

    private func reloadCanvasDrawing(resetHistory: Bool) {
        let key = "\(documentID)|\(model.selectedRevisionHash ?? "")|\(model.pageIndex)"
        if resetHistory || loadedCanvasKey != key {
            undoStack = []
            redoStack = []
            loadedCanvasKey = key
        }
        guard let page = model.activePage else {
            drawing = PKDrawing()
            return
        }
        if let existing = currentInkAnnotation(),
           let b64 = existing.pencilKitDataBase64,
           let data = Data(base64Encoded: b64),
           let loaded = try? PKDrawing(data: data) {
            drawing = Self.displayDrawing(from: loaded, annotation: existing, canvasSize: canvasSize, page: page)
        } else {
            drawing = PKDrawing()
        }
    }

    private func currentInkAnnotation() -> ReviewAnnotation? {
        model.currentPageAnnotations.first { $0.kind == "ink" && $0.pencilKitDataBase64 != nil }
    }

    private func commitPencilDrawing(_ newDrawing: PKDrawing, size: CGSize, revision: ReviewRevision) {
        guard size.width > 0, size.height > 0, let page = model.activePage else { return }
        undoStack.append(Self.canonicalDrawing(from: drawing, canvasSize: size, page: page))
        redoStack.removeAll()
        drawing = newDrawing
        let canonical = Self.canonicalDrawing(from: newDrawing, canvasSize: size, page: page)
        saveCanonicalDrawing(canonical, page: page, revision: revision)
    }

    private func undoDrawing() {
        guard let previousCanonical = undoStack.popLast(),
              let rev = model.activeRevision,
              let page = model.activePage else { return }
        redoStack.append(Self.canonicalDrawing(from: drawing, canvasSize: canvasSize, page: page))
        drawing = Self.displayFromCanonical(previousCanonical, canvasSize: canvasSize, page: page)
        saveCanonicalDrawing(previousCanonical, page: page, revision: rev)
    }

    private func redoDrawing() {
        guard let nextCanonical = redoStack.popLast(),
              let rev = model.activeRevision,
              let page = model.activePage else { return }
        undoStack.append(Self.canonicalDrawing(from: drawing, canvasSize: canvasSize, page: page))
        drawing = Self.displayFromCanonical(nextCanonical, canvasSize: canvasSize, page: page)
        saveCanonicalDrawing(nextCanonical, page: page, revision: rev)
    }

    private func saveCanonicalDrawing(_ canonical: PKDrawing, page: ReviewPage, revision: ReviewRevision) {
        guard page.widthPoints > 0, page.heightPoints > 0 else { return }
        let pageSize = CGSize(width: page.widthPoints, height: page.heightPoints)
        let existing = currentInkAnnotation()
        if canonical.strokes.isEmpty {
            if let existing {
                Task { await model.deleteAnnotation(id: existing.id, session: session) }
            }
            return
        }
        let strokes = Self.normalizedStrokes(from: canonical, canvasSize: pageSize)
        let bounds = canonical.bounds
        let rect = ReviewRect(
            x: max(0, min(1, bounds.origin.x / pageSize.width)),
            y: max(0, min(1, bounds.origin.y / pageSize.height)),
            width: max(0.01, min(1, bounds.width / pageSize.width)),
            height: max(0.01, min(1, bounds.height / pageSize.height))
        )
        let b64 = canonical.dataRepresentation().base64EncodedString()
        let excerpt = nearestLineText(at: ReviewPoint(x: rect.x, y: rect.y))
        var ann = existing ?? ReviewAnnotation(
            revisionHash: revision.revisionHash,
            pageIndex: model.pageIndex,
            kind: "ink",
            sourceDevice: UIDevice.current.userInterfaceIdiom == .pad ? "ipad" : "iphone"
        )
        ann.rect = rect
        ann.strokes = strokes
        ann.pencilKitDataBase64 = b64
        ann.excerpt = excerpt
        Task { await model.saveAnnotation(ann, session: session) }
    }

    private static func canonicalDrawing(from display: PKDrawing, canvasSize: CGSize, page: ReviewPage) -> PKDrawing {
        guard canvasSize.width > 0, canvasSize.height > 0, page.widthPoints > 0, page.heightPoints > 0 else {
            return display
        }
        return display.transformed(using: CGAffineTransform(
            scaleX: page.widthPoints / canvasSize.width,
            y: page.heightPoints / canvasSize.height))
    }

    private static func displayFromCanonical(_ canonical: PKDrawing, canvasSize: CGSize, page: ReviewPage) -> PKDrawing {
        guard canvasSize.width > 0, canvasSize.height > 0, page.widthPoints > 0, page.heightPoints > 0 else {
            return canonical
        }
        return canonical.transformed(using: CGAffineTransform(
            scaleX: canvasSize.width / page.widthPoints,
            y: canvasSize.height / page.heightPoints))
    }

    private static func displayDrawing(
        from stored: PKDrawing,
        annotation: ReviewAnnotation,
        canvasSize: CGSize,
        page: ReviewPage
    ) -> PKDrawing {
        guard canvasSize.width > 0, canvasSize.height > 0, page.widthPoints > 0, page.heightPoints > 0 else {
            return stored
        }
        var sourceWidth = page.widthPoints
        var sourceHeight = page.heightPoints
        if let rect = annotation.rect, rect.width > 0.02, rect.height > 0.02, !stored.bounds.isEmpty {
            let expectedWidth = stored.bounds.width / page.widthPoints
            let expectedHeight = stored.bounds.height / page.heightPoints
            let widthDrift = abs(expectedWidth - rect.width) / rect.width
            let heightDrift = abs(expectedHeight - rect.height) / rect.height
            if widthDrift > 0.08 || heightDrift > 0.08 {
                sourceWidth = stored.bounds.width / rect.width
                sourceHeight = stored.bounds.height / rect.height
            }
        }
        guard sourceWidth > 0, sourceHeight > 0 else { return stored }
        return stored.transformed(using: CGAffineTransform(
            scaleX: canvasSize.width / sourceWidth,
            y: canvasSize.height / sourceHeight))
    }

    private func transcribeCurrentPageInk(revision: ReviewRevision) async {
        guard !drawing.strokes.isEmpty else { return }
        guard let targetID = currentInkAnnotation()?.id else { return }
        isTranscribing = true
        defer { isTranscribing = false }
        let bounds = drawing.bounds.insetBy(dx: -16, dy: -16)
        let image = drawing.image(from: bounds, scale: 2.0)
        guard let cgImage = image.cgImage else { return }
        let recognized = await Self.recognizeHandwriting(cgImage: cgImage)
        guard let existing = model.activeAnnotations.first(where: { $0.id == targetID }) else { return }
        var updated = existing
        updated.transcribedText = recognized
        updated.transcriptionAccepted = false
        await model.saveAnnotation(updated, session: session)
        editingTranscriptionAnnotation = updated
        transcriptionDraft = recognized
    }

    private func nearestLineText(at point: ReviewPoint) -> String? {
        guard let lines = model.activePage?.lines, !lines.isEmpty else { return nil }
        let best = lines.min { lhs, rhs in
            let ly = lhs.rect.y + lhs.rect.height * 0.5
            let ry = rhs.rect.y + rhs.rect.height * 0.5
            return abs(ly - point.y) < abs(ry - point.y)
        }
        return best?.text
    }

    private static func normalizedStrokes(from drawing: PKDrawing, canvasSize: CGSize) -> [ReviewStroke] {
        drawing.strokes.map { stroke in
            let isMarker = stroke.ink.inkType == .marker
            let points = stroke.path.interpolatedPoints(by: .distance(4)).map { pt in
                ReviewPoint(
                    x: min(max(0, pt.location.x / canvasSize.width), 1),
                    y: min(max(0, pt.location.y / canvasSize.height), 1)
                )
            }
            return ReviewStroke(
                tool: isMarker ? "highlighter" : "pen",
                color: isMarker ? "#FACC15" : "#0F766E",
                widthNormalized: isMarker ? 0.022 : 0.0045,
                points: points
            )
        }
    }

    private static func recognizeHandwriting(cgImage: CGImage) async -> String {
        await withCheckedContinuation { continuation in
            DispatchQueue.global(qos: .userInitiated).async {
                let request = VNRecognizeTextRequest()
                request.recognitionLevel = .accurate
                request.usesLanguageCorrection = true
                let handler = VNImageRequestHandler(cgImage: cgImage, options: [:])
                do {
                    try handler.perform([request])
                    let lines = (request.results ?? []).compactMap { $0.topCandidates(1).first?.string }
                    continuation.resume(returning: lines.joined(separator: " "))
                } catch {
                    continuation.resume(returning: "")
                }
            }
        }
    }
}

struct ReviewPageTypographyView: View {
    let page: ReviewPage
    let revision: ReviewRevision
    let pageNumber: Int
    let totalPages: Int

    private static let paperBackground = Color(red: 0.98, green: 0.968, blue: 0.941)
    private static let inkColor = Color(red: 0.12, green: 0.11, blue: 0.10)

    var body: some View {
        GeometryReader { proxy in
            let size = proxy.size
            ZStack(alignment: .topLeading) {
                Self.paperBackground
                if page.lines.isEmpty {
                    Text(page.plainText)
                        .font(.custom("Georgia", size: max(10, size.width * 0.026)))
                        .foregroundStyle(Self.inkColor)
                        .padding(size.width * (page.marginPoints / max(1, page.widthPoints)))
                } else {
                    ForEach(Array(page.lines.enumerated()), id: \.offset) { _, line in
                        let display = line.prefix.map { "\($0) \(line.text)" } ?? line.text
                        Text(display)
                            .font(font(for: line, pageWidth: size.width))
                            .foregroundStyle(Self.inkColor)
                            .lineLimit(nil)
                            .fixedSize(horizontal: false, vertical: true)
                            .frame(width: max(20, line.rect.width * size.width), alignment: .leading)
                            .position(
                                x: (line.rect.x + line.rect.width * 0.5) * size.width,
                                y: (line.rect.y + line.rect.height * 0.5) * size.height
                            )
                    }
                }
                VStack {
                    Spacer()
                    HStack {
                        Text("#\(revision.shortHash)")
                            .monospaced()
                        Spacer()
                        Text("Page \(pageNumber) / \(totalPages)")
                    }
                    .font(.system(size: max(8, size.width * 0.02)))
                    .foregroundStyle(.secondary)
                    .padding(.horizontal, size.width * 0.13)
                    .padding(.bottom, size.height * 0.03)
                }
            }
        }
    }

    private func font(for line: ReviewLayoutLine, pageWidth: Double) -> Font {
        let scale = pageWidth / max(1, page.widthPoints)
        let baseSize: Double
        switch line.kind {
        case "heading1": baseSize = 16.5 * scale
        case "heading2": baseSize = 13.5 * scale
        case "heading3": baseSize = 12.0 * scale
        case "code": baseSize = 9.5 * scale
        default: baseSize = 11.0 * scale
        }
        if line.isCode || line.kind == "code" {
            return .system(size: max(8, baseSize), design: .monospaced)
        }
        if line.isBold || line.kind.hasPrefix("heading") {
            return .custom("Georgia-Bold", size: max(9, baseSize))
        }
        if line.isItalic {
            return .custom("Georgia-Italic", size: max(9, baseSize))
        }
        return .custom("Georgia", size: max(9, baseSize))
    }
}

struct PencilKitPageOverlay: UIViewRepresentable {
    @Binding var drawing: PKDrawing
    let tool: ReaderTool
    let onCommit: (PKDrawing) -> Void

    func makeCoordinator() -> Coordinator {
        Coordinator(self)
    }

    func makeUIView(context: Context) -> PKCanvasView {
        let view = PKCanvasView()
        view.backgroundColor = .clear
        view.isOpaque = false
        view.drawingPolicy = .anyInput
        view.delegate = context.coordinator
        view.drawing = drawing
        applyTool(to: view)
        return view
    }

    func updateUIView(_ uiView: PKCanvasView, context: Context) {
        context.coordinator.parent = self
        if uiView.drawing.dataRepresentation() != drawing.dataRepresentation() {
            context.coordinator.suppressDelegate = true
            uiView.drawing = drawing
            context.coordinator.suppressDelegate = false
        }
        applyTool(to: uiView)
    }

    private func applyTool(to view: PKCanvasView) {
        switch tool {
        case .pen:
            view.tool = PKInkingTool(.pen, color: UIColor(red: 0.06, green: 0.46, blue: 0.43, alpha: 1), width: 2.2)
        case .highlighter:
            view.tool = PKInkingTool(.marker, color: UIColor.systemYellow.withAlphaComponent(0.45), width: 14)
        case .pan, .note:
            break
        }
    }

    final class Coordinator: NSObject, PKCanvasViewDelegate {
        var parent: PencilKitPageOverlay
        var suppressDelegate = false

        init(_ parent: PencilKitPageOverlay) {
            self.parent = parent
        }

        func canvasViewDrawingDidChange(_ canvasView: PKCanvasView) {
            guard !suppressDelegate else { return }
            let updated = canvasView.drawing
            parent.onCommit(updated)
        }
    }
}
