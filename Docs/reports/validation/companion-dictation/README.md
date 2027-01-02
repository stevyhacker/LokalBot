# Companion dictation checks

## Android emulator

On 31 December 2026 I opened Dictate on the welcome screen of a temporary
Android 16 emulator. I installed the pinned English pack in app storage,
allowed microphone access and stopped dictation. The emulator returned
silence. The app showed “No speech detected.” Only the two pack files
remained under the recordings directory.

I then opened Dictate from Ask in the sample library. I typed “um please send
the report to Maria on Friday at 3 pm” and ran the optional Qwen cleanup in
a debug build. It produced “Please send the report to Maria on Friday at
3 pm.” After **Use edit** I could still change it. **Use text** put it
in the composer without sending it. I repeated the insertion in Meetings
with “Maya”. Switching apps during capture stopped the microphone and kept
the previous query.

| Listening before pairing | Ask editor after accepting the local edit |
| --- | --- |
| <img src="android-listening.png" width="275" alt="Stop button and active microphone in the Dictate dialog"> | <img src="android-edited.png" width="275" alt="Editable synthetic message with Copy, Share and Use text"> |

## Shared decoder

I ran the streaming test on Linux with the English pack, once at the original
tempo and once at 1.45×. Both the 16 kHz PCM16 and 48 kHz Float32 paths
returned a partial result. The final text contained “Friday” once and
“notebook”. The test also checks cancellation, silence, restarting and the
absence of saved audio and transcript files.

To repeat it, use a short mono ADTS file named `en.aac` in a scratch
directory. The sample said “The next meeting is on Friday morning, please
bring a notebook and a pencil so we can write down the questions.” Put
`en-ru-uk.tzf.gz` and `silero_vad.onnx.gz` from the [pinned model
revision](https://huggingface.co/TelegramMessenger/TinyASR/tree/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models)
in the same directory. Run from the repository root.

```sh
cd LinuxWindows
LOKALBOT_PHONE_ASR_FIXTURES=/path/to/scratch cargo test --locked -p lokalbot-sync --features phone-asr --lib live_dictation -- --include-ignored
```

## Remaining checks

I built the iOS simulator and unsigned device targets and ran the companion
kit tests. I did not run the iOS UI. Before a store release, check real
speech on iPhone, iPad and Android, including Bluetooth input, incoming
calls and words spoken just before Stop.
