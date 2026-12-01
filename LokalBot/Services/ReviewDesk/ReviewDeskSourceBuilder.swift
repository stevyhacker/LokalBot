import Foundation

enum ReviewDeskSourceBuilder {
    static func meetingMarkdown(
        meeting: Meeting,
        summaryMarkdown: String?,
        projection: MeetingOutcomeProjection?
    ) -> String {
        var lines: [String] = []
        lines.append("# \(meeting.displayTitle)")
        lines.append("")
        let dayFormatter = DateFormatter()
        dayFormatter.dateStyle = .medium
        dayFormatter.timeStyle = .short
        lines.append("**Meeting.** \(dayFormatter.string(from: meeting.startedAt))")
        if !meeting.appName.isEmpty {
            lines.append("**Source.** \(meeting.appName)")
        }
        lines.append("")

        if let summary = summaryMarkdown?.trimmingCharacters(in: .whitespacesAndNewlines), !summary.isEmpty {
            lines.append(summary)
        } else {
            lines.append("## Recap")
            lines.append("No meeting summary generated yet.")
        }

        if let projection {
            let decisions = projection.outcomes.decisions
            if !decisions.isEmpty {
                lines.append("")
                lines.append("## Decisions")
                for decision in decisions {
                    lines.append("- \(decision)")
                }
            }
            let openActions = projection.actionReferences.filter { $0.status != .done }
            if !openActions.isEmpty {
                lines.append("")
                lines.append("## Open actions")
                for item in openActions {
                    let owner = item.owner ?? (item.action.isForUser ? "You" : "Owner unclear")
                    let due = item.due.map { " (\($0))" } ?? ""
                    lines.append("- [ ] **\(owner):** \(item.text)\(due)")
                }
            }
            if !projection.outcomes.openQuestions.isEmpty {
                lines.append("")
                lines.append("## Open questions")
                for question in projection.outcomes.openQuestions {
                    lines.append("- \(question)")
                }
            }
        }
        return lines.joined(separator: "\n")
    }

    static func projectMarkdown(
        profile: ProjectProfile,
        summary: ProjectStatusSummary?
    ) -> String {
        var lines: [String] = []
        lines.append("# \(profile.name) — Where it stands")
        lines.append("")

        if let summary {
            if !summary.overview.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                lines.append(summary.overview.trimmingCharacters(in: .whitespacesAndNewlines))
                lines.append("")
            }
            if !summary.points.isEmpty {
                lines.append("## Status")
                for point in summary.points {
                    lines.append("- \(point.text)")
                }
                lines.append("")
            }
            if !summary.openQuestions.isEmpty {
                lines.append("## Open questions")
                for q in summary.openQuestions {
                    lines.append("- \(q)")
                }
                lines.append("")
            }
        } else {
            lines.append("No project status note generated yet.")
            lines.append("")
        }

        if !profile.myActions.isEmpty {
            lines.append("## Your open actions")
            for thread in profile.myActions {
                let due = thread.due.map { " (\($0))" } ?? ""
                lines.append("- [ ] \(thread.text)\(due)")
            }
            lines.append("")
        }

        if !profile.othersActions.isEmpty {
            lines.append("## Waiting on others")
            for thread in profile.othersActions {
                let owner = thread.owner ?? "Unassigned"
                lines.append("- [ ] **\(owner):** \(thread.text)")
            }
            lines.append("")
        }

        if !profile.decisions.isEmpty {
            lines.append("## Recent decisions")
            for decision in profile.decisions.prefix(8) {
                lines.append("- \(decision.text)")
            }
        }
        return lines.joined(separator: "\n")
    }

    static func agentSessionMarkdown(burst: CodingAgentBurst) -> String {
        var lines: [String] = []
        let heading = burst.title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            ? "\(burst.agent.displayName) session — \(burst.project)"
            : burst.title
        lines.append("# \(heading)")
        lines.append("")
        var meta = "**Agent.** \(burst.agent.displayName) · **Project.** \(burst.project)"
        if let branch = burst.branch, !branch.isEmpty {
            meta += " (`\(branch)`)"
        }
        lines.append(meta)
        lines.append("")

        if !burst.prompts.isEmpty {
            lines.append("## Requests")
            for prompt in burst.prompts.prefix(6) {
                lines.append("- \(prompt)")
            }
            lines.append("")
        }

        if !burst.changedFiles.isEmpty {
            lines.append("## Changed files")
            for file in burst.changedFiles.prefix(20) {
                lines.append("- \(file)")
            }
            lines.append("")
        }

        if !burst.actions.isEmpty {
            lines.append("## Recorded actions")
            for action in burst.actions.prefix(15) {
                lines.append("- \(action.summary)")
            }
            lines.append("")
        }

        if !burst.pullRequests.isEmpty {
            lines.append("## Pull requests")
            for pr in burst.pullRequests {
                lines.append("- \(pr)")
            }
            lines.append("")
        }

        if let reply = burst.finalReply?.trimmingCharacters(in: .whitespacesAndNewlines), !reply.isEmpty {
            lines.append("## Final report")
            lines.append(reply)
        }
        return lines.joined(separator: "\n")
    }

    static func agentNoteMarkdown(hit: AgentNoteHit, fullText: String) -> String {
        var lines: [String] = []
        lines.append("# \(hit.title)")
        lines.append("")
        lines.append("**Source.** \(hit.sourceLabel)")
        if let summary = hit.summary, !summary.isEmpty {
            lines.append("**Summary.** \(summary)")
        }
        lines.append("")
        lines.append(fullText)
        return lines.joined(separator: "\n")
    }
}
