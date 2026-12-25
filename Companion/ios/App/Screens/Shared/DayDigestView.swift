import LokalBotCompanionKit
import LokalBotSync
import SwiftUI

struct DigestHeader<Accessory: View>: View {
    var day: String?
    let record: DayRecord?
    @ViewBuilder var accessory: Accessory

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text("Day Digest").font(LBTokens.Typography.section).accessibilityAddTraits(.isHeader)
            if let day {
                Text(verbatim: "· \(day)")
                    .font(LBTokens.Typography.secondary)
                    .workspaceSupportingForeground()
            }
            Spacer(minLength: 8)
            if let record {
                DigestShareButton(record: record)
            }
            accessory
        }
    }
}

struct DigestShareButton: View {
    let record: DayRecord
    @State private var sharing = false

    var body: some View {
        if let day = DayKey(record.date), let text = record.digest?.markdown,
           !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            Button {
                sharing = true
            } label: {
                Label("Share Day Digest", systemImage: "square.and.arrow.up")
                    .labelStyle(.iconOnly)
            }
            .buttonStyle(.workspaceLink)
            .accessibilityIdentifier("digest.share")
            .sheet(isPresented: $sharing) {
                let content = MeetingShareContent(text: text, preview: nil, filename: "\(day).md")
                ShareReviewSheet(title: "Day Digest", content: content, format: .markdown) {
                    EmptyView()
                } options: {
                    EmptyView()
                }
                .presentationDragIndicator(.visible)
            }
        }
    }
}

struct DayDigestView: View {
    let digest: DayDigest

    var body: some View {
        let sections = digest.sections
        VStack(alignment: .leading, spacing: 18) {
            if sections.isEmpty {
                MarkdownText(digest.markdown)
            } else {
                if !sections.blockers.isEmpty {
                    blockers(sections.blockers)
                }
                section("Highlights", icon: "star", items: sections.highlights)
                section("Decisions", icon: "checkmark.seal", items: sections.decisions)
                section("Tasks", icon: "briefcase", items: sections.tasks)
                section("Follow-ups", icon: "arrow.turn.down.right", items: sections.followUps)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func blockers(_ items: [String]) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Label(items.count == 1 ? "Blocker" : "Blockers", systemImage: "exclamationmark.triangle.fill")
                .font(LBTokens.Typography.secondary.weight(.semibold))
                .foregroundStyle(LBTokens.Palette.attentionText)
            ForEach(Array(items.enumerated()), id: \.offset) { _, item in
                Text(MarkdownInline.attributed(item)).readingText().fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .lbStatusSurface(LBTokens.Palette.attention)
        .accessibilityElement(children: .combine)
    }

    @ViewBuilder
    private func section(_ title: LocalizedStringKey, icon: String, items: [String]) -> some View {
        if !items.isEmpty {
            VStack(alignment: .leading, spacing: 8) {
                Label(title, systemImage: icon)
                    .font(LBTokens.Typography.secondary.weight(.semibold))
                    .accessibilityAddTraits(.isHeader)
                ForEach(Array(items.enumerated()), id: \.offset) { _, item in
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        Circle().fill(LBTokens.Palette.supporting).frame(width: 5, height: 5)
                            .alignmentGuide(.firstTextBaseline) { $0[VerticalAlignment.center] + 4 }
                            .accessibilityHidden(true)
                        Text(MarkdownInline.attributed(item)).readingText().fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
        }
    }
}

struct DayOverview: View {
    let timeline: DayTimeline
    var meetingCount: Int
    var showsLegend = true

    var body: some View {
        let segments = ProportionBarMath.segments(timeline.byProject.isEmpty ? timeline.byApp : timeline.byProject)
        VStack(alignment: .leading, spacing: 10) {
            FlowLayout(spacing: 8, lineSpacing: 8) {
                StatTile.tracked(timeline.trackedSeconds)
                StatTile(icon: "square.grid.2x2", String(localized: "\(timeline.byApp.count) apps"),
                         emphasizing: timeline.byApp.count.formatted())
                StatTile(icon: "waveform", String(localized: "\(meetingCount) meetings"), emphasizing: meetingCount.formatted())
                if !timeline.savedMoments.isEmpty {
                    StatTile(icon: "bookmark", String(localized: "\(timeline.savedMoments.count) moments"),
                             emphasizing: timeline.savedMoments.count.formatted())
                }
            }
            if !segments.isEmpty {
                ProportionBar(segments: segments, label: timeline.byProject.isEmpty ? "Time by app" : "Time by project")
                if showsLegend { ProportionLegend(segments: segments) }
            }
        }
    }
}

extension StatTile {
    static func tracked(_ seconds: Double) -> StatTile {
        let duration = LBFormat.hm(seconds)
        return StatTile(icon: "clock", String(localized: "\(duration) tracked"), emphasizing: duration)
    }
}

struct MeetingRowView: View {
    let meeting: Meeting
    var showsDay = false

    var body: some View {
        let format = LBFormat.current
        VStack(alignment: .leading, spacing: 3) {
            Text(meeting.title)
                .font(LBTokens.Typography.body.weight(.semibold))
                .foregroundStyle(Color.primary)
                .lineLimit(2)
            Text(([showsDay ? format.shortDate(DayKey(meeting.day) ?? DayKey(meeting.startedAt)) : nil,
                   format.time(meeting.startedAt, in: meeting.timeZone),
                   LBFormat.meetingDuration(meeting.durationSeconds),
                   meeting.appName].compactMap { $0 }).joined(separator: " · "))
                .font(LBTokens.Typography.secondary)
                .foregroundStyle(LBTokens.Palette.supporting)
                .lineLimit(1)
            if !meeting.people.isEmpty {
                Text(meeting.people.map(\.displayName).joined(separator: ", "))
                    .font(LBTokens.Typography.caption)
                    .foregroundStyle(LBTokens.Palette.supporting)
                    .lineLimit(1)
            }
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .combine)
    }
}

struct PageColumn: ViewModifier {
    var maxWidth: CGFloat = 956

    func body(content: Content) -> some View {
        content
            .scenePadding(.horizontal)
            .padding(.top, 4)
            .padding(.bottom, 28)
            .frame(maxWidth: maxWidth, alignment: .leading)
            .frame(maxWidth: .infinity, alignment: .top)
    }
}

extension View {
    func pageColumn(maxWidth: CGFloat = 956) -> some View { modifier(PageColumn(maxWidth: maxWidth)) }
}
