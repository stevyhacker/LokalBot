# LokalBot

LokalBot is a private work-memory app for macOS, Windows and Linux (`LinuxWindows/`, Rust + GPUI) and iPhone, iPad and Android companion apps (`Companion/`). Preserve local processing defaults, capture exclusions, retention behavior, and separate consent boundaries for meeting-library access, screen memory, remote inference origins, Agent Mode actions, and sharing with phones and tablets. [PRIVACY.md](PRIVACY.md) defines the data and network contract.

## Working agreements

- Complete the requested scope through relevant verification and correction of failures caused by the change. Reuse authorization already given; ask when a material decision or action exceeds that scope. Keep reviews and audits read-only unless implementation is requested.
- Open pull requests as drafts while still pushing fixes, and mark them ready for review when complete. The required UI suite (about an hour of macOS runner time) runs only on pull requests that are ready for review.
- When work depends on pending CI, prefer the agent host’s PR watcher or job completion notification over repeated sleeps and status queries. Continue independent work while the checks run. If notifications are unavailable, use a bounded wait for the relevant run. Confirm the current head and required results before reporting success or merging.
- Preserve unrelated work. When committing is authorized, stage only task files. Publication, releases, and production changes require authorization covering those actions.
- Run checks relevant to the change and required by the repository. Repeat or broaden them when new changes, failures, or unresolved risks justify it. Documentation-only edits need link and diff checks, not an app build.
- Never run UI tests locally on this MacBook. Use hosted CI or a remote runner; `Scripts/test/ui-tests.sh --remote` is the explicit remote entry point. Local compilation and non-UI tests are allowed. Verify the tested revision includes the requested changes.
- When a change alters what an existing test expects, list it under the pull request template's **Changed test expectations** with the reason.
- When fixing a bug that reached users, add the check that would have caught it — a capture replay trace, a model scenario, a day-in-the-life assertion, or an upgrade check — and confirm it fails with the fix undone. See [Testing](Docs/development/testing.md).
- Code carries no comments. Put a non-obvious decision in its area's ADR under `Docs/decisions/`, file a known shortcut as an issue, and say the rest in code. The Lint workflow's comment ratchet (`Scripts/ci/comment-ratchet.py`) fails when a file gains comments; the `/delete-comment` skill (`.claude/skills/delete-comment/SKILL.md`) removes the ones left. Lint and formatter directives, shebangs and license notices are not comments.
- When asked to reinstall the installed app, use `Scripts/build/reinstall-preserve-permissions.sh`. Preserve its identity and permissions; do not use a delete-first installation.
- `project.yml` owns the generated Xcode project. Run `xcodegen generate` after changing project configuration or adding/removing source files. Preserve dependency pins unless the task calls for an update or a verified incompatibility blocks it.
- When asked to do a new feature/bugfix whatever task, implement it across all platforms, for example don't skip Windows or Linux if you do it for macOS, also keep the companion apps platforms in sync so Android and iOS/iPadOS don't diverge.

## References by task

Read the relevant sections when the task touches them:

- Build, schemes, CLI packaging, runtime, or tests: [DEVELOPMENT.md](DEVELOPMENT.md), which links one page per topic under `Docs/development/`.
- Capture, retention, or data leaving the computer: [PRIVACY.md](PRIVACY.md).
- The Windows and Linux app: [LinuxWindows/README.md](LinuxWindows/README.md).
- The phone and tablet apps, their sync protocol, or what the Mac shares with them: [Companion/README.md](Companion/README.md).
- Signing, release artifacts, or publication: [RELEASING.md](RELEASING.md); setup and the non-Mac channels are under `Docs/releasing/`.
- Website changes: [Website/AGENTS.md](Website/AGENTS.md).
- Where a new file goes: [Project layout](Docs/development/project-layout.md). Scratch output (previews, exports, drafts, evidence you don't commit) goes in `Local/`, which git ignores, not in new top-level folders.
- Video work: [Video/AGENTS.md](Video/AGENTS.md) and the selected project's guide.
- Retrieving recorded work through the CLI or MCP: [.agents/skills/lokalbot-cli/SKILL.md](.agents/skills/lokalbot-cli/SKILL.md).

Report whether the requested result was built, tested, installed, or released, with any concrete blocker and remaining work. A successful build or CI run alone does not establish installation or release completion.
