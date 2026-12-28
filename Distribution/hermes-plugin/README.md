# LokalBot for Hermes Agent

**Did we agree to replace ETA?** Run `/lokalbot demo` in Hermes. You can try this synthetic example before installing the desktop app.

> **Orders API delivery window**
> 00:56 — Maya proposes replacing ETA in v3.
> 01:59 — Maya changes the decision. “ETA stays exactly as it is”
> 02:15 — Daniel confirms that the new delivery window is optional in v2. Omit it when unknown.

The demo displays a fixed example. It needs no model, permissions, or library. [Download LokalBot and try a live search](https://www.lokalbot.com/hermes?utm_source=hermes&utm_medium=plugin&utm_campaign=meeting_recall&utm_content=readme).

## Install from source

Use Hermes Agent 1.1.0 or later on the computer with your library. This is a direct Git installation. Review the plugin source at the commit you select. From a checkout containing this plugin, use the following in a POSIX shell for a commit already pushed to GitHub.

```sh
hermes plugins install stevyhacker/LokalBot/Distribution/hermes-plugin --ref "$(git rev-parse HEAD)"
hermes plugins enable lokalbot
```

Skip the second command if you enabled it during installation. For local development, copy this folder as `plugins/lokalbot` into a fresh disposable Hermes profile, enable it within that profile and open a new chat. There is no separate SDK package to install.

## Connect on this computer

1. Run `/lokalbot setup`. If needed, install the desktop app and use **Settings → AI agents → Agent CLI**. The Mac app includes its helper. Linux and Windows are in alpha.
2. Review what you are sharing. On Mac, in **Settings → AI agents**, turn on **Allow external agents to read your LokalBot data** and select **Meetings**. On Windows or Linux use **Allow external agents to read your meeting library**.
3. If your library is empty, choose **Try a sample meeting** in Meetings. Allow the model downloads and wait for transcription and notes. Ask in the sample's language.
4. Ask “Use LokalBot to check the Orders API meeting. Did we agree to replace ETA? Cite where the decision changed.” Look for a tool call and the returned timestamps. **Remove sample** deletes the synthetic call.
5. With your own meetings, try “What did I agree to do in the last seven days? Cite the meetings.” LokalBot excludes the sample from personal actions.

## What you share

The meeting grant covers the library and other external agents can use it too. Results may include other meetings. Hermes can retain results and send them to your selected model provider. Queries passed to the CLI can also be visible to local process inspection. Enable only if you trust this setup.

The plugin checks the local executable and starts the installed native `lokalbot-cli` directly for each read. It runs `search` for snippets, `get` for one summary or `actions` for your active commitments. It never requests whole transcripts, screen memory, other files or settings. It has no shell, credentials, network calls, telemetry, background jobs, or private result cache. It does not change your memory provider. Its optional skill is `lokalbot:recall`.

## Troubleshooting and removal

- **No CLI** — Use the standard application location on Mac, `~/.local/bin/lokalbot-cli` on Linux or `%LOCALAPPDATA%\Programs\LokalBot\bin\lokalbot-cli.exe` on Windows. Use a native executable. Restart Hermes if its environment changed.
- **Session refused** — Use one private interactive CLI, TUI or Desktop chat. The plugin requires local session metadata and rejects messaging, automation, shared and unknown contexts. A remote Hermes host cannot reach the library on your laptop.
- **Missing evidence** — Check access, try narrower terms or wait for transcription. An empty result does not establish what happened. A ten-second timeout or oversized response discards the read.
- **Disconnect** — Run `hermes plugins disable lokalbot`, then `hermes plugins remove lokalbot`. Separately revoke meeting access in LokalBot if other agents no longer need it. Revocation blocks subsequent reads. A read already authorized can finish, and earlier results may remain in Hermes.
