import CoreGraphics
import CoreText
import Foundation
import PDFKit

struct ReviewPaginationResult: Equatable, Sendable {
    var title: String
    var frontMatter: ReviewFrontMatter
    var revisionHash: String
    var shortHash: String
    var pages: [ReviewRenderedPage]
    var laidOutPageCount: Int
    var truncated: Bool
    var remainderHash: String?
    var overOnePageWarning: Bool
}

enum ReviewDeskPaginator {
    private struct ParsedBlock {
        var id: String
        var kind: ReviewLayoutLineKind
        var text: String
        var prefix: String?
        var indentLevel: Int
        var sourceStart: Int
        var sourceEnd: Int
        var isBold: Bool
        var isItalic: Bool
        var isCode: Bool
    }

    static func parseFrontMatter(_ markdown: String) -> ReviewFrontMatter {
        let normalized = markdown.replacingOccurrences(of: "\r\n", with: "\n")
            .replacingOccurrences(of: "\r", with: "\n")
        let lines = normalized.components(separatedBy: "\n")
        guard lines.first?.trimmingCharacters(in: .whitespaces) == "---" else {
            return ReviewFrontMatter(body: normalized)
        }
        var endIndex: Int?
        for idx in 1..<lines.count {
            if lines[idx].trimmingCharacters(in: .whitespaces) == "---" {
                endIndex = idx
                break
            }
        }
        guard let endIndex else {
            return ReviewFrontMatter(body: normalized)
        }
        var title: String?
        var kind: ReviewDocumentKind?
        var project: String?
        var source: String?
        for line in lines[1..<endIndex] {
            guard let colon = line.firstIndex(of: ":") else { continue }
            let key = line[..<colon].trimmingCharacters(in: .whitespaces).lowercased()
            let rawValue = line[line.index(after: colon)...]
                .trimmingCharacters(in: .whitespaces)
                .trimmingCharacters(in: CharacterSet(charactersIn: "\"'"))
            guard !rawValue.isEmpty else { continue }
            switch key {
            case "title": title = rawValue
            case "kind":
                switch rawValue.lowercased() {
                case "plan", "spec": kind = .plan
                case "result": kind = .result
                case "meeting": kind = .meeting
                case "project": kind = .project
                case "file": kind = .file
                case "session": kind = .session
                default: break
                }
            case "project": project = rawValue
            case "source": source = rawValue
            default: break
            }
        }
        let body = lines[(endIndex + 1)...].joined(separator: "\n")
            .trimmingCharacters(in: .newlines)
        return ReviewFrontMatter(
            title: title,
            kind: kind,
            project: project,
            source: source,
            body: body)
    }

    static func inferTitle(from frontMatter: ReviewFrontMatter, fallback: String) -> String {
        if let title = frontMatter.title?.trimmingCharacters(in: .whitespacesAndNewlines), !title.isEmpty {
            return title
        }
        for rawLine in frontMatter.body.components(separatedBy: "\n") {
            let trimmed = rawLine.trimmingCharacters(in: .whitespaces)
            if trimmed.hasPrefix("# ") {
                let heading = trimmed.dropFirst(2).trimmingCharacters(in: .whitespaces)
                if !heading.isEmpty { return heading }
            }
        }
        for rawLine in frontMatter.body.components(separatedBy: "\n") {
            let trimmed = rawLine.trimmingCharacters(in: .whitespaces)
            if !trimmed.isEmpty {
                return String(trimmed.prefix(80))
            }
        }
        return fallback
    }

    static func paginateMarkdown(
        _ markdown: String,
        fallbackTitle: String = "Untitled",
        preset: ReviewPagePreset = .a5,
        enforcePlanBudget: Bool = false
    ) -> ReviewPaginationResult {
        let frontMatter = parseFrontMatter(markdown)
        let title = inferTitle(from: frontMatter, fallback: fallbackTitle)
        let canonicalBody = frontMatter.body
        let hashInput = "\(ReviewDeskPlanTemplate.layoutVersion)|\(preset.rawValue)|\(canonicalBody)"
        let revisionHash = ReviewDeskPlanTemplate.sha256Hex(hashInput)
        let shortHash = ReviewDeskPlanTemplate.shortHash(revisionHash)

        let blocks = parseBlocks(canonicalBody)
        let allPages = layOutBlocks(blocks, preset: preset)
        let laidOutCount = max(1, allPages.count)

        if enforcePlanBudget && laidOutCount > ReviewDeskPlanTemplate.hardPageCap {
            var kept = Array(allPages.prefix(ReviewDeskPlanTemplate.hardPageCap))
            let omitted = Array(allPages.dropFirst(ReviewDeskPlanTemplate.hardPageCap))
            let omittedText = omitted.map(\.plainText).joined(separator: "\n")
            let remainderHash = ReviewDeskPlanTemplate.shortHash(
                ReviewDeskPlanTemplate.sha256Hex(omittedText))
            if var lastPage = kept.last {
                let markerY = min(0.90, max(0.84, (lastPage.lines.last.map { $0.rect.y + $0.rect.height + 0.015 }) ?? 0.85))
                let markerLine = ReviewLayoutLine(
                    blockID: "truncation-marker",
                    kind: .truncationMarker,
                    text: "— truncated (remainder \(remainderHash)) —",
                    prefix: nil,
                    indentLevel: 0,
                    startOffset: lastPage.sourceEndOffset,
                    endOffset: lastPage.sourceEndOffset,
                    rect: ReviewNormalizedRect(
                        x: preset.marginPoints / preset.widthPoints,
                        y: markerY,
                        width: (preset.widthPoints - preset.marginPoints * 2) / preset.widthPoints,
                        height: 16.0 / preset.heightPoints).clamped,
                    isBold: false,
                    isItalic: true,
                    isCode: false)
                lastPage.lines.append(markerLine)
                lastPage.plainText = lastPage.plainText.isEmpty
                    ? markerLine.text
                    : lastPage.plainText + "\n" + markerLine.text
                kept[kept.count - 1] = lastPage
            }
            return ReviewPaginationResult(
                title: title,
                frontMatter: frontMatter,
                revisionHash: revisionHash,
                shortHash: shortHash,
                pages: kept,
                laidOutPageCount: laidOutCount,
                truncated: true,
                remainderHash: remainderHash,
                overOnePageWarning: true)
        }

        return ReviewPaginationResult(
            title: title,
            frontMatter: frontMatter,
            revisionHash: revisionHash,
            shortHash: shortHash,
            pages: allPages,
            laidOutPageCount: laidOutCount,
            truncated: false,
            remainderHash: nil,
            overOnePageWarning: enforcePlanBudget && laidOutCount > ReviewDeskPlanTemplate.targetPageCount)
    }

    static func paginatePDF(
        data: Data,
        fallbackTitle: String,
        preset: ReviewPagePreset = .a5
    ) -> ReviewPaginationResult? {
        guard let pdf = PDFDocument(data: data), pdf.pageCount > 0 else { return nil }
        let revisionHash = ReviewDeskPlanTemplate.sha256Hex(data)
        let shortHash = ReviewDeskPlanTemplate.shortHash(revisionHash)
        let titleAttr = pdf.documentAttributes?[PDFDocumentAttribute.titleAttribute] as? String
        let title = (titleAttr?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false)
            ? titleAttr!.trimmingCharacters(in: .whitespacesAndNewlines)
            : fallbackTitle

        var pages: [ReviewRenderedPage] = []
        var cursorOffset = 0
        for index in 0..<pdf.pageCount {
            guard let page = pdf.page(at: index) else { continue }
            let bounds = page.bounds(for: .mediaBox)
            let width = max(100.0, Double(bounds.width))
            let height = max(100.0, Double(bounds.height))
            let rawText = (page.string ?? "").replacingOccurrences(of: "\r\n", with: "\n")
            let textLines = rawText.components(separatedBy: "\n").filter { !$0.trimmingCharacters(in: .whitespaces).isEmpty }
            let startOffset = cursorOffset
            var layoutLines: [ReviewLayoutLine] = []
            let lineCount = max(1, textLines.count)
            for (lineIndex, lineText) in textLines.enumerated() {
                let endOffset = cursorOffset + lineText.count
                let yFrac = 0.08 + (Double(lineIndex) / Double(lineCount)) * 0.80
                let lineHeight = min(0.04, 0.80 / Double(lineCount))
                layoutLines.append(ReviewLayoutLine(
                    blockID: "pdf-p\(index)-l\(lineIndex)",
                    kind: .body,
                    text: lineText,
                    prefix: nil,
                    indentLevel: 0,
                    startOffset: cursorOffset,
                    endOffset: endOffset,
                    rect: ReviewNormalizedRect(x: 0.08, y: yFrac, width: 0.84, height: lineHeight).clamped,
                    isBold: false,
                    isItalic: false,
                    isCode: false))
                cursorOffset = endOffset + 1
            }
            pages.append(ReviewRenderedPage(
                pageIndex: index,
                widthPoints: width,
                heightPoints: height,
                marginPoints: preset.marginPoints,
                lines: layoutLines,
                plainText: rawText,
                sourceStartOffset: startOffset,
                sourceEndOffset: cursorOffset,
                isPDFBacked: true))
        }
        guard !pages.isEmpty else { return nil }
        return ReviewPaginationResult(
            title: title,
            frontMatter: ReviewFrontMatter(title: title, body: pages.map(\.plainText).joined(separator: "\n\n")),
            revisionHash: revisionHash,
            shortHash: shortHash,
            pages: pages,
            laidOutPageCount: pages.count,
            truncated: false,
            remainderHash: nil,
            overOnePageWarning: false)
    }

    static func hitTest(
        page: ReviewRenderedPage,
        point: ReviewNormalizedPoint
    ) -> (range: ReviewTextRange, excerpt: String)? {
        let clamped = point.clamped
        if let direct = page.lines.first(where: { $0.kind != .rule && $0.rect.contains(clamped) }) {
            let trimmed = direct.text.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmed.isEmpty else { return nil }
            return (
                ReviewTextRange(
                    blockID: direct.blockID,
                    startOffset: direct.startOffset,
                    endOffset: direct.endOffset),
                trimmed)
        }
        let candidates = page.lines.filter {
            $0.kind != .rule && !$0.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        }
        guard let nearest = candidates.min(by: { lhs, rhs in
            let lMid = lhs.rect.y + lhs.rect.height * 0.5
            let rMid = rhs.rect.y + rhs.rect.height * 0.5
            return abs(lMid - clamped.y) < abs(rMid - clamped.y)
        }) else { return nil }
        let midY = nearest.rect.y + nearest.rect.height * 0.5
        guard abs(midY - clamped.y) <= 0.06 else { return nil }
        return (
            ReviewTextRange(
                blockID: nearest.blockID,
                startOffset: nearest.startOffset,
                endOffset: nearest.endOffset),
            nearest.text.trimmingCharacters(in: .whitespacesAndNewlines))
    }

    static func hitTest(
        page: ReviewRenderedPage,
        rect: ReviewNormalizedRect
    ) -> (range: ReviewTextRange, excerpt: String)? {
        let matched = page.lines.filter {
            $0.kind != .rule
                && !$0.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                && $0.rect.intersects(rect)
        }
        guard let first = matched.first, let last = matched.last else {
            let center = ReviewNormalizedPoint(
                x: rect.x + rect.width * 0.5,
                y: rect.y + rect.height * 0.5)
            return hitTest(page: page, point: center)
        }
        let excerpt = matched
            .map { $0.text.trimmingCharacters(in: .whitespacesAndNewlines) }
            .joined(separator: " ")
        return (
            ReviewTextRange(
                blockID: first.blockID,
                startOffset: first.startOffset,
                endOffset: last.endOffset),
            excerpt)
    }

    private static func parseBlocks(_ markdown: String) -> [ParsedBlock] {
        let rawLines = markdown.components(separatedBy: "\n")
        var blocks: [ParsedBlock] = []
        var offset = 0
        var blockCounter = 0
        var inCodeFence = false
        var codeBuffer: [String] = []
        var codeStartOffset = 0
        var paragraphBuffer: [String] = []
        var paragraphStartOffset = 0

        func flushParagraph() {
            guard !paragraphBuffer.isEmpty else { return }
            let joined = paragraphBuffer.joined(separator: " ")
            let cleaned = stripInlineMarkdown(joined)
            let endOffset = paragraphStartOffset + joined.count
            blockCounter += 1
            blocks.append(ParsedBlock(
                id: "b\(blockCounter)",
                kind: .body,
                text: cleaned.text,
                prefix: nil,
                indentLevel: 0,
                sourceStart: paragraphStartOffset,
                sourceEnd: endOffset,
                isBold: cleaned.isBold,
                isItalic: cleaned.isItalic,
                isCode: false))
            paragraphBuffer.removeAll()
        }

        func flushCode() {
            guard !codeBuffer.isEmpty else { return }
            for codeLine in codeBuffer {
                blockCounter += 1
                blocks.append(ParsedBlock(
                    id: "b\(blockCounter)",
                    kind: .code,
                    text: codeLine,
                    prefix: nil,
                    indentLevel: 1,
                    sourceStart: codeStartOffset,
                    sourceEnd: codeStartOffset + codeLine.count,
                    isBold: false,
                    isItalic: false,
                    isCode: true))
                codeStartOffset += codeLine.count + 1
            }
            codeBuffer.removeAll()
        }

        for raw in rawLines {
            let lineLen = raw.count
            let trimmed = raw.trimmingCharacters(in: .whitespaces)
            if trimmed.hasPrefix("```") {
                flushParagraph()
                if inCodeFence {
                    flushCode()
                    inCodeFence = false
                } else {
                    inCodeFence = true
                    codeStartOffset = offset + lineLen + 1
                }
                offset += lineLen + 1
                continue
            }

            if inCodeFence {
                codeBuffer.append(raw)
                offset += lineLen + 1
                continue
            }

            if trimmed.isEmpty {
                flushParagraph()
                offset += lineLen + 1
                continue
            }

            if trimmed == "---" || trimmed == "***" || trimmed == "___" {
                flushParagraph()
                blockCounter += 1
                blocks.append(ParsedBlock(
                    id: "b\(blockCounter)",
                    kind: .rule,
                    text: "",
                    prefix: nil,
                    indentLevel: 0,
                    sourceStart: offset,
                    sourceEnd: offset + lineLen,
                    isBold: false,
                    isItalic: false,
                    isCode: false))
                offset += lineLen + 1
                continue
            }

            if trimmed.hasPrefix("### ") {
                flushParagraph()
                let content = stripInlineMarkdown(String(trimmed.dropFirst(4)))
                blockCounter += 1
                blocks.append(ParsedBlock(
                    id: "b\(blockCounter)",
                    kind: .h3,
                    text: content.text,
                    prefix: nil,
                    indentLevel: 0,
                    sourceStart: offset,
                    sourceEnd: offset + lineLen,
                    isBold: true,
                    isItalic: false,
                    isCode: false))
                offset += lineLen + 1
                continue
            }

            if trimmed.hasPrefix("## ") {
                flushParagraph()
                let content = stripInlineMarkdown(String(trimmed.dropFirst(3)))
                blockCounter += 1
                blocks.append(ParsedBlock(
                    id: "b\(blockCounter)",
                    kind: .h2,
                    text: content.text,
                    prefix: nil,
                    indentLevel: 0,
                    sourceStart: offset,
                    sourceEnd: offset + lineLen,
                    isBold: true,
                    isItalic: false,
                    isCode: false))
                offset += lineLen + 1
                continue
            }

            if trimmed.hasPrefix("# ") {
                flushParagraph()
                let content = stripInlineMarkdown(String(trimmed.dropFirst(2)))
                blockCounter += 1
                blocks.append(ParsedBlock(
                    id: "b\(blockCounter)",
                    kind: .h1,
                    text: content.text,
                    prefix: nil,
                    indentLevel: 0,
                    sourceStart: offset,
                    sourceEnd: offset + lineLen,
                    isBold: true,
                    isItalic: false,
                    isCode: false))
                offset += lineLen + 1
                continue
            }

            if trimmed.hasPrefix("> ") {
                flushParagraph()
                let content = stripInlineMarkdown(String(trimmed.dropFirst(2)))
                blockCounter += 1
                blocks.append(ParsedBlock(
                    id: "b\(blockCounter)",
                    kind: .quote,
                    text: content.text,
                    prefix: nil,
                    indentLevel: 1,
                    sourceStart: offset,
                    sourceEnd: offset + lineLen,
                    isBold: false,
                    isItalic: true,
                    isCode: false))
                offset += lineLen + 1
                continue
            }

            if let checkbox = parseCheckbox(trimmed) {
                flushParagraph()
                let leadingSpaces = raw.prefix(while: { $0 == " " }).count
                let content = stripInlineMarkdown(checkbox.text)
                blockCounter += 1
                blocks.append(ParsedBlock(
                    id: "b\(blockCounter)",
                    kind: .bullet,
                    text: content.text,
                    prefix: checkbox.checked ? "☑" : "☐",
                    indentLevel: min(3, leadingSpaces / 2),
                    sourceStart: offset,
                    sourceEnd: offset + lineLen,
                    isBold: content.isBold,
                    isItalic: content.isItalic,
                    isCode: false))
                offset += lineLen + 1
                continue
            }

            if trimmed.hasPrefix("- ") || trimmed.hasPrefix("* ") {
                flushParagraph()
                let leadingSpaces = raw.prefix(while: { $0 == " " }).count
                let content = stripInlineMarkdown(String(trimmed.dropFirst(2)))
                blockCounter += 1
                blocks.append(ParsedBlock(
                    id: "b\(blockCounter)",
                    kind: .bullet,
                    text: content.text,
                    prefix: "•",
                    indentLevel: min(3, leadingSpaces / 2),
                    sourceStart: offset,
                    sourceEnd: offset + lineLen,
                    isBold: content.isBold,
                    isItalic: content.isItalic,
                    isCode: false))
                offset += lineLen + 1
                continue
            }

            if let numbered = parseNumberedList(trimmed) {
                flushParagraph()
                let leadingSpaces = raw.prefix(while: { $0 == " " }).count
                let content = stripInlineMarkdown(numbered.text)
                blockCounter += 1
                blocks.append(ParsedBlock(
                    id: "b\(blockCounter)",
                    kind: .numbered,
                    text: content.text,
                    prefix: numbered.marker,
                    indentLevel: min(3, leadingSpaces / 2),
                    sourceStart: offset,
                    sourceEnd: offset + lineLen,
                    isBold: content.isBold,
                    isItalic: content.isItalic,
                    isCode: false))
                offset += lineLen + 1
                continue
            }

            if paragraphBuffer.isEmpty {
                paragraphStartOffset = offset
            }
            paragraphBuffer.append(trimmed)
            offset += lineLen + 1
        }
        flushParagraph()
        if inCodeFence { flushCode() }
        return blocks
    }

    private static func parseCheckbox(_ trimmed: String) -> (checked: Bool, text: String)? {
        if trimmed.hasPrefix("- [ ] ") || trimmed.hasPrefix("* [ ] ") {
            return (false, String(trimmed.dropFirst(6)))
        }
        if trimmed.hasPrefix("- [x] ") || trimmed.hasPrefix("- [X] ")
            || trimmed.hasPrefix("* [x] ") || trimmed.hasPrefix("* [X] ") {
            return (true, String(trimmed.dropFirst(6)))
        }
        return nil
    }

    private static func parseNumberedList(_ trimmed: String) -> (marker: String, text: String)? {
        var digits = ""
        var idx = trimmed.startIndex
        while idx < trimmed.endIndex && trimmed[idx].isNumber {
            digits.append(trimmed[idx])
            idx = trimmed.index(after: idx)
        }
        guard !digits.isEmpty, idx < trimmed.endIndex, trimmed[idx] == "." else { return nil }
        let afterDot = trimmed.index(after: idx)
        guard afterDot < trimmed.endIndex, trimmed[afterDot] == " " else { return nil }
        let text = String(trimmed[trimmed.index(after: afterDot)...])
        return ("\(digits).", text)
    }

    private static func stripInlineMarkdown(_ text: String) -> (text: String, isBold: Bool, isItalic: Bool) {
        var result = text
        let allBold = result.hasPrefix("**") && result.hasSuffix("**") && result.count > 4
        let allItalic = !allBold && result.hasPrefix("*") && result.hasSuffix("*") && result.count > 2
        result = result.replacingOccurrences(of: "**", with: "")
        result = result.replacingOccurrences(of: "__", with: "")
        result = result.replacingOccurrences(of: "`", with: "")
        if result.contains("[") && result.contains("](") {
            result = stripMarkdownLinks(result)
        }
        return (result, allBold, allItalic)
    }

    private static func stripMarkdownLinks(_ input: String) -> String {
        guard let regex = try? NSRegularExpression(pattern: #"\[([^\]]+)\]\([^)]+\)"#) else {
            return input
        }
        let range = NSRange(input.startIndex..., in: input)
        return regex.stringByReplacingMatches(in: input, range: range, withTemplate: "$1")
    }

    static func font(for kind: ReviewLayoutLineKind, bold: Bool, italic: Bool) -> CTFont {
        switch kind {
        case .h1:
            return makeCTFont(name: "Georgia-Bold", fallback: "Times-Bold", size: 17.5)
        case .h2:
            return makeCTFont(name: "Georgia-Bold", fallback: "Times-Bold", size: 13.0)
        case .h3:
            return makeCTFont(name: "Georgia-Bold", fallback: "Times-Bold", size: 11.5)
        case .code:
            return makeCTFont(name: "Menlo-Regular", fallback: "Courier", size: 9.0)
        case .quote, .truncationMarker:
            return makeCTFont(name: "Georgia-Italic", fallback: "Times-Italic", size: 10.5)
        case .body, .bullet, .numbered, .rule:
            if bold {
                return makeCTFont(name: "Georgia-Bold", fallback: "Times-Bold", size: 11.0)
            }
            if italic {
                return makeCTFont(name: "Georgia-Italic", fallback: "Times-Italic", size: 11.0)
            }
            return makeCTFont(name: "Georgia", fallback: "Times-Roman", size: 11.0)
        }
    }

    private static func makeCTFont(name: String, fallback: String, size: CGFloat) -> CTFont {
        let primary = CTFontCreateWithName(name as CFString, size, nil)
        let actualName = CTFontCopyPostScriptName(primary) as String
        if actualName.lowercased().contains(name.prefix(5).lowercased()) {
            return primary
        }
        return CTFontCreateWithName(fallback as CFString, size, nil)
    }

    private static func metrics(for kind: ReviewLayoutLineKind) -> (lineHeight: Double, spaceBefore: Double, spaceAfter: Double) {
        switch kind {
        case .h1: (23.0, 2.0, 8.0)
        case .h2: (18.0, 10.0, 4.0)
        case .h3: (16.0, 7.0, 3.0)
        case .code: (13.0, 1.0, 1.0)
        case .quote: (15.0, 4.0, 4.0)
        case .bullet, .numbered: (15.5, 1.5, 2.5)
        case .rule: (10.0, 4.0, 4.0)
        case .truncationMarker: (16.0, 6.0, 2.0)
        case .body: (15.5, 2.0, 5.5)
        }
    }

    private static func layOutBlocks(_ blocks: [ParsedBlock], preset: ReviewPagePreset) -> [ReviewRenderedPage] {
        let pageW = preset.widthPoints
        let pageH = preset.heightPoints
        let margin = preset.marginPoints
        let contentW = pageW - margin * 2.0
        let contentTop = margin
        let contentBottom = pageH - margin - preset.footerHeightPoints

        var pages: [ReviewRenderedPage] = []
        var currentLines: [ReviewLayoutLine] = []
        var currentPlainParts: [String] = []
        var cursorY = contentTop
        var pageStartOffset = 0
        var pageEndOffset = 0

        func finishPage() {
            let page = ReviewRenderedPage(
                pageIndex: pages.count,
                widthPoints: pageW,
                heightPoints: pageH,
                marginPoints: margin,
                lines: currentLines,
                plainText: currentPlainParts.joined(separator: "\n"),
                sourceStartOffset: pageStartOffset,
                sourceEndOffset: pageEndOffset,
                isPDFBacked: false)
            pages.append(page)
            currentLines = []
            currentPlainParts = []
            cursorY = contentTop
            pageStartOffset = pageEndOffset
        }

        for block in blocks {
            let spec = metrics(for: block.kind)
            if !currentLines.isEmpty {
                cursorY += spec.spaceBefore
            }

            if block.kind == .rule {
                if cursorY + spec.lineHeight > contentBottom && !currentLines.isEmpty {
                    finishPage()
                }
                let rect = ReviewNormalizedRect(
                    x: margin / pageW,
                    y: cursorY / pageH,
                    width: contentW / pageW,
                    height: 1.0 / pageH).clamped
                currentLines.append(ReviewLayoutLine(
                    blockID: block.id,
                    kind: .rule,
                    text: "",
                    prefix: nil,
                    indentLevel: 0,
                    startOffset: block.sourceStart,
                    endOffset: block.sourceEnd,
                    rect: rect,
                    isBold: false,
                    isItalic: false,
                    isCode: false))
                cursorY += spec.lineHeight + spec.spaceAfter
                pageEndOffset = max(pageEndOffset, block.sourceEnd)
                continue
            }

            let indentPts = Double(block.indentLevel) * 14.0
                + (block.kind == .bullet || block.kind == .numbered ? 14.0 : 0.0)
                + (block.kind == .quote ? 10.0 : 0.0)
            let lineWidth = max(60.0, contentW - indentPts)
            let ctFont = font(for: block.kind, bold: block.isBold, italic: block.isItalic)
            let wrapped = wrapText(block.text, font: ctFont, maxWidth: lineWidth)

            var lineCharCursor = block.sourceStart
            for (lineIndex, segment) in wrapped.enumerated() {
                if cursorY + spec.lineHeight > contentBottom && !currentLines.isEmpty {
                    finishPage()
                }
                if currentLines.isEmpty {
                    pageStartOffset = lineCharCursor
                }
                let segmentEnd = min(block.sourceEnd, lineCharCursor + segment.count)
                let rect = ReviewNormalizedRect(
                    x: (margin + indentPts) / pageW,
                    y: cursorY / pageH,
                    width: lineWidth / pageW,
                    height: spec.lineHeight / pageH).clamped
                currentLines.append(ReviewLayoutLine(
                    blockID: block.id,
                    kind: block.kind,
                    text: segment,
                    prefix: lineIndex == 0 ? block.prefix : nil,
                    indentLevel: block.indentLevel,
                    startOffset: lineCharCursor,
                    endOffset: segmentEnd,
                    rect: rect,
                    isBold: block.isBold,
                    isItalic: block.isItalic,
                    isCode: block.isCode))
                if lineIndex == 0, let prefix = block.prefix {
                    currentPlainParts.append("\(prefix) \(segment)")
                } else {
                    currentPlainParts.append(segment)
                }
                cursorY += spec.lineHeight
                lineCharCursor = segmentEnd + 1
                pageEndOffset = max(pageEndOffset, segmentEnd)
            }
            cursorY += spec.spaceAfter
        }

        if !currentLines.isEmpty || pages.isEmpty {
            finishPage()
        }
        return pages
    }

    private static func wrapText(_ text: String, font: CTFont, maxWidth: Double) -> [String] {
        guard !text.isEmpty else { return [""] }
        let attrs: [CFString: Any] = [kCTFontAttributeName: font]
        let attrString = CFAttributedStringCreate(
            kCFAllocatorDefault,
            text as CFString,
            attrs as CFDictionary)!
        let typesetter = CTTypesetterCreateWithAttributedString(attrString)
        let nsText = text as NSString
        let totalLength = nsText.length
        var start = 0
        var result: [String] = []
        while start < totalLength {
            let count = CTTypesetterSuggestLineBreak(typesetter, start, maxWidth)
            let safeCount = max(1, count)
            let range = NSRange(location: start, length: min(safeCount, totalLength - start))
            let chunk = nsText.substring(with: range).trimmingCharacters(in: .newlines)
            result.append(chunk)
            start += range.length
        }
        return result.isEmpty ? [text] : result
    }
}
