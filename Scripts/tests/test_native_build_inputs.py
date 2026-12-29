import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]


class NativeBuildInputsTests(unittest.TestCase):
    def check_inputs(self, name, out, outputs):
        with tempfile.TemporaryDirectory(prefix="native inputs ") as tmp:
            root = Path(tmp)
            script = Path("Scripts/build") / name
            (root / script).parent.mkdir(parents=True)
            shutil.copyfile(ROOT / script, root / script)
            workspace = Path("LinuxWindows")
            inputs = [script, workspace / "Cargo.toml", workspace / "Cargo.lock", workspace / "rust-toolchain.toml"]
            if "infer" in name:
                crates = ["lokalbot-infer-" + part for part in ("core", "proto", "ggml", "ipc", "ffi")] + ["lokalbot-inferd"]
                inputs.append(workspace / "crates/lokalbot-infer-ffi/include/lokalbot_infer.h")
            elif "tinyasr" in name:
                crates = ["lokalbot-tinyasr-ffi"]
                inputs.append(workspace / "crates/lokalbot-tinyasr-ffi/include/lokalbot_tinyasr.h")
            else:
                crates = ["lokalbot-sync", "lokalbot-retrieval"]
                inputs.append(workspace / "crates/lokalbot-sync/uniffi.toml")
            for crate in crates:
                folder = workspace / "crates" / crate
                inputs.extend([folder / "Cargo.toml", folder / "src/a file.rs"])
            for path in inputs[1:]:
                (root / path).parent.mkdir(parents=True, exist_ok=True)
                (root / path).write_text("sample")
            if "sync" in name:
                tests = root / workspace / "crates/lokalbot-sync/src/tests"
                tests.mkdir()
                (tests / "ignored.rs").write_text("test only")
            for path in outputs:
                dest = root / out / path
                dest.parent.mkdir(parents=True, exist_ok=True)
                dest.write_text("cached")
                dest.chmod(0o755)
            manifest = "".join(f"{hashlib.sha256((root / p).read_bytes()).hexdigest()}  {p}\n" for p in sorted(inputs, key=str))
            (root / out / ".inputs.sha256").write_text(hashlib.sha256(manifest.encode()).hexdigest() + "\n")
            for tool in ("cargo", "rustup"):
                (root / tool).write_text("#!/bin/sh\necho rebuilding >&2\nexit 73\n")
                (root / tool).chmod(0o755)
            env = dict(os.environ, PATH=f"{root}:{os.environ['PATH']}", LOKALBOT_SYNC_CLEAN_ENV="1",
                       LOKALBOT_INFER_CLEAN_ENV="1", LOKALBOT_TINYASR_CLEAN_ENV="1", ANDROID_NDK_HOME=str(root))
            (root / "source.properties").touch()

            def run():
                return subprocess.run(["bash", script], cwd=root, env=env, capture_output=True, text=True)

            cached = run()
            self.assertEqual(cached.returncode, 0, cached.stderr)
            self.assertIn("up to date", cached.stderr)
            dest.unlink()
            self.assertIn("rebuilding", run().stderr)
            dest.write_text("cached")
            dest.chmod(0o755)
            source = root / inputs[-1]
            source.write_text("change")
            self.assertIn("rebuilding", run().stderr)
            source.write_text("sample")
            source.rename(source.with_name("renamed.rs"))
            self.assertIn("rebuilding", run().stderr)
            (root / workspace / "Cargo.lock").unlink()
            failed = run()
            self.assertNotEqual(failed.returncode, 0)
            self.assertNotIn("rebuilding", failed.stderr)

    def test_apple_sync(self):
        self.check_inputs("build-sync-xcframework.sh", "Vendor/lokalbot-sync", [
            "Package.swift", "Sources/LokalBotSync/LokalBotSync.swift", "LokalBotSyncFFI.xcframework/Info.plist"])

    def test_apple_infer(self):
        self.check_inputs("build-infer-xcframework.sh", "Vendor/lokalbot-infer", [
            "Package.swift", "LokalBotInferFFI.xcframework/Info.plist", "bin/lokalbot-inferd"])

    def test_apple_tinyasr(self):
        self.check_inputs("build-tinyasr-xcframework.sh", "Vendor/lokalbot-tinyasr", [
            "Package.swift", "LokalBotTinyAsrFFI.xcframework/Info.plist"])

    def test_android_sync(self):
        self.check_inputs("build-sync-android.sh", "Companion/android/sync/build/rust", [
            "jniLibs/arm64-v8a/liblokalbot_sync.so", "jniLibs/x86_64/liblokalbot_sync.so",
            "kotlin/me/dotenv/lokalbot/sync/lokalbot_sync.kt"])
