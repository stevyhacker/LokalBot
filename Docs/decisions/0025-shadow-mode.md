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

The [Skydive overview](https://openai.com/index/meet-skydive/) motivated switching between guidance, control and edits during review. Three useful ideas from [Freefall](https://github.com/walidboulanouar/freefall/tree/9bd78f8bbf79be04bea87b3d779798fecff16ac5) carry over here. Bind a live native control, verify effects in the receiving application, and replay the same examples across languages. The implementation uses LokalBot’s own model runtimes, direct desktop APIs and permissions. Hands-free sessions sample one permitted window locally while the user speaks, while the app acts and between turns. No browser driver, Python service, external model endpoint or video connection is involved. The test harness uses Python outside the product to observe a disposable desktop.

### Scope and commands

Open **Settings → Ask**. Enable **Use Local Shadow** and, on Mac, **Enable Shadow Mode shortcut**. For a continuous session turn on **Hands-free session**. Allow Microphone, and on Mac grant Accessibility, Input Monitoring and Screen Recording. Focus a document and press **⌃⇧ S** on Mac or **Ctrl+Alt+J** on Windows or X11 once. Wait for **Listening**. Speak normally and pause between instructions. The card stays visible without taking focus. Say **“Stop”** to end the session.

With **Hands-free session** off, tap the shortcut to type and press Return, or hold for at least 300 ms to speak and release to submit. This one-shot mode needs no screen images. In either mode only supported English phrases can request actions. Screen text, inferred intentions and model output have no execution privileges.

| Instruction | Required grant | Effect |
| --- | --- | --- |
| “Show me Northwind”, “Point to status” | Hands-free | Mark a unique visible text match. The pointer has no click authority. |
| “What color is the large shape?”, “What changed?”, “Write a reply to this invitation” | Hands-free | Use the current window to answer on the card. Compare to the last question where possible. Composing a reply leaves the document unchanged. |
| “Show Bold”, “Where is Italic?” | Local Shadow | Identify the corresponding control. Guide also interprets direct formatting and zoom commands as requests to locate a control. |
| “Click Bold”, “Turn on Underline”, “Turn off Italic” | Allow document changes | Toggle one native control or request an explicit state. An already satisfied request has no write. |
| “Select Northwind”, “Select all”, “Clear the selection”, “Move to the end” | Hands-free and document changes | Change the selection in a supported text field or paragraph. A named phrase must have one whole-word match. |
| “Make this bold”, “Turn it off” | Hands-free and document changes | Use the selection, then reference the last resolved native control. |
| “Zoom in”, “Zoom out” | Allow document changes | Change document zoom by one native step and check the direction. |
| “Insert hello” | Allow document changes | Open an editable preview for the current caret. Text after the verb stays literal, even when it looks like a command. |
| “Insert that” | Hands-free and document changes | Place the preceding screen answer in a review at the current caret. |
| “Draft from meeting Northwind”, “Use yesterday’s Northwind decision to draft two lines here” | Both document changes and meeting drafts | Show a local draft with the meeting title and date. The destination is still unchanged. |
| “Keep only the first sentence” | A draft in review | Revise the draft and return to the first page. In one-shot mode type the edit or hold the shortcut to speak it for a meeting draft. |
| “Next page”, “Previous page” | Hands-free | Read long answers and reviews without touching the keyboard. |
| “Insert the draft”, “Cancel draft” | Hands-free review | A separate spoken approval after the last page commits the text. Cancelling returns to listening. One-shot mode keeps the **Insert** button. |

### Two inputs, one foreground window

The session has a visible stop control and a lifetime of 15 minutes, with a 90-second inactivity timeout. The app checks the active application, window identity and capture policy before opening the microphone. Screen reads repeat independently of speech and generation, with a target period of 160 ms. Slower capture or text recognition reduces the actual frame rate. The app checks the window before and after capture, rejects private, browser, excluded and secure targets and stops on lost freshness. It uses a ScreenCaptureKit window on Mac, PrintWindow on Windows and the client's XComposite pixmap on X11. A whole-display crop could include a neighboring window or the card itself.

To keep up with changes the app compares a 192 × 128 sample grid, then runs local text recognition on changed images. A five-sample threshold ignores small changes such as a blinking caret. Brief changes or small text can be missed. Detected secrets block the content before the prompt is shortened. The app keeps the latest pair of distinct views and an anchor for the previous answered question in session memory. “What changed?” compares to that anchor even if other images arrived during the last answer. Each question uses a fixed snapshot so a later frame cannot silently replace a question's evidence. The model receives up to 2,400 characters of recognized text per view and, with local vision installed, one or two scaled images. A question about a named field can skip image processing when recognized text matches its subject and the request has no visual or positional qualifiers. Comparisons keep their images. A single prior exchange supplies follow-up context. Screen text and replies are untrusted data. No microphone or window frames are added to meetings, screen memory, Ask history or companion sync.

The speech detector consumes 20 ms blocks of 16 kHz mono audio, adapts to ambient noise and keeps up to 200 ms of leading audio. After 160 ms of quiet it can start decoding a candidate. Resumed speech discards that candidate. After 360 ms of quiet the final turn can act. Oversize utterances are discarded rather than executed in parts. New speech interrupts pending recognition or generation and retires the previous result. Interruption does not undo an action already submitted to the OS. “Stop” also depends on successful recognition, so Escape and input takeover remain independent ways out.

The app binds a document target at the start of speech. A reviewed insertion retains that original target, selection and text through revisions. Page acknowledgements are specific to each presentation. Moving forward requires the current page to have appeared. Approval must start at least 240 ms after the last page appears, and all pages must have been presented. A revision resets this state. Generic assent, a negative answer or words displayed in the document cannot confirm. A nearby speaker can still give commands. This feature does not identify speakers.

Overnight review and other automatic background jobs used to regard a live question as idle time. In a replay the one-minute scheduler replaced the vision model with a writing model and delayed the next answer by about five seconds. Background digests, overnight reviews and routines now check Shadow activity before starting. This avoids evicting the model without reserving a second local server or disabling scheduled work. The check does not preempt a job already in progress.

### Choosing the hands-free model

The **Model** setting applies to hands-free answers, drafts and generated revisions. **Automatic** is the default for both new and existing libraries. It grants no access. A manual choice of **Qwen3.5 2B** or **Qwen4 35B-A3B** takes precedence over hardware and timing estimates. The download button shows the size of the missing files. Selecting a model never starts a download. Changing this setting cancels a running session and any pending insertion.

At activation the app selects one installed model and its matching vision projector. Keeping that pair loaded across screen questions and text-only turns avoids reloading the server when a user asks for an edit. Only the current request’s evidence and any allowed follow-up context go into the prompt. Direct controls and exact sentence edits bypass generation. Qwen3-ASR continues to use the separate installed speech model. No model output can invoke a control.

| Automatic checks, in order | What runs |
| --- | --- |
| The Qwen4 pair is present, the hardware qualifies and recent Qwen4 replies have stayed within budget | Qwen4 35B-A3B Q4_K_M and its Q8_0 projector, about 33.51 GB on disk |
| Otherwise, the compact pair is present | Qwen3.5 2B Q4_K_M and its F16 projector, about 1.95 GB on disk |
| Neither pair qualifies | Use a local text model with recognized words only. Try the compact weights, then the configured or default built-in writer, skipping Qwen4. With no suitable writer, generation stays unavailable. |

The initial Qwen4 estimate requires Apple silicon with at least 48 GiB of unified memory, or a Windows or Linux PC with roughly 48 GiB of system RAM and an installed CUDA or Vulkan runtime reporting at least 24,000 MiB of video memory. PCs allow 1 GiB for memory reserved by the system. Unknown capacity and CPU-only systems take the compact route. These are conservative selection rules. The [Ubuntu comparison](../../Benchmarks/ShadowControl/AUTOMATIC.md) measures CPU performance only.

Two consecutive Qwen4 requests taking at least one second each, or two seconds for a two-view comparison, move Automatic to the smaller route at the next activation. A failed generation also does so. The clock covers local model preparation and generation. It excludes speech recognition, capture, OCR and rendering. An interrupted request does not count. A faster Qwen4 reply, including a manually selected one, clears the count. The count lives in memory and resets when the app restarts.

A manual choice requires its complete pair. The app verifies the selected files before use. Missing assets leave native commands available. Speech and generation stay on the built-in local path even with an approved remote provider elsewhere. The card shows answers visually to keep speaker output out of the microphone. For a reply without a stated decision, Shadow requests a neutral acknowledgment. The model can still invent details, so read the draft before approving it.

In a desktop trial Qwen4 returned a closing reasoning tag before the draft, even with reasoning disabled. Shadow removes complete reasoning regions and a stray leading closing tag from generated text before showing a result. It rejects an empty result or any remaining reasoning tags. Literal dictation bypasses this cleanup. The write path uses exactly the reviewed text.

### Evidence for one native action

Binding starts on shortcut press, before the prompt can take focus. A reference belongs to one process, window, accessible field and turn. Each adapter checks the foreground window again, the text and selection where applicable, the identity and state of the requested control, and the right to act. An insert needs a collapsed caret. The field or paragraph is bounded at 16,384 native text units. Command and draft text are each limited to 4,096 UTF-8 bytes.

- **Mac** uses the system copies of TextEdit and Preview. TextEdit exposes an editable text area and may expose formatting in its toolbar or Format → Font menu. Preview zoom requires an actionable button and a scroll thumb whose change in height can be checked. A control can still be located when a reliable before-state is unavailable.
- **Linux** binds an X11 client to a local process with XRes and checks the active AT-SPI frame. Writer exposes formatting toggles and a focused paragraph. Mousepad and gedit can expose editable multiline text. Evince uses the verified window’s GTK action endpoint and its displayed zoom percentage. For Writer guidance, the embedded accessibility pane sometimes omits a GTK menu strip. The offset comes from the enclosing panel in the downward tree, because the reported parent can jump past that panel. This correction positions a marker only. Wayland registration is disabled until target identity and takeover can be checked there.
- **Windows** checks the foreground HWND, executable, process creation time, document and original UI Automation references. Word and Writer must expose a supported toolbar or formatting group and toggle pattern. A status-bar range control can support zoom. Notepad insertion requires a supported native Edit or RichEdit control and a matching text range.

The final gate consumes one authorization immediately before the platform call. Escape, cancellation, input takeover, a locked session, lost focus or a changed target can prevent pending changes. A one-shot turn expires after 90 seconds. Once an OS call has been submitted it cannot be recalled. A failed readback is reported as uncertain. No coordinate clicks, clipboard paste, blind retries, shell operations, send or save commands are available.

### On-device work and retrieval

Typed control, zoom and literal insertion need no model. A hold starts an in-memory microphone buffer capped at 15 seconds and overlaps speech model preparation with recording. Only the final utterance can request a change. Speech uses installed Qwen3-ASR weights. A draft uses an installed built-in writing model with reasoning disabled and an output cap of 160 tokens. Both use the app-managed loopback runtime. Missing assets stop that path. The session never invokes the conversational screenshot, remote inference, subscription, download, Ask history or Agent Mode paths.

Meeting access follows a parsed meeting request and a fresh target check. Match a unique, completed, non-sample meeting in the loaded library by consecutive whole title words, ignoring case and whitespace. “Yesterday” uses the start date in the local calendar. Exclude merged sources. Reading the already loaded list avoids triggering merge repair or scanning every meeting folder for a draft. Recheck the selected record on disk before opening its notes. Both metadata and notes must be regular files under the meeting directory, each at most 1 MiB. Use up to 4,000 characters of notes. The meeting-draft prompt excludes the destination text. An explicit screen question can include visible document text.

Revisions use the current preview and the requested edit. Hands-free recognition first decodes speech without hints. If it recognizes an edit to a meeting preview, it can try the same audio again with up to 16 capitalized words from that preview. A correction must still be an edit with the same first word and word count. Only one word may change to a word from the list. This keeps the preview from turning a command into an approval. Simple removal of one of two unambiguous sentences bypasses both the second recognition pass and generation. The citation keeps the original meeting ID and display label through every revision. **Open meeting** cancels the turn and opens the **Notes** tab of the cited meeting in LokalBot. Generated text always returns to the editor as data. Nothing grants a model an executable action.

The [shared command corpus](../../Benchmarks/ShadowControl/commands.json) exercises equivalent Swift and Rust parsing. The [hands-free benchmark](../../Benchmarks/ShadowControl/LIVE.md) measures from both the onset and the end of speech at the virtual microphone. The [original one-shot report](../../Benchmarks/ShadowControl/REPORT.md) uses shortcut and release times.
