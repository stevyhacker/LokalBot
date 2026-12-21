import CoreTransferable
import LokalBotSync
import SwiftUI
import UniformTypeIdentifiers
#if os(macOS)
import AppKit
#else
import LokalBotCompanionKit
import UIKit
#endif

extension MeetingShare {
    var shareFormats: [ShareFormat] {
        let hasSummary = summary?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
        let hasActions = actions.contains { $0.status != .done && !$0.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
        let hasOutcomes = (decisions + openQuestions).contains { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
        var result: [ShareFormat] = []
        if hasSummary || hasOutcomes || hasActions { result.append(.recap) }
        if hasActions { result.append(.actions) }
        if hasSummary { result.append(.summary) }
        if notes?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false { result.append(.notes) }
        if transcript.contains(where: { !$0.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }) {
            result.append(.transcript)
        }
        if !result.isEmpty || actions.contains(where: { !$0.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }) {
            result += [.markdown, .html]
        }
        return result
    }
}

struct MeetingShareSelection: Equatable, Sendable {
    var format: ShareFormat
    var includeNotes = false
    var includeTranscript = false
    var includeAttribution = false

    var isDocument: Bool { format == .markdown || format == .html }

    func render(_ source: MeetingShare) -> MeetingShareContent {
        var input = source
        if format != .notes && !(isDocument && includeNotes) { input.notes = nil }
        if format != .transcript && !(isDocument && includeTranscript) { input.transcript = [] }
        return renderMeetingShare(meeting: input, format: format, includeAttribution: includeAttribution)
    }
}

struct MeetingShareSheet: View {
    private let source: MeetingShare
    private let formats: [ShareFormat]
    @State private var selection: MeetingShareSelection
    @State private var rendered: (selection: MeetingShareSelection, output: MeetingShareContent)?

    init(source: MeetingShare, format: ShareFormat = .recap, includeAttribution: Bool = false) {
        self.source = source
        formats = source.shareFormats
        let initial = formats.contains(format) ? format : .markdown
        _selection = State(initialValue: MeetingShareSelection(format: initial, includeAttribution: includeAttribution))
    }

    private var content: MeetingShareContent? {
        rendered?.selection == selection ? rendered?.output : nil
    }

    var body: some View {
        ShareReviewSheet(title: "Share", content: content, format: selection.format) {
            Picker("Format", selection: $selection.format) {
                ForEach(formats, id: \.self) { format in
                    Text(label(format)).tag(format)
                }
            }
            .pickerStyle(.menu)
            .accessibilityIdentifier("meeting.share.format")
        } options: {
            if selection.isDocument && formats.contains(.notes) {
                Toggle("Your notes", isOn: $selection.includeNotes)
                    .accessibilityIdentifier("meeting.share.notes")
            }
            if selection.isDocument && formats.contains(.transcript) {
                Toggle("Include the transcript", isOn: $selection.includeTranscript)
                    .accessibilityIdentifier("meeting.share.transcript")
            }
            if selection.isDocument || selection.format == .recap {
                Toggle("Include LokalBot credit", isOn: $selection.includeAttribution)
                    .font(.callout)
                    .accessibilityIdentifier("meeting.share.attribution")
            }
        }
        .task(id: selection) {
            let request = selection
            let output = await Task.detached(priority: .userInitiated) { [source] in
                request.render(source)
            }.value
            guard !Task.isCancelled else { return }
            rendered = (request, output)
        }
    }

    private func label(_ format: ShareFormat) -> LocalizedStringKey {
        switch format {
        case .recap: "Recap"
        case .actions: "Actions"
        case .summary: "Summary"
        case .notes: "Your notes"
        case .transcript: "Transcript"
        case .markdown: "Markdown"
        case .html: "HTML"
        }
    }
}

struct ShareReviewSheet<PickerContent: View, Options: View>: View {
    let title: LocalizedStringKey
    let content: MeetingShareContent?
    let format: ShareFormat
    @ViewBuilder let picker: () -> PickerContent
    @ViewBuilder let options: () -> Options
    @Environment(\.dismiss) private var dismiss
    @State private var copied = false
    @State private var exporting = false
    @State private var error: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack {
                Text(title).font(.title2.bold())
                Spacer()
                picker()
                Button("Done") { dismiss() }
                    .keyboardShortcut(.cancelAction)
            }
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    options()
                    if let content {
                        if content.text.isEmpty {
                            Text("Choose items…").foregroundStyle(.secondary)
                        } else if let markdown = content.preview {
                            MarkdownText(markdown)
                                .textSelection(.enabled)
                                .fixedSize(horizontal: false, vertical: true)
                                .accessibilityIdentifier("share.preview")
                        } else {
                            Text(verbatim: content.text)
                                .font(.body)
                                .lineSpacing(3)
                                .textSelection(.enabled)
                                .fixedSize(horizontal: false, vertical: true)
                                .accessibilityIdentifier("share.preview")
                        }
                    } else {
                        ProgressView()
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(14)
            }
            .id(format)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 12))
            if let error {
                Text(verbatim: error).foregroundStyle(.red).font(.callout)
            }
            if let content, !content.text.isEmpty {
                controls(content)
            }
        }
        .padding(20)
        #if os(macOS)
        .frame(width: 580, height: 560)
        #endif
        .onChange(of: content) {
            copied = false
            error = nil
        }
    }

    private func controls(_ output: MeetingShareContent) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            if let name = output.filename {
                Text(verbatim: name).font(.caption).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
            }
            HStack(spacing: 10) {
                if format != .html {
                    Button {
                        #if os(macOS)
                        NSPasteboard.general.clearContents()
                        copied = NSPasteboard.general.setString(output.text, forType: .string)
                        #else
                        UIPasteboard.general.string = output.text
                        copied = true
                        #endif
                    } label: {
                        Label(copied ? "Copied" : "Copy", systemImage: copied ? "checkmark" : "doc.on.doc")
                    }
                    .accessibilityIdentifier("share.copy")
                }
                Spacer(minLength: 0)
                if let name = output.filename {
                    let file = ShareDocument(text: output.text, filename: name)
                    Button("Export") { exporting = true }
                        .fileExporter(isPresented: $exporting, document: file, contentType: file.type,
                                      defaultFilename: name) { result in
                            if case .failure(let failure) = result { error = failure.localizedDescription }
                        }
                    ShareLink(item: file, preview: SharePreview(Text(verbatim: name)))
                        .buttonStyle(.borderedProminent)
                } else {
                    ShareLink(item: output.text)
                        .buttonStyle(.borderedProminent)
                }
            }
        }
        .buttonStyle(.bordered)
    }
}

private struct ShareDocument: FileDocument, Transferable {
    static let markdown = UTType(filenameExtension: "md", conformingTo: .plainText) ?? .plainText
    static var readableContentTypes: [UTType] { [.html, markdown] }
    let text: String
    let filename: String
    var type: UTType { filename.hasSuffix(".html") ? .html : Self.markdown }

    init(text: String, filename: String) {
        self.text = text
        self.filename = filename
    }

    init(configuration: ReadConfiguration) throws {
        guard let bytes = configuration.file.regularFileContents, let text = String(data: bytes, encoding: .utf8),
              let name = configuration.file.preferredFilename else { throw CocoaError(.fileReadCorruptFile) }
        self.init(text: text, filename: name)
    }

    func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper {
        FileWrapper(regularFileWithContents: Data(text.utf8))
    }

    static var transferRepresentation: some TransferRepresentation {
        DataRepresentation(exportedContentType: .html) { (file: ShareDocument) in Data(file.text.utf8) }
            .exportingCondition { $0.type == .html }
            .suggestedFileName { $0.filename }
        DataRepresentation(exportedContentType: markdown) { (file: ShareDocument) in Data(file.text.utf8) }
            .exportingCondition { $0.type == markdown }
            .suggestedFileName { $0.filename }
    }
}
