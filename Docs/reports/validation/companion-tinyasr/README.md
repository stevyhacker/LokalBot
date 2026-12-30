# On-device transcription in Companion

## Automatic language detection

30 December 2026. I turned on **Detect language automatically** and tapped
**Download detector** on both devices. The 6 MiB download included Silero.
The apps identified Spanish and offered a separate 31 MiB pack. I installed
it and turned off Wi-Fi and mobile data on Android. Both devices transcribed
the Spanish and English samples with that pack. The iPhone simulator had
network access throughout.

With only that pack installed, both apps identified French and offered the
French and German pack. Five seconds of silence brought up **Choose language**
without a pack suggestion. Choosing a language manually switched off detection.
I removed TinyLID from the welcome screen and checked that both transcripts,
the installed pack and Silero remained. Both apps offered a 4 MiB detector
download. I also tried the download offline on Android and could retry it.

### Two-second clips

The first 1.5 seconds of speech from the Serbian sample favored Croatian
with a score of 0.71. The full clip favored Serbian at 0.88. I raised the
minimum score to 0.80 for less than four seconds of speech, rebuilt both
apps and tried two short clips. I copied just TinyLID and Silero into each
test installation. Android was in airplane mode. Both devices suggested
Spanish for the synthetic Spanish clip and asked me to choose a language
for the start of the public Serbian clip.

| Device | Spanish | Uncertain Serbian |
| --- | --- | --- |
| iPhone 17 simulator, iOS 27.2 | ![iPhone suggests Spanish](iOS-short-es.png) | ![iPhone offers manual selection](iOS-brief.png) |
| Android 16 emulator, x86_64 | ![Android suggests Spanish offline](Android-short-es.png) | ![Android offers manual selection offline](Android-brief.png) |

### Shared code

The Linux tests read the pinned model's 79 labels. Of those, 74 mapped to
a transcription pack. Catalan, Nepali, Swahili, Tagalog and `other` fell back
to manual selection. Another test put over 12 seconds of silence before
the Serbian sample and checked the Latin and Cyrillic choices. It also
checked that corrupting TinyLID prompted only a 4 MiB detector download.

The eight full speech samples described below all selected the expected
language, including when its pack was missing. In a separate check with
two-second cuts, Spanish and French produced suggestions. English and
Serbian required a manual choice. A few short clips cannot establish accuracy across speakers.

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
