# ADR 0026: Review Desk (Experimental)

### Off-by-default experimental flag gates UI, scanning, and sharing
Review Desk is gated behind `AppSettings.reviewDeskEnabled` (default `false`),
surfaced under Settings → General → Experimental. When off, Mac navigation hides
Review Desk, source views omit Review Desk badges, background follow-up scanning
does not run, and Companion sync does not publish Review Desk records.

Where: `LokalBot/Models/Settings/AppSettings.swift`, `LokalBot/AppState+ReviewDesk.swift`, `LokalBot/Views/Window/MainWindowView.swift`, `LokalBot/Services/Companion/CompanionPublisher.swift`.

### Immutable hashed revisions never reflow ink onto new content
Each rendered revision hashes its canonical Markdown and page preset (`SHA-256`)
to produce `revisionHash`. Annotations store `revisionHash` and a SQLite foreign
key on `(document_id, revision_hash)`. Regenerating a source creates a new
unmarked revision while older revisions and their ink remain intact; attempting
to attach an annotation to a missing or mismatched hash fails (`revisionNotFound`
locally, `unmatched` over Companion sync, rejected on manual PDF import).

Where: `LokalBot/Services/ReviewDesk/ReviewDeskStore.swift`, `LokalBot/Services/ReviewDesk/ReviewDeskPageRenderer.swift`, `LokalBot/Services/Companion/CompanionOpApplier.swift`, `Companion/ios/LokalBotCompanionKit/Sources/LokalBotCompanionKit/Data/FixtureStore.swift`.

### Deterministic CoreText/CoreGraphics pagination and one-page plan budget
`ReviewDeskPaginator` lays out Markdown deterministically onto A5 portrait
(`148 × 210 mm`, 20 mm margins, Georgia 11 pt serif) or 10.3-inch 3:4 e-ink
(`157 × 209 mm`) pages with normalized `[0, 1]` line rects so Mac Quartz, PDF
export, PNG snapshots, and iPad Companion render identical page geometry.
Agent-submitted plans and results check a one-page budget: exceeding 1 page sets
`overOnePageWarning = true`, and exceeding 2 pages truncates at 2 pages with a
visible `— truncated (remainder <hash>) —` cut marker and stored `remainderHash`.

Where: `LokalBot/Services/ReviewDesk/ReviewDeskPaginator.swift`, `LokalBot/Services/ReviewDesk/ReviewDeskPageRenderer.swift`.

### Separate per-agent submit gate independent of read access and settings control
External agents reading Review Desk require `AgentReadAccess.Kind.reviewDesk`
(`control/review-desk-access.enabled`), off by default. Submitting documents via
`submit_review_doc` or `lokalbot-cli review submit` uses a completely separate
off-by-default policy (`control/review-desk-submit.json`) with per-agent grants
identified from MCP `initialize` `params.clientInfo.name` or CLI `--agent`,
independent of both read grants and `SettingsControlGate`. Every accepted or
rejected submission is logged locally in SQLite, and identical `(agentId,
contentHash)` submissions are idempotent.

Where: `LokalBot/CLISupport/ReviewDeskAccess.swift`, `LokalBot/CLISupport/MCPDispatcher.swift`, `LokalBot/Services/AgentAccess/ReviewDeskAccessManagers.swift`, `LokalBot/Views/Settings/ReviewDeskSettingsSection.swift`.

### Local-only handwriting transcription and guarded single-item follow-up scanning
Handwriting-to-text uses Apple Vision on-device on both Mac and iPad and always
preserves the original ink strokes alongside editable transcribed text. Follow-up
scanning runs a deterministic rule pass plus an optional local Think model pass
that is skipped on lightweight presets and whenever recording, transcribing,
dictating, or cotyping is active (`allowsAutomaticMainInference`). Coding-agent
bursts are merged per `(agent, sessionID)` into settled recent sessions (within
48 hours, newest first, excluding scheduled runs and all-time agent notes) so
intermediate bursts from completed threads cannot trigger stale follow-ups.
Findings below 0.85 confidence are dropped, duplicates across reworded titles or
repeated scans are merged, dismissals persist until the source hash changes, and
Review Desk keeps only the single most important open follow-up (`maxOpenItems =
1`, `maxNewItemsPerScan = 1`) and discards the rest. Open items carrying a
user-written operator note are exempt from automatic pruning and replacement
(including during v0 migration) so user notes are never silently discarded, and
they count against the open budget so no new unnoted item is added while a noted
item remains open. Automatic scans skip unchanged source hashes via
`follow_up_scan_state` (committed in the same transaction as follow-up updates),
and idle scans trigger only on document or annotation edits (never on follow-up
updates or scan completion) to prevent self-triggering loops. Existing v0
databases migrate once (`PRAGMA user_version = 1`) to discard legacy
burst-fragmented and excess unnoted open follow-ups while keeping preserved
dismissed rows reopenable from Archive regardless of confidence.

Where: `LokalBot/Services/ReviewDesk/ReviewDeskHandwritingTranscriber.swift`, `LokalBot/Services/ReviewDesk/ReviewDeskFollowUpScanner.swift`, `LokalBot/Services/ReviewDesk/ReviewDeskStore.swift`, `LokalBot/Services/ReviewDesk/ReviewDeskController.swift`, `Companion/ios/App/Screens/ReviewDesk/ReviewDeskReaderScreen.swift`.

### Manual annotated PDF import with no automatic folder watcher
PDF export supports Screen/Archive and high-contrast E-ink/Print styles, both
flattened and layered `PDFAnnotation` ink/highlight/freeText outputs, and an
optional user-chosen export folder. Re-importing marked-up PDFs from external
e-ink devices is strictly manual and matches by embedded revision hash (metadata,
filename, or footer) to avoid background filesystem watchers and mismatched ink.

Where: `LokalBot/Services/ReviewDesk/ReviewDeskPageRenderer.swift`, `LokalBot/Services/ReviewDesk/ReviewDeskController.swift`.

### Companion sync forward compatibility and off-by-default sharing
`lokalbot-sync` adds allowlisted `reviewDocument` and `reviewFollowUp` record
kinds and five `review.*` device-to-Mac ops (`upsertAnnotation`,
`deleteAnnotation`, `setStatus`, `updateFollowUp`, `queueAgentHandoff`).
`DataClasses.reviewDesk` defaults to `false` when omitted from older manifests,
keeping `sample-library.json` and older Android/iOS clients unaffected. iPad
keeps an in-memory optimistic op overlay in `RustStore` so offline markup stays
visible until the next sync flushes ops to the Mac.

Where: `LinuxWindows/crates/lokalbot-sync/src/records.rs`, `LinuxWindows/crates/lokalbot-sync/src/server/session.rs`, `LinuxWindows/crates/lokalbot-sync/src/client/mod.rs`, `Companion/ios/App/Platform/RustStore.swift`.
