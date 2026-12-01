import CoreGraphics
import Foundation
import Vision

enum ReviewDeskHandwritingTranscriber {
    static func recognizeOnDevice(
        strokes: [ReviewInkStroke],
        pageWidth: Double,
        pageHeight: Double,
        scale: Double = 3.0
    ) async -> String? {
        let nonEmpty = strokes.filter { $0.points.count >= 2 && $0.tool == .pen }
        guard !nonEmpty.isEmpty else { return nil }
        guard let image = renderStrokesCrop(
            strokes: nonEmpty,
            pageWidth: pageWidth,
            pageHeight: pageHeight,
            scale: scale) else { return nil }
        return await recognizeText(in: image)
    }

    static func recognizeText(in cgImage: CGImage) async -> String? {
        await withCheckedContinuation { continuation in
            DispatchQueue.global(qos: .userInitiated).async {
                let request = VNRecognizeTextRequest()
                request.recognitionLevel = .accurate
                request.usesLanguageCorrection = true
                let handler = VNImageRequestHandler(cgImage: cgImage, options: [:])
                do {
                    try handler.perform([request])
                    let observations = request.results ?? []
                    let lines = observations.compactMap { $0.topCandidates(1).first?.string }
                        .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
                        .filter { !$0.isEmpty }
                    let joined = lines.joined(separator: " ")
                    continuation.resume(returning: joined.isEmpty ? nil : joined)
                } catch {
                    continuation.resume(returning: nil)
                }
            }
        }
    }

    private static func renderStrokesCrop(
        strokes: [ReviewInkStroke],
        pageWidth: Double,
        pageHeight: Double,
        scale: Double
    ) -> CGImage? {
        let boxes = strokes.compactMap(\.boundingRect)
        guard let first = boxes.first else { return nil }
        var minX = first.x
        var minY = first.y
        var maxX = first.x + first.width
        var maxY = first.y + first.height
        for box in boxes.dropFirst() {
            minX = min(minX, box.x)
            minY = min(minY, box.y)
            maxX = max(maxX, box.x + box.width)
            maxY = max(maxY, box.y + box.height)
        }
        let pad = 0.03
        let cropX = max(0.0, minX - pad)
        let cropY = max(0.0, minY - pad)
        let cropW = min(1.0 - cropX, max(0.06, maxX - minX + pad * 2))
        let cropH = min(1.0 - cropY, max(0.04, maxY - minY + pad * 2))

        let pixelW = max(64, Int((cropW * pageWidth * scale).rounded()))
        let pixelH = max(48, Int((cropH * pageHeight * scale).rounded()))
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

        ctx.setFillColor(red: 1.0, green: 1.0, blue: 1.0, alpha: 1.0)
        ctx.fill(CGRect(x: 0, y: 0, width: pixelW, height: pixelH))
        ctx.setStrokeColor(red: 0.0, green: 0.0, blue: 0.0, alpha: 1.0)
        ctx.setLineCap(.round)
        ctx.setLineJoin(.round)

        for stroke in strokes where stroke.points.count >= 2 {
            ctx.setLineWidth(max(2.0, stroke.widthNormalized * pageWidth * scale))
            for (idx, pt) in stroke.points.enumerated() {
                let x = ((pt.x - cropX) / cropW) * Double(pixelW)
                let y = (1.0 - (pt.y - cropY) / cropH) * Double(pixelH)
                if idx == 0 {
                    ctx.move(to: CGPoint(x: x, y: y))
                } else {
                    ctx.addLine(to: CGPoint(x: x, y: y))
                }
            }
            ctx.strokePath()
        }
        return ctx.makeImage()
    }
}
