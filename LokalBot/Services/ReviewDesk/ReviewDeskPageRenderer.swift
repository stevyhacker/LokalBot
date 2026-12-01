import CoreGraphics
import CoreText
import Foundation
import ImageIO
import PDFKit
import UniformTypeIdentifiers
#if os(macOS)
import AppKit
#elseif os(iOS)
import UIKit
#endif

enum ReviewPDFError: LocalizedError, Equatable {
    case emptyRevision
    case renderFailed
    case invalidPDF
    case revisionHashNotMatched(String)
    case unmappedAppendixMarkup(skippedPages: Int, skippedAnnotations: Int)
    case unmappedAppendixPages(skippedPages: Int)

    var errorDescription: String? {
        switch self {
        case .emptyRevision: "Revision has no pages to render."
        case .renderFailed: "Could not render Review Desk PDF or page image."
        case .invalidPDF: "The selected file is not a valid PDF."
        case .revisionHashNotMatched(let detail):
            "Could not match this annotated PDF to any existing revision hash (\(detail)). Annotations are never attached onto a different revision."
        case .unmappedAppendixMarkup(let skippedPages, let skippedAnnotations):
            "Skipped \(skippedAnnotations) annotation(s) on \(skippedPages) appendix or extra page(s) that could not be mapped to this revision. No annotations were imported."
        case .unmappedAppendixPages(let skippedPages):
            "Found no extractable annotations on the revision pages, and skipped \(skippedPages) appendix or extra page(s) that could not be mapped to this revision. No annotations were imported."
        }
    }
}

struct ReviewImportedPDFResult: Equatable, Sendable {
    var documentID: String
    var revisionHash: String
    var importedAnnotations: [ReviewAnnotation]
    var matchedBy: String
    var skippedPageCount: Int = 0
    var skippedAnnotationCount: Int = 0
    var usedPlaceholder: Bool = false
}

enum ReviewDeskPageRenderer {
    static let hashAttributePrefix = "LokalBotReviewHash:"
    static let reflowedSubjectMarker = "LokalBotReviewReflowed"

    private struct FlattenedNoteEntry {
        var index: Int
        var pageNumber: Int
        var text: String
    }

    static func renderPagePNG(
        revision: ReviewRevision,
        pageIndex: Int,
        annotations: [ReviewAnnotation],
        style: ReviewExportStyle = .screen,
        scale: Double = 2.0,
        pdfSourceData: Data? = nil,
        darkAppearance: Bool = false
    ) -> Data? {
        guard pageIndex >= 0, pageIndex < revision.pages.count else { return nil }
        let page = revision.pages[pageIndex]
        let pixelW = max(1, Int((page.widthPoints * scale).rounded()))
        let pixelH = max(1, Int((page.heightPoints * scale).rounded()))
        let colorSpace = CGColorSpaceCreateDeviceRGB()
        guard let ctx = CGContext(
            data: nil,
            width: pixelW,
            height: pixelH,
            bitsPerComponent: 8,
            bytesPerRow: 0,
            space: colorSpace,
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else {
            return nil
        }

        ctx.scaleBy(x: scale, y: scale)
        let pageAnnotations = annotations.filter {
            $0.revisionHash == revision.revisionHash && $0.pageIndex == pageIndex
        }
        drawPage(
            in: ctx,
            page: page,
            revision: revision,
            pageNumber: pageIndex + 1,
            totalPages: revision.pages.count,
            annotations: pageAnnotations,
            style: style,
            includeAnnotations: true,
            pdfDocument: pdfSourceData.flatMap { PDFDocument(data: $0) },
            darkAppearance: darkAppearance)

        guard let cgImage = ctx.makeImage() else { return nil }
        let mutableData = NSMutableData()
        guard let dest = CGImageDestinationCreateWithData(
            mutableData,
            UTType.png.identifier as CFString,
            1,
            nil) else { return nil }
        CGImageDestinationAddImage(dest, cgImage, nil)
        guard CGImageDestinationFinalize(dest) else { return nil }
        return mutableData as Data
    }

    static func exportPDF(
        document: ReviewDocument,
        revision: ReviewRevision,
        annotations: [ReviewAnnotation],
        preset: ReviewPagePreset? = nil,
        style: ReviewExportStyle = .screen,
        inkMode: ReviewInkExportMode = .flattened,
        pdfSourceData: Data? = nil
    ) throws -> Data {
        let matchingAnnotations = annotations.filter { $0.revisionHash == revision.revisionHash }
        let shouldReflow = preset != nil
            && preset != revision.pagePreset
            && revision.pdfRelativePath == nil
            && matchingAnnotations.isEmpty
            && inkMode == .flattened
        let effectiveRevision: ReviewRevision
        if shouldReflow, let preset {
            let repaginated = ReviewDeskPaginator.paginateMarkdown(
                revision.sourceMarkdown,
                fallbackTitle: document.title,
                preset: preset,
                enforcePlanBudget: document.kind.isPlanBudgeted)
            effectiveRevision = ReviewRevision(
                documentID: revision.documentID,
                revisionHash: revision.revisionHash,
                shortHash: revision.shortHash,
                sourceMarkdown: revision.sourceMarkdown,
                pdfRelativePath: nil,
                pagePreset: preset,
                pages: repaginated.pages,
                laidOutPageCount: repaginated.laidOutPageCount,
                truncated: repaginated.truncated,
                remainderHash: repaginated.remainderHash,
                overOnePageWarning: repaginated.overOnePageWarning,
                createdAt: revision.createdAt)
        } else {
            effectiveRevision = revision
        }

        guard !effectiveRevision.pages.isEmpty else {
            throw ReviewPDFError.emptyRevision
        }

        let pdfBuffer = NSMutableData()
        guard let consumer = CGDataConsumer(data: pdfBuffer as CFMutableData) else {
            throw ReviewPDFError.renderFailed
        }

        let firstPage = effectiveRevision.pages[0]
        var initialMediaBox = CGRect(x: 0, y: 0, width: firstPage.widthPoints, height: firstPage.heightPoints)
        let pdfInfo: [CFString: Any]
        if shouldReflow {
            pdfInfo = [
                kCGPDFContextTitle: document.title,
                kCGPDFContextCreator: "LokalBot Review Desk",
                kCGPDFContextSubject: Self.reflowedSubjectMarker,
                kCGPDFContextKeywords: document.id,
            ]
        } else {
            pdfInfo = [
                kCGPDFContextTitle: document.title,
                kCGPDFContextCreator: "LokalBot Review Desk",
                kCGPDFContextSubject: "\(Self.hashAttributePrefix)\(revision.revisionHash)",
                kCGPDFContextKeywords: "\(revision.shortHash), \(document.id)",
            ]
        }
        guard let ctx = CGContext(consumer: consumer, mediaBox: &initialMediaBox, pdfInfo as CFDictionary) else {
            throw ReviewPDFError.renderFailed
        }

        let sourcePDF = pdfSourceData.flatMap { PDFDocument(data: $0) }
        var globalNoteIndex = 0
        var collectedNotes: [FlattenedNoteEntry] = []
        for (index, page) in effectiveRevision.pages.enumerated() {
            var box = CGRect(x: 0, y: 0, width: page.widthPoints, height: page.heightPoints)
            let boxData = Data(bytes: &box, count: MemoryLayout<CGRect>.size)
            let pageInfo: [CFString: Any] = [
                kCGPDFContextMediaBox: boxData as CFData,
            ]
            ctx.beginPDFPage(pageInfo as CFDictionary)
            let pageAnnotations = shouldReflow
                ? []
                : matchingAnnotations.filter { $0.pageIndex == index }
            let startNoteIndex = globalNoteIndex
            drawPage(
                in: ctx,
                page: page,
                revision: effectiveRevision,
                pageNumber: index + 1,
                totalPages: effectiveRevision.pages.count,
                annotations: pageAnnotations,
                style: style,
                includeAnnotations: inkMode == .flattened,
                pdfDocument: sourcePDF,
                isReflowed: shouldReflow,
                noteNumberBase: startNoteIndex)
            if inkMode == .flattened {
                for ann in pageAnnotations where ann.kind == .typedNote {
                    globalNoteIndex += 1
                    if let body = ann.effectiveNoteText?.trimmingCharacters(in: .whitespacesAndNewlines),
                       !body.isEmpty {
                        collectedNotes.append(FlattenedNoteEntry(
                            index: globalNoteIndex,
                            pageNumber: index + 1,
                            text: body))
                    }
                }
            }
            ctx.endPDFPage()
        }
        if inkMode == .flattened && !collectedNotes.isEmpty {
            drawTypedNotesAppendixPages(
                in: ctx,
                templatePage: firstPage,
                documentTitle: document.title,
                revision: effectiveRevision,
                notes: collectedNotes,
                style: style)
        }
        ctx.closePDF()

        let baseData = pdfBuffer as Data
        guard inkMode == .layered else { return baseData }
        return try attachLayeredPDFAnnotations(
            basePDFData: baseData,
            document: document,
            revision: effectiveRevision,
            annotations: annotations)
    }

    static func exportPDFToFolder(
        document: ReviewDocument,
        revision: ReviewRevision,
        annotations: [ReviewAnnotation],
        preset: ReviewPagePreset? = nil,
        style: ReviewExportStyle = .einkPrint,
        inkMode: ReviewInkExportMode = .flattened,
        folderURL: URL,
        pdfSourceData: Data? = nil
    ) throws -> URL {
        let matchingAnnotations = annotations.filter { $0.revisionHash == revision.revisionHash }
        let isReflowed = preset != nil
            && preset != revision.pagePreset
            && revision.pdfRelativePath == nil
            && matchingAnnotations.isEmpty
            && inkMode == .flattened
        let data = try exportPDF(
            document: document,
            revision: revision,
            annotations: annotations,
            preset: preset,
            style: style,
            inkMode: inkMode,
            pdfSourceData: pdfSourceData)
        try FileManager.default.createDirectory(at: folderURL, withIntermediateDirectories: true)
        let slug = sanitizeFileName(document.title)
        let fileName = isReflowed
            ? "\(slug)-\((preset ?? revision.pagePreset).rawValue)-\(revision.shortHash)-reflowed.pdf"
            : "\(slug)-\(revision.shortHash).pdf"
        let fileURL = folderURL.appendingPathComponent(fileName)
        try data.write(to: fileURL, options: .atomic)
        return fileURL
    }

    static func extractAnnotatedPDFImport(
        url: URL,
        knownRevisions: [(document: ReviewDocument, revision: ReviewRevision)]
    ) throws -> ReviewImportedPDFResult {
        guard let data = try? Data(contentsOf: url),
              let pdf = PDFDocument(data: data),
              pdf.pageCount > 0 else {
            throw ReviewPDFError.invalidPDF
        }

        let matched = matchRevision(url: url, pdf: pdf, knownRevisions: knownRevisions)
        guard let (doc, rev, matchedBy) = matched else {
            throw ReviewPDFError.revisionHashNotMatched(url.lastPathComponent)
        }

        var extracted: [ReviewAnnotation] = []
        let now = Date()
        for pageIndex in 0..<min(pdf.pageCount, rev.pages.count) {
            guard let pdfPage = pdf.page(at: pageIndex) else { continue }
            let bounds = pdfPage.bounds(for: .mediaBox)
            let pageW = max(1.0, Double(bounds.width))
            let pageH = max(1.0, Double(bounds.height))
            let renderedPage = rev.pages[pageIndex]

            for pdfAnn in pdfPage.annotations {
                let rawType = (pdfAnn.type ?? "").trimmingCharacters(in: CharacterSet(charactersIn: "/")).lowercased()
                let normRect = normalizedRectFromPDF(pdfAnn.bounds, pageW: pageW, pageH: pageH)
                let hit = ReviewDeskPaginator.hitTest(page: renderedPage, rect: normRect)

                if rawType == "ink" {
                    let strokes = extractInkStrokes(from: pdfAnn, pageW: pageW, pageH: pageH)
                    if !strokes.isEmpty {
                        extracted.append(ReviewAnnotation(
                            documentID: doc.id,
                            revisionHash: rev.revisionHash,
                            pageIndex: pageIndex,
                            kind: .ink,
                            rect: normRect,
                            strokes: strokes,
                            textRange: hit?.range,
                            excerpt: hit?.excerpt,
                            typedText: nonEmpty(pdfAnn.contents),
                            createdAt: now,
                            updatedAt: now,
                            sourceDevice: "pdf-import"))
                    }
                } else if rawType == "highlight" {
                    extracted.append(ReviewAnnotation(
                        documentID: doc.id,
                        revisionHash: rev.revisionHash,
                        pageIndex: pageIndex,
                        kind: .highlight,
                        rect: normRect,
                        textRange: hit?.range,
                        excerpt: hit?.excerpt,
                        typedText: nonEmpty(pdfAnn.contents),
                        createdAt: now,
                        updatedAt: now,
                        sourceDevice: "pdf-import"))
                } else if rawType == "text" || rawType == "freetext" || rawType == "popup" {
                    if let body = nonEmpty(pdfAnn.contents) {
                        extracted.append(ReviewAnnotation(
                            documentID: doc.id,
                            revisionHash: rev.revisionHash,
                            pageIndex: pageIndex,
                            kind: .typedNote,
                            rect: normRect,
                            textRange: hit?.range,
                            excerpt: hit?.excerpt,
                            typedText: body,
                            createdAt: now,
                            updatedAt: now,
                            sourceDevice: "pdf-import"))
                    }
                }
            }
        }

        let extraPageCount = max(0, pdf.pageCount - rev.pages.count)
        var skippedAnnotationCount = 0
        if extraPageCount > 0 {
            for extraIndex in rev.pages.count..<pdf.pageCount {
                guard let extraPage = pdf.page(at: extraIndex) else { continue }
                let bounds = extraPage.bounds(for: .mediaBox)
                let pageW = max(1.0, Double(bounds.width))
                let pageH = max(1.0, Double(bounds.height))
                for pdfAnn in extraPage.annotations {
                    let rawType = (pdfAnn.type ?? "").trimmingCharacters(in: CharacterSet(charactersIn: "/")).lowercased()
                    if rawType == "ink" {
                        if !extractInkStrokes(from: pdfAnn, pageW: pageW, pageH: pageH).isEmpty {
                            skippedAnnotationCount += 1
                        }
                    } else if rawType == "highlight" {
                        skippedAnnotationCount += 1
                    } else if rawType == "text" || rawType == "freetext" || rawType == "popup" {
                        if nonEmpty(pdfAnn.contents) != nil {
                            skippedAnnotationCount += 1
                        }
                    }
                }
            }
        }

        var usedPlaceholder = false
        if extracted.isEmpty {
            if skippedAnnotationCount > 0 {
                throw ReviewPDFError.unmappedAppendixMarkup(
                    skippedPages: extraPageCount,
                    skippedAnnotations: skippedAnnotationCount)
            }
            if extraPageCount > 0 {
                throw ReviewPDFError.unmappedAppendixPages(skippedPages: extraPageCount)
            }
            usedPlaceholder = true
            extracted.append(ReviewAnnotation(
                documentID: doc.id,
                revisionHash: rev.revisionHash,
                pageIndex: 0,
                kind: .importedPDF,
                rect: ReviewNormalizedRect(x: 0.05, y: 0.05, width: 0.9, height: 0.9),
                typedText: "Imported annotated PDF: \(url.lastPathComponent)",
                createdAt: now,
                updatedAt: now,
                sourceDevice: "pdf-import"))
        }

        return ReviewImportedPDFResult(
            documentID: doc.id,
            revisionHash: rev.revisionHash,
            importedAnnotations: extracted,
            matchedBy: matchedBy,
            skippedPageCount: extraPageCount,
            skippedAnnotationCount: skippedAnnotationCount,
            usedPlaceholder: usedPlaceholder)
    }

    private static func extractKeywords(from pdf: PDFDocument) -> [String] {
        guard let raw = pdf.documentAttributes?[PDFDocumentAttribute.keywordsAttribute] else {
            return []
        }
        if let list = raw as? [String] {
            return list
                .flatMap { $0.split(separator: ",").map(String.init) }
                .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
                .filter { !$0.isEmpty }
        }
        if let text = raw as? String {
            return text
                .split(separator: ",")
                .map { String($0).trimmingCharacters(in: .whitespacesAndNewlines) }
                .filter { !$0.isEmpty }
        }
        return []
    }

    private static func matchRevision(
        url: URL,
        pdf: PDFDocument,
        knownRevisions: [(document: ReviewDocument, revision: ReviewRevision)]
    ) -> (ReviewDocument, ReviewRevision, String)? {
        if let subject = pdf.documentAttributes?[PDFDocumentAttribute.subjectAttribute] as? String {
            if subject.contains(Self.reflowedSubjectMarker) {
                return nil
            }
            if let range = subject.range(of: Self.hashAttributePrefix) {
                let hash = String(subject[range.upperBound...]).trimmingCharacters(in: .whitespacesAndNewlines)
                let keywords = extractKeywords(from: pdf)
                let documentIDCandidates = keywords.filter { candidate in
                    candidate.caseInsensitiveCompare(hash) != .orderedSame
                        && !hash.lowercased().hasPrefix(candidate.lowercased())
                }
                if !documentIDCandidates.isEmpty {
                    let exactMatches = knownRevisions.filter { pair in
                        pair.revision.revisionHash == hash && documentIDCandidates.contains(pair.document.id)
                    }
                    if exactMatches.count == 1, let hit = exactMatches.first {
                        return (hit.document, hit.revision, "pdf-metadata")
                    }
                    return nil
                }
                let fullHashMatches = knownRevisions.filter { $0.revision.revisionHash == hash }
                if fullHashMatches.count == 1, let hit = fullHashMatches.first {
                    return (hit.document, hit.revision, "pdf-metadata")
                }
                return nil
            }
        }

        let fileStem = url.deletingPathExtension().lastPathComponent.lowercased()
        let filenameMatches = knownRevisions.filter { pair in
            let short = pair.revision.shortHash.lowercased()
            return fileStem.hasSuffix("-\(short)") || fileStem.hasSuffix("_\(short)") || fileStem == short
        }
        if filenameMatches.count == 1, let hit = filenameMatches.first {
            return (hit.document, hit.revision, "filename")
        }
        if filenameMatches.count > 1 {
            return nil
        }

        var footerMatches: [(document: ReviewDocument, revision: ReviewRevision)] = []
        var seenPairs: Set<String> = []
        for pageIndex in 0..<pdf.pageCount {
            guard let text = pdf.page(at: pageIndex)?.string?.lowercased() else { continue }
            for pair in knownRevisions where text.contains(pair.revision.shortHash.lowercased()) {
                let key = "\(pair.document.id)|\(pair.revision.revisionHash)"
                if seenPairs.insert(key).inserted {
                    footerMatches.append(pair)
                }
            }
        }
        if footerMatches.count == 1, let hit = footerMatches.first {
            return (hit.document, hit.revision, "footer-text")
        }
        return nil
    }

    private static func attachLayeredPDFAnnotations(
        basePDFData: Data,
        document: ReviewDocument,
        revision: ReviewRevision,
        annotations: [ReviewAnnotation]
    ) throws -> Data {
        guard let pdf = PDFDocument(data: basePDFData) else {
            throw ReviewPDFError.renderFailed
        }
        var attrs = pdf.documentAttributes ?? [:]
        attrs[PDFDocumentAttribute.titleAttribute] = document.title
        attrs[PDFDocumentAttribute.subjectAttribute] = "\(Self.hashAttributePrefix)\(revision.revisionHash)"
        attrs[PDFDocumentAttribute.keywordsAttribute] = [revision.shortHash, document.id]
        pdf.documentAttributes = attrs

        for pageIndex in 0..<min(pdf.pageCount, revision.pages.count) {
            guard let pdfPage = pdf.page(at: pageIndex) else { continue }
            let box = pdfPage.bounds(for: .mediaBox)
            let pageW = Double(box.width)
            let pageH = Double(box.height)
            let pageAnns = annotations.filter {
                $0.revisionHash == revision.revisionHash && $0.pageIndex == pageIndex
            }

            for ann in pageAnns {
                switch ann.kind {
                case .highlight:
                    if let bounds = ann.effectiveBounds {
                        let pdfRect = pdfRectFromNormalized(bounds, pageW: pageW, pageH: pageH)
                        let highlight = PDFAnnotation(bounds: pdfRect, forType: .highlight, withProperties: nil)
                        highlight.color = platformColor(color: .amber, alpha: 0.35)
                        if let note = ann.effectiveNoteText {
                            highlight.contents = note
                        }
                        pdfPage.addAnnotation(highlight)
                    }
                case .ink:
                    for stroke in ann.strokes where stroke.points.count >= 2 {
                        guard let strokeBounds = stroke.boundingRect else { continue }
                        let pdfBounds = pdfRectFromNormalized(strokeBounds, pageW: pageW, pageH: pageH)
                        let inkAnn = PDFAnnotation(bounds: pdfBounds, forType: .ink, withProperties: nil)
                        inkAnn.color = platformColor(
                            color: stroke.color,
                            alpha: stroke.tool == .highlighter ? 0.32 : 0.92)
                        let border = PDFBorder()
                        border.lineWidth = CGFloat(max(1.0, stroke.widthNormalized * pageW))
                        inkAnn.border = border
                        let path = makePlatformBezierPath(
                            points: stroke.points,
                            pageW: pageW,
                            pageH: pageH,
                            origin: pdfBounds.origin)
                        inkAnn.add(path)
                        if let note = ann.effectiveNoteText {
                            inkAnn.contents = note
                        }
                        pdfPage.addAnnotation(inkAnn)
                    }
                case .typedNote:
                    if let bounds = ann.effectiveBounds, let text = ann.effectiveNoteText {
                        let pdfRect = pdfRectFromNormalized(
                            ReviewNormalizedRect(
                                x: min(0.72, bounds.x),
                                y: bounds.y,
                                width: max(0.24, bounds.width),
                                height: max(0.06, bounds.height)).clamped,
                            pageW: pageW,
                            pageH: pageH)
                        let noteAnn = PDFAnnotation(bounds: pdfRect, forType: .freeText, withProperties: nil)
                        noteAnn.contents = text
                        noteAnn.color = platformColor(color: .amber, alpha: 0.16)
                        noteAnn.fontColor = platformColor(color: .ink, alpha: 1.0)
                        pdfPage.addAnnotation(noteAnn)
                    }
                case .importedPDF:
                    break
                }
            }
        }

        guard let out = pdf.dataRepresentation() else {
            throw ReviewPDFError.renderFailed
        }
        return out
    }

    private static func drawPage(
        in ctx: CGContext,
        page: ReviewRenderedPage,
        revision: ReviewRevision,
        pageNumber: Int,
        totalPages: Int,
        annotations: [ReviewAnnotation],
        style: ReviewExportStyle,
        includeAnnotations: Bool,
        pdfDocument: PDFDocument?,
        isReflowed: Bool = false,
        noteNumberBase: Int = 0,
        darkAppearance: Bool = false
    ) {
        let pageW = page.widthPoints
        let pageH = page.heightPoints
        let pageRect = CGRect(x: 0, y: 0, width: pageW, height: pageH)
        let isDarkPaper = style == .screen && darkAppearance && !page.isPDFBacked

        ctx.saveGState()
        if isDarkPaper {
            ctx.setFillColor(red: 0.137, green: 0.131, blue: 0.124, alpha: 1.0)
        } else if style == .screen {
            ctx.setFillColor(red: 0.976, green: 0.965, blue: 0.937, alpha: 1.0)
        } else {
            ctx.setFillColor(red: 1.0, green: 1.0, blue: 1.0, alpha: 1.0)
        }
        ctx.fill(pageRect)

        if page.isPDFBacked, let pdfPage = pdfDocument?.page(at: page.pageIndex) {
            ctx.saveGState()
            let srcBox = pdfPage.bounds(for: .mediaBox)
            if srcBox.width > 0 && srcBox.height > 0 {
                ctx.scaleBy(x: pageW / Double(srcBox.width), y: pageH / Double(srcBox.height))
                pdfPage.draw(with: .mediaBox, to: ctx)
            }
            ctx.restoreGState()
        } else {
            drawTypographyLines(in: ctx, page: page, style: style, darkPaper: isDarkPaper)
        }

        drawFooter(
            in: ctx,
            page: page,
            revision: revision,
            pageNumber: pageNumber,
            totalPages: totalPages,
            style: style,
            isReflowed: isReflowed,
            darkPaper: isDarkPaper)

        if includeAnnotations {
            drawAnnotations(
                in: ctx,
                page: page,
                annotations: annotations,
                style: style,
                noteNumberBase: noteNumberBase,
                darkPaper: isDarkPaper)
        }
        ctx.restoreGState()
    }

    private static func drawTypographyLines(
        in ctx: CGContext,
        page: ReviewRenderedPage,
        style: ReviewExportStyle,
        darkPaper: Bool = false
    ) {
        let pageW = page.widthPoints
        let pageH = page.heightPoints
        let inkColor: CGColor = darkPaper
            ? CGColor(red: 0.898, green: 0.875, blue: 0.835, alpha: 1.0)
            : style == .screen
                ? CGColor(red: 0.153, green: 0.141, blue: 0.129, alpha: 1.0)
                : CGColor(red: 0.0, green: 0.0, blue: 0.0, alpha: 1.0)
        let mutedColor: CGColor = darkPaper
            ? CGColor(red: 0.612, green: 0.584, blue: 0.545, alpha: 1.0)
            : style == .screen
                ? CGColor(red: 0.46, green: 0.44, blue: 0.40, alpha: 1.0)
                : CGColor(red: 0.25, green: 0.25, blue: 0.25, alpha: 1.0)

        for line in page.lines {
            let x = line.rect.x * pageW
            let topY = line.rect.y * pageH
            let h = line.rect.height * pageH
            let w = line.rect.width * pageW
            let cgY = pageH - topY - h

            if line.kind == .rule {
                ctx.setStrokeColor(mutedColor)
                ctx.setLineWidth(0.6)
                ctx.move(to: CGPoint(x: x, y: cgY + h * 0.5))
                ctx.addLine(to: CGPoint(x: x + w, y: cgY + h * 0.5))
                ctx.strokePath()
                continue
            }

            if line.kind == .code {
                ctx.setFillColor(
                    darkPaper
                        ? CGColor(red: 0.185, green: 0.178, blue: 0.170, alpha: 1.0)
                        : style == .screen
                            ? CGColor(red: 0.937, green: 0.918, blue: 0.878, alpha: 1.0)
                            : CGColor(red: 0.94, green: 0.94, blue: 0.94, alpha: 1.0))
                ctx.fill(CGRect(x: x - 4, y: cgY - 1, width: w + 8, height: h + 1))
            }

            if line.kind == .quote {
                ctx.setFillColor(mutedColor)
                ctx.fill(CGRect(x: x - 8, y: cgY + 1, width: 2.0, height: h - 2))
            }

            if line.kind == .truncationMarker {
                let markerColor = darkPaper
                    ? CGColor(red: 1.0, green: 0.72, blue: 0.30, alpha: 1.0)
                    : style == .screen
                        ? CGColor(red: 0.60, green: 0.30, blue: 0.0, alpha: 1.0)
                        : CGColor(red: 0.0, green: 0.0, blue: 0.0, alpha: 1.0)
                let font = ReviewDeskPaginator.font(for: .truncationMarker, bold: false, italic: true)
                drawString(line.text, at: CGPoint(x: x, y: cgY + 3), font: font, color: markerColor, in: ctx)
                continue
            }

            let font = ReviewDeskPaginator.font(for: line.kind, bold: line.isBold, italic: line.isItalic)
            let textColor = line.kind == .quote ? mutedColor : inkColor
            if let prefix = line.prefix {
                let prefixX = max(page.marginPoints, x - 14.0)
                drawString(prefix, at: CGPoint(x: prefixX, y: cgY + 3), font: font, color: mutedColor, in: ctx)
            }
            drawString(line.text, at: CGPoint(x: x, y: cgY + 3), font: font, color: textColor, in: ctx)
        }
    }

    private static func drawFooter(
        in ctx: CGContext,
        page: ReviewRenderedPage,
        revision: ReviewRevision,
        pageNumber: Int,
        totalPages: Int,
        style: ReviewExportStyle,
        isReflowed: Bool = false,
        darkPaper: Bool = false
    ) {
        let pageW = page.widthPoints
        let margin = page.marginPoints
        let ruleY = margin * 0.62
        let footerColor: CGColor = darkPaper
            ? CGColor(red: 0.612, green: 0.584, blue: 0.545, alpha: 1.0)
            : style == .screen
                ? CGColor(red: 0.48, green: 0.45, blue: 0.41, alpha: 1.0)
                : CGColor(red: 0.15, green: 0.15, blue: 0.15, alpha: 1.0)
        let ruleColor: CGColor = darkPaper
            ? CGColor(red: 0.24, green: 0.23, blue: 0.21, alpha: 1.0)
            : style == .screen
                ? CGColor(red: 0.855, green: 0.831, blue: 0.776, alpha: 1.0)
                : CGColor(red: 0.70, green: 0.70, blue: 0.70, alpha: 1.0)

        ctx.setStrokeColor(ruleColor)
        ctx.setLineWidth(0.5)
        ctx.move(to: CGPoint(x: margin, y: ruleY + 12))
        ctx.addLine(to: CGPoint(x: pageW - margin, y: ruleY + 12))
        ctx.strokePath()

        let footerFont = CTFontCreateWithName("Menlo-Regular" as CFString, 8.0, nil)
        let leftText = "\(pageNumber) / \(totalPages)"
        let rightText: String
        if isReflowed {
            rightText = "reflowed"
        } else if let rem = revision.remainderHash {
            rightText = "\(revision.shortHash) · rem \(rem)"
        } else {
            rightText = revision.shortHash
        }
        drawString(leftText, at: CGPoint(x: margin, y: ruleY), font: footerFont, color: footerColor, in: ctx)
        let rightWidth = measureWidth(rightText, font: footerFont)
        drawString(
            rightText,
            at: CGPoint(x: pageW - margin - rightWidth, y: ruleY),
            font: footerFont,
            color: footerColor,
            in: ctx)
    }

    private static func drawAnnotations(
        in ctx: CGContext,
        page: ReviewRenderedPage,
        annotations: [ReviewAnnotation],
        style: ReviewExportStyle,
        noteNumberBase: Int = 0,
        darkPaper: Bool = false
    ) {
        let pageW = page.widthPoints
        let pageH = page.heightPoints
        var noteIndex = noteNumberBase

        for ann in annotations {
            switch ann.kind {
            case .highlight:
                if let rect = ann.effectiveBounds {
                    let pdfRect = pdfRectFromNormalized(rect, pageW: pageW, pageH: pageH)
                    if darkPaper {
                        ctx.setFillColor(red: 0.88, green: 0.68, blue: 0.24, alpha: 0.24)
                    } else if style == .screen {
                        ctx.setFillColor(red: 0.95, green: 0.79, blue: 0.24, alpha: 0.28)
                    } else {
                        ctx.setFillColor(red: 0.78, green: 0.78, blue: 0.78, alpha: 0.45)
                    }
                    ctx.fill(pdfRect)
                }
            case .ink:
                for stroke in ann.strokes where stroke.points.count >= 2 {
                    ctx.saveGState()
                    let rgb = stroke.color.rgbComponents
                    if style == .einkPrint {
                        let gray = stroke.tool == .highlighter ? 0.65 : 0.0
                        let alpha = stroke.tool == .highlighter ? 0.38 : 1.0
                        ctx.setStrokeColor(red: gray, green: gray, blue: gray, alpha: alpha)
                    } else if darkPaper && stroke.tool != .highlighter && stroke.color == .ink {
                        ctx.setStrokeColor(red: 0.90, green: 0.87, blue: 0.82, alpha: 0.92)
                    } else {
                        let alpha = stroke.tool == .highlighter ? 0.28 : 0.92
                        ctx.setStrokeColor(red: rgb.r, green: rgb.g, blue: rgb.b, alpha: alpha)
                    }
                    ctx.setLineCap(.round)
                    ctx.setLineJoin(.round)
                    ctx.setLineWidth(max(1.0, stroke.widthNormalized * pageW))
                    let first = stroke.points[0]
                    ctx.move(to: CGPoint(x: first.x * pageW, y: (1.0 - first.y) * pageH))
                    for pt in stroke.points.dropFirst() {
                        ctx.addLine(to: CGPoint(x: pt.x * pageW, y: (1.0 - pt.y) * pageH))
                    }
                    ctx.strokePath()
                    ctx.restoreGState()
                }
            case .typedNote:
                noteIndex += 1
                let anchor = ann.effectiveBounds ?? ReviewNormalizedRect(x: 0.86, y: 0.15, width: 0.04, height: 0.03)
                let cx = anchor.x * pageW
                let cy = (1.0 - anchor.y) * pageH
                let badgeRadius = 7.0
                ctx.saveGState()
                if style == .screen {
                    ctx.setFillColor(red: 0.047, green: 0.510, blue: 0.459, alpha: 0.96)
                } else {
                    ctx.setFillColor(red: 0.0, green: 0.0, blue: 0.0, alpha: 1.0)
                }
                ctx.fillEllipse(in: CGRect(
                    x: cx - badgeRadius,
                    y: cy - badgeRadius,
                    width: badgeRadius * 2,
                    height: badgeRadius * 2))
                let badgeFont = CTFontCreateWithName("Helvetica-Bold" as CFString, 8.0, nil)
                let label = "\(noteIndex)"
                let w = measureWidth(label, font: badgeFont)
                drawString(
                    label,
                    at: CGPoint(x: cx - w * 0.5, y: cy - 3.0),
                    font: badgeFont,
                    color: CGColor(red: 1, green: 1, blue: 1, alpha: 1),
                    in: ctx)
                ctx.restoreGState()
            case .importedPDF:
                break
            }
        }
    }

    private static func drawTypedNotesAppendixPages(
        in ctx: CGContext,
        templatePage: ReviewRenderedPage,
        documentTitle: String,
        revision: ReviewRevision,
        notes: [FlattenedNoteEntry],
        style: ReviewExportStyle
    ) {
        let pageW = templatePage.widthPoints
        let pageH = templatePage.heightPoints
        let margin = templatePage.marginPoints
        let textWidth = max(120.0, pageW - margin * 2.0)
        let headingFont = CTFontCreateWithName("Helvetica-Bold" as CFString, 12.0, nil)
        let bodyFont = CTFontCreateWithName("Helvetica" as CFString, 9.5, nil)
        let footerFont = CTFontCreateWithName("Menlo-Regular" as CFString, 8.0, nil)
        let lineHeight = 13.5
        let entryGap = 6.0
        let bottomLimit = margin + 16.0
        let topStart = pageH - margin - 26.0

        var renderedBlocks: [[String]] = []
        for entry in notes {
            let cleaned = entry.text
                .replacingOccurrences(of: "\r\n", with: " ")
                .replacingOccurrences(of: "\n", with: " ")
            let text = "[\(entry.index)] (Page \(entry.pageNumber)) \(cleaned)"
            renderedBlocks.append(wrapLegendText(text, font: bodyFont, maxWidth: textWidth))
        }

        var pages: [[(line: String, extraGapAfter: Bool)]] = [[]]
        var cursorY = topStart
        for block in renderedBlocks {
            for (idx, line) in block.enumerated() {
                if cursorY - lineHeight < bottomLimit && !pages[pages.count - 1].isEmpty {
                    pages.append([])
                    cursorY = topStart
                }
                let isLast = idx == block.count - 1
                pages[pages.count - 1].append((line, isLast))
                cursorY -= lineHeight + (isLast ? entryGap : 0.0)
            }
        }

        let textColor: CGColor = style == .screen
            ? CGColor(red: 0.14, green: 0.14, blue: 0.14, alpha: 1.0)
            : CGColor(red: 0.0, green: 0.0, blue: 0.0, alpha: 1.0)
        let mutedColor: CGColor = style == .screen
            ? CGColor(red: 0.45, green: 0.42, blue: 0.38, alpha: 1.0)
            : CGColor(red: 0.15, green: 0.15, blue: 0.15, alpha: 1.0)

        for (appendixIdx, pageLines) in pages.enumerated() {
            var box = CGRect(x: 0, y: 0, width: pageW, height: pageH)
            let boxData = Data(bytes: &box, count: MemoryLayout<CGRect>.size)
            let pageInfo: [CFString: Any] = [kCGPDFContextMediaBox: boxData as CFData]
            ctx.beginPDFPage(pageInfo as CFDictionary)
            ctx.saveGState()
            if style == .screen {
                ctx.setFillColor(red: 0.980, green: 0.969, blue: 0.941, alpha: 1.0)
            } else {
                ctx.setFillColor(red: 1.0, green: 1.0, blue: 1.0, alpha: 1.0)
            }
            ctx.fill(CGRect(x: 0, y: 0, width: pageW, height: pageH))

            let heading = pages.count > 1
                ? "Review Notes (\(appendixIdx + 1) / \(pages.count)) — \(documentTitle)"
                : "Review Notes — \(documentTitle)"
            drawString(heading, at: CGPoint(x: margin, y: pageH - margin - 6.0), font: headingFont, color: textColor, in: ctx)

            var y = topStart
            for item in pageLines {
                drawString(item.line, at: CGPoint(x: margin, y: y), font: bodyFont, color: textColor, in: ctx)
                y -= lineHeight + (item.extraGapAfter ? entryGap : 0.0)
            }

            let footerLabel = "Notes \(appendixIdx + 1) / \(pages.count) · \(revision.shortHash)"
            drawString(footerLabel, at: CGPoint(x: margin, y: margin * 0.62), font: footerFont, color: mutedColor, in: ctx)
            ctx.restoreGState()
            ctx.endPDFPage()
        }
    }

    private static func wrapLegendText(_ text: String, font: CTFont, maxWidth: Double) -> [String] {
        guard !text.isEmpty else { return [] }
        let attrs: [CFString: Any] = [kCTFontAttributeName: font]
        let attrString = CFAttributedStringCreate(kCFAllocatorDefault, text as CFString, attrs as CFDictionary)!
        let typesetter = CTTypesetterCreateWithAttributedString(attrString)
        let nsText = text as NSString
        let totalLength = nsText.length
        var start = 0
        var lines: [String] = []
        while start < totalLength {
            let count = max(1, CTTypesetterSuggestLineBreak(typesetter, start, maxWidth))
            let range = NSRange(location: start, length: min(count, totalLength - start))
            let piece = nsText.substring(with: range).trimmingCharacters(in: .whitespacesAndNewlines)
            if !piece.isEmpty { lines.append(piece) }
            start += range.length
        }
        return lines.isEmpty ? [text] : lines
    }

    private static func drawString(
        _ string: String,
        at point: CGPoint,
        font: CTFont,
        color: CGColor,
        in ctx: CGContext
    ) {
        let attrs: [CFString: Any] = [
            kCTFontAttributeName: font,
            kCTForegroundColorAttributeName: color,
        ]
        let attr = CFAttributedStringCreate(kCFAllocatorDefault, string as CFString, attrs as CFDictionary)!
        let ctLine = CTLineCreateWithAttributedString(attr)
        ctx.saveGState()
        ctx.textMatrix = .identity
        ctx.textPosition = point
        CTLineDraw(ctLine, ctx)
        ctx.restoreGState()
    }

    private static func measureWidth(_ string: String, font: CTFont) -> Double {
        let attrs: [CFString: Any] = [kCTFontAttributeName: font]
        let attr = CFAttributedStringCreate(kCFAllocatorDefault, string as CFString, attrs as CFDictionary)!
        let ctLine = CTLineCreateWithAttributedString(attr)
        return CTLineGetTypographicBounds(ctLine, nil, nil, nil)
    }

    private static func pdfRectFromNormalized(
        _ rect: ReviewNormalizedRect,
        pageW: Double,
        pageH: Double
    ) -> CGRect {
        let x = rect.x * pageW
        let w = rect.width * pageW
        let h = rect.height * pageH
        let y = (1.0 - rect.y - rect.height) * pageH
        return CGRect(x: x, y: y, width: w, height: h)
    }

    private static func normalizedRectFromPDF(
        _ rect: CGRect,
        pageW: Double,
        pageH: Double
    ) -> ReviewNormalizedRect {
        let x = Double(rect.minX) / pageW
        let y = 1.0 - (Double(rect.maxY) / pageH)
        let w = Double(rect.width) / pageW
        let h = Double(rect.height) / pageH
        return ReviewNormalizedRect(x: x, y: y, width: w, height: h).clamped
    }

    private static func extractInkStrokes(
        from annotation: PDFAnnotation,
        pageW: Double,
        pageH: Double
    ) -> [ReviewInkStroke] {
        guard let paths = annotation.paths else { return [] }
        let origin = annotation.bounds.origin
        let widthNorm = max(0.003, Double(annotation.border?.lineWidth ?? 2.0) / pageW)
        var strokes: [ReviewInkStroke] = []
        for path in paths {
            let pts = sampleBezierPoints(path: path, origin: origin, pageW: pageW, pageH: pageH)
            if pts.count >= 2 {
                strokes.append(ReviewInkStroke(
                    tool: .pen,
                    color: .ink,
                    widthNormalized: widthNorm,
                    points: pts))
            }
        }
        return strokes
    }

    private static func sanitizeFileName(_ raw: String) -> String {
        let allowed = CharacterSet.alphanumerics.union(CharacterSet(charactersIn: "-_ "))
        let filtered = raw.unicodeScalars.map { allowed.contains($0) ? Character($0) : "-" }
        let collapsed = String(filtered)
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .replacingOccurrences(of: " ", with: "-")
        return collapsed.isEmpty ? "review-doc" : String(collapsed.prefix(64))
    }

    private static func nonEmpty(_ value: String?) -> String? {
        guard let trimmed = value?.trimmingCharacters(in: .whitespacesAndNewlines), !trimmed.isEmpty else {
            return nil
        }
        return trimmed
    }

#if os(macOS)
    private static func platformColor(color: ReviewInkColor, alpha: Double) -> NSColor {
        let rgb = color.rgbComponents
        return NSColor(calibratedRed: rgb.r, green: rgb.g, blue: rgb.b, alpha: alpha)
    }

    private static func makePlatformBezierPath(
        points: [ReviewNormalizedPoint],
        pageW: Double,
        pageH: Double,
        origin: CGPoint
    ) -> NSBezierPath {
        let path = NSBezierPath()
        for (idx, pt) in points.enumerated() {
            let p = CGPoint(x: pt.x * pageW - origin.x, y: (1.0 - pt.y) * pageH - origin.y)
            if idx == 0 {
                path.move(to: p)
            } else {
                path.line(to: p)
            }
        }
        return path
    }

    private static func sampleBezierPoints(
        path: NSBezierPath,
        origin: CGPoint,
        pageW: Double,
        pageH: Double
    ) -> [ReviewNormalizedPoint] {
        var pts: [ReviewNormalizedPoint] = []
        var coords = [NSPoint](repeating: .zero, count: 3)
        for idx in 0..<path.elementCount {
            let element = path.element(at: idx, associatedPoints: &coords)
            let p: NSPoint
            switch element {
            case .moveTo, .lineTo: p = coords[0]
            case .curveTo, .cubicCurveTo: p = coords[2]
            case .quadraticCurveTo: p = coords[1]
            case .closePath: continue
            @unknown default: continue
            }
            let norm = ReviewNormalizedPoint(
                x: Double(p.x + origin.x) / pageW,
                y: 1.0 - Double(p.y + origin.y) / pageH).clamped
            pts.append(norm)
        }
        return pts
    }
#elseif os(iOS)
    private static func platformColor(color: ReviewInkColor, alpha: Double) -> UIColor {
        let rgb = color.rgbComponents
        return UIColor(red: rgb.r, green: rgb.g, blue: rgb.b, alpha: alpha)
    }

    private static func makePlatformBezierPath(
        points: [ReviewNormalizedPoint],
        pageW: Double,
        pageH: Double,
        origin: CGPoint
    ) -> UIBezierPath {
        let path = UIBezierPath()
        for (idx, pt) in points.enumerated() {
            let p = CGPoint(x: pt.x * pageW - origin.x, y: (1.0 - pt.y) * pageH - origin.y)
            if idx == 0 {
                path.move(to: p)
            } else {
                path.addLine(to: p)
            }
        }
        return path
    }

    private static func sampleBezierPoints(
        path: UIBezierPath,
        origin: CGPoint,
        pageW: Double,
        pageH: Double
    ) -> [ReviewNormalizedPoint] {
        var pts: [ReviewNormalizedPoint] = []
        path.cgPath.applyWithBlock { elementPtr in
            let element = elementPtr.pointee
            let p: CGPoint
            switch element.type {
            case .moveToPoint, .addLineToPoint:
                p = element.points[0]
            case .addQuadCurveToPoint:
                p = element.points[1]
            case .addCurveToPoint:
                p = element.points[2]
            case .closeSubpath:
                return
            @unknown default:
                return
            }
            let norm = ReviewNormalizedPoint(
                x: Double(p.x + origin.x) / pageW,
                y: 1.0 - Double(p.y + origin.y) / pageH).clamped
            pts.append(norm)
        }
        return pts
    }
#endif
}
