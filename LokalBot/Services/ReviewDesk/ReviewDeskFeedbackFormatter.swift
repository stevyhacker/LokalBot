import Foundation

struct ReviewRenderedPageImage: Equatable, Sendable {
    var pageIndex: Int
    var pageNumber: Int
    var fileURL: URL
    var pngData: Data
}

struct ReviewFeedbackBundle: Equatable, Sendable {
    var markdown: String
    var pageImages: [ReviewRenderedPageImage]
}

enum ReviewDeskFeedbackFormatter {
    static func markdown(
        document: ReviewDocument,
        revision: ReviewRevision,
        annotations: [ReviewAnnotation],
        imagePathsByPage: [Int: String] = [:]
    ) -> String {
        let filtered = annotations
            .filter { $0.revisionHash == revision.revisionHash }
            .sorted {
                if $0.pageIndex != $1.pageIndex { return $0.pageIndex < $1.pageIndex }
                return $0.createdAt < $1.createdAt
            }

        var lines: [String] = []
        lines.append("# Review feedback: \(document.title)")
        lines.append("")
        lines.append("- Document ID: `\(document.id)`")
        lines.append("- Revision: `\(revision.shortHash)` (`\(revision.revisionHash)`)")
        lines.append("- Source: \(document.sourceLabel)")
        lines.append("- Status: \(document.status.displayName)")
        if revision.truncated, let remainder = revision.remainderHash {
            lines.append("- Truncated at 2 pages (remainder hash: `\(remainder)`)")
        }

        if filtered.isEmpty {
            lines.append("")
            lines.append("No annotations on this revision.")
            return lines.joined(separator: "\n")
        }

        let grouped = Dictionary(grouping: filtered, by: \.pageIndex)
        for pageIndex in grouped.keys.sorted() {
            let pageNum = pageIndex + 1
            lines.append("")
            lines.append("## Page \(pageNum) / \(revision.pageCount)")
            if let imagePath = imagePathsByPage[pageIndex] {
                lines.append("Page image: `\(imagePath)`")
            }
            for ann in grouped[pageIndex] ?? [] {
                var bulletParts: [String] = []
                if let excerpt = ann.excerpt?.trimmingCharacters(in: .whitespacesAndNewlines), !excerpt.isEmpty {
                    bulletParts.append("> \(excerpt)")
                }
                if let note = ann.effectiveNoteText {
                    let prefix = ann.typedText?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
                        ? "Note"
                        : "Handwriting (transcribed)"
                    bulletParts.append("**\(prefix):** \(note)")
                } else if ann.kind == .highlight {
                    bulletParts.append("**Highlighted passage**")
                } else if ann.kind == .ink {
                    bulletParts.append("**Handwritten margin ink** (see page image)")
                } else {
                    bulletParts.append("**Annotation**")
                }

                var anchorBits: [String] = ["page \(pageNum)"]
                if let range = ann.textRange {
                    anchorBits.append("block \(range.blockID) [\(range.startOffset)–\(range.endOffset)]")
                } else if let bounds = ann.effectiveBounds {
                    anchorBits.append(String(
                        format: "rect (%.2f, %.2f, %.2f, %.2f)",
                        bounds.x, bounds.y, bounds.width, bounds.height))
                }
                if let device = ann.sourceDevice, !device.isEmpty {
                    anchorBits.append("via \(device)")
                }
                lines.append("- \(bulletParts.joined(separator: " — ")) _(\(anchorBits.joined(separator: ", ")))_")
            }
        }
        return lines.joined(separator: "\n")
    }

    static func renderAnnotatedPageImages(
        document: ReviewDocument,
        revision: ReviewRevision,
        annotations: [ReviewAnnotation],
        pdfSourceData: Data? = nil,
        outputDirectory: URL,
        includeAllPages: Bool = false
    ) throws -> [ReviewRenderedPageImage] {
        try FileManager.default.createDirectory(
            at: outputDirectory,
            withIntermediateDirectories: true,
            attributes: [.posixPermissions: 0o700])

        let annotatedIndices = Set(annotations
            .filter { $0.revisionHash == revision.revisionHash }
            .map(\.pageIndex))
        let targetIndices: [Int]
        if includeAllPages {
            targetIndices = Array(0..<revision.pages.count)
        } else {
            targetIndices = annotatedIndices.sorted().filter { $0 >= 0 && $0 < revision.pages.count }
        }

        var rendered: [ReviewRenderedPageImage] = []
        for pageIndex in targetIndices {
            guard let png = ReviewDeskPageRenderer.renderPagePNG(
                revision: revision,
                pageIndex: pageIndex,
                annotations: annotations,
                style: .screen,
                scale: 2.0,
                pdfSourceData: pdfSourceData) else { continue }
            let fileName = "\(document.id)-\(revision.shortHash)-page-\(pageIndex + 1).png"
            let url = outputDirectory.appendingPathComponent(fileName)
            try png.write(to: url, options: .atomic)
            try? FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: url.path)
            rendered.append(ReviewRenderedPageImage(
                pageIndex: pageIndex,
                pageNumber: pageIndex + 1,
                fileURL: url,
                pngData: png))
        }
        return rendered
    }

    static func buildFeedbackBundle(
        document: ReviewDocument,
        revision: ReviewRevision,
        annotations: [ReviewAnnotation],
        pdfSourceData: Data? = nil,
        outputDirectory: URL,
        includeAllPages: Bool = false
    ) throws -> ReviewFeedbackBundle {
        let images = try renderAnnotatedPageImages(
            document: document,
            revision: revision,
            annotations: annotations,
            pdfSourceData: pdfSourceData,
            outputDirectory: outputDirectory,
            includeAllPages: includeAllPages)
        let imageMap = Dictionary(uniqueKeysWithValues: images.map { ($0.pageIndex, $0.fileURL.path) })
        let md = markdown(
            document: document,
            revision: revision,
            annotations: annotations,
            imagePathsByPage: imageMap)
        return ReviewFeedbackBundle(markdown: md, pageImages: images)
    }
}
