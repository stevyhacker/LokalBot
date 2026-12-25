import AppKit
import Combine
import SwiftUI

enum ShadowOverlayGeometry {
    static let cardWidth: CGFloat = 340
    static let listeningCardSize = CGSize(width: 220, height: 54)
    static let statusCardSize = CGSize(width: 260, height: 58)
    static let answerCardMaxHeight: CGFloat = 360
    static let cursorOffset = CGPoint(x: 18, y: 18)
    static let screenMargin: CGFloat = 14

    static func cardOrigin(
        near cursorAppKitPoint: CGPoint,
        cardSize: CGSize,
        visibleFrame: CGRect
    ) -> CGPoint {
        var originX = cursorAppKitPoint.x + cursorOffset.x
        var originY = cursorAppKitPoint.y - cardSize.height - cursorOffset.y
        if originX + cardSize.width + screenMargin > visibleFrame.maxX {
            originX = cursorAppKitPoint.x - cardSize.width - cursorOffset.x
        }
        if originY < visibleFrame.minY + screenMargin {
            originY = cursorAppKitPoint.y + cursorOffset.y
        }
        let clampedX = max(
            visibleFrame.minX + screenMargin,
            min(visibleFrame.maxX - cardSize.width - screenMargin, originX))
        let clampedY = max(
            visibleFrame.minY + screenMargin,
            min(visibleFrame.maxY - cardSize.height - screenMargin, originY))
        return CGPoint(x: clampedX.rounded(), y: clampedY.rounded())
    }

    static func highlightAutoHideDuration(for highlightCount: Int) -> Double {
        highlightCount > 1 ? 12 : 8
    }

    static func pointerAnchor(for rect: CGRect, in canvasSize: CGSize) -> CGPoint {
        let insetX = min(14, max(4, rect.width * 0.22))
        let insetY = min(10, max(4, rect.height * 0.28))
        let rawX = rect.maxX - insetX
        let rawY = rect.maxY - insetY
        let clampedX = max(12, min(max(12, canvasSize.width - 28), rawX))
        let clampedY = max(12, min(max(12, canvasSize.height - 32), rawY))
        return CGPoint(x: clampedX.rounded(), y: clampedY.rounded())
    }
}

@MainActor
final class ShadowOverlayController {
    private let settingsStore: SettingsStore
    private weak var coordinator: ShadowCoordinator?
    private var changeObserver: AnyCancellable?
    private var cardPanel: NSPanel?
    private var cardHostingView: NSHostingView<AnyView>?
    private var highlightPanel: NSPanel?
    private var highlightDismissTask: Task<Void, Never>?
    private var globalClickMonitor: Any?
    private var workspaceObserver: NSObjectProtocol?
    private var syncScheduled = false

    init(settingsStore: SettingsStore) {
        self.settingsStore = settingsStore
    }

    func bind(to coordinator: ShadowCoordinator) {
        guard self.coordinator !== coordinator else { return }
        self.coordinator = coordinator
        changeObserver = coordinator.objectWillChange.sink { [weak self] _ in
            MainActor.assumeIsolated { self?.scheduleSync() }
        }
        sync()
    }

    func scheduleSync() {
        guard !syncScheduled else { return }
        syncScheduled = true
        Task { @MainActor [weak self] in
            guard let self else { return }
            self.syncScheduled = false
            self.sync()
        }
    }

    func sync() {
        guard let coordinator else {
            hideAll()
            return
        }
        switch coordinator.phase {
        case .idle:
            hideAll()
        case .listening, .transcribing, .thinking, .failed:
            hideHighlights()
            showCard(for: coordinator)
        case .answered(let response):
            showCard(for: coordinator)
            if response.highlights.isEmpty {
                hideHighlights()
            } else {
                showHighlights(response.highlights, capture: coordinator.activeCapture)
            }
        }
    }

    private func showCard(for coordinator: ShadowCoordinator) {
        let panel = cardPanel ?? makeCardPanel(for: coordinator)
        let cursorPoint = coordinator.activeCapture?.cursorAppKitPoint ?? NSEvent.mouseLocation
        let screen = NSScreen.screens.first { $0.frame.contains(cursorPoint) } ?? NSScreen.main ?? NSScreen.screens.first
        let visibleFrame = screen?.visibleFrame ?? CGRect(x: 0, y: 0, width: 1440, height: 900)
        let size = cardSize(for: coordinator)
        let origin = ShadowOverlayGeometry.cardOrigin(
            near: cursorPoint,
            cardSize: size,
            visibleFrame: visibleFrame)
        panel.setFrame(CGRect(origin: origin, size: size), display: true, animate: false)
        cardHostingView?.frame = CGRect(origin: .zero, size: size)
        panel.orderFrontRegardless()
    }

    private func cardSize(for coordinator: ShadowCoordinator) -> CGSize {
        switch coordinator.phase {
        case .idle:
            .zero
        case .listening:
            !coordinator.captureStatus.isEmpty || !coordinator.hasMicrophoneAudio
                ? ShadowOverlayGeometry.statusCardSize
                : ShadowOverlayGeometry.listeningCardSize
        case .transcribing, .thinking:
            ShadowOverlayGeometry.statusCardSize
        case .failed:
            CGSize(width: ShadowOverlayGeometry.cardWidth, height: 112)
        case .answered(let response):
            estimatedAnswerSize(response)
        }
    }

    private func estimatedAnswerSize(_ response: ShadowResponse) -> CGSize {
        let bodyChars = response.spoken.count + (response.display?.count ?? 0)
        var height: CGFloat = 132 + CGFloat(min(bodyChars, 600)) * 0.28
        if !response.sources.isEmpty { height += 36 }
        if response.handoff != nil { height += 32 }
        return CGSize(
            width: ShadowOverlayGeometry.cardWidth,
            height: min(ShadowOverlayGeometry.answerCardMaxHeight, max(148, height.rounded())))
    }

    private func makeCardPanel(for coordinator: ShadowCoordinator) -> NSPanel {
        let panel = NSPanel(
            contentRect: NSRect(origin: .zero, size: ShadowOverlayGeometry.listeningCardSize),
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false)
        panel.backgroundColor = .clear
        panel.isOpaque = false
        panel.hasShadow = true
        panel.hidesOnDeactivate = false
        panel.isMovable = false
        panel.level = .floating
        panel.sharingType = .none
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .transient]

        let root = ShadowCardRootView(coordinator: coordinator)
            .appLanguageRoot(settingsStore)
        let hosting = NSHostingView(rootView: AnyView(root))
        hosting.sizingOptions = []
        panel.contentView = hosting
        cardPanel = panel
        cardHostingView = hosting
        return panel
    }

    private func showHighlights(_ highlights: [ShadowHighlight], capture: ShadowCapture?) {
        let displayRect: CGRect
        if let capture {
            displayRect = capture.geometry.appKitRect(fromCGRect: capture.geometry.displayFrame)
        } else {
            displayRect = (NSScreen.main ?? NSScreen.screens.first)?.frame ?? CGRect(x: 0, y: 0, width: 1440, height: 900)
        }
        let panel = highlightPanel ?? makeHighlightPanel(frame: displayRect)
        panel.setFrame(displayRect, display: true, animate: false)
        let localHighlights = highlights.map { item -> ShadowHighlight in
            var copy = item
            copy.appKitRect = CGRect(
                x: item.appKitRect.minX - displayRect.minX,
                y: displayRect.height - (item.appKitRect.maxY - displayRect.minY),
                width: item.appKitRect.width,
                height: item.appKitRect.height)
            return copy
        }
        let hosting = NSHostingView(rootView: ShadowHighlightCanvasView(
            highlights: localHighlights,
            canvasSize: displayRect.size))
        hosting.frame = CGRect(origin: .zero, size: displayRect.size)
        panel.contentView = hosting
        panel.orderFrontRegardless()
        installHighlightDismissMonitors(highlightCount: localHighlights.count)
    }

    private func makeHighlightPanel(frame: CGRect) -> NSPanel {
        let panel = NSPanel(
            contentRect: frame,
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false)
        panel.backgroundColor = .clear
        panel.isOpaque = false
        panel.hasShadow = false
        panel.ignoresMouseEvents = true
        panel.hidesOnDeactivate = false
        panel.level = .floating
        panel.sharingType = .none
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .transient]
        highlightPanel = panel
        return panel
    }

    private func installHighlightDismissMonitors(highlightCount: Int) {
        let autoHideSeconds = ShadowOverlayGeometry.highlightAutoHideDuration(for: highlightCount)
        highlightDismissTask?.cancel()
        highlightDismissTask = Task { @MainActor [weak self] in
            try? await Task.sleep(for: .seconds(autoHideSeconds))
            guard let self, !Task.isCancelled else { return }
            self.hideHighlights()
        }
        if globalClickMonitor == nil {
            globalClickMonitor = NSEvent.addGlobalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown]) { [weak self] _ in
                Task { @MainActor in self?.hideHighlights() }
            }
        }
        if workspaceObserver == nil {
            workspaceObserver = NSWorkspace.shared.notificationCenter.addObserver(
                forName: NSWorkspace.didActivateApplicationNotification,
                object: nil,
                queue: .main
            ) { [weak self] _ in
                Task { @MainActor in self?.hideHighlights() }
            }
        }
    }

    private func hideHighlights() {
        highlightDismissTask?.cancel()
        highlightDismissTask = nil
        if let globalClickMonitor {
            NSEvent.removeMonitor(globalClickMonitor)
            self.globalClickMonitor = nil
        }
        if let workspaceObserver {
            NSWorkspace.shared.notificationCenter.removeObserver(workspaceObserver)
            self.workspaceObserver = nil
        }
        highlightPanel?.orderOut(nil)
    }

    private func hideAll() {
        hideHighlights()
        cardPanel?.orderOut(nil)
    }
}

private struct ShadowCardRootView: View {
    @ObservedObject var coordinator: ShadowCoordinator

    var body: some View {
        Group {
            switch coordinator.phase {
            case .idle:
                EmptyView()
            case .listening:
                listeningPill
            case .transcribing:
                statusPill("Transcribing…")
            case .thinking(let status):
                statusPill(status)
            case .answered(let response):
                answerCard(response)
            case .failed(let message):
                errorCard(message)
            }
        }
        .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 14, style: .continuous)
                .strokeBorder(Color.primary.opacity(0.14), lineWidth: 1))
    }

    private var listeningPill: some View {
        HStack(spacing: 10) {
            StatusDot(
                color: coordinator.hasMicrophoneAudio ? Brand.recording : Color.secondary.opacity(0.6),
                size: 9,
                pulses: coordinator.hasMicrophoneAudio)
            if coordinator.captureStatus.isEmpty {
                Text(coordinator.hasMicrophoneAudio ? "Listening…" : "Starting the microphone")
                    .font(.system(size: 13, weight: .semibold))
                    .lineLimit(1)
                    .minimumScaleFactor(0.85)
            } else {
                Text(verbatim: coordinator.captureStatus)
                    .font(.system(size: 12, weight: .medium))
                    .foregroundStyle(LBTokens.Palette.attentionText)
                    .lineLimit(1)
                    .minimumScaleFactor(0.85)
            }
            if coordinator.hasConversationHistory, coordinator.captureStatus.isEmpty {
                Text("Follow-up")
                    .font(.system(size: 10, weight: .medium))
                    .padding(.horizontal, 6)
                    .padding(.vertical, 2)
                    .background(Color.accentColor.opacity(0.14), in: Capsule())
            }
            Spacer(minLength: 4)
            Button { coordinator.cancel() } label: {
                Image(systemName: "xmark")
                    .font(.system(size: 11, weight: .semibold))
                    .frame(width: 22, height: 22)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .foregroundStyle(.secondary)
            .accessibilityLabel("Close")
            .help("Close")
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 12)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private func statusPill(_ status: String) -> some View {
        HStack(spacing: 10) {
            ProgressView()
                .controlSize(.small)
            Text(verbatim: status)
                .font(.system(size: 13, weight: .medium))
                .lineLimit(1)
            Spacer(minLength: 4)
            Button { coordinator.cancel() } label: {
                Image(systemName: "xmark")
                    .font(.system(size: 11, weight: .semibold))
                    .frame(width: 22, height: 22)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .foregroundStyle(.secondary)
            .accessibilityLabel("Close")
            .help("Close")
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 12)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private func errorCard(_ message: String) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Label("Shadow Mode", systemImage: "exclamationmark.triangle.fill")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(.orange)
                Spacer()
                Button { coordinator.dismiss() } label: {
                    Image(systemName: "xmark")
                        .font(.system(size: 11, weight: .semibold))
                        .frame(width: 22, height: 22)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .foregroundStyle(.secondary)
                .accessibilityLabel("Close")
                .help("Close")
            }
            Text(verbatim: message)
                .font(.system(size: 12))
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(14)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }

    private func answerCard(_ response: ShadowResponse) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                Label("Shadow Mode", systemImage: "sparkles")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(.secondary)
                if response.usedVision {
                    Text("Vision")
                        .font(.system(size: 10, weight: .medium))
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(Color.accentColor.opacity(0.14), in: Capsule())
                }
                if !response.toolsUsed.isEmpty {
                    Text("Memory")
                        .font(.system(size: 10, weight: .medium))
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(Color.secondary.opacity(0.16), in: Capsule())
                }
                if coordinator.conversationTurns.count > 1 {
                    Text(verbatim: "\(coordinator.conversationTurns.count)/\(ShadowSession.maximumHistoryTurns)")
                        .font(.system(size: 10, weight: .medium, design: .monospaced))
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(Color.primary.opacity(0.08), in: Capsule())
                }
                Spacer()
                if coordinator.isSpeaking {
                    Button { coordinator.stopSpeech() } label: {
                        Image(systemName: "speaker.slash.fill")
                            .font(.system(size: 12))
                    }
                    .buttonStyle(.plain)
                    .help("Stop speaking")
                }
                if coordinator.conversationTurns.count > 1 {
                    Button { coordinator.resetConversation() } label: {
                        Image(systemName: "arrow.counterclockwise")
                            .font(.system(size: 11))
                    }
                    .buttonStyle(.plain)
                    .foregroundStyle(.secondary)
                    .help("Reset")
                }
                Button {
                    SelectionDelivery.copy(response.display ?? response.spoken)
                } label: {
                    Image(systemName: "doc.on.doc")
                        .font(.system(size: 11))
                }
                .buttonStyle(.plain)
                .foregroundStyle(.secondary)
                .help("Copy")
                Button { coordinator.dismiss() } label: {
                    Image(systemName: "xmark")
                        .font(.system(size: 11, weight: .semibold))
                        .frame(width: 22, height: 22)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .foregroundStyle(.secondary)
                .accessibilityLabel("Close")
                .help("Close")
            }

            ScrollView {
                VStack(alignment: .leading, spacing: 8) {
                    Text(verbatim: response.spoken)
                        .font(.system(size: 13))
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                    if let display = response.display, display != response.spoken {
                        Divider()
                        Text(verbatim: display)
                            .font(.system(size: 12))
                            .foregroundStyle(.secondary)
                            .textSelection(.enabled)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }

            if !response.sources.isEmpty {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 6) {
                        ForEach(response.sources) { source in
                            Button {
                                coordinator.openCitation(source)
                            } label: {
                                Text(verbatim: source.title)
                                    .font(.system(size: 11, weight: .medium))
                                    .lineLimit(1)
                                    .padding(.horizontal, 8)
                                    .padding(.vertical, 3)
                                    .background(Color.primary.opacity(0.08), in: Capsule())
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
            }

            Divider()
            HStack(spacing: 8) {
                if let handoff = response.handoff {
                    Button {
                        coordinator.handOffProposal(handoff)
                    } label: {
                        Label("Send to Agent Mode", systemImage: "arrow.up.forward.app")
                            .font(.system(size: 12, weight: .semibold))
                    }
                    .buttonStyle(.borderedProminent)
                    .controlSize(.small)
                }
                Spacer(minLength: 4)
                HStack(spacing: 4) {
                    Text(verbatim: coordinator.shortcutDisplayLabel)
                        .font(.system(size: 10, weight: .semibold, design: .monospaced))
                        .padding(.horizontal, 5)
                        .padding(.vertical, 2)
                        .background(Color.primary.opacity(0.08), in: RoundedRectangle(cornerRadius: 4, style: .continuous))
                    Text("Follow-up")
                        .font(.system(size: 10))
                }
                .foregroundStyle(.secondary)
            }

            if let notice = coordinator.handoffNotice {
                Text(verbatim: notice)
                    .font(.system(size: 11))
                    .foregroundStyle(.orange)
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }
}

private struct ShadowHighlightCanvasView: View {
    let highlights: [ShadowHighlight]
    let canvasSize: CGSize

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var activeIndex = 0
    @State private var pulseActive = false
    @State private var pointerArrived = false

    private var activeHighlight: ShadowHighlight? {
        guard !highlights.isEmpty else { return nil }
        return highlights[min(activeIndex, highlights.count - 1)]
    }

    var body: some View {
        ZStack(alignment: .topLeading) {
            ForEach(Array(highlights.enumerated()), id: \.element.id) { index, highlight in
                highlightItem(highlight, isActive: index == activeIndex, showStepBadge: highlights.count > 1)
            }
            if let target = activeHighlight {
                let anchor = ShadowOverlayGeometry.pointerAnchor(for: target.appKitRect, in: canvasSize)
                ShadowCoachingPointerView(step: highlights.count > 1 ? target.step : nil)
                    .offset(
                        x: anchor.x + (pointerArrived || reduceMotion ? 0 : 18),
                        y: anchor.y + (pointerArrived || reduceMotion ? 0 : 22))
                    .animation(
                        reduceMotion ? nil : .spring(response: 0.44, dampingFraction: 0.78),
                        value: activeIndex)
                    .animation(
                        reduceMotion ? nil : .spring(response: 0.36, dampingFraction: 0.76),
                        value: pointerArrived)
            }
        }
        .frame(width: canvasSize.width, height: canvasSize.height)
        .task(id: highlights.map(\.id)) {
            activeIndex = 0
            pointerArrived = reduceMotion
            pulseActive = false
            if !reduceMotion {
                withAnimation(.spring(response: 0.36, dampingFraction: 0.76)) {
                    pointerArrived = true
                }
                pulseActive = true
            }
            guard highlights.count > 1, !reduceMotion else { return }
            for nextIndex in 1..<highlights.count {
                try? await Task.sleep(for: .milliseconds(1_700))
                guard !Task.isCancelled else { return }
                withAnimation(.spring(response: 0.44, dampingFraction: 0.78)) {
                    activeIndex = nextIndex
                }
            }
        }
    }

    @ViewBuilder
    private func highlightItem(_ highlight: ShadowHighlight, isActive: Bool, showStepBadge: Bool) -> some View {
        let rect = highlight.appKitRect
        let frameWidth = max(20, rect.width)
        let frameHeight = max(20, rect.height)
        ZStack(alignment: .topLeading) {
            if isActive, !reduceMotion {
                RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .stroke(Color.accentColor.opacity(pulseActive ? 0.0 : 0.48), lineWidth: 2)
                    .frame(width: frameWidth, height: frameHeight)
                    .scaleEffect(pulseActive ? 1.07 : 1.0)
                    .position(x: rect.midX, y: rect.midY)
                    .animation(.easeOut(duration: 1.35).repeatForever(autoreverses: false), value: pulseActive)
            }

            RoundedRectangle(cornerRadius: 8, style: .continuous)
                .strokeBorder(
                    Color.accentColor.opacity(isActive ? 1.0 : 0.52),
                    lineWidth: isActive ? 3 : 2)
                .background(
                    RoundedRectangle(cornerRadius: 8, style: .continuous)
                        .fill(Color.accentColor.opacity(isActive ? 0.14 : 0.06)))
                .frame(width: frameWidth, height: frameHeight)
                .position(x: rect.midX, y: rect.midY)

            if showStepBadge || !highlight.label.isEmpty {
                HStack(spacing: 5) {
                    if showStepBadge {
                        Text(verbatim: "\(highlight.step)")
                            .font(.system(size: 10, weight: .bold, design: .rounded))
                            .foregroundStyle(Color.accentColor)
                            .frame(width: 16, height: 16)
                            .background(Color.white, in: Circle())
                    }
                    if !highlight.label.isEmpty {
                        Text(verbatim: highlight.label)
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundStyle(.white)
                            .lineLimit(1)
                    }
                }
                .padding(.leading, showStepBadge ? 4 : 8)
                .padding(.trailing, 8)
                .padding(.vertical, 4)
                .background(Color.accentColor.opacity(isActive ? 1.0 : 0.72), in: Capsule())
                .shadow(color: .black.opacity(0.18), radius: 4, y: 2)
                .position(
                    x: min(max(72, rect.midX), canvasSize.width - 72),
                    y: max(20, rect.minY - 16))
            }
        }
    }
}

private struct ShadowCoachingPointerView: View {
    let step: Int?

    var body: some View {
        ZStack(alignment: .bottomTrailing) {
            ShadowPointerShape()
                .fill(Color.accentColor)
                .overlay(
                    ShadowPointerShape()
                        .stroke(Color.white, style: StrokeStyle(lineWidth: 1.8, lineJoin: .round)))
                .frame(width: 20, height: 24)
                .shadow(color: .black.opacity(0.28), radius: 4, x: 0, y: 2)
            if let step {
                Text(verbatim: "\(step)")
                    .font(.system(size: 9, weight: .bold, design: .rounded))
                    .foregroundStyle(.white)
                    .frame(width: 15, height: 15)
                    .background(Color.accentColor, in: Circle())
                    .overlay(Circle().stroke(Color.white, lineWidth: 1.2))
                    .offset(x: 9, y: 5)
            }
        }
    }
}

private struct ShadowPointerShape: Shape {
    func path(in rect: CGRect) -> Path {
        var path = Path()
        path.move(to: CGPoint(x: rect.minX + 1, y: rect.minY + 1))
        path.addLine(to: CGPoint(x: rect.minX + 1, y: rect.maxY - 4))
        path.addLine(to: CGPoint(x: rect.minX + rect.width * 0.34, y: rect.maxY - rect.height * 0.34))
        path.addLine(to: CGPoint(x: rect.minX + rect.width * 0.56, y: rect.maxY - 1))
        path.addLine(to: CGPoint(x: rect.minX + rect.width * 0.74, y: rect.maxY - rect.height * 0.1))
        path.addLine(to: CGPoint(x: rect.minX + rect.width * 0.52, y: rect.maxY - rect.height * 0.42))
        path.addLine(to: CGPoint(x: rect.maxX - 1, y: rect.maxY - rect.height * 0.44))
        path.closeSubpath()
        return path
    }
}
