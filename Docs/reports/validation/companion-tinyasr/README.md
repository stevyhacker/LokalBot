# On-device transcription in Companion

## Language selection and offline use

30 December 2026. I searched for Spanish in both apps, selected Español and
downloaded the 33 MiB pack. English, Italian and Portuguese became available
without another request. I downloaded French and German together, then removed
that pack. Each device kept the first pack and the shared voice detector.
Both apps remembered Español and showed the saved text after an app upgrade.

| Device | Installed languages | Spanish transcript |
| --- | --- | --- |
| iPhone 17 simulator, iOS 27.2 | ![iPhone language selection](iOS-languages.png) | ![iPhone Spanish transcript](iOS-spanish.png) |
| Android 16 emulator, x86_64 | ![Android language selection](Android-languages.png) | ![Android Spanish transcript](Android-spanish.png) |

Both apps transcribed the same 48 kHz mono ADTS AAC sample of synthesized
Spanish speech. Android was in airplane mode with Wi-Fi and mobile data off.
The iPhone simulator had network access. Neither app was paired.

On Linux, the shared mobile code verified the 37 compressed language packs
and Silero VAD against the pinned digests, checked every expanded file and
started a decoder for every advertised code. Each decoder received a second
of silence. This tests compatibility.

I also passed speech through ten settings in that code. I used synthesized
English, Spanish, French, German, Japanese, Mandarin and Arabic and the public
Serbian sample below. Both Mandarin scripts and both Serbian scripts produced
text in the requested script. The transcripts contained some word errors.
These short samples do not establish accuracy across languages or speakers.

## Initial recording flow

In the first build, the same saved recording is open on the welcome screen at
`d4de9bd1a` and with on-device transcription enabled. Both apps kept the
recording across an upgrade. The new control sits under the recording.
The last column shows the result after a model download and a tap on Transcribe.

| Device | Before | After | Transcript |
| --- | --- | --- | --- |
| iPhone 17 simulator, iOS 27.2 | ![Saved recording on iPhone](iOS-before.png) | ![iPhone transcription action](iOS-after.png) | ![Searchable text on iPhone](iOS-result.png) |
| Android 16 emulator, x86_64 | ![Saved recording on Android](Android-before.png) | ![Android transcription action](Android-after.png) | ![Searchable text in airplane mode](Android-result.png) |

### Serbian checks

- Both apps downloaded the pack, produced the same Serbian sentence, found
  `kamping` and returned no matches for an absent word. The Android emulator
  had airplane mode on, with Wi-Fi and cellular data off during transcription.
  The iOS simulator had network access.
- Reopening the recording worked after removing the pack. Deleting the
  recording removed the audio and local transcript from private storage.
- The shared Rust upload test checked the received audio byte for byte and
  verified that the preview stayed out of the metadata and was removed on
  receipt. The device runs used unpaired recordings.
- The [long regression test](../../../../Companion/README.md#repeat-the-long-speech-check)
  found all 16 repetitions of the final phrase with greedy decoding.

The fixture came from [Google FLEURS](https://huggingface.co/datasets/google/fleurs/tree/70bb2e84b976b7e960aa89f1c648e09c59f894dd/data/sr_rs),
Serbian test clip `10293592125004386044.wav`, under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).
The test used the clip encoded as 48 kHz mono ADTS AAC in the app's saved
recordings folder. It did not use a microphone. This checks the recording format
and workflow on simulated devices. It does not measure physical phone speed or
accuracy across the supported languages.
