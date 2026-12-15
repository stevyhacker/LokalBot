# 0025. Shadow Mode

- Status: Accepted
- Date: 2026-11-30

## Context

The original conversational Shadow Mode on macOS is a cursor-aware, voice-driven desktop assistant triggered by a dedicated global shortcut (`⌃⇧ S` by default). It captures cursor position, Accessibility metadata, and optional screen images on demand, runs a bounded read-only Think loop (with optional multimodal image input and pull-only LokalBot memory tools), speaks concise replies with Kokoro 82M, highlights referenced UI elements on screen, and can prepare an Agent Mode handoff without ever executing GUI clicks or shell commands automatically.

![LokalBot Shadow Mode interactive walkthrough](assets/0025-shadow-mode-demo.gif)

[Full 1280x720 30fps MP4](assets/0025-shadow-mode-demo.mp4) (source: [Video/shadow-mode-demo](../../Video/shadow-mode-demo/)).

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/0025-shadow-mode-dark.png">
  <source media="(prefers-color-scheme: light)" srcset="assets/0025-shadow-mode-light.png">
  <img alt="LokalBot Shadow Mode visual walkthrough and system architecture" src="assets/0025-shadow-mode-light.png">
</picture>

## Trigger and capture

### Shadow Mode uses a dedicated push-to-talk shortcut instead of an always-on microphone

Holding the macOS microphone open continuously keeps the menu-bar orange indicator lit, degrades Bluetooth headset playback to low-bitrate HFP/SCO, drains battery, and collides with mic-based meeting detection. Multiplexing voice commands onto the Dictation shortcut also collides with dictated questions (`Docs/decisions/0003-dictation.md`). Shadow Mode therefore owns its own global shortcut through `DictationInputMonitor`, defaulting to push-to-talk on `⌃⇧ S` (avoiding `⌃⌥` which VoiceOver reserves), with `Esc` interrupting listening, thinking, playback, and overlays.

Where: `LokalBot/Services/Shadow/ShadowCoordinator.swift`, `LokalBot/Dictation/DictationModels.swift` (`DictationShortcut.shadowDefault`).

### Capture starts in parallel with the microphone at key-down and targets the window under the cursor

Users frequently point at an unfocused split-screen window while asking about it. At key-down, `ShadowCoordinator` opens the microphone immediately while `ShadowCapturer` probes `NSEvent.mouseLocation` and `AXUIElementCopyElementAtPosition` in parallel, so screen and Accessibility capture add zero latency after speech finishes.

Where: `LokalBot/Services/Shadow/ShadowCoordinator.swift` (`startFromShortcut`), `LokalBot/Services/Shadow/ShadowCapture.swift` (`ShadowAccessibilityProbe.capture`).

### Full-display captures black out excluded and private neighbor windows before encoding

A display screenshot centered on a permitted window can still include a side-by-side password manager, excluded app, or private browser window. Before encoding the display JPEG or the 512x512 cursor crop, `ShadowImageProcessor.excludedWindowRects` resolves every visible excluded or private window intersecting the display and paints those rectangles solid black. If text redaction fires in the target window, pixel payloads are dropped entirely.

Where: `LokalBot/Services/Shadow/ShadowCapture.swift` (`ShadowImageProcessor`, `ShadowCapturer.capture`).

## Multimodal Think and fallback

### Image attachments travel on `TextGenerationOptions` with explicit `supportsVision` gating

Placing `[ImageAttachment]` on `TextGenerationOptions` (default empty) and `supportsVision: Bool` on `TextEngine` (default `false`) keeps every existing text-only call site and test stub unchanged while enabling image payloads across `OpenAICompatibleEngine`, `AnthropicEngine`, `OllamaEngine`, `ChatGPTPlanEngine`, `ClaudePlanEngine`, and `LlamaServer` (via optional pinned `--mmproj` vision projectors in `ModelCatalog`). When `supportsVision` is `false`, or when a remote OpenAI-compatible server rejects image input with HTTP 400/415/422, `ShadowSession` retries text-only using the Accessibility manifest and on-device OCR.

Where: `LokalBot/Engines/TextEngine.swift`, `LokalBot/Engines/AnthropicEngine.swift`, `LokalBot/Engines/Subscription/ChatGPTPlanEngine.swift`, `LokalBot/Engines/Subscription/ClaudePlanEngine.swift`, `LokalBot/Engines/LlamaServer.swift`, `LokalBot/Engines/ModelCatalog.swift`, `LokalBot/Services/Shadow/ShadowSession.swift`.

## Memory tools and actions

### Memory access is pull-only, read-only, and capped at three tool calls

Turn 1 never preloads meeting history, screen history, files, or Personal Context into the prompt. Screen-only questions finish in one turn with zero library reads. When the user asks about past work or preferences, `ShadowMemoryTools` exposes only sources enabled by existing settings (meetings, screen memory text, Files, coding-agent notes, and keyword-filtered Personal Context claims), clips each observation to 2,000 characters, and caps each session at three memory tool calls before requiring a `respond` call.

Where: `LokalBot/Services/Shadow/ShadowMemoryTools.swift`, `LokalBot/Services/Shadow/ShadowSession.swift`.

### Highlights prefer Accessibility element IDs over raw coordinates and handoffs require explicit confirmation

Vision models estimate coarse bounding boxes, while macOS Accessibility exposes exact `AXFrame` rects. Sending up to 40 visible labeled controls (`E1`..`E40` plus `HOVER`) lets `ShadowSession` resolve `ax_id` references to pixel-exact overlay frames across Retina and multi-monitor layouts, falling back to `0..1000` normalized boxes on canvas apps. Multi-control responses render numbered step badges (`1`, `2`, `3`) with a spring-animated coaching pointer (respecting Reduce Motion). Overlays use `sharingType = .none` and click-through windows that dismiss on click, app switch, `Esc`, or timeout (8 seconds for a single highlight, 12 seconds for multi-step guidance). Multi-step actions produce an optional `handoff` proposal that writes a normal `WindowHandoffPackage` only when the user clicks **Send to Agent Mode**.

Where: `LokalBot/Services/Shadow/ShadowSession.swift` (`resolveHighlights`), `LokalBot/Views/Shadow/ShadowOverlayView.swift`, `LokalBot/Services/Shadow/ShadowCoordinator.swift` (`handOffProposal`).

### Active cursor cards support bounded multi-turn follow-ups and sentence-streamed Kokoro speech

Pressing the Shadow Mode shortcut while an answered card is open interrupts speech, captures a fresh screen and cursor state, and carries up to four prior text turns (`ShadowTurn`) in memory so follow-up questions continue naturally without retaining prior screenshots. Dismissing the card or pressing `Esc` wipes the conversation thread. Spoken replies are chunked sentence by sentence with `NLTokenizer` (`ShadowSpeechChunker`) and pipelined with one-sentence Kokoro lookahead so sentence 1 starts playing while sentence 2 synthesizes, with every temporary WAV deleted on completion or interruption.

Where: `LokalBot/Services/Shadow/ShadowCoordinator.swift` (`ShadowSpeechChunker`, `startFromShortcut`, `speak`), `LokalBot/Services/Shadow/ShadowSession.swift` (`userPrompt`), `LokalBot/Views/Shadow/ShadowOverlayView.swift`.

## Local Shadow

Decision added 15 December 2026.

On macOS, **Use Local Shadow** selects a separate path for the existing Shadow shortcut. The conversational path described above keeps its original consent and provider settings. An external settings request needs approval to change the Mac shortcut mode in either direction. Clearing the local choice restores conversational capture and may restore a previously approved remote provider. Disabling document changes or meeting drafts still reduces access directly. On Windows and Linux the new document shortcut opens only Local Shadow. All new grants default to off, including on upgrade. The phone and tablet apps have no role in the approval flow.

The [Skydive overview](https://openai.com/index/meet-skydive/) motivated switching between guidance, control and edits during review. Three useful ideas from [Freefall](https://github.com/walidboulanouar/freefall/tree/9bd78f8bbf79be04bea87b3d779798fecff16ac5) carry over here. Bind a live native control, verify effects in the receiving application, and replay the same examples across languages. The implementation uses LokalBot’s own model runtimes, direct desktop APIs and permissions. Local Shadow has no continuous desktop video stream, browser driver or separate Python service.

### Scope and commands

Open **Settings → Ask**. Enable **Use Local Shadow** and, on Mac, **Enable Shadow Mode shortcut**. On Mac, allow Accessibility for document access and Input Monitoring for the shortcut. The menu bar and the shortcuts overview show **Local Shadow** when it is selected. Local Shadow itself requires no Screen Recording permission. Focus a supported document. Tap **⌃⇧ S** on Mac or **Ctrl+Alt+J** on Windows or X11 to type and press Return. Hold for at least 300 ms and wait for **Listening** to speak. Release to submit. The first version recognizes a small English command grammar and uses English control names. Multiple instructions, unknown controls and questions asking whether to act have no executable interpretation.

| Instruction | Required grant | Effect |
| --- | --- | --- |
| “Show Bold”, “Where is Italic?” | Local Shadow | Identify the corresponding control. Guide also interprets direct formatting and zoom commands as requests to locate a control. |
| “Click Bold”, “Turn on Underline”, “Turn off Italic” | Allow document changes | Toggle one native control or request an explicit state. An already satisfied request has no write. |
| “Zoom in”, “Zoom out” | Allow document changes | Change document zoom by one native step and check the direction. |
| “Insert hello” | Allow document changes | Open an editable preview for the current caret. Text after the verb stays literal, even when it looks like a command. |
| “Draft from meeting Northwind”, “Use yesterday’s Northwind decision to draft two lines here” | Both document changes and meeting drafts | Show a local draft with the meeting title and date. The destination is still unchanged. |
| “Keep only the first sentence” | Open meeting preview | Type an edit or hold the shortcut again to speak. The revised draft returns to review. Only **Insert** can commit the displayed text. |

### Evidence for one native action

Binding starts on shortcut press, before the prompt can take focus. A reference belongs to one process, window, accessible field and turn. Each adapter checks the foreground window again, the text and selection where applicable, the identity and state of the requested control, and the right to act. An insert needs a collapsed caret. The field or paragraph is bounded at 16,384 native text units. Command and draft text are each limited to 4,096 UTF-8 bytes.

- **Mac** uses the system copies of TextEdit and Preview. TextEdit exposes an editable text area and may expose formatting in its toolbar or Format → Font menu. Preview zoom requires an actionable button and a scroll thumb whose change in height can be checked. A control can still be located when a reliable before-state is unavailable.
- **Linux** binds an X11 client to a local process with XRes and checks the active AT-SPI frame. Writer exposes formatting toggles and a focused paragraph. Mousepad and gedit can expose editable multiline text. Evince uses the verified window’s GTK action endpoint and its displayed zoom percentage. For Writer guidance, the embedded accessibility pane sometimes omits a GTK menu strip. The offset comes from the enclosing panel in the downward tree, because the reported parent can jump past that panel. This correction positions a marker only. Wayland registration is disabled until target identity and takeover can be checked there.
- **Windows** checks the foreground HWND, executable, process creation time, document and original UI Automation references. Word and Writer must expose a supported toolbar or formatting group and toggle pattern. A status-bar range control can support zoom. Notepad insertion requires a supported native Edit or RichEdit control and a matching text range.

The final gate consumes one authorization immediately before the platform call. Escape, cancellation, input takeover, a locked session, lost focus or a changed target can prevent pending changes. A turn expires after 90 seconds. Once an OS call has been submitted it cannot be recalled. A failed readback is reported as uncertain. No coordinate clicks, clipboard paste, blind retries, shell operations, send or save commands are available.

### On-device work and retrieval

Typed control, zoom and literal insertion need no model. A hold starts an in-memory microphone buffer capped at 15 seconds and overlaps speech model preparation with recording. Only the final utterance can request a change. Speech uses installed Qwen3-ASR weights. A draft uses an installed built-in writing model with reasoning disabled and an output cap of 160 tokens. Both use the app-managed loopback runtime. Missing assets stop that path. The session never invokes the conversational screenshot, remote inference, subscription, download, Ask history or Agent Mode paths.

Meeting access follows a parsed meeting request and a fresh target check. Match a unique, completed, non-sample meeting in the loaded library by consecutive whole title words, ignoring case and whitespace. “Yesterday” uses the start date in the local calendar. Exclude merged sources. Reading the already loaded list avoids triggering merge repair or scanning every meeting folder for a draft. Recheck the selected record on disk before opening its notes. Both metadata and notes must be regular files under the meeting directory, each at most 1 MiB. Use up to 4,000 characters of notes. The destination text stays out of the model prompt.

Revisions use the current preview and the requested edit. Up to 16 capitalized words from a meeting preview can bias local speech recognition during a revision. Simple removal of one of two unambiguous sentences can run without another generation. The citation keeps the original meeting ID and display label through every revision. **Open meeting** cancels the turn and opens the **Notes** tab of the cited meeting in LokalBot. Generated text always returns to the editor as data. Nothing grants a model an executable action.

The [shared command corpus](../../Benchmarks/ShadowControl/commands.json) exercises equivalent Swift and Rust parsing. The [benchmark report](../../Benchmarks/ShadowControl/REPORT.md) separates the app’s state change, the text becoming visible, and time spent speaking or reviewing.
