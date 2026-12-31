# On-device summaries and dictation cleanup

Release builds for iPhone, iPad and Android include the CPU runtime for [Qwen3.5 2B LokalBot v4](https://huggingface.co/stevyhacker/Qwen3.5-2B-LokalBot-GGUF/tree/4efd3b4d7fa1ac2cfea6b5e5bcbfec7d5ae87959). Both features share one optional download. They work offline without pairing. The controls follow the app language. Summaries are in English.

## Try it

1. Open **On-device transcription** on a saved recording. Transcribe it if it has no transcript yet.
2. Open **Summarize on device**. Tap **Download model (1.29 GB)** once. Hugging Face and its download hosts receive the file request and IP address. The transcript stays on the device.
3. Tap **Generate draft**. Keep this screen open. You can do this step offline. Cancel or close the screen to stop.
4. Tap **View source passage** to check the text used for each section. Check dates and names before copying anything. Closing the summary drops the draft. It never creates tasks or syncs notes.
5. Use **Remove model** to recover storage. You can also manage it from **On-device transcription** without opening a recording. Removing it leaves the transcript intact.

Long recordings get separate drafts in order. A decision in a later section can override one in an earlier section. The model can omit details or infer the wrong person. The source shows the entire input to each draft. Individual bullets have no verified citations.

## Review a dictation edit

Stop dictating and tap **Clean up on
device**. Choose **Generate draft** after the model is installed. This asks
the same model to fix punctuation and grammar and remove fillers in the
original language. Compare the suggestion with **View source passage**.
**Use edit** replaces the text in the dictation editor. Going back keeps
the original. Neither action submits a question.

Cleanup takes up to 768 input tokens. A longer input or unfinished output
fails without applying any changes. The model can still change facts or
omit words. Check names, numbers and dates before using the result.

## Build from the repository root

Use the [Companion prerequisites](../README.md#building), CMake 3.22 or later and a C++17 compiler. The build script verifies the pinned llama.cpp b13604 source archive before compiling. The model is never bundled.

For iOS and iPadOS, use a Mac with Xcode and XcodeGen. Either native target can be built independently.

```sh
Scripts/build/build-sync-xcframework.sh
Companion/summary/build.sh iphonesimulator iphoneos
(cd Companion/ios && xcodegen generate)
```

Build the LokalBotCompanion scheme. Release requires the module for the selected SDK. Debug builds can omit the module to skip both features.

For Android, install the NDK under the SDK or set `ANDROID_NDK_HOME`. Gradle automatically builds both release libraries in a generated JNI directory.

```sh
Scripts/build/build-sync-android.sh
(cd Companion/android && ./gradlew :app:assembleRelease :app:bundleRelease)
python3 Companion/summary/verify_release.py Companion/android/app/build/outputs/apk/release/app-release-unsigned.apk Companion/android/app/build/outputs/bundle/release/app-release.aab
```

For a Debug build with these features, set `ANDROID_NDK_HOME` and build both libraries manually.

```sh
Scripts/build/build-sync-android.sh
Companion/summary/build.sh arm64-v8a x86_64
(cd Companion/android && ./gradlew :app:assembleDebug)
```

For a debug emulator that advertises AVX and F16C, you can use `EMULATOR_AVX=ON Companion/summary/build.sh x86_64` before assembling. The release task disables this option and ignores the debug libraries.

## Verify on a Linux development host

Use the pinned Q4_K_M file named in [summary.cpp](summary.cpp). The smoke check verifies the file, uses synthetic examples, checks cancellation and validates the original text across chunk boundaries. It prints model output. Run only with the supplied synthetic cases.

```sh
Companion/summary/build.sh host
uv run --no-project python Companion/summary/smoke.py /path/to/Qwen3.5-2B-LokalBot-v4-Q4_K_M.gguf --long
```

Before distribution, test on physical phones for memory pressure, battery use, thermal throttling and cancellation during longer meetings. Check cleanup with names and numbers, then remove the model and confirm both screens offer the download again.
