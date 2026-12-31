# Local summary prototype

This optional debug build runs [Qwen3.5 2B LokalBot v4](https://huggingface.co/stevyhacker/Qwen3.5-2B-LokalBot-GGUF/tree/4efd3b4d7fa1ac2cfea6b5e5bcbfec7d5ae87959) in the iPhone, iPad and Android apps. It needs no pairing or inference server. The controls and notes are in English for this experiment.

## Try it

1. Open **On-device transcription** on a saved recording. Transcribe it if it has no transcript yet.
2. Open **Summarize on device**. Tap **Download model (1.29 GB)** once. Hugging Face and its download hosts receive the file request and IP address. The transcript stays on the device.
3. Tap **Generate draft**. Keep this screen open. You can do this step offline. Cancel or close the screen to stop.
4. Tap **View source passage** to check the text used for each section. Check dates and names before copying anything. Closing the summary drops the draft. It never creates tasks or syncs notes.
5. Use **Remove model** to recover storage. You can also manage it from **On-device transcription** without opening a recording. Removing it leaves the transcript intact.

Long recordings get separate drafts in order. A decision in a later section can override one in an earlier section. The model can omit details or infer the wrong person. The source shows the entire input to each draft. Individual bullets have no verified citations.

## Review a dictation edit

In a debug build with this runtime, stop dictating and tap **Clean up on
device**. Choose **Generate draft** after the model is installed. This asks
the same model to fix punctuation and grammar and remove fillers in the
original language. Compare the suggestion with **View source passage**.
**Use edit** replaces the text in the dictation editor. Going back keeps
the original. Neither action submits a question.

Cleanup takes up to 768 input tokens. A longer input or unfinished output
fails without applying any changes. The model can still change facts or
omit words. Check names, numbers and dates before using the result.

## Build from the repository root

Use the [Companion prerequisites](../README.md#building), CMake and a C++17 compiler. The build script verifies the same llama.cpp b13604 archive as the Mac app and writes only to the ignored Vendor directory. It builds a CPU runtime. The model is never bundled.

For iOS and iPadOS, use a Mac with Xcode and XcodeGen. Either native target can be built independently.

```sh
Scripts/build/build-sync-xcframework.sh
Companion/summary/build.sh iphonesimulator iphoneos
(cd Companion/ios && xcodegen generate)
```

Build the LokalBotCompanion scheme in Debug. The summary screen is conditional on the generated module for the selected SDK.

For Android, set ANDROID_NDK_HOME to the installed NDK and build both ABIs before running Gradle.

```sh
Scripts/build/build-sync-android.sh
Companion/summary/build.sh arm64-v8a x86_64
(cd Companion/android && ./gradlew :app:assembleDebug)
```

The x86_64 build uses a conservative CPU target. For an emulator whose guest CPU advertises both avx and f16c, use `EMULATOR_AVX=ON Companion/summary/build.sh x86_64` before assembling. That binary requires those instructions. The flag leaves arm64-v8a unchanged.

## Verify on a Linux development host

Use the pinned Q4_K_M file named in [summary.cpp](summary.cpp). The smoke check verifies the file, uses synthetic examples, checks cancellation and validates the original text across chunk boundaries. It prints model output. Run only with the supplied synthetic cases.

```sh
Companion/summary/build.sh host
uv run --no-project python Companion/summary/smoke.py /path/to/Qwen3.5-2B-LokalBot-v4-Q4_K_M.gguf --long
```

Before distribution, test on physical phones for memory pressure, battery use, thermal throttling and cancellation during longer meetings. Include runtime and model notices and translate the controls before enabling release builds.
