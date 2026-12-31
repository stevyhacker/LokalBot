import LokalBotCompanionKit
import SwiftUI

struct TodayScreen: View {
    @Environment(CompanionSession.self) private var session
    @Environment(AppNavigator.self) private var navigator
    @State private var model = TodayModel()

    private let format = LBFormat.current

    var body: some View {
        ScrollView {
            ViewThatFits(in: .horizontal) {
                wide
                narrow
            }
            .pageColumn()
        }
        .navigationTitle("Today")
        .toolbarTitleDisplayMode(.inlineLarge)
        .refreshable { await session.pullToRefresh() }
        .toolbar {
            ToolbarItem(placement: .primaryAction) { DictationButton().labelStyle(.iconOnly) }
            RecordToolbarItem()
            ToolbarItem(placement: .primaryAction) {
                Button {
                    navigator.ask(about: .init(day: session.today.description))
                } label: {
                    Label("Ask about today", systemImage: "sparkle.magnifyingglass")
                }
            }
        }
        .task(id: session.revision) { await model.load(session) }
    }

    private var wide: some View {
        VStack(alignment: .leading, spacing: LBTokens.Spacing.sectionSpacing) {
            header
            HStack(alignment: .top, spacing: 28) {
                VStack(alignment: .leading, spacing: LBTokens.Spacing.sectionSpacing) {
                    attention
                    meetings
                    time
                }
                .frame(minWidth: 340, maxWidth: .infinity, alignment: .topLeading)
                digest
                    .frame(minWidth: 340, maxWidth: .infinity, alignment: .topLeading)
            }
        }
        .frame(minWidth: 740)
    }

    private var narrow: some View {
        VStack(alignment: .leading, spacing: LBTokens.Spacing.sectionSpacing) {
            header
            attention
            digest
            meetings
            time
        }
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(format.longDay(session.today))
                .font(LBTokens.Typography.secondary)
                .workspaceSupportingForeground()
            SyncStatusPill(state: session.presentation, pinnedNow: session.referenceDateOverride)
        }
    }

    @ViewBuilder private var attention: some View {
        if !model.attention.isEmpty {
            WorkspaceSection("Needs attention") {
                ActionRowList(rows: model.attention)
            } accessory: {
                Button {
                    navigator.open(.actions)
                } label: {
                    Text(model.openActionCount > model.attention.count
                         ? "All \(model.openActionCount) actions" : "Review actions")
                }
                .buttonStyle(.workspaceLink)
                .font(LBTokens.Typography.secondary)
            }
        } else if model.loaded {
            WorkspaceSection("Needs attention") {
                EmptyWorkspaceRow("Nothing open is waiting on you.")
            }
        }
    }

    @ViewBuilder private var digest: some View {
        VStack(alignment: .leading, spacing: LBTokens.Spacing.headerToContent) {
            let digestDay = (model.digestRecord?.date).flatMap(DayKey.init)
            DigestHeader(day: model.digestIsToday ? nil : digestDay.map { format.dayTitle($0, today: session.today) },
                         record: model.digestRecord) {
                if let day = digestDay {
                    NavigationLink(value: DayRoute(day: day)) {
                        Text("Open day")
                    }
                    .buttonStyle(.workspaceLink)
                    .font(LBTokens.Typography.secondary)
                }
            }
            VStack(alignment: .leading, spacing: 12) {
                if let digest = model.digestRecord?.digest {
                    DayDigestView(digest: digest)
                    Text(digest.generatedAt.map { "Written \(format.ago($0, now: session.referenceDate)) on \(session.macName)" } ?? "Written on \(session.macName)")
                        .font(LBTokens.Typography.caption)
                        .workspaceSupportingForeground()
                } else {
                    Text("Your computer writes the Day Digest from the day's meetings and activity. It shows here after the next sync.")
                        .workspaceTextRole(.supporting)
                }
                if model.digestRecord != nil, !model.digestIsToday {
                    Text("Today's digest isn't ready yet, so this is the latest one.")
                        .font(LBTokens.Typography.caption)
                        .workspaceSupportingForeground()
                }
            }
            .padding(16)
            .frame(maxWidth: .infinity, alignment: .leading)
            .lbGroupedSurface()
        }
    }

    @ViewBuilder private var meetings: some View {
        WorkspaceSection("Today's meetings") {
            if model.meetings.isEmpty {
                EmptyWorkspaceRow(model.loaded ? "No meetings recorded today." : "")
            } else {
                VStack(spacing: 0) {
                    ForEach(model.meetings) { meeting in
                        NavigationLink(value: MeetingRoute(id: meeting.id)) {
                            HStack {
                                MeetingRowView(meeting: meeting)
                                Spacer(minLength: 8)
                                Image(systemName: "chevron.forward")
                                    .font(.footnote.weight(.semibold))
                                    .foregroundStyle(.tertiary)
                            }
                            .padding(.vertical, 8)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .lbHoverEffect()
                        if meeting.id != model.meetings.last?.id { Divider() }
                    }
                }
            }
        }
    }

    @ViewBuilder private var time: some View {
        if let timeline = model.todayRecord?.timeline {
            VStack(alignment: .leading, spacing: LBTokens.Spacing.headerToContent) {
                HStack {
                    Text("Day so far").font(LBTokens.Typography.section).accessibilityAddTraits(.isHeader)
                    Spacer()
                    Button("Open Timeline") { navigator.openDay(session.today) }
                        .buttonStyle(.workspaceLink)
                        .font(LBTokens.Typography.secondary)
                }
                DayOverview(timeline: timeline, meetingCount: model.meetings.count)
                    .padding(16)
                    .lbGroupedSurface()
            }
        }
    }
}
