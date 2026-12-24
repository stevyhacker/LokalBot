---
description: Install and set up LokalBot on this computer, with your approval in the app
argument-hint: "[anything you already know you want, such as automatic recording]"
disable-model-invocation: true
---

# Set up LokalBot

The user's request: $ARGUMENTS

Install LokalBot and set it up for the user with the steps below; `lokalbot-cli <command> --help` describes each command. The user approves access and changes to what LokalBot captures, reads, or sends, in LokalBot; you do the rest from the terminal.

## On a Mac

1. If `/Applications/LokalBot.app` is missing, run `brew install --cask stevyhacker/tap/lokalbot`. If macOS asks the user to confirm opening it the first time, they confirm it. Never remove the quarantine attribute.
2. Use `CLI=/Applications/LokalBot.app/Contents/Helpers/lokalbot-cli`. Run `$CLI setup start --wait 300` and tell the user to click Allow in LokalBot. Add `--meeting-library`, `--screen-memory`, or `--files` only if they want you to read their meetings or screen memory, or search the folders they chose under Files.
3. Run `$CLI setup plan` and talk it through with the user: automatic recording, calendar, notes language, Screen & activity detail, dictation, autocomplete, and launch at login. Explain each setting listed in `notes.needsApproval` before asking for it. Use `$CLI config describe <key>` for the choices.
4. Save the agreed plan and run `$CLI setup apply plan.json --wait 300`. Tell the user one approval card is waiting for them in LokalBot.
5. Poll `$CLI models status` until `meetingReady` is true.
6. Run `$CLI permissions`. For each permission an enabled feature needs, run `$CLI permissions request <name>`, tell the user exactly what to click, and poll until it shows as granted. Run `$CLI restart` if macOS asks for one.
7. Run `$CLI setup finish`, then `$CLI doctor`, and report what is ready and anything left.
8. This plugin's commands run `lokalbot-cli` by name. If `command -v lokalbot-cli` finds nothing, ask the user before running `$CLI install-skill`, which links the CLI into `~/.local/bin` (and the skill into `~/.agents/skills` and `~/.claude/skills`).

## On Windows or Linux (alpha)

Installing differs, and the same commands work once the app is running. Work through it with the user:

1. They install LokalBot: on Windows, run `winget install LokalBot` (or download and run `LokalBot-<version>-windows-x86_64-setup.exe` from the [latest release](https://github.com/stevyhacker/lokalbot/releases/latest), which installs for their user without administrator rights); on Linux, download from the [latest release](https://github.com/stevyhacker/lokalbot/releases/latest), extract `LokalBot-<version>-linux-x86_64.tar.gz`, and run `./install.sh` (the `.deb`, `.rpm`, and Arch packages need their `sudo`). The Windows build isn't code-signed yet, so SmartScreen may ask first. Never unblock the file or turn SmartScreen off for them.
2. They choose what LokalBot remembers and which models to download, in the app's onboarding.
3. If they want you to read their library, they turn on the matching switches: meeting library, screen memory, files, and agent notes in Settings → AI agents, and what they shared about themselves in Settings → About you.
4. Run `lokalbot-cli install-skill`, or have them click **Install for your coding agent…** in Settings → AI agents → Agent CLI. On Windows, the CLI goes to `%LOCALAPPDATA%\Programs\LokalBot\bin`, whose folder they add to PATH.
5. Run `lokalbot-cli brief` to show which sources are on, and `lokalbot-cli doctor` for anything left.

## Guardrails

- Exit code 3 means the user hasn't answered yet, 4 that they declined (don't ask again unless they say so), and 5 that the request expired (ask before trying again). Other errors exit 1 with a `[code]` message; `[settings_access_disabled]` means the user hasn't allowed access yet, so run `setup start`.
- Never use `defaults write`, and never create or edit files in LokalBot's `control/` folder.
- Pass an API key only on standard input to `$CLI secret set <name>`, and only when the user gives you one for that purpose. Never put it on the command line or echo it back.
- Change only what the user agreed to.
