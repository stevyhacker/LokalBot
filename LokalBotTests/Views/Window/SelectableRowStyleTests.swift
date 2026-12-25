import AppKit
import SwiftUI
import XCTest
@testable import LokalBot

@MainActor
final class SelectableRowStyleTests: XCTestCase {
    private func descendants<V: NSView>(of type: V.Type, in view: NSView?) -> [V] {
        guard let view else { return [] }
        return ((view as? V).map { [$0] } ?? []) + view.subviews.flatMap { descendants(of: type, in: $0) }
    }

    private func highlightedRow(_ list: some View) async throws -> NSBitmapImageRep {
        let size = CGSize(width: 240, height: 120)
        let window = NSWindow(contentRect: NSRect(origin: CGPoint(x: -20_000, y: -20_000), size: size),
                              styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.appearance = NSAppearance(named: .aqua)
        let content = NSHostingView(rootView: list.tint(Brand.tealFill)
            .environment(\.locale, Locale(identifier: "en")).frame(width: size.width, height: size.height))
        window.contentView = content
        defer { window.close() }
        content.layoutSubtreeIfNeeded()
        try await Task.sleep(for: .milliseconds(300))
        let row = try XCTUnwrap(descendants(of: NSTableRowView.self, in: content).first { $0.isSelected })
        row.isEmphasized = true
        try await Task.sleep(for: .milliseconds(300))
        content.layoutSubtreeIfNeeded()
        let frame = row.convert(row.bounds, to: content)
        let image = try XCTUnwrap(content.bitmapImageRepForCachingDisplay(in: frame))
        content.cacheDisplay(in: frame, to: image)
        return image
    }

    private func brightest(_ image: NSBitmapImageRep, from start: Double, to end: Double) -> CGFloat {
        let columns = Int(Double(image.pixelsWide) * start)..<Int(Double(image.pixelsWide) * end)
        let rows = image.pixelsHigh / 4..<image.pixelsHigh * 3 / 4
        return columns.flatMap { x in rows.map { y in
            guard let color = image.colorAt(x: x, y: y)?.usingColorSpace(.sRGB) else { return 0 }
            return min(color.redComponent, color.greenComponent, color.blueComponent)
        } }.max() ?? 0
    }

    func testTheHighlightedSidebarRowKeepsItsIconVisible() async throws {
        let image = try await highlightedRow(List(selection: .constant(Optional(1))) {
            ForEach(0..<2, id: \.self) { index in
                SidebarDestinationLabel(title: "Actions", systemImage: "checkmark.circle", scriptedLabelColor: nil)
                    .tag(index)
                    .listRowInsets(EdgeInsets())
                    .listRowBackground(Color.clear)
            }
        }.listStyle(.sidebar))
        XCTAssertGreaterThan(brightest(image, from: 0.06, to: 0.2), 0.8, "the icon is teal on teal")
    }

    func testTheHighlightedSettingsRowKeepsItsIconAndStateVisible() async throws {
        let image = try await highlightedRow(List(selection: .constant(Optional(1))) {
            ForEach(0..<2, id: \.self) { index in
                SettingsCategoryRow(page: .recording, state: .paused, badge: 0).tag(index)
            }
        }.listStyle(.inset))
        XCTAssertGreaterThan(brightest(image, from: 0.04, to: 0.15), 0.8, "the icon is teal on teal")
        XCTAssertGreaterThan(brightest(image, from: 0.8, to: 0.95), 0.8, "Paused is orange on teal")
    }

    func testTheHighlightIsTheSameHeightOnEverySettingsPage() async throws {
        let app = AppState()
        var heights: [CGFloat] = []
        for page in [AppState.SettingsTab.general, .advanced] {
            app.settingsTab = page
            let content = NSHostingView(rootView: SettingsSidebar(status: SettingsStatus(.init()), query: .constant(""))
                .environmentObject(app).frame(width: 240, height: 900))
            let window = NSWindow(contentRect: NSRect(x: -20_000, y: -20_000, width: 240, height: 900),
                                  styleMask: [.borderless], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.contentView = content
            defer { window.close() }
            content.layoutSubtreeIfNeeded()
            try await Task.sleep(for: .milliseconds(300))
            heights.append(try XCTUnwrap(descendants(of: NSTableRowView.self, in: content).first { $0.isSelected }).frame.height)
        }
        XCTAssertEqual(heights[0], heights[1], accuracy: 1)
    }
}
