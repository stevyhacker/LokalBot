import AppKit
import SwiftUI

@MainActor
final class ShadowLocalPanel: NSPanel, NSWindowDelegate {
    var language: AppLanguage = .system
    private var dismiss: (() -> Void)?
    private var marker: NSPanel?

    override var canBecomeKey: Bool { dismiss != nil }
    override var canBecomeMain: Bool { false }

    init() {
        super.init(
            contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered, defer: false)
        isReleasedWhenClosed = false
        hidesOnDeactivate = false
        becomesKeyOnlyIfNeeded = true
        level = .floating
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .transient, .ignoresCycle]
        isOpaque = false
        backgroundColor = .clear
        sharingType = .none
        delegate = self
    }

    func hide() {
        dismiss = nil
        marker?.orderOut(nil)
        marker = nil
        orderOut(nil)
        contentView = nil
    }

    func windowDidResignKey(_ notification: Notification) {
        dismiss?()
    }

    override func cancelOperation(_ sender: Any?) {
        dismiss?()
    }

    func prompt(
        destination: String, control: Bool, hint: String, draft: ShadowLocalDraft?,
        shortcut: String, openSource: @escaping () -> Void, edit: @escaping (String) -> Void,
        send: @escaping (String, String?) -> Void, stop: @escaping () -> Void
    ) {
        hide()
        dismiss = stop
        let root = ShadowCommandCard(
            destination: destination, control: control, hint: hint, draft: draft,
            shortcut: shortcut, openSource: openSource, edit: edit, send: send, stop: stop,
            text: draft?.text ?? "")
        present(root, interactive: true)
    }

    func status(_ message: String, symbol: String, stop: (() -> Void)? = nil) {
        hide()
        present(
            HStack(spacing: 12) {
                Image(systemName: symbol).foregroundStyle(Color.accentColor)
                Text(language.localized(message))
                    .font(.callout.weight(.medium))
                    .fixedSize(horizontal: false, vertical: true)
                if let stop { Button("Stop", action: stop).controlSize(.small) }
            }
            .padding(.horizontal, 18)
            .padding(.vertical, 14)
            .frame(maxWidth: 430)
            .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 14)),
            interactive: false, clickable: stop != nil)
    }

    func result(_ receipt: ShadowReceipt) {
        switch receipt {
        case .verified(let message):
            status(message, symbol: "checkmark.circle.fill")
        case .located(let label, let frame):
            status(label, symbol: "scope")
            highlight(frame)
        }
    }

    func live(
        _ frame: ShadowLiveDisplay, stop: @escaping () -> Void, visible: @escaping () -> Void
    ) {
        marker?.orderOut(nil)
        marker = nil
        dismiss = nil
        let view = ShadowLiveCard(frame: frame, language: language, stop: stop)
        present(view, interactive: false, clickable: true)
        if let location = frame.marker { highlight(location) }
        DispatchQueue.main.async { [weak self] in
            guard let self, isVisible, occlusionState.contains(.visible) else { return }
            displayIfNeeded()
            visible()
        }
    }

    private func highlight(_ frame: CGRect) {
        guard let top = NSScreen.screens.first?.frame.maxY else { return }
        let bounds = NSRect(x: frame.minX, y: top - frame.maxY, width: frame.width, height: frame.height)
        let ring = NSPanel(
            contentRect: bounds.insetBy(dx: -5, dy: -5),
            styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        ring.isReleasedWhenClosed = false
        ring.ignoresMouseEvents = true
        ring.isOpaque = false
        ring.hidesOnDeactivate = false
        ring.backgroundColor = .clear
        ring.collectionBehavior = collectionBehavior
        ring.level = level
        ring.sharingType = .none
        ring.contentView = NSHostingView(
            rootView: RoundedRectangle(cornerRadius: 8).strokeBorder(Color.accentColor, lineWidth: 3))
        marker = ring
        ring.orderFrontRegardless()
    }

    private func present<V: View>(_ view: V, interactive: Bool, clickable: Bool = false) {
        let hosting = NSHostingView(rootView: view
            .environment(\.locale, language.locale)
            .environment(\.layoutDirection, language.isRightToLeft ? .rightToLeft : .leftToRight))
        contentView = hosting
        ignoresMouseEvents = !interactive && !clickable
        let point = NSEvent.mouseLocation
        let screen = NSScreen.screens.first { $0.frame.contains(point) } ?? NSScreen.main
        let area = screen?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1024, height: 768)
        let size = hosting.fittingSize
        setFrame(NSRect(
            x: area.midX - size.width / 2,
            y: interactive ? area.midY - size.height / 2 : area.minY + 48,
            width: size.width, height: size.height), display: true)
        if interactive { makeKeyAndOrderFront(nil) } else { orderFrontRegardless() }
    }
}

private struct ShadowCommandCard: View {
    let destination: String
    let control: Bool
    let hint: String
    let draft: ShadowLocalDraft?
    let shortcut: String
    let openSource: () -> Void
    let edit: (String) -> Void
    let send: (String, String?) -> Void
    let stop: () -> Void
    @State var text: String
    @State private var direction = ""
    @FocusState private var focused: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(spacing: 10) {
                Label("Local Shadow", systemImage: "scope").font(.headline)
                Text(control ? "Control" : "Guide")
                    .font(.caption.weight(.medium))
                    .foregroundStyle(Color.accentColor)
                    .padding(.horizontal, 8).padding(.vertical, 3)
                    .background(Color.accentColor.opacity(0.12), in: Capsule())
                Spacer()
                Text(destination).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
            }
            if let source = draft?.source {
                HStack {
                    Label(source.label, systemImage: "doc.text")
                        .foregroundStyle(.secondary)
                        .lineLimit(2)
                    Spacer()
                    Button("Open meeting", action: openSource)
                        .controlSize(.small)
                        .fixedSize()
                        .accessibilityIdentifier("localShadow.source")
                }
            } else {
                Text(hint)
                    .foregroundStyle(.secondary)
                    .lineLimit(3)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Group {
                if draft != nil {
                    TextEditor(text: $text).frame(height: 130)
                        .scrollContentBackground(.hidden)
                        .accessibilityLabel("Review text")
                } else {
                    TextField("Type a command…", text: $text)
                        .textFieldStyle(.plain)
                        .onSubmit(submit)
                }
            }
            .autocorrectionDisabled()
            .writingToolsBehavior(.disabled)
            .focused($focused)
            .font(.body)
            .padding(10)
            .background(.background, in: RoundedRectangle(cornerRadius: 8))
            .accessibilityIdentifier("localShadow.input")
            if draft?.source != nil {
                HStack(spacing: 10) {
                    TextField("Describe an edit…", text: $direction)
                        .textFieldStyle(.roundedBorder)
                        .autocorrectionDisabled()
                        .writingToolsBehavior(.disabled)
                        .onSubmit(requestRevision)
                        .accessibilityIdentifier("localShadow.edit")
                    Button("Revise", action: requestRevision)
                        .disabled(!ShadowCommand.validDraft(direction) || !ShadowCommand.validDraft(text))
                }
            }
            HStack {
                if draft?.source != nil {
                    HStack(spacing: 5) {
                        Label("Hold to revise", systemImage: "mic")
                        Text(shortcut).fontWeight(.semibold)
                    }
                    .font(.caption).foregroundStyle(.secondary)
                } else {
                    Label("On device · Esc to stop", systemImage: "lock").font(.caption).foregroundStyle(.secondary)
                }
                Spacer()
                Button("Cancel", action: stop).keyboardShortcut(.cancelAction)
                Button(draft == nil ? (control ? "Run" : "Show") : "Insert", action: submit)
                    .buttonStyle(.borderedProminent)
                    .disabled(!ShadowCommand.validDraft(text) || !direction.isEmpty)
                    .accessibilityIdentifier("localShadow.submit")
            }
        }
        .padding(20)
        .frame(width: 530)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 16))
        .onAppear { focused = true }
        .onChange(of: text) { _, value in edit(value) }
    }

    private func submit() {
        if direction.isEmpty && ShadowCommand.validDraft(text) { send(text, nil) }
    }

    private func requestRevision() {
        if ShadowCommand.validDraft(text) && ShadowCommand.validDraft(direction) { send(text, direction) }
    }
}
