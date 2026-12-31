# LokalBot companion apps

iPhone, iPad, and Android apps that record meetings offline right after install
and sync with what LokalBot on your Mac, Windows, or Linux computer remembers:
meetings, action items, the Timeline and Day Digests (including earlier days),
People, and Projects. They also send questions for your computer to answer, and
transfer recordings made on your phone or tablet for it to transcribe and
summarize.

Your computer stays the source of truth. A phone or tablet holds an end-to-end
encrypted, allowlisted copy that it gets straight from your computer over your
local network or your Tailscale network. There is no LokalBot server and no
cloud in between. Before you pair, you can still record meetings directly onto
your device. Recordings stay in private storage until you pair. Downloading
an optional speech model contacts Hugging Face. The plan and its decisions are in
[Docs/plans/companion-apps-plan-2026-10-30.md](../Docs/plans/companion-apps-plan-2026-10-30.md).

[Local Shadow](../Docs/decisions/0025-shadow-mode.md#local-shadow) runs on the computer. Pairing an iPhone, iPad or Android device does not grant desktop control. Hands-free sessions stay on the active desktop. The companion protocol carries no Shadow audio, window frames, transcripts, commands, targets, previews or approvals. A paired device cannot start listening or confirm an insertion. Existing meeting sharing remains independent.

## Layout

| Path | Role |
| --- | --- |
| [protocol/](protocol/) | Wire contract, record schema, FFI API, sample fixture |
| [design/](design/) | Shared design tokens and Swift/Kotlin generator |
| [localization/](localization/) | Shared translations and the generator for both apps |
| `../LinuxWindows/crates/lokalbot-sync/` | Shared Rust core (Noise sessions, pairing, local store, UniFFI) |
| [ios/](ios/) | iPhone and iPad app (SwiftUI) and `LokalBotCompanionKit` |
| [android/](android/) | Android app (Jetpack Compose, Material 3 Adaptive) |
| [store-metadata/](store-metadata/) | App Store and Google Play ASO copy, review notes, screenshot lists |
| `../LokalBot/Services/Companion/` | macOS host, record builders, publisher, settings UI |
| `../LinuxWindows/crates/lokalbot-app/` | Windows and Linux host integration |

Protocol references live in [protocol.md](protocol/protocol.md),
[records.md](protocol/records.md), [ffi.md](protocol/ffi.md), and
[sample-library.json](protocol/fixtures/sample-library.json).

## How it works

1. **Record right away, even before pairing.** Open the app on a cold install
   and tap **Record a meeting** (or record while exploring the sample library).
   Audio streams directly to a crash-safe ADTS AAC file in private on-device
   storage excluded from device backups, continuing with the screen locked.
   Recording works without an internet connection. Held recordings show
   their title, timestamp, and duration, and can be renamed or deleted on the
   device at any time.
2. **Pair with Mac, Windows, or Linux.** On your computer, open LokalBot
   **Settings > Phones & tablets**, turn sharing on, and choose what to share.
   Nothing listens until you do. Choose **Add a device** and scan the QR code
   with the phone (or paste the link). The code holds a one-time secret that
   expires after 5 minutes. Approve the device on your computer.
3. **Sync over Wi-Fi or Tailscale.** The phone syncs whenever it can reach your
   computer on the same Wi-Fi (discovered via Bonjour/mDNS) or from anywhere
   with Tailscale on both devices. It keeps a full local copy, so synced
   meetings, actions, Timeline, and digests stay readable offline.
   To rename a meeting, open it and tap the pencil. The title changes
   immediately and syncs when the computer is reachable again. On a computer,
   right-click the meeting or open its **More** menu and choose **Rename**.
4. **Ask with citations.** Questions asked on the phone are answered by your
   computer's Ask engine using your model and approvals. When your computer is
   unreachable, the phone searches its local copy or queues the question.
   Sharing an answer includes its cited meeting titles.
5. **Automatic encrypted transfer of recordings.** Once paired, any recordings
   saved before pairing (and any new ones you make) upload directly to your
   computer over the end-to-end encrypted Noise link, resuming if the
   connection drops. Your phone deletes its audio file once the computer
   confirms receipt. Your computer turns the audio into a meeting, transcribes
   and summarizes it, and syncs the finished notes back to your phone. A crash
   or dead battery loses only the last moments; a cut-short recording is
   recovered automatically at the next launch.

## Dictate without saving a recording

Open **Dictate** on the welcome screen, in Settings or from the waveform
button in Today. No pairing is needed. Pick one spoken language. If you
already downloaded its TinyASR pack for recordings, you can use it offline.
Otherwise tap **Download TinyASR**. You can enter names or technical terms
separated by commas to help the recognizer.

Tap **Start dictation**, speak and tap **Stop**. The last few words may
change as you speak. Edit the result, dictate more, copy it or share it.
Closing the sheet discards the draft and vocabulary hints. No audio file
or meeting is created. Switching apps interrupts the current take.

The waveform in **Ask** or **Meetings** starts with a copy of your question
or search. Tap **Use text** to put the edited draft back. Search updates
immediately. Ask waits for you to send it. Dismiss the sheet to leave the
original field unchanged.

Dictation is available inside the app. Automatic detection and language
changes are available for saved recordings.

[Dictation checks and Android screenshots](../Docs/reports/validation/companion-dictation/README.md)
include a repeatable test for both microphone formats.

## Transcribe a recording without a computer

You can transcribe saved recordings in more than 70 languages. This also
works before you pair the app with a computer.

1. Tap **On-device transcription** under a saved recording. To download a
   pack before you record, start on the welcome screen or in Settings.
2. Choose **Spoken language** or turn on **Detect language automatically**.
   For automatic detection, tap **Download detector** once. It takes 6 MiB
   on a fresh install or 4 MiB with a language pack already installed.
3. If the speakers switch languages, turn on **Multiple languages** after
   installing the detector. This scans the whole recording and lists the
   languages it recognizes.
4. Tap **Download TinyASR** for each missing pack. The first pack takes
   31–40 MiB including the shared voice detector. If you already have
   the voice detector, the app skips that part of the download. Allow
   about 100 MiB free to install each pack.
5. Tap **Transcribe** and keep the sheet open until the text appears. You can
   search and select the transcript offline. Closing the sheet cancels the job.

With automatic detection on, opening a recording's transcription screen
checks up to 15 seconds of speech on your device. The app suggests one
language for the whole recording. It asks you to choose if there is too
little speech or the result is uncertain or unsupported. No pack downloads
until you tap the button.

**Multiple languages** applies to the current recording while the sheet is
open. If you start in English, switch to Spanish and return to English,
you get one searchable transcript with those passages in order. The app
keeps the original languages. Pauses help it spot a switch. It can miss
short phrases, especially when someone changes language mid-sentence.
Turn this option off to go back to the quick check.

Tap the suggested language to correct it. Search by native or English name.
Choosing a language on a recording switches back to manual mode and saves
your choice. You can turn detection back on at any time. To delete the
detector, open **On-device transcription** in Settings or on the welcome
screen and tap **Remove language detector**. Your packs and text stay put.

Some packs cover several languages. For example, downloading Spanish also
makes English, Italian and Portuguese available offline. Installed choices
appear first. You can keep several packs and switch between them. **Remove
language pack** shows which languages share that pack before you confirm.
Removing a pack keeps your recordings and text.

The [catalog](../LinuxWindows/crates/lokalbot-sync/src/phone_asr/catalog.rs)
includes Serbian in Latin and Cyrillic, both Mandarin scripts, Cantonese and
regional Arabic. Montenegrin uses the Bosnian decoder. The language picker
includes script and dialect variants, so the number of choices is higher
than the number of languages.

Transcripts stay on this device until you delete the recording or the paired
computer confirms receipt of its audio. Transfer still starts automatically
when available. The computer generates its own meeting and summary.

## Clean up dictation and summarize a recording

After dictating, tap **Clean up on device**. For a recording with a local
transcript, tap **Summarize on device**. Both use the same optional
[1.29 GB model](summary/README.md). Download it once, then tap
**Generate draft**. Both features work offline without pairing.

Check **View source passage** before accepting an edit with **Use edit**.
Cleanup keeps the original language. Summaries are in English, with separate
drafts for longer recordings. Closing the screen discards the drafts.
**Remove model** frees the space and keeps your recordings and transcripts.

## Share a meeting or Day Digest

Open a meeting and tap **Share**. The preview starts with the recap. Choose
action items, summary, notes, or transcript to share just that part. Only
content already on the device is available. You can copy text or use the
system share sheet. Android offers long text as a file. Its temporary
attachments and pending saves expire after 15 minutes. If a picker stays
open longer, start the export again.

Choose **Markdown** or **HTML** to save or send a document. Your notes and
the transcript start off. Select either to include it and review the result
before exporting. The optional LokalBot credit is off by default. On desktop
use **Share → Review…** for these options or use the direct copy commands.

In **Today** or **Timeline**, tap **Share** next to a Day Digest to review,
copy, save, or send its synced Markdown. The file is named for the day shown,
including when Today displays an earlier digest.

## Building

Everything needs Rust (`rustup`; the toolchain is pinned in
`LinuxWindows/rust-toolchain.toml`).

```sh
# Shared Rust core: tests
cd LinuxWindows && cargo test --locked -p lokalbot-sync --features phone-asr --lib

# Swift package for the Mac app and the iOS app (writes Vendor/lokalbot-sync/)
Scripts/build/build-sync-xcframework.sh
Companion/summary/build.sh iphoneos iphonesimulator

# Android native libraries and Kotlin bindings (needs the Android NDK)
Scripts/build/build-sync-android.sh

# Design tokens after editing tokens.json
node Companion/design/generate.mjs

# Translations after editing localization/*.json or Android's English strings.xml
python3 Companion/localization/generate.py
```

The iOS and Android READMEs in their folders cover building and installing
each app. The iPhone and iPad app is on the [App Store](https://apps.apple.com/app/id6836773709)
(iOS and iPadOS 18 or later). The Android app is on [Google Play](https://play.google.com/store/apps/details?id=me.dotenv.lokalbot.companion), and each
LokalBot release also attaches the signed APK, under a different key from Play's
([Android releases](../Docs/releasing/android.md)).

## Languages

Both apps follow the phone's language, in the [languages of the desktop
app](../Docs/development/configuration.md#interface-languages) except Egyptian
Arabic. To use another one, choose it for LokalBot in the system settings (iOS, or
Android 13 and later). What you recorded, the sample library, exported documents
and errors from the shared sync core stay in the language they were written in.

English lives in the code: Swift literals on iOS and
`android/app/src/main/res/values/strings.xml` on Android. Translations live in
[localization/](localization/), one file per language, keyed by the English text.
Counted texts hold one form for each plural category of the language. `en.json`
holds only the entries whose English differs from the key.

After adding or changing a text:

1. Add it to every `localization/<code>.json` with `%@` for text and `%lld` for
   numbers, numbered (`%1$@`) when there are several.
2. Run `python3 Companion/localization/generate.py`. Never edit the generated
   `values-*/strings.xml`, `locales_config.xml` or `.xcstrings` files.

CI runs it with `--check`. The iOS job also compares the catalog with the texts
Swift extracted. To do that locally, build with `SWIFT_EMIT_LOC_STRINGS=YES` and
pass the derived data folder as `--swift`.

## Trying it without a desktop app

`lokalbot-sync` has a development host that serves the sample library, so a
phone can pair and sync before a desktop app is involved:

```sh
cd LinuxWindows
cargo run -p lokalbot-sync --example companion_host -- --name "Dev Computer"
```

It prints the pairing link and a QR code, asks `y`/`n` when a device pairs
(`--auto-approve` skips that), applies action changes, answers questions
with a canned reply, and keeps the recordings devices send in its `uploads/`
folder. Type `pair` for a new code, `devices`, `remove <id>`,
`publish`, or `quit`. `--port`, `--dir`, and `--loopback` are optional. Both
apps also have **Record a meeting** on the welcome screen (for immediate
offline recording) and **Try it without a computer**, which loads the same
sample library on the device.

## Repeat the long speech check

[View the iPhone and Android validation screenshots](../Docs/reports/validation/companion-tinyasr/README.md).

The optional test uses public Google FLEURS Serbian audio
(`sr_rs/10293592125004386044.wav`). In a scratch folder, encode that clip as
`sample.aac` with `ffmpeg -i 10293592125004386044.wav -ac 1 -ar 48000 -c:a aac -b:a 64k -f adts sample.aac`.
Place the original compressed `bg-sr-hr-bs-sl-mk.tzf.gz` and `silero_vad.onnx.gz`
from the [pinned revision](https://huggingface.co/TelegramMessenger/TinyASR/tree/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models)
beside it. The test checks the pack and repeats the clip 16 times. It runs offline.

```sh
cd LinuxWindows
LOKALBOT_PHONE_ASR_FIXTURES=/path/to/scratch cargo test --locked -p lokalbot-sync --features phone-asr --lib serbian_aac_repeats -- --ignored
```

To check automatic detection, add `tinylid.bin.gz` from the same revision.
These tests check every detector label, silence, Serbian after a quiet
start, script preference and removing the models without losing text.

```sh
cd LinuxWindows
LOKALBOT_PHONE_ASR_FIXTURES=/path/to/scratch cargo test --release --locked -p lokalbot-sync --features phone-asr --lib -- --ignored detector_label detects_serbian_after_silence
```

To check language changes, also add `en-es-it-pt.tzf.gz` and two synthetic
clips in the same mono 48 kHz ADTS format as `sample.aac`. Use a voice
for each language. The test joins five passages with pauses, checks that
English and Spanish share one pack and looks for a keyword in each passage.

- For `en.aac`, record “The next meeting is on Friday morning. Please bring a notebook and a pencil so we can write down the questions.”
- For `es.aac`, record “La próxima reunión será el viernes por la mañana. Por favor, trae un cuaderno y un lápiz para escribir las preguntas.”

```sh
cd LinuxWindows
LOKALBOT_PHONE_ASR_FIXTURES=/path/to/scratch cargo test --release --locked -p lokalbot-sync --features phone-asr --lib language_changes_use_shared -- --ignored
```

To verify all 37 packs, put the compressed `.tzf.gz` files and
`silero_vad.onnx.gz` from that revision in the scratch folder. The test
installs each pack through the mobile API, checks the decoder codes against
the actual weights and removes the packs. It uses a second temporary
directory for expanded files. Allow 3 GiB for the downloads and test.

```sh
cd LinuxWindows
LOKALBOT_PHONE_ASR_FIXTURES=/path/to/scratch cargo test --release --locked -p lokalbot-sync --features phone-asr --lib all_downloads_verify -- --ignored
```

## End-to-end tests

`Companion/e2e/` runs each app against that development host, and CI runs each
one when that app or the sync core changes. No desktop app or real phone is
involved.

- **Android** (`android_trip.py`) installs the shrunk release build on an emulator,
  opens the QR scanner, pairs, syncs, opens every screen, asks a question and
  records, including a recording cut off by a force-stop and one made while the
  host is away. Before that it cancels a pairing on the phone and then allows it
  on a host that asks first, and checks the pairing is kept and synced. It pairs
  through the link, so no QR code gets decoded. The
  emulator's microphone is silent, so it proves the recorder, its service and the
  upload, not how speech sounds.
- **iOS** (`ios_trip.py`) runs a Debug build in the Simulator: it pairs, syncs,
  changes an action item and sends a fixture queued with `-demoQueueRecording`,
  including one queued while the host is away. It never starts the recorder,
  because the Simulator's microphone is the Mac's.

The top of each script has the command to run it. On a machine other people use
at the same time, wrap the Android test in `own_emulator.py`, which boots an
emulator and adb server nobody else's adb can see. When the Android test fails in
CI, the job's reports hold a screenshot, the UI tree, logcat, the host's log and
the R8 mapping that decodes a stack trace. iOS keeps a screenshot, the app's log
and the host's log.

Check these on a real phone before a store release, because the tests can't: real
speech, recording with the screen locked, a phone call interrupting a recording,
and a phone recording transcribed on each desktop app.
