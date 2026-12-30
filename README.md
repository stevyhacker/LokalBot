<div align="center">

<img src="Assets/lokalbot-icon.svg" width="100" alt="LokalBot icon" />

# LokalBot

**Your personal context engine.**

A free, open-source, local-first alternative to Granola, Wispr Flow, and Rewind.<br />
Claude Code, Codex, and any MCP client can search it too.

Notes from every call with no bot. One search for everything you saw and heard.<br />
Autocomplete and dictation in any app. Local by default.

<a id="see-it-in-action"></a>

<picture><source media="(prefers-color-scheme: dark)" srcset="Assets/hero/lokalbot-demo-dark.gif" /><img src="Assets/hero/lokalbot-demo-light.gif" width="920" alt="LokalBot in use, in six looping scenes with fictional demo data, each under a caption. Notes from every call, with no bot: a Google Chrome call is recorded, its live transcript fills in, the notes appear, and clicking an action item's citation opens the transcript at that line. One search for everything you saw and heard: typing &quot;demo pres&quot; finds a Keynote deck and a Mail reply seen on screen, and two meetings. Autocomplete that knows what your meetings decided: in TextEdit, it finishes &quot;the Team plan will be $15&quot; with &quot;per seat, billed annually.&quot; and Tab accepts it. Say what you need, and it writes at your cursor: holding Option-Space writes a short team update into an empty document. Ask your own work, then check the source: an answer about a holiday shoot cites a meeting, and clicking the citation opens it. Your AI agents can search it too: in a terminal, Claude Code calls LokalBot and lists what a design review decided and what is still owed." /></picture>

<sub>The real app on fictional data. Waits are cut and some typing is sped up.</sub>

**Install on macOS, Windows, or Linux** (or try [Agent Wrapped 2026](https://www.lokalbot.com/wrapped) with zero install):

</div>

```bash
# macOS (Apple Silicon, macOS 15+)
brew install --cask stevyhacker/tap/lokalbot

# Windows (10/11 x64, alpha)
winget install LokalBot

# Debian / Ubuntu (x86_64, alpha)
curl -fsSL https://pkg.lokalbot.com/lokalbot.gpg | sudo tee /usr/share/keyrings/lokalbot-archive-keyring.gpg > /dev/null && printf 'Types: deb\nURIs: https://pkg.lokalbot.com/apt\nSuites: stable\nComponents: main\nArchitectures: amd64\nSigned-By: /usr/share/keyrings/lokalbot-archive-keyring.gpg\n' | sudo tee /etc/apt/sources.list.d/lokalbot.sources > /dev/null && sudo apt update && sudo apt install lokalbot

# Fedora (x86_64, alpha)
curl -fsSL https://pkg.lokalbot.com/lokalbot.asc | sudo tee /etc/pki/rpm-gpg/RPM-GPG-KEY-lokalbot > /dev/null && printf '[lokalbot]\nname=LokalBot (alpha)\nbaseurl=https://pkg.lokalbot.com/rpm\nenabled=1\ngpgcheck=1\nrepo_gpgcheck=1\ngpgkey=file:///etc/pki/rpm-gpg/RPM-GPG-KEY-lokalbot\n' | sudo tee /etc/yum.repos.d/lokalbot.repo > /dev/null && sudo dnf install lokalbot

# Agent Wrapped 2026 (zero install, local coding-agent logs only)
npx lokalbot
```

<div align="center">

[![Download LokalBot for macOS](https://img.shields.io/badge/%E2%80%82Download%20for%20macOS%E2%80%82-Apple%20Silicon-0969da?style=for-the-badge&logo=apple&logoColor=white)](https://github.com/stevyhacker/lokalbot/releases/latest)
[![Download LokalBot for Windows (alpha)](https://img.shields.io/badge/%E2%80%82Download%20for%20Windows%E2%80%82-alpha-0969da?style=for-the-badge&logo=data%3Aimage%2Fsvg%2Bxml%3Bbase64%2CPHN2ZyB4bWxucz0naHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmcnIHZpZXdCb3g9JzAgMCAxNiAxNic%2BPHBhdGggZmlsbD0nd2hpdGUnIGQ9J00wIDBoNy41djcuNUgwek04LjUgMEgxNnY3LjVIOC41ek0wIDguNWg3LjVWMTZIMHpNOC41IDguNUgxNlYxNkg4LjV6Jy8%2BPC9zdmc%2B)](https://github.com/stevyhacker/lokalbot/releases/latest)
[![Download LokalBot for Linux (alpha)](https://img.shields.io/badge/%E2%80%82Download%20for%20Linux%E2%80%82-alpha-0969da?style=for-the-badge&logo=linux&logoColor=white)](https://github.com/stevyhacker/lokalbot/releases/latest)
[![Download LokalBot for iPhone and iPad on the App Store](https://img.shields.io/badge/%E2%80%82Download%20on%20the%20App%20Store%E2%80%82-iOS%20%26%20iPadOS-0969da?style=for-the-badge&logo=apple&logoColor=white)](https://apps.apple.com/app/id6836773709)
[![Get the LokalBot companion app for Android on Google Play](https://img.shields.io/badge/%E2%80%82Get%20it%20on%20Google%20Play%E2%80%82-Android-0969da?style=for-the-badge&logo=googleplay&logoColor=white)](https://play.google.com/store/apps/details?id=me.dotenv.lokalbot.companion)

<sub>macOS: <code>.dmg</code> or Homebrew · Windows 10/11 x64: winget, <code>setup.exe</code>, Scoop, or portable zip (alpha) · Linux x86_64: <code>apt</code>/<code>dnf</code>, <code>.deb</code>, <code>.rpm</code>, Arch, or <code>.tar.gz</code> (alpha) · iOS/iPadOS 18+ &amp; Android 10+ companions. <a href="#download">Install details</a></sub>

**Free and open source (GPLv3) · No account · No analytics or telemetry · Notarized Mac app · Built-in AI works offline once the models are downloaded**

[![Latest release](https://img.shields.io/github/v/release/stevyhacker/lokalbot?color=1f6feb&label=release)](https://github.com/stevyhacker/lokalbot/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/stevyhacker/lokalbot/total?color=1f6feb&label=downloads)](https://github.com/stevyhacker/lokalbot/releases)
[![License: GPLv3](https://img.shields.io/badge/license-GPLv3-2ea043)](LICENSE)
[![MCP: read-only server](https://img.shields.io/badge/MCP-read--only%20server-8250df)](#for-developers--agents)
[![stevyhacker/LokalBot MCP server](https://glama.ai/mcp/servers/stevyhacker/LokalBot/badges/score.svg)](https://glama.ai/mcp/servers/stevyhacker/LokalBot)
[![Raycast Store](https://img.shields.io/badge/Raycast-Store-FF6363?logo=raycast&logoColor=white)](https://www.raycast.com/stevan_bogosavljevic/lokalbot)
[![GitHub Discussions](https://img.shields.io/github/discussions/stevyhacker/lokalbot?color=8250df&label=discussions)](https://github.com/stevyhacker/lokalbot/discussions)

<sub>⭐ If LokalBot is useful to you, star the repo. It's built by one developer, and stars are how other people find it.</sub>

<sub>Built by <a href="https://stevan.bogosavljevic.me/">Stevan Bogosavljević</a>. Available for senior applied AI, post-training, and evaluation engineering roles (remote European hours, or relocation) · <a href="https://x.com/stevyhacker">X</a> · <a href="https://www.linkedin.com/in/stevan-bogosavljevic/">LinkedIn</a></sub>

**English** · [简体中文](README.zh-CN.md) · [Türkçe](README.tr.md) · [Deutsch](README.de.md) · [日本語](README.ja.md)

[Agents & CLI](#for-developers--agents) · [Features](#features) · [Windows & Linux](#windows-and-linux) · [iOS & Android](#on-your-phone) · [Compare](#how-it-compares) · [Performance](#performance) · [Benchmarks](https://www.lokalbot.com/benchmarks) · [Hardware calculator](https://www.lokalbot.com/hardware) · [Cost calculator](https://www.lokalbot.com/calculator) · [Agent Wrapped](https://www.lokalbot.com/wrapped) · [Privacy](#privacy) · [Get started](#get-started) · [Models](#local-ai-your-choice) · [Discussions](https://github.com/stevyhacker/lokalbot/discussions) · [Website](https://www.lokalbot.com/)

</div>

## For developers & agents

Give Claude Code, Codex, or any MCP client the context from your meetings: ask what was decided, who owns an action item, or where a topic came up. Agents read through the bundled **`lokalbot-cli`** or its stdio **Model Context Protocol (MCP)** server. They can read your library but can't change it.

<div align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/agents-dark.gif" /><img src="Assets/readme/agents-light.gif" width="720" alt="In a terminal, Claude Code is asked what today's design review decided about caching and what is still owed; it calls LokalBot twice and lists the decisions and the open actions" /></picture></div>

**Claude Code plugin.** From within Claude Code:

```
/plugin marketplace add stevyhacker/lokalbot
/plugin install lokalbot@lokalbot
```

It adds `/lokalbot:brief` for a cited catch-up, `/lokalbot:recall` to find what you said, saw, or agreed, and `/lokalbot:setup`, which installs LokalBot and sets it up with you. See the [plugin guide](Distribution/claude-plugin/README.md).

**Or connect with one command:**

```bash
# macOS
claude mcp add lokalbot -- /Applications/LokalBot.app/Contents/Helpers/lokalbot-cli mcp
# Windows and Linux, with lokalbot-cli on your PATH
claude mcp add lokalbot -- lokalbot-cli mcp
```

**Codex:** `codex plugin marketplace add stevyhacker/lokalbot --sparse .agents/plugins --sparse Distribution/openai-plugin`, then `codex plugin add lokalbot@lokalbot`. See the [ChatGPT and Codex plugin](Distribution/openai-plugin/README.md).

**Hermes Agent:** [Install the plugin](https://www.lokalbot.com/hermes) and run `/lokalbot demo` for a synthetic API decision with timestamps. Use `/lokalbot setup` to search your meetings, read one summary or check your open commitments. [Source and permissions](Distribution/hermes-plugin/README.md).

Access is off by default: you turn it on in LokalBot and choose what agents may read. External clients may send results to their own model providers.

**Ready to act on a meeting?** Open any action item in Claude Code or Codex, and the prompt is already typed in with the task and where it came from, for you to review and send.

Or use the CLI from any shell or agent:

```bash
lokalbot-cli search "database decision"
lokalbot-cli get latest --include metadata,summary
lokalbot-cli search-files "lease renewal" --kind pdf   # with Files access on
lokalbot-cli search-notes "release steps"              # notes your coding agents saved (with Agent notes access on)
lokalbot-cli mcp
```

<details>
<summary><strong>Turning on access, installing the CLI, and what each tool returns</strong></summary>

On a Mac, turn on **Allow external agents to read your LokalBot data** in **Settings → AI agents** and tick what agents may read: Meetings, Screen memory, What I shared about myself, Files, or Agent notes. On Windows and Linux, each has its own switch: meeting library, files, agent notes, and screen memory in **Settings → AI agents**, and What I shared about myself in **Settings → About you**. Then install the CLI from **Settings → AI agents → Agent CLI**.

Without a PATH installation, use `/Applications/LokalBot.app/Contents/Helpers/lokalbot-cli` on Mac. On Windows and Linux, **Settings → AI agents → Agent CLI** installs it too; see [Coding agents](LinuxWindows/README.md#coding-agents) for where it goes and how to add it to your PATH. The commands and MCP tools are the same on every platform.

Screen-memory MCP tools require separate permission scoped to today, the last seven days, or all retained history. They return text and metadata, not decrypted screenshots. `search_files` searches the folders you chose under Files by their words and returns file paths, excerpts, and the matched passages; it needs Files access and never changes your files. `search_agent_notes` searches the notes Claude Code and Codex saved for their own later sessions, once you turn on **Read coding agent notes** (**Settings → Screen & activity**) and allow Agent notes for external agents, so one agent can find what another wrote down.

</details>

The app also has an optional **Agent Mode** for working with reviewed context. File and shell actions follow its approval settings; it is separate from the read-only CLI/MCP interface.

[CLI examples](.agents/skills/lokalbot-cli/SKILL.md) · [Claude Code plugin](Distribution/claude-plugin/README.md) · [Raycast extension](https://www.raycast.com/stevan_bogosavljevic/lokalbot) · [Agent Wrapped (`npx lokalbot`)](https://www.lokalbot.com/wrapped) · [MCP architecture](Docs/development/agent-cli.md)

## Features

### Meetings & memory

<a id="remember-what-was-agreed"></a>**Remember what was agreed.** Record microphone and meeting-app audio without a bot joining. Get local transcripts, recaps, decisions, and action items, with citations back to the discussion. You can also import audio and video files as meetings.

<div align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/meetings-dark.png" /><img src="Assets/readme/meetings-light.png" width="800" alt="A recorded call's notes: audio playback, a recap of what was decided, and action items, each with the time it was said" /></picture></div>

<a id="ask-then-check-the-source"></a>**Ask, then check the source.** Ask your own work a question. Answers cite their sources, and say so when one can't be verified. Follow a citation back to the transcript or audio. Generated notes are a starting point, not a substitute for the discussion.

<div align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/ask-dark.gif" /><img src="Assets/readme/ask-light.gif" width="720" alt="Asking what was decided about the shoot: the answer streams in with numbered citations and an evidence list, and clicking the source opens the Holiday shoot planning meeting" /></picture></div>

<table>
  <tr>
    <td width="50%" valign="top"><strong>What's open with Maya?</strong><br />
      See what's waiting on you and what you decided together. Name a speaker once, and LokalBot recognizes their voice in later meetings.</td>
    <td width="50%" valign="top"><strong>Where does this project stand?</strong><br />
      Track a project, and LokalBot gathers the meetings, actions, and decisions that name it. Open it for a short note on where it stands, with links back to the meetings behind it. Not sure what to track? It suggests names that keep coming up in your meetings.</td>
  </tr>
  <tr>
    <td><picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/people-dark.gif" /><img src="Assets/readme/people-light.gif" width="420" alt="People showing Maya's page: an action waiting on you, a suggested project, and decisions made together with links to the meeting" /></picture></td>
    <td><picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/projects-dark.gif" /><img src="Assets/readme/projects-light.gif" width="420" alt="Projects suggesting Northwind, which came up in four meetings; tracking it starts a note, which then says where the holiday cut stands with a link back to each meeting" /></picture></td>
  </tr>
</table>

<a id="it-remembers-how-you-work"></a>**It remembers how you work.** Personal Context is an encrypted list of your facts, preferences, goals, and principles. Tell Ask "Remember I want the agenda the day before," add items in Settings, or let the overnight review pick up facts and preferences from your own words in meetings. Ask uses what it holds, so answers fit your work.

<details>
<summary>How Personal Context learns, and how to turn it off</summary>

- **Only your own words.** It learns from your lines, never other speakers'. The model that reads them stays on your computer unless you approve a server.
- **You see where it came from.** Every learned item shows the line behind it. Preferences, and anything from what you typed, wait for you to keep or dismiss them. Facts and goals from meetings are saved directly.
- **Yours to turn off.** Learning is on by default, at up to three items a night. One switch in Settings stops it.
- **Private from agents.** Agents read only the items you choose to share, under a separate permission.

</details>

### Write & speak anywhere

<a id="finish-the-sentence"></a>**Finish the sentence.** As you type in other apps, gray text suggests how your sentence ends. Press **Tab** to take the next word, **\`** to take the rest, or keep typing.

<div align="center"><img src="Assets/screenshots/autocomplete-memory.gif" alt="Typing an update in TextEdit after a call with John: after &quot;the Harbor beta ships&quot;, autocomplete suggests &quot;Thursday morning, after the accessibility review.&quot; and Tab accepts it word by word" width="920" /></div>

<div align="center"><sub>Live suggestions in TextEdit, in real time. The ship date and condition come from the meeting with John. Fictional demo meeting.</sub></div>

- **Knows what you're answering.** It reads the message or page above the field, so a reply fits the thread.
- **Remembers your meetings, if you let it.** Turn on meeting and work memory, and it can bring in what was decided, like the ship date above.
- **Writes in your language.** The same small model keeps up in German, French, Italian, Spanish, and more.
- **Stays on your computer.** A small model runs inside the app: Gemma 4 E2B on Mac, Windows and Linux. What you type and the context it reads stay on your computer, unless you choose an autocomplete server and approve it.

<details>
<summary>Turn it on</summary>

Turn it on in **Settings → Autocomplete**, where you can try it on a sample conversation first and later see how much it wrote for you.

</details>

<a id="talk-instead-of-typing"></a>**Talk instead of typing.** Hold a shortcut, speak, and release to insert text at your cursor in any app. Transcription runs on your computer, and your recent dictations are kept so you can copy one again. In Compose mode, say what you need and LokalBot writes it at your cursor, from your meetings if you let it.

<div align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/dictation-dark.gif" /><img src="Assets/readme/dictation-light.gif" width="720" alt="Holding Option-Space to dictate into an empty document: a small panel listens, then a short team update with the launch pricing appears at the cursor" /></picture></div>

<details>
<summary>Shortcuts and settings</summary>

Turn on Dictation in **Settings → Dictation**, then hold **⌥ Space** (**Alt+Space** on Windows and Linux, or a shortcut you choose there), speak, and release. On Wayland, bind `lokalbot dictate` to a shortcut in your desktop's settings.

</details>

<a id="rewrite-what-you-selected"></a>**Rewrite what you selected.** Select text in any app to fix the grammar, make it shorter, translate it, summarize it, or type your own instruction, then replace the selection or copy the result. **Draft a reply with my memory** also searches your meetings, so the reply can use what was actually agreed, and lists the meetings it used. It runs on your Think model, which stays on your computer unless you chose and approved a server.

<details>
<summary>Shortcuts and settings</summary>

Turn on selection actions in **Settings → Ask** (**Settings → General** on Windows and Linux), select text in any app, and press **⌃⇧ W**. On Windows and Linux the shortcut is **Ctrl+Alt+Space**, because ⌃⇧ W closes tabs and windows there; on Wayland, bind `lokalbot selection-actions` to a shortcut in your desktop's settings.

</details>

**Talk to Local Shadow while you work.** In **Settings → Ask**, enable **Use Local Shadow** and **Hands-free session**. Install a local Qwen3-ASR speech model and a built-in writing model. For pictures and colors, install the optional vision model and its projector. On Mac, enable the Shadow Mode shortcut and allow Accessibility, Input Monitoring, Microphone and Screen Recording.

Focus a document and press **⌃⇧ S** on Mac or **Ctrl+Alt+J** on Windows or Linux (X11) once. When **Listening** appears, ask “What’s on my screen?” or “Show me Northwind”. Ask “What changed?” as the window updates. The card shows answers and lets you interrupt with another request. Say **“Stop”** to finish. The session stays in one window and ends if you take over or switch apps.

<details>
<summary>Document changes, meeting drafts and supported apps</summary>

Guide is read-only. Enable **Allow document changes** to try “Select Northwind”, “Make this bold” or “Zoom in” where supported. To place an answer at the caret, say “Insert that”. Review the destination and text, use “Next page” if needed, then say **“Insert the draft”** or **“Cancel draft”**. Insertion needs a separate spoken confirmation after the final preview. Saving and sending remain yours.

With **Allow meeting drafts** enabled, try “Draft from meeting Northwind” using a meeting from your library. Check the title and date. Say “Keep only the first sentence” to revise, or “Open meeting” to cancel the draft and inspect the notes.

With **Hands-free session** off, tap to type or hold to speak and release to submit. In that mode use the **Insert** button to approve text. Typed formatting, zoom and literal insertion need no model or screen capture. On Mac, turning off **Use Local Shadow** restores conversational Shadow and its provider settings.

English commands work with native controls in TextEdit and Preview on Mac and [selected apps on Linux and Windows](LinuxWindows/README.md#local-shadow). The live view skips browsers, private windows and excluded apps. It needs local text recognition for screen answers. [Supported operations](Docs/decisions/0025-shadow-mode.md#local-shadow) · [Privacy](PRIVACY.md#shortcuts-writing-assistants-and-handoffs) · [Measured latency](Benchmarks/ShadowControl/LIVE.md)

</details>

<a id="draft-the-follow-up"></a>**Draft the follow-up.** Prepare local follow-up drafts, and get daily briefs and weekly work logs. You review and send them yourself.

### Recall & timeline

<a id="find-something-you-saw"></a>**Find something you saw.** One search across your meeting transcripts and, if you turn it on, what you saw on screen. Search by keyword or by meaning, then open the matching passage or screen moment instead of hunting through apps.

<div align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/search-dark.png" /><img src="Assets/readme/search-light.png" width="640" alt="Quick Recall finding a Keynote deck and a Mail reply seen on screen, and two meetings that mention the demo presentation" /></picture></div>

<details>
<summary>Shortcut and app commands</summary>

The same window (**⌃⇧ Space**, or **Ctrl+Shift+Space** on Windows and Linux, once you turn on the shortcut in **Settings → Ask**, or **Settings → General** on Windows and Linux) also runs app commands such as **Record now** or **Start dictation** from whatever app you're in.

</details>

<a id="pick-up-where-you-left-off"></a>

<table>
  <tr>
    <td width="50%" valign="top"><strong>What do I still need to do?</strong><br />
      Today shows the day's summary and every open action, each linked to the meeting it came from. Each morning the overnight review adds a look back at yesterday.</td>
    <td width="50%" valign="top"><strong>Where did the day go?</strong><br />
      Retrace your day session by session. Tracking starts with app and window activity; screen text and screenshots are opt-in. If you use Claude Code or Codex, it can name the work by project and show related pull requests and commits.</td>
  </tr>
  <tr>
    <td><picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/today-dark.gif" /><img src="Assets/readme/today-light.gif" width="420" alt="Today listing the actions that need attention, each linked to its meeting; ticking one off leaves the rest, then the day digest scrolls in" /></picture></td>
    <td><picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/timeline-dark.gif" /><img src="Assets/readme/timeline-light.gif" width="420" alt="Timeline showing the hours tracked and the day's sessions; clicking a session opens its evidence and the documents and windows behind it" /></picture></td>
  </tr>
  <tr>
    <td colspan="2" align="center">
      <strong>Where did I save that?</strong><br />
      Search the folders you choose by what's in them: documents, PDF pages, pictures, and moments in recordings and video.<br /><br />
      <picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/files-dark.gif" /><img src="Assets/readme/files-light.gif" width="420" alt="Searching for the clause about pets in the lease finds a page of a PDF, and searching for where they talk about sleep finds a moment in a podcast recording" /></picture>
    </td>
  </tr>
</table>

### Your notes, agents & devices

**Keep your notes in Obsidian or Logseq.** Turn on **Meeting note export** to keep a Markdown note for every meeting in a folder you choose, such as an Obsidian vault or a Logseq graph, or use the open-source [LokalBot plugin for Obsidian](https://github.com/stevyhacker/obsidian-lokalbot) to search meetings, insert open action items into Daily Notes, and ask LokalBot locally inside Obsidian. Coming from Granola, Otter, Fireflies, Fathom, or Zoom? Try the zero-upload [Meeting Export to Obsidian converter](https://www.lokalbot.com/migrate) or import directly inside LokalBot. See [Can I take my notes elsewhere?](#faq) and [Meeting transcripts in Obsidian](https://www.lokalbot.com/meeting-transcripts-obsidian-markdown).

**Hand your work to coding agents.** Claude Code, Codex, and any MCP client can read what you allow; see [For developers & agents](#for-developers--agents).

<a id="on-your-phone"></a>

#### On your phone and tablet (iOS & Android)

You can [transcribe saved recordings on your device](Companion/README.md#transcribe-a-recording-without-a-computer) in more than 70 languages. Choose a language or let the app detect it. If speakers switch languages, turn on **Multiple languages** to keep the passages together in one searchable transcript. Once you download the required packs, this works offline without pairing.

> [!TIP]
> **LokalBot is on the [App Store](https://apps.apple.com/app/id6836773709) for iPhone & iPad and on [Google Play](https://play.google.com/store/apps/details?id=me.dotenv.lokalbot.companion) for Android.** Read and search your meetings, actions, and Day Digests offline, ask your computer questions, and record meetings from your phone or tablet. It syncs straight from your computer, end-to-end encrypted, with no LokalBot server in between.

The iPhone, iPad, and Android apps keep an end-to-end encrypted copy of the meetings, actions, Timeline, Day Digests, people, and projects you choose to share, so you can read and search them offline. Ask sends your question to your computer, which answers with its own AI settings; away from it, queue the question for later. Pair them with a QR code under **Settings → Phones & tablets** on a Mac, Windows, or Linux computer. They sync straight from your computer over your local network or Tailscale, with no LokalBot server in between. A paired phone or tablet can also record a meeting and send it the same way; your computer processes it, and the device then deletes its copy.

<div align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/ios-today-dark.png" /><img src="Assets/readme/ios-today-light.png" width="260" alt="LokalBot on iPhone showing Today: open action items with their meetings and yesterday's Day Digest, from the sample library" /></picture>&nbsp;&nbsp;&nbsp;&nbsp;<picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/android-today-dark.png" /><img src="Assets/readme/android-today-light.png" width="260" alt="LokalBot on Android showing Today: open action items with their meetings and yesterday's Day Digest, from the sample library" /></picture></div>

[Download on the App Store](https://apps.apple.com/app/id6836773709) (iOS and iPadOS 18 or later), [get it on Google Play](https://play.google.com/store/apps/details?id=me.dotenv.lokalbot.companion) (Android 10 or later), or install the Android APK from the [latest release](https://github.com/stevyhacker/lokalbot/releases/latest). Google Play and release APKs are signed with different keys, so pick one: switching later means uninstalling, which removes the phone's copy and its pairing. You can try the sample library before you pair.

<a id="windows-and-linux"></a>

#### Also on Windows and Linux (alpha)

A native Windows and Linux app, written in Rust, has the same pages and reads the same library, so a library moves between computers. Encrypted items, such as Ask history, Personal Context, screenshots, and remembered voices, open only on the computer that saved them. Meetings, transcription, Ask, search, day memory, screen context, dictation, autocomplete, selection actions, spoken summaries, Files, overnight review, Personal Context, calendar, Agent Mode, and the CLI and MCP server all work. It's an alpha: the Windows build isn't code-signed yet, some features depend on your Linux desktop (Wayland support is partial), and Gmail in meeting briefs hasn't been ported. See [what works where](LinuxWindows/README.md#what-works-where) and [screenshots](LinuxWindows/docs/screenshots).

<sub>The clips show the real Mac app on fictional data, with waits cut and some typing sped up. Search, Today, Timeline and People use a seeded library; the notes, Ask answers, dictation, autocomplete and Files results come from the on-device models. <a href="Video/lokalbot-landing-demos/README.md">How they were made</a>.</sub>

## How it compares

| Coming from… | What's different with LokalBot |
| --- | --- |
| [Granola](https://www.lokalbot.com/lokalbot-vs-granola) | The same bot-free capture, but transcription and summaries run on your computer by default. No account and no subscription. |
| [Apple Notes](https://www.lokalbot.com/lokalbot-vs-apple-notes) | Notes records your microphone, so with headphones on it misses the other side of a Zoom or Teams call. LokalBot records both sides and keeps every meeting searchable, with notes that cite the discussion. |
| [Otter](https://www.lokalbot.com/lokalbot-vs-otter) · [Fireflies](https://www.lokalbot.com/lokalbot-vs-fireflies) · [Fathom](https://www.lokalbot.com/lokalbot-vs-fathom) · [Read.ai](https://www.lokalbot.com/lokalbot-vs-read-ai) | Nothing joins your call, audio stays on your computer, and there are no minute or summary caps. |
| [Notion AI](https://www.lokalbot.com/lokalbot-vs-notion-ai) | Bot-free capture without upgrading every workspace seat to Business ($20/user/mo), with local models, Linux support, and plain Markdown export. |
| [Hyprnote (anarlog)](https://www.lokalbot.com/lokalbot-vs-hyprnote) | Local AI ships built in, with no separate model runner or API keys to set up. Dictation, a day timeline, and autocomplete come in the same app. |
| [Meetily](https://www.lokalbot.com/lokalbot-vs-meetily) | Both are open source and run locally. Speaker separation, meeting detection, and MCP access are free here rather than Pro features, and dictation, a day timeline, and autocomplete come in the same app. |
| [Screenpipe](https://www.lokalbot.com/lokalbot-vs-screenpipe) | Starts with app and window activity. Screen text and screenshots are opt-in and deleted after 14 days by default. GPLv3 rather than source-available. |
| [Rewind / Limitless](https://www.lokalbot.com/lokalbot-vs-rewind) | The Rewind / Limitless Mac app is discontinued after Meta's acquisition. LokalBot's timeline is open source and actively developed. |
| [MacWhisper](https://www.lokalbot.com/lokalbot-vs-macwhisper) · [Superwhisper](https://www.lokalbot.com/lokalbot-vs-superwhisper) | Dictation comes alongside meeting notes, recall, and autocomplete, for free. For transcribing files you already have, MacWhisper is the better tool. |
| [Wispr Flow](https://www.lokalbot.com/lokalbot-vs-wispr-flow) | Dictation and bot-free meeting notes run on your computer, with no account, word cap, or connection required. Wispr Flow transcribes both in its cloud. |

<sub>Competitor details were last verified on October 26, 2026 (and November 20, 2026 for Fathom, Notion AI, Read.ai, and Rewind / Limitless); each link has the full comparison and sources. Trademarks belong to their owners.</sub>

## Performance

Measured on Apple M4 Max Macs (48 GB of memory where the report records it), using the default models. Your speed and memory use depend on your computer, the models you choose, context length, and other workloads.

| Task | Measured |
| --- | --- |
| Notes and action items for a 26-minute meeting | 33.4 s with the model loaded, 59.8 s from a cold start |
| Notes and action items for a 91-minute meeting | about 72 s |
| Speaker separation | 500× real time |
| Semantic search | about 9 ms per query; the search model's server idles at about 0.5 GiB |
| Autocomplete | 56 ms median per keystroke (102 ms p95) |
| Screen text (Apple Vision) | about 120 ms per synthetic screenshot, 243 ms on average for real ones |

The default models take about 8.8 GB of disk on a Mac if you use every role, and about 4 GB on Windows and Linux. That's download size, not a RAM requirement. Check exact disk, resident RAM, and GPU VRAM fit for your machine in the [Local AI Hardware & RAM Calculator](https://www.lokalbot.com/hardware), or estimate annual cloud SaaS savings in the [SaaS AI Cost Calculator](https://www.lokalbot.com/calculator). The Lightweight preset swaps in smaller models, including LFM2.5 1.2B Instruct (0.73 GB) for autocomplete. Full interactive tables and reproducible JSON live on the [Local Desktop AI Leaderboard](https://www.lokalbot.com/benchmarks) ([JSON](https://www.lokalbot.com/benchmarks.json)), mirrored on the [Hugging Face Benchmark Space](https://huggingface.co/spaces/stevyhacker/lokalbot-benchmarks), with raw harnesses in the [benchmark reports](Benchmarks/README.md).

## Local AI, your choice

Start with the built-in models, then change them in **Settings > Models**. LokalBot supports its bundled llama.cpp runtime, Ollama, OpenAI-compatible servers, and Apple Intelligence on supported Macs running macOS 26 or later. Think can also run on your own ChatGPT plan (Sign in with ChatGPT), Claude plan (through your signed-in Claude Code), Antigravity plan (through your signed-in `agy` CLI), or Gemini plan (through your signed-in `gemini` CLI), without an API key, and Agent Mode can run on the ChatGPT plan. Remote servers and plans require approval before receiving context.

Different jobs use different models. Mac defaults ship our four open-weight Apache-2.0 fine-tunes (`stevyhacker/*-LokalBot-GGUF` on Hugging Face), about 8.8 GB of model files if you use every role (stock upstream checkpoints remain selectable in Settings). File sizes are disk usage, not a RAM requirement:

| Role | Default model | Format | Approx. model files |
| --- | --- | --- | ---: |
| Transcription | [Qwen3-ASR 1.7B (LokalBot v5)](https://huggingface.co/stevyhacker/Qwen3-ASR-1.7B-LokalBot-GGUF) | GGUF Q8_0 | 2.52 GB |
| Summaries and chat | [Qwen3.5 4B (LokalBot v4)](https://huggingface.co/stevyhacker/Qwen3.5-4B-LokalBot-GGUF) | `Q4_K_M` | 2.74 GB |
| Autocomplete | [Gemma 4 E2B (LokalBot v4)](https://huggingface.co/stevyhacker/Gemma-4-E2B-LokalBot-GGUF) | `i1-Q5_K_M` | 3.02 GB |
| Semantic search | EmbeddingGemma 2 | `Q8_0` | 0.31 GB |
| Speaker diarization | Nemotron 3 (preview) via FluidAudio | Core ML | ~0.20 GB |

The compact Mac transcription tier uses [Qwen3-ASR 0.6B (LokalBot v1)](https://huggingface.co/stevyhacker/Qwen3-ASR-0.6B-LokalBot-GGUF) (`1.02 GB` GGUF Q8_0, Apache-2.0). The table leaves out helper models, which download when a feature first needs them: with Qwen3-ASR, speaker separation adds a word-timing model of about 1 GB, and turning on Files adds a 555 MB image and audio projector.

Qwen3-ASR covers 52 languages and dialects. Transcription alternatives include Parakeet, Granite Speech, Whisper large-v3 turbo, SenseVoice for Chinese, Japanese, and Korean, and GigaAM for Russian; Pyannote Community-1 remains available for diarization. The Lightweight preset swaps in smaller models, including LFM2.5 1.2B Instruct (0.73 GB) for autocomplete. Model choices can vary by release; Settings shows the active selections and available presets. Speed and memory use depend on your computer, model, context length, and other workloads.

On Windows and Linux, transcription uses Qwen3-ASR 0.6B through sherpa-onnx (Parakeet v3 and v2, SenseVoice, GigaAM Russian, and Whisper turbo are optional), speakers are separated with pyannote segmentation and TitaNet, and autocomplete uses [Gemma 4 E2B (LokalBot v4)](https://huggingface.co/stevyhacker/Gemma-4-E2B-LokalBot-GGUF) by default, as on Mac. Summaries ([Qwen3.5 4B (LokalBot v4)](https://huggingface.co/stevyhacker/Qwen3.5-4B-LokalBot-GGUF)) and search (EmbeddingGemma 2) use the same models as on Mac. The default download is about 4 GB, and llama.cpp runs on a Vulkan GPU, experimental CUDA, or the CPU.

[Interactive leaderboard](https://www.lokalbot.com/benchmarks) · [Hardware & RAM calculator](https://www.lokalbot.com/hardware) · [SaaS cost calculator](https://www.lokalbot.com/calculator) · [Agent Wrapped](https://www.lokalbot.com/wrapped) · [Hugging Face benchmark Space](https://huggingface.co/spaces/stevyhacker/lokalbot-benchmarks) · [Hugging Face model Collection](https://huggingface.co/collections/stevyhacker/lokalbot-recommended-local-stack) · [Project benchmarks](Benchmarks/README.md) · [Model catalog](LokalBot/Engines/ModelCatalog.swift) · [Search implementation](LokalBot/Services/Search/EmbeddingIndex.swift) · [Model and runtime details](Docs/development/llm-runtime.md)

<a id="privacy--verify-it"></a>

## Privacy

**Your work is personal. Keeping it local should be the starting point.**

Recording and built-in AI processing happen on your computer. LokalBot has no account system, analytics service, or telemetry backend. Your library lives in local files and SQLite under your user account.

```mermaid
flowchart LR
  subgraph mac [Your computer]
    direction LR
    audio["Mic + meeting-app audio"] --> asr["On-device<br/>transcription"]
    asr --> llm["Local summaries<br/>built-in llama.cpp"]
    screen["Opt-in screen text"] --> db[("Local library<br/>full-text + vector search")]
    asr --> db
    llm --> db
    db --> use["Search · Ask · Today · Timeline"]
    db -.->|read-only, off by default| cli["lokalbot-cli · MCP"]
  end
```

- **You choose what to retain.** Activity-only tracking is the default. Visible screen text and encrypted screenshots are opt-in. Pause capture or exclude apps and domains at any time. Detection has limits; exclude anything you never want retained.
- **You control retention.** Captured screen text and screenshots expire after 14 days by default. Adjust the window or explicitly save a moment to keep it until you unsave or delete it.
- **Network access has boundaries.** Models, updates, and optional agent runtimes need downloads. Automatic update checks can be disabled. A remote model server receives context only after you approve its origin; optional Agent Mode and external CLI/MCP clients have separate permissions and data handling.
- **Your phone gets a copy only if you pair it.** Settings → Phones & tablets is off by default. When you turn it on, the Mac sends the phones and tablets you pair an end-to-end encrypted copy of the data you choose, over your local network or Tailscale, with no LokalBot server in between. Screenshots, screen text, attendee emails, and voice profiles are never shared. A paired phone can also record a meeting and send it the same way; your Mac processes it, and the phone then deletes its copy.

To check the local processing path, download the models, select the built-in backend, disable automatic update checks, and observe network traffic while recording, transcribing, and summarizing. Approved agent commands and external clients are separate paths.

[Read the full privacy policy](PRIVACY.md) · [Report a security issue privately](SECURITY.md)

<a id="download"></a>

## Get started

LokalBot runs on Apple Silicon Macs with macOS 15 or later. Windows and Linux are in alpha. You'll also need space for your selected models: **Settings → Models** shows download sizes and readiness, and storage and memory needs depend on the models you choose.

| | macOS | Windows (alpha) | Linux (alpha) |
| --- | --- | --- | --- |
| Runs on | Apple Silicon (M1 or later), macOS 15+ | Windows 10 or 11, x64 | x86_64 with glibc 2.39 or later (Ubuntu 24.04, Debian 13, Fedora 40 or newer), PulseAudio or PipeWire, and a Vulkan or OpenGL driver |
| Install | [`LokalBot-<version>-macos-arm64.dmg`](https://github.com/stevyhacker/lokalbot/releases/latest): drag LokalBot to Applications. Or `brew install --cask stevyhacker/tap/lokalbot`. | `winget install LokalBot`, or download [`LokalBot-<version>-windows-x86_64-setup.exe`](https://github.com/stevyhacker/lokalbot/releases/latest) to install LokalBot for your user, with a Start menu shortcut, `lokalbot-cli` on `PATH`, and no administrator rights (pass `/ALLUSERS /VERYSILENT` for IT machine-wide deployment). Also on [Scoop](https://github.com/stevyhacker/scoop-bucket): `scoop bucket add lokalbot https://github.com/stevyhacker/scoop-bucket && scoop install lokalbot/lokalbot`. It isn't code-signed yet, so SmartScreen asks first: **More info → Run anyway**. The same release has a portable zip. | [`LokalBot-<version>-linux-x86_64.tar.gz`](https://github.com/stevyhacker/lokalbot/releases/latest): extract it and run `./install.sh`, which adds LokalBot to your applications menu. Or install the `.deb` (Debian, Ubuntu), `.rpm` (Fedora, openSUSE) or Arch package from the same release. The `.deb`, and the `.rpm` on Fedora, add the LokalBot repository, so `sudo apt upgrade` or `sudo dnf upgrade` brings later versions; with the Arch package, LokalBot tells you about updates instead of installing them. |
| Your library | `~/Library/Application Support/me.dotenv.LokalBot` | `%LOCALAPPDATA%\LokalBot` | `~/.local/share/LokalBot` |

A library recorded on one platform opens on the others. Not every Mac feature is on Windows and Linux yet; see [what works where](LinuxWindows/README.md#what-works-where).

**On your phone or tablet:** download the companion app on the [App Store](https://apps.apple.com/app/id6836773709) (iOS and iPadOS 18 or later) or [Google Play](https://play.google.com/store/apps/details?id=me.dotenv.lokalbot.companion) (Android 10 or later) and pair it under **Settings → Phones & tablets**. See [On your phone and tablet](#on-your-phone).

1. **Install the app** for your platform and open it.
2. **Choose what to capture.** Review recording settings: automatic detection, ask-first, or manual recording. Day tracking starts with activity only; saving screen text or screenshots is a separate opt-in. Grant only the permissions for the features you enable.
3. **Let the models download.** Built-in transcription, search, summaries, and writing can then work offline. No model server to set up and no API key to bring.

**Try this first:** make a short test recording, let it transcribe, then search for a phrase you said and open the matching passage. Add screen memory or writing tools when you're ready.

Let meeting participants know before recording and get their consent.

[Release notes](https://github.com/stevyhacker/lokalbot/releases) · [Setup help](SUPPORT.md) · [Homebrew options](Distribution/homebrew/README.md) · [Windows and Linux guide](LinuxWindows/README.md)

## FAQ

<details>
<summary><strong>Does a bot join my meetings?</strong></summary>

No. LokalBot records your microphone and the meeting app's audio on your computer. On Windows and Linux it records the meeting app alone where it can, and otherwise everything the computer plays. Audio sources are separate from individual speaker identification. When system-audio capture is unavailable, the app warns that recording is microphone-only. Always record with participants' consent.

</details>

<details>
<summary><strong>Does it record everything on my screen?</strong></summary>

No. New installs use activity-only tracking, which you can turn off. Saving visible text or screenshots requires a separate choice and the relevant macOS permissions (on Linux, your desktop's accessibility and screenshot support). Excluded apps and domains and secure fields are skipped; private browser windows are captured unless you exclude the browser or site. Detected credentials are redacted and associated pixels are dropped, but detection is not perfect. See [PRIVACY.md](PRIVACY.md).

</details>

<details>
<summary><strong>Can I take my notes elsewhere?</strong></summary>

Yes. Turn on **Meeting note export** to keep a Markdown note for every meeting in a folder you choose, such as an Obsidian vault or a Logseq graph: the summary, action items, the people and projects involved, and the transcript. You can also export a single meeting, write a daily memory note, or let local routines save drafts. These are ordinary, unencrypted files; any service you sync them with has its own privacy settings. See [Meeting transcripts in Obsidian](https://www.lokalbot.com/meeting-transcripts-obsidian-markdown).

</details>

<details>
<summary><strong>Does it run on Windows or Linux?</strong></summary>

Yes, as an alpha. The Windows and Linux app is a native Rust app with the same pages, the same models for summaries and search, and the same library format, so a library moves between computers. Encrypted items, such as Ask history, Personal Context, screenshots, and remembered voices, open only on the computer that saved them. Gmail in meeting briefs is Mac only for now, and on Wayland some features depend on your desktop. See [what works where](LinuxWindows/README.md#what-works-where).

</details>

<details>
<summary><strong>Is there a phone app?</strong></summary>

Yes — for iPhone and iPad (iOS and iPadOS 18 or later) on the [App Store](https://apps.apple.com/app/id6836773709), and for Android (Android 10 or later) on [Google Play](https://play.google.com/store/apps/details?id=me.dotenv.lokalbot.companion). They're companions to LokalBot on your computer: they read the meetings, actions, and Day Digests your computer shares, search them offline, record meetings for your computer to transcribe, and send your questions to your computer. Sharing is off until you turn on **Settings → Phones & tablets**, and the copy travels end-to-end encrypted over your local network or Tailscale, never through a LokalBot server.

</details>

<a id="contributing--security"></a>

## Contributing

Bug reports, documentation improvements, and code contributions are welcome. [Report an issue](https://github.com/stevyhacker/lokalbot/issues/new/choose) with steps to reproduce, expected and actual behavior, the app version, your OS and its version (on Linux, also the distribution, desktop, and X11 or Wayland), your chip or CPU and GPU, RAM, and selected models. Keep private recordings and transcripts out of reports.

Questions, ideas, or a workflow worth sharing? Start a thread in [Discussions](https://github.com/stevyhacker/lokalbot/discussions).

For larger changes, [open an issue](https://github.com/stevyhacker/lokalbot/issues) to discuss the approach first. See [CONTRIBUTING.md](CONTRIBUTING.md), our [Code of Conduct](CODE_OF_CONDUCT.md), the [working agreements](AGENTS.md), and the [development guide](DEVELOPMENT.md). Keep pull requests focused, and record your checks in the [PR template](.github/PULL_REQUEST_TEMPLATE.md). For a change people can see, attach before and after recordings of the same steps on master and on your branch, using sample data rather than your own meetings or messages ([example](https://github.com/stevyhacker/lokalbot/pull/578#issuecomment-7078094930)). Run UI tests on hosted CI or a remote runner. Hardware benchmark submissions (M1, M2, M3, Windows, and Linux) are welcome too; see [Benchmarks/README.md](Benchmarks/README.md#contribute-hardware-benchmarks).

<a id="build-from-source"></a>

**Build from source:** see [Build from source](DEVELOPMENT.md#build-from-source) and [Find your way around the code](DEVELOPMENT.md#find-your-way-around-the-code) in the development guide.

## License & acknowledgements

LokalBot is free software under [GPLv3](LICENSE). Code in the Autocomplete engine that was ported from [Cotabby](https://github.com/FuJacob/cotabby) stays under [AGPLv3](LICENSES/AGPL-3.0.txt). Other third-party components and models retain their own licenses; see [third-party notices](THIRD_PARTY_NOTICES.md).

### Code signing policy

Free code signing provided by [SignPath.io](https://signpath.io), certificate by [SignPath Foundation](https://signpath.org).

- **Scope:** Windows release executables (`lokalbot.exe`, `lokalbot-cli.exe`, `lokalbot-inferd.exe`) and the Inno Setup installer (`LokalBot-<version>-windows-x86_64-setup.exe`) built from this repository in GitHub Actions. Upstream third-party runtime DLLs are not re-signed.
- **Committers and reviewers:** repository maintainers of `stevyhacker/LokalBot`.
- **Approvers:** repository owner (`@stevyhacker`), who manually reviews and approves production signing requests in SignPath.
- **Privacy policy:** This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it. See [PRIVACY.md](PRIVACY.md) and [lokalbot.com/privacy](https://www.lokalbot.com/privacy).

Built with [llama.cpp](https://github.com/ggml-org/llama.cpp), [speech-swift](https://github.com/soniqo/speech-swift), [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx), [WhisperKit](https://github.com/argmaxinc/WhisperKit), [FluidAudio](https://github.com/FluidInference/FluidAudio), [Sparkle](https://github.com/sparkle-project/Sparkle), [XcodeGen](https://github.com/yonaskolb/XcodeGen), [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui), [GPUI Kit](https://github.com/longbridge/gpui-kit), and [ONNX Runtime](https://github.com/microsoft/onnxruntime), with models including [Qwen3-ASR](https://huggingface.co/Qwen), [IBM Granite Speech](https://huggingface.co/ibm-granite), [Parakeet](https://huggingface.co/nvidia), and [LFM2.5](https://huggingface.co/LiquidAI). The Autocomplete engine started from [Cotabby](https://cotabby.app)'s open-source code.
