# On-device transcription in Companion

30 December 2026. The same saved recording is open on the welcome screen at
`d4de9bd1a` and with on-device transcription enabled. Both apps kept the
recording across an upgrade. The new control sits under the recording.
The last column shows the result after a model download and a tap on Transcribe.

| Device | Before | After | Transcript |
| --- | --- | --- | --- |
| iPhone 17 simulator, iOS 27.2 | ![Saved recording on iPhone](iOS-before.png) | ![iPhone transcription action](iOS-after.png) | ![Searchable text on iPhone](iOS-result.png) |
| Android 16 emulator, x86_64 | ![Saved recording on Android](Android-before.png) | ![Android transcription action](Android-after.png) | ![Searchable text in airplane mode](Android-result.png) |

## Checks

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
