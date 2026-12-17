import SwiftUI

struct ShadowLiveDisplay {
    let title: String
    let control: Bool
    let destination: String
    var content = ""
    var source: String?
    var marker: CGRect?
    var reviewing = false
    var examples = false
    var index = 0
    var count = 0

    var hint: String {
        if index + 1 < count { return "“Next page”" }
        if reviewing { return "“Insert the draft”    ·    “Cancel draft”" }
        return "“What changed?”    ·    “Stop”"
    }
}

struct ShadowLiveCard: View {
    let frame: ShadowLiveDisplay
    let language: AppLanguage
    let stop: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                Label(language.localized("Live on device"), systemImage: "waveform")
                    .foregroundStyle(Color.accentColor)
                    .font(.caption.weight(.semibold))
                Text(language.localized(frame.control ? "Control" : "Guide"))
                    .font(.caption.weight(.medium))
                Text(verbatim: frame.destination)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                Spacer()
                Button("Stop", action: stop).controlSize(.small)
            }
            HStack {
                Text(language.localized(frame.title)).font(.callout.weight(.semibold))
                Spacer()
                if frame.count > 1 {
                    Text(verbatim: "\(frame.index + 1) / \(frame.count)")
                        .monospacedDigit()
                        .font(.caption)
                }
            }
            if let source = frame.source {
                Text(verbatim: "\(source)    ·    “Open meeting”")
                    .lineLimit(1).truncationMode(.middle).font(.caption).foregroundStyle(.secondary)
            }
            if !frame.content.isEmpty {
                Text(verbatim: frame.content)
                    .font(.body)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(10)
                    .background(.quaternary, in: RoundedRectangle(cornerRadius: 8))
            } else if frame.examples {
                Text(verbatim: "“What’s on my screen?”    ·    “Show Bold”").font(.callout)
            }
            Text(verbatim: frame.hint)
                .font(.caption)
                .foregroundStyle(.secondary)
        }
        .padding(16)
        .frame(width: 470, alignment: .leading)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 16))
    }
}
