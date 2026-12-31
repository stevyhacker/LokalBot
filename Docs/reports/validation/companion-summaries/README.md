# Local summary prototype in Companion

On 30 December 2026 I used the same 33-second synthetic recording in the
[transcription build](https://github.com/stevyhacker/LokalBot/pull/807)
and the [summary prototype](../../../../Companion/summary/README.md).
The speaker gives the same reminder five times in English, Spanish, French,
Spanish and English. Both apps produced the same five passages.

The first screen shows the saved transcript. In the prototype, I tapped
**Summarize on device**, downloaded Qwen3.5 2B LokalBot v4 and tapped
**Generate draft**. Each draft mentions Friday morning, the notebook and
the pencil once. **View source passage** opens the original text below it.

| Device | Before | After |
| --- | --- | --- |
| iPhone 17 simulator, iOS 27.2 | ![iOS transcript with five passages](ios-before.png) | ![iOS reminder with its source expanded](ios-after.png) |
| Android 16 emulator, x86_64 | ![Android transcript with five passages](android-before.png) | ![Android reminder with its source expanded](android-after.png) |

I put Android in airplane mode after installing the models and verified
that it had no default network during transcription and generation. The
iOS simulator had network access. On both devices I removed the summary
model and confirmed the transcripts were still there.

A separate [synthetic transcript](../../../../Companion/summary/smoke.py)
changes the release plan midway through the discussion. Both drafts kept
Thursday for Android, left the iOS date open and assigned the Wednesday
report to Marko. This case started from saved text.

The Linux smoke test split a long list of room inspections into two
sections. The source passages joined back into the original text byte for
byte, but one draft mentioned only the last room in its section. Review
the original passages for omissions and later corrections. I haven't
measured memory pressure, battery use or speed on physical phones.
