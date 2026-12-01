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

enum ReaderPenColor: String, CaseIterable, Identifiable {
    case teal
    case ink
    case crimson
    case cobalt

    var id: String { rawValue }

    var label: String {
        switch self {
        case .teal: "Teal"
        case .ink: "Ink"
        case .crimson: "Crimson"
        case .cobalt: "Cobalt"
        }
    }

    var hexString: String {
        switch self {
        case .teal: "#0F766E"
        case .ink: "#1E1B18"
        case .crimson: "#B8292F"
        case .cobalt: "#1D4ED8"
        }
    }

    func uiColor(darkPaper: Bool) -> UIColor {
        switch self {
        case .teal:
            darkPaper
                ? UIColor(red: 0.34, green: 0.80, blue: 0.74, alpha: 1)
                : UIColor(red: 0.06, green: 0.46, blue: 0.43, alpha: 1)
        case .ink:
            darkPaper
                ? UIColor(red: 0.90, green: 0.87, blue: 0.82, alpha: 1)
                : UIColor(red: 0.14, green: 0.13, blue: 0.12, alpha: 1)
        case .crimson:
            darkPaper
                ? UIColor(red: 0.92, green: 0.45, blue: 0.44, alpha: 1)
                : UIColor(red: 0.72, green: 0.18, blue: 0.20, alpha: 1)
        case .cobalt:
            darkPaper
                ? UIColor(red: 0.49, green: 0.67, blue: 0.96, alpha: 1)
                : UIColor(red: 0.14, green: 0.34, blue: 0.78, alpha: 1)
        }
    }

    func swatchColor(darkPaper: Bool) -> Color {
        Color(uiColor: uiColor(darkPaper: darkPaper))
    }
}

struct ReviewPaperPalette {
    let isDarkPaper: Bool
    let deskBackground: Color
    let sheetBackground: Color
    let sheetBorder: Color
    let sheetShadow: Color
    let ink: Color
    let mutedInk: Color
    let footerRule: Color
    let codeFill: Color
    let quoteRule: Color
    let highlightFill: Color

    static func resolve(colorScheme: ColorScheme, preferLightPaper: Bool) -> ReviewPaperPalette {
        if colorScheme == .dark && !preferLightPaper {
            return ReviewPaperPalette(
                isDarkPaper: true,
                deskBackground: Color(red: 0.086, green: 0.084, blue: 0.082),
                sheetBackground: Color(red: 0.137, green: 0.131, blue: 0.124),
                sheetBorder: Color.white.opacity(0.08),
                sheetShadow: Color.black.opacity(0.42),
                ink: Color(red: 0.898, green: 0.875, blue: 0.835),
                mutedInk: Color(red: 0.612, green: 0.584, blue: 0.545),
                footerRule: Color.white.opacity(0.10),
                codeFill: Color.white.opacity(0.06),
                quoteRule: Color.white.opacity(0.24),
                highlightFill: Color(red: 0.88, green: 0.68, blue: 0.24).opacity(0.24)
            )
        }
        return ReviewPaperPalette(
            isDarkPaper: false,
            deskBackground: colorScheme == .dark
                ? Color(red: 0.105, green: 0.102, blue: 0.098)
                : Color(red: 0.918, green: 0.902, blue: 0.874),
            sheetBackground: Color(red: 0.976, green: 0.965, blue: 0.937),
            sheetBorder: Color.black.opacity(0.08),
            sheetShadow: Color.black.opacity(colorScheme == .dark ? 0.36 : 0.10),
            ink: Color(red: 0.153, green: 0.141, blue: 0.129),
            mutedInk: Color(red: 0.463, green: 0.439, blue: 0.404),
            footerRule: Color(red: 0.855, green: 0.831, blue: 0.776),
            codeFill: Color(red: 0.937, green: 0.918, blue: 0.878),
            quoteRule: Color(red: 0.745, green: 0.710, blue: 0.651),
            highlightFill: Color(red: 0.95, green: 0.79, blue: 0.24).opacity(0.28)
        )
    }
}

struct ReviewDeskReaderScreen: View {
    let documentID: String
    let revisionHash: String?

    @Environment(CompanionSession.self) private var session
    @Environment(AppNavigator.self) private var navigator
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @AppStorage("reviewDesk.preferLightPaper") private var preferLightPaper = false

    @State private var model: ReviewDocumentModel
    @State private var tool: ReaderTool = .pan
    @State private var penColor: ReaderPenColor = .teal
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

    private var palette: ReviewPaperPalette {
        ReviewPaperPalette.resolve(colorScheme: colorScheme, preferLightPaper: preferLightPaper)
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
                ZStack(alignment: .bottom) {
                    pageViewport(document: document, revision: revision)
                    floatingToolDock(revision: revision)
                        .padding(.horizontal, 16)
                        .padding(.bottom, 16)
                }
            }
            if showNotesPanel {
                Rectangle()
                    .fill(LBTokens.Palette.separator)
                    .frame(width: 1)
                notesSidebar(revision: revision)
                    .frame(width: 288)
                    .transition(.move(edge: .trailing).combined(with: .opacity))
            }
        }
        .workspaceAnimation(.drawer, value: showNotesPanel)
    }

    private func headerBar(document: ReviewDocument, revision: ReviewRevision) -> some View {
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                VStack(alignment: .leading, spacing: 3) {
                    HStack(spacing: 8) {
                        BrandChip(document.kindLabel, size: .compact, tint: document.kind == "plan" ? Brand.teal : nil)
                        Text(document.title)
                            .font(LBTokens.Typography.body.weight(.semibold))
                            .lineLimit(1)
                    }
                    HStack(spacing: 6) {
                        Text(document.sourceLabel)
                        Text("· #\(revision.shortHash)")
                            .monospaced()
                        if revision.revisionHash != document.currentRevisionHash {
                            Text("· Older revision")
                                .foregroundStyle(LBTokens.Palette.attentionText)
                        }
                        if revision.truncated {
                            Text("· Truncated at 2 pages")
                                .foregroundStyle(LBTokens.Palette.attentionText)
                        }
                    }
                    .font(LBTokens.Typography.caption)
                    .workspaceSupportingForeground()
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
                        BrandChip(
                            icon: "clock.arrow.circlepath",
                            "#\(revision.shortHash)",
                            size: .compact
                        )
                    }
                }
                if let meetingID = document.sourceMeetingId {
                    NavigationLink(value: MeetingRoute(id: meetingID)) {
                        BrandChip(icon: "waveform.circle", "Meeting", size: .compact, tint: Brand.teal)
                    }
                    .buttonStyle(.plain)
                    .lbHoverEffect()
                } else if let projectID = document.sourceProjectId {
                    NavigationLink(value: ProjectRoute(id: projectID)) {
                        BrandChip(icon: "folder", "Project", size: .compact, tint: Brand.teal)
                    }
                    .buttonStyle(.plain)
                    .lbHoverEffect()
                }
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 10)
            .background(.ultraThinMaterial)

            Rectangle()
                .fill(LBTokens.Palette.separator)
                .frame(height: 1)

            if !model.failedOps.isEmpty {
                failedOpsBanner
                    .padding(.horizontal, 16)
                    .padding(.vertical, 10)
                    .background(palette.deskBackground)
            }
        }
    }

    private func floatingToolDock(revision: ReviewRevision) -> some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 6) {
                HStack(spacing: 3) {
                    toolButton(.pan, icon: "hand.point.up.left", label: "Pan")
                    toolButton(.note, icon: "note.text.badge.plus", label: "Note")
                    toolButton(.pen, icon: "pencil.tip", label: "Pen")
                    toolButton(.highlighter, icon: "highlighter", label: "Highlight")
                }

                if tool == .pen {
                    dockDivider
                    HStack(spacing: 7) {
                        ForEach(ReaderPenColor.allCases) { swatch in
                            Button {
                                penColor = swatch
                            } label: {
                                Circle()
                                    .fill(swatch.swatchColor(darkPaper: palette.isDarkPaper))
                                    .frame(width: 17, height: 17)
                                    .overlay {
                                        if penColor == swatch {
                                            Circle()
                                                .strokeBorder(Color.primary.opacity(0.65), lineWidth: 2)
                                                .padding(-3)
                                        }
                                    }
                            }
                            .buttonStyle(.plain)
                            .accessibilityLabel(swatch.label)
                        }
                    }
                    .padding(.horizontal, 4)
                    .transition(.opacity.combined(with: .scale(scale: 0.92)))
                }

                dockDivider

                HStack(spacing: 2) {
                    Button {
                        undoDrawing()
                    } label: {
                        Image(systemName: "arrow.uturn.backward")
                            .font(.subheadline.weight(.medium))
                            .frame(width: 30, height: 30)
                    }
                    .buttonStyle(.plain)
                    .foregroundStyle(undoStack.isEmpty ? AnyShapeStyle(.tertiary) : AnyShapeStyle(.primary))
                    .disabled(undoStack.isEmpty)
                    .accessibilityLabel("Undo")

                    Button {
                        redoDrawing()
                    } label: {
                        Image(systemName: "arrow.uturn.forward")
                            .font(.subheadline.weight(.medium))
                            .frame(width: 30, height: 30)
                    }
                    .buttonStyle(.plain)
                    .foregroundStyle(redoStack.isEmpty ? AnyShapeStyle(.tertiary) : AnyShapeStyle(.primary))
                    .disabled(redoStack.isEmpty)
                    .accessibilityLabel("Redo")
                }

                if !drawing.strokes.isEmpty {
                    dockDivider
                    Button {
                        Task { await transcribeCurrentPageInk(revision: revision) }
                    } label: {
                        HStack(spacing: 5) {
                            if isTranscribing {
                                ProgressView().controlSize(.small)
                            } else {
                                Image(systemName: "text.viewfinder")
                                Text("Transcribe")
                            }
                        }
                        .font(LBTokens.Typography.caption.weight(.medium))
                        .foregroundStyle(Brand.teal)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 6)
                        .background(LBTokens.Palette.accentWash, in: Capsule())
                    }
                    .buttonStyle(.plain)
                    .disabled(isTranscribing)
                    .transition(.opacity.combined(with: .scale(scale: 0.94)))
                }

                dockDivider

                HStack(spacing: 4) {
                    Button {
                        model.pageIndex = max(0, model.pageIndex - 1)
                    } label: {
                        Image(systemName: "chevron.left")
                            .font(.caption.weight(.semibold))
                            .frame(width: 26, height: 28)
                    }
                    .buttonStyle(.plain)
                    .foregroundStyle(model.pageIndex <= 0 ? AnyShapeStyle(.tertiary) : AnyShapeStyle(.primary))
                    .disabled(model.pageIndex <= 0)

                    Text("\(model.pageIndex + 1) / \(max(1, revision.pages.count))")
                        .font(LBTokens.Typography.caption.weight(.medium).monospacedDigit())
                        .workspaceSupportingForeground()
                        .padding(.horizontal, 4)

                    Button {
                        model.pageIndex = min(max(0, revision.pages.count - 1), model.pageIndex + 1)
                    } label: {
                        Image(systemName: "chevron.right")
                            .font(.caption.weight(.semibold))
                            .frame(width: 26, height: 28)
                    }
                    .buttonStyle(.plain)
                    .foregroundStyle(
                        model.pageIndex + 1 >= revision.pages.count ? AnyShapeStyle(.tertiary) : AnyShapeStyle(.primary)
                    )
                    .disabled(model.pageIndex + 1 >= revision.pages.count)
                }
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 7)
        }
        .fixedSize(horizontal: true, vertical: true)
        .lbFloatingComposer()
        .shadow(color: Color.black.opacity(colorScheme == .dark ? 0.32 : 0.10), radius: 14, y: 6)
        .workspaceAnimation(.selection, value: tool)
        .workspaceAnimation(.disclosure, value: drawing.strokes.isEmpty)
    }

    private var dockDivider: some View {
        Rectangle()
            .fill(LBTokens.Palette.separator)
            .frame(width: 1, height: 18)
            .padding(.horizontal, 2)
    }

    private func toolButton(_ target: ReaderTool, icon: String, label: String) -> some View {
        let selected = tool == target
        return Button {
            withAnimation(WorkspaceMotion.animation(.selection, reduceMotion: reduceMotion)) {
                tool = target
            }
        } label: {
            Image(systemName: icon)
                .font(.subheadline.weight(selected ? .semibold : .regular))
                .frame(width: 34, height: 30)
                .background(selected ? Brand.tealFill : Color.clear, in: Capsule())
                .foregroundStyle(selected ? Color.white : Color.primary)
        }
        .buttonStyle(.plain)
        .lbHoverEffect()
        .accessibilityLabel(label)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }

    private func pageViewport(document: ReviewDocument, revision: ReviewRevision) -> some View {
        ScrollView([.vertical, .horizontal]) {
            if let page = model.activePage {
                let sheetShape = RoundedRectangle(cornerRadius: 10, style: .continuous)
                GeometryReader { proxy in
                    let size = proxy.size
                    ZStack(alignment: .topLeading) {
                        ReviewPageTypographyView(
                            page: page,
                            revision: revision,
                            pageNumber: model.pageIndex + 1,
                            totalPages: max(1, revision.pages.count),
                            palette: palette
                        )
                        existingVectorInkOverlay(size: size)
                        notePinOverlay(size: size)
                        PencilKitPageOverlay(
                            drawing: $drawing,
                            tool: tool,
                            penColor: penColor,
                            darkPaper: palette.isDarkPaper,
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
                .frame(minWidth: 320, maxWidth: 660)
                .clipShape(sheetShape)
                .overlay {
                    sheetShape
                        .strokeBorder(palette.sheetBorder, lineWidth: 1)
                        .allowsHitTesting(false)
                }
                .shadow(color: palette.sheetShadow, radius: 18, y: 8)
                .padding(.top, 24)
                .padding(.horizontal, 24)
                .padding(.bottom, 92)
                .frame(maxWidth: .infinity)
            }
        }
        .background(palette.deskBackground)
    }

    private func existingVectorInkOverlay(size: CGSize) -> some View {
        Canvas { context, canvasSize in
            for ann in model.currentPageAnnotations where ann.pencilKitDataBase64 == nil {
                if ann.kind == "highlight", let rect = ann.rect, ann.strokes.isEmpty {
                    let cgRect = CGRect(
                        x: rect.x * canvasSize.width,
                        y: rect.y * canvasSize.height,
                        width: rect.width * canvasSize.width,
                        height: rect.height * canvasSize.height
                    )
                    context.fill(
                        Path(roundedRect: cgRect, cornerRadius: 3),
                        with: .color(palette.highlightFill)
                    )
                }
                for stroke in ann.strokes where stroke.points.count >= 2 {
                    var path = Path()
                    let first = stroke.points[0]
                    path.move(to: CGPoint(x: first.x * canvasSize.width, y: first.y * canvasSize.height))
                    for pt in stroke.points.dropFirst() {
                        path.addLine(to: CGPoint(x: pt.x * canvasSize.width, y: pt.y * canvasSize.height))
                    }
                    let lineWidth = max(1.5, stroke.widthNormalized * canvasSize.width)
                    let isHighlighter = stroke.tool == "highlighter"
                    let color = isHighlighter
                        ? palette.highlightFill
                        : resolvedStrokeColor(hex: stroke.color, darkPaper: palette.isDarkPaper)
                    context.stroke(
                        path,
                        with: .color(color),
                        style: StrokeStyle(lineWidth: lineWidth, lineCap: .round, lineJoin: .round)
                    )
                }
            }
        }
        .allowsHitTesting(false)
    }

    private func resolvedStrokeColor(hex: String, darkPaper: Bool) -> Color {
        switch hex.lowercased() {
        case "#b8292f", "crimson":
            return ReaderPenColor.crimson.swatchColor(darkPaper: darkPaper)
        case "#1d4ed8", "cobalt":
            return ReaderPenColor.cobalt.swatchColor(darkPaper: darkPaper)
        case "#1e1b18", "ink":
            return ReaderPenColor.ink.swatchColor(darkPaper: darkPaper)
        default:
            return ReaderPenColor.teal.swatchColor(darkPaper: darkPaper)
        }
    }

    private func notePinOverlay(size: CGSize) -> some View {
        let notes = model.currentPageAnnotations.filter { $0.kind == "typedNote" || $0.kind == "note" }
        return ForEach(Array(notes.enumerated()), id: \.element.id) { index, ann in
            if let rect = ann.rect {
                Button {
                    editingTranscriptionAnnotation = ann
                    transcriptionDraft = ann.typedText ?? ""
                } label: {
                    Text("\(index + 1)")
                        .font(.caption2.weight(.bold).monospacedDigit())
                        .foregroundStyle(Color.white)
                        .frame(width: 22, height: 22)
                        .background(Brand.tealFill, in: Circle())
                        .overlay {
                            Circle()
                                .strokeBorder(palette.sheetBackground, lineWidth: 1.5)
                        }
                        .shadow(color: Color.black.opacity(0.22), radius: 3, y: 1)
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
            HStack(spacing: 8) {
                Text("Review Notes")
                    .font(LBTokens.Typography.section)
                Spacer()
                if !model.activeAnnotations.isEmpty {
                    BrandChip("\(model.activeAnnotations.count)", size: .compact)
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 12)

            Rectangle()
                .fill(LBTokens.Palette.separator)
                .frame(height: 1)

            if model.activeAnnotations.isEmpty {
                VStack(spacing: 10) {
                    Image(systemName: "pencil.and.outline")
                        .font(.title3)
                        .workspaceSupportingForeground()
                    Text("No notes on #\(revision.shortHash)")
                        .font(LBTokens.Typography.secondary.weight(.medium))
                    Text("Pick Pen, Highlight, or Note from the dock below to mark up this page.")
                        .font(LBTokens.Typography.caption)
                        .workspaceSupportingForeground()
                        .multilineTextAlignment(.center)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .padding(24)
            } else {
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 10) {
                        ForEach(model.activeAnnotations) { ann in
                            noteCard(ann)
                        }
                    }
                    .padding(12)
                }
            }

            if let error = model.errorMessage {
                Text(error)
                    .font(LBTokens.Typography.caption)
                    .foregroundStyle(LBTokens.Palette.recordingText)
                    .padding(12)
            }
        }
        .background(Color(uiColor: .secondarySystemGroupedBackground))
    }

    private func noteCard(_ ann: ReviewAnnotation) -> some View {
        let onCurrentPage = ann.pageIndex == model.pageIndex
        return VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                BrandChip(
                    "p.\(ann.pageIndex + 1)",
                    size: .compact,
                    tint: onCurrentPage ? Brand.teal : nil
                )
                Text(annotationKindLabel(ann.kind))
                    .font(.caption2.weight(.medium))
                    .workspaceSupportingForeground()
                Spacer()
                Button {
                    Task { await model.deleteAnnotation(id: ann.id, session: session) }
                } label: {
                    Image(systemName: "trash")
                        .font(.caption2)
                        .workspaceSupportingForeground()
                        .padding(4)
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Delete note")
            }

            if let excerpt = ann.excerpt, !excerpt.isEmpty {
                HStack(alignment: .top, spacing: 8) {
                    RoundedRectangle(cornerRadius: 1.5)
                        .fill(Brand.teal.opacity(0.45))
                        .frame(width: 2.5)
                    Text("“\(excerpt)”")
                        .font(LBTokens.Typography.caption)
                        .italic()
                        .workspaceSupportingForeground()
                        .lineLimit(2)
                }
                .fixedSize(horizontal: false, vertical: true)
            }

            Text(ann.displayNote)
                .font(LBTokens.Typography.secondary)
                .foregroundStyle(.primary)

            if ann.kind == "ink" {
                Button {
                    editingTranscriptionAnnotation = ann
                    transcriptionDraft = ann.transcribedText ?? ann.typedText ?? ""
                } label: {
                    Label("Edit text", systemImage: "text.cursor")
                        .font(LBTokens.Typography.caption.weight(.medium))
                }
                .buttonStyle(.workspaceLink)
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .lbGroupedSurface(radius: LBTokens.Radius.card)
        .contentShape(RoundedRectangle(cornerRadius: LBTokens.Radius.card, style: .continuous))
        .onTapGesture {
            model.pageIndex = ann.pageIndex
        }
        .lbHoverEffect()
    }

    private func annotationKindLabel(_ kind: String) -> String {
        switch kind {
        case "typedNote", "note": "Note"
        case "ink": "Ink"
        case "highlight": "Highlight"
        default: kind.capitalized
        }
    }

    @ToolbarContentBuilder
    private var readerToolbar: some ToolbarContent {
        ToolbarItemGroup(placement: .primaryAction) {
            Button {
                withAnimation(WorkspaceMotion.animation(.drawer, reduceMotion: reduceMotion)) {
                    showNotesPanel.toggle()
                }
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
                    if colorScheme == .dark {
                        Divider()
                        Button {
                            preferLightPaper.toggle()
                        } label: {
                            Label(
                                preferLightPaper ? "Match Dark Appearance" : "Use Light Paper",
                                systemImage: preferLightPaper ? "moon.stars" : "sun.max"
                            )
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
        VStack(alignment: .leading, spacing: 8) {
            ForEach(model.failedOps) { failure in
                HStack(alignment: .center, spacing: 8) {
                    Image(systemName: "exclamationmark.triangle.fill")
                        .foregroundStyle(LBTokens.Palette.attentionText)
                    Text(failure.displayMessage)
                        .font(LBTokens.Typography.caption)
                        .foregroundStyle(.primary)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    Button("Retry") {
                        Task { await model.retryFailedOp(failure, session: session) }
                    }
                    .font(LBTokens.Typography.caption.weight(.semibold))
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                    Button("Discard", role: .destructive) {
                        Task { await model.discardFailedOp(failure, session: session) }
                    }
                    .font(LBTokens.Typography.caption)
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                }
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .lbStatusSurface(LBTokens.Palette.attention, radius: LBTokens.Radius.panel)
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
        let strokes = Self.normalizedStrokes(from: canonical, canvasSize: pageSize, fallbackColor: penColor)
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

    private static func normalizedStrokes(
        from drawing: PKDrawing,
        canvasSize: CGSize,
        fallbackColor: ReaderPenColor
    ) -> [ReviewStroke] {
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
                color: isMarker ? "#EAB308" : strokeColorHex(for: stroke.ink.color, fallback: fallbackColor),
                widthNormalized: isMarker ? 0.022 : 0.0045,
                points: points
            )
        }
    }

    private static func strokeColorHex(for uiColor: UIColor, fallback: ReaderPenColor) -> String {
        var r: CGFloat = 0
        var g: CGFloat = 0
        var b: CGFloat = 0
        var a: CGFloat = 0
        guard uiColor.getRed(&r, green: &g, blue: &b, alpha: &a) else {
            return fallback.hexString
        }
        if r > g + 0.15 && r > b + 0.15 { return ReaderPenColor.crimson.hexString }
        if b > r + 0.12 && b > g + 0.05 { return ReaderPenColor.cobalt.hexString }
        if g > r + 0.10 && b > r + 0.08 { return ReaderPenColor.teal.hexString }
        if abs(r - g) < 0.08 && abs(g - b) < 0.08 { return ReaderPenColor.ink.hexString }
        return fallback.hexString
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
    let palette: ReviewPaperPalette

    var body: some View {
        GeometryReader { proxy in
            let size = proxy.size
            let marginX = size.width * (page.marginPoints / max(1, page.widthPoints))
            ZStack(alignment: .topLeading) {
                palette.sheetBackground
                if page.lines.isEmpty {
                    Text(page.plainText)
                        .font(.custom("Georgia", size: max(10, size.width * 0.026)))
                        .foregroundStyle(palette.ink)
                        .padding(marginX)
                } else {
                    ForEach(Array(page.lines.enumerated()), id: \.offset) { _, line in
                        lineView(line, size: size)
                    }
                }
                VStack(spacing: 4) {
                    Spacer()
                    Rectangle()
                        .fill(palette.footerRule)
                        .frame(height: 0.5)
                        .padding(.horizontal, marginX)
                    HStack {
                        Text("\(pageNumber) / \(totalPages)")
                            .monospacedDigit()
                        Spacer()
                        Text(revision.shortHash)
                            .monospaced()
                    }
                    .font(.system(size: max(8, size.width * 0.019), design: .monospaced))
                    .foregroundStyle(palette.mutedInk)
                    .padding(.horizontal, marginX)
                    .padding(.bottom, max(8, size.height * 0.025))
                }
            }
        }
    }

    @ViewBuilder
    private func lineView(_ line: ReviewLayoutLine, size: CGSize) -> some View {
        let w = max(20, line.rect.width * size.width)
        let h = max(10, line.rect.height * size.height)
        let cx = (line.rect.x + line.rect.width * 0.5) * size.width
        let cy = (line.rect.y + line.rect.height * 0.5) * size.height

        if line.kind == "rule" {
            Rectangle()
                .fill(palette.footerRule)
                .frame(width: w, height: 0.75)
                .position(x: cx, y: cy)
        } else {
            let display = line.prefix.map { "\($0) \(line.text)" } ?? line.text
            let textColor: Color = {
                switch line.kind {
                case "quote": palette.mutedInk
                case "truncationMarker": LBTokens.Palette.attentionText
                default: palette.ink
                }
            }()

            ZStack(alignment: .leading) {
                if line.kind == "code" {
                    RoundedRectangle(cornerRadius: 3, style: .continuous)
                        .fill(palette.codeFill)
                        .frame(width: w + 8, height: h + 2)
                        .offset(x: -4)
                }
                if line.kind == "quote" {
                    RoundedRectangle(cornerRadius: 1)
                        .fill(palette.quoteRule)
                        .frame(width: 2, height: max(8, h - 2))
                        .offset(x: -8)
                }
                Text(display)
                    .font(font(for: line, pageWidth: size.width))
                    .foregroundStyle(textColor)
                    .lineLimit(nil)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(width: w, alignment: .leading)
            }
            .position(x: cx, y: cy)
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
    let penColor: ReaderPenColor
    let darkPaper: Bool
    let onCommit: (PKDrawing) -> Void

    func makeCoordinator() -> Coordinator {
        Coordinator(self)
    }

    func makeUIView(context: Context) -> PKCanvasView {
        let view = PKCanvasView()
        view.backgroundColor = .clear
        view.isOpaque = false
        view.drawingPolicy = .anyInput
        view.overrideUserInterfaceStyle = darkPaper ? .dark : .light
        view.delegate = context.coordinator
        view.drawing = drawing
        applyTool(to: view)
        return view
    }

    func updateUIView(_ uiView: PKCanvasView, context: Context) {
        context.coordinator.parent = self
        uiView.overrideUserInterfaceStyle = darkPaper ? .dark : .light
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
            view.tool = PKInkingTool(.pen, color: penColor.uiColor(darkPaper: darkPaper), width: 2.2)
        case .highlighter:
            let tint = darkPaper
                ? UIColor(red: 0.90, green: 0.72, blue: 0.25, alpha: 0.30)
                : UIColor(red: 0.96, green: 0.80, blue: 0.24, alpha: 0.32)
            view.tool = PKInkingTool(.marker, color: tint, width: 14)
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
