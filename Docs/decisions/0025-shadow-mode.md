# 0025. Shadow Mode

- Status: Accepted
- Date: 2026-11-30

## Context

Shadow Mode is a cursor-aware, voice-driven desktop assistant triggered by a dedicated global shortcut (`⌃⇧ S` by default). It captures cursor position, Accessibility metadata, and optional screen images on demand, runs a bounded read-only Think loop (with optional multimodal image input and pull-only LokalBot memory tools), speaks concise replies with Kokoro 82M, highlights referenced UI elements on screen, and can prepare an Agent Mode handoff without ever executing GUI clicks or shell commands automatically.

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
