#!/usr/bin/env python3
"""Exercise the production vendor cache gates without fetching/building runtimes."""
import os
import hashlib
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


class VendorCacheTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="lokalbot-vendor-cache-")
        self.root = Path(self.temp.name)
        (self.root / "Scripts" / "build").mkdir(parents=True)
        self.bin = self.root / "bin"
        self.bin.mkdir()
        for script in ["fetch-llama.sh", "fetch-sherpa.sh", "check-runtime-layout.awk"]:
            shutil.copyfile(Path(__file__).resolve().parents[1] / "build" / script, self.root / "Scripts" / "build" / script)
        self.stub("otool", '''#!/bin/sh
shift
for path do
    [ "$path" != "${OMIT:-}" ] || continue
    echo "$path:"
    echo "minos ${TEST_MINOS:-15.0}"
    echo "cmd LC_RPATH"
    [ "$path" = "${NO_RPATH:-}" ] || echo "path @loader_path (offset 12)"
done
''')
        self.stub("file", '''#!/bin/sh
shift
for path do
    if [ "$path" = "${BAD_ARCH:-}" ]; then echo "Mach-O 64-bit x86_64"; else echo "Mach-O 64-bit arm64"; fi
done
''')
        self.stub("curl", "#!/bin/sh\necho 'NETWORK MUST NOT RUN' >&2\nexit 99\n")
        self.stub("cmake", "#!/bin/sh\nexit 99\n")
        self.stub("cargo", "#!/bin/sh\nexit 99\n")
        self.env = dict(os.environ, PATH=str(self.bin) + ":" + os.environ["PATH"])

    def tearDown(self):
        self.temp.cleanup()

    def stub(self, name, text):
        path = self.bin / name
        path.write_text(text)
        path.chmod(0o755)

    def prepare(self, runtime):
        destination = self.root / "Vendor" / runtime
        destination.mkdir(parents=True)
        if runtime == "llama-cpp":
            marker = "b13604-macos15.0-arm64-generic-llguidance-loader-rpath"
            names = [
                "llama-server", "libllama.dylib", "libllama.1.dylib",
                "libggml.dylib", "libggml.1.dylib",
                "libggml-base.dylib", "libggml-base.1.dylib",
                "libggml-cpu.dylib", "libggml-cpu.1.dylib",
                "libggml-blas.dylib", "libggml-blas.1.dylib",
                "libggml-metal.dylib", "libggml-metal.1.dylib",
                "libllama-common.dylib", "libllama-common.1.dylib",
                "libllama-server-impl.dylib", "libmtmd.dylib", "libmtmd.1.dylib",
                "include/llama.h",
            ]
        else:
            marker = "v1.13.8-onnxruntime-v1.28.2-macos15.0-arm64-verified"
            names = ["sherpa-onnx-offline", "sherpa-onnx-offline-tts", "libonnxruntime.dylib", "libsherpa-onnx-c-api.dylib"]
        for name in names:
            path = destination / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("#!/bin/sh\necho '--model-type --nemo-ctc-model --sense-voice-model --sense-voice-use-itn "
                            "--encoder --decoder --joiner --decoding-method --max-active-paths "
                            "--kokoro-model --kokoro-voices --kokoro-tokens --kokoro-data-dir'\n")
            path.chmod(0o755)
        if runtime == "llama-cpp":
            manifest = destination / ".lokalbot-runtime.sha256"
            lines = []
            for path in sorted(file for file in destination.rglob("*") if file.is_file()):
                relative = "./" + path.relative_to(destination).as_posix()
                lines.append(f"{hashlib.sha256(path.read_bytes()).hexdigest()}  {relative}\n")
            manifest.write_text("".join(lines))
            digest = hashlib.sha256(manifest.read_bytes()).hexdigest()
            (destination / ".lokalbot-build").write_text(f"{marker}\n{digest}\n")
        else:
            (destination / ".lokalbot-build").write_text(marker + "\n")
        return destination

    def run_script(self, name, **env):
        return subprocess.run(["/bin/bash", str(self.root / "Scripts" / "build" / name)],
                              env=dict(self.env, **env), capture_output=True, text=True)

    def test_llama_rechecks_failed_compatibility_on_every_cached_attempt(self):
        self.prepare("llama-cpp")
        for _ in range(2):
            result = self.run_script("fetch-llama.sh", TEST_MINOS="26.0")
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("expected 15.0", result.stderr)
        self.assertEqual(self.run_script("fetch-llama.sh").returncode, 0)

    def test_every_file_needs_its_own_header_and_loader_path(self):
        for runtime, script, library in [
            ("llama-cpp", "fetch-llama.sh", "libggml.dylib"),
            ("sherpa-onnx", "fetch-sherpa.sh", "libonnxruntime.dylib"),
        ]:
            self.prepare(runtime)
            for failure in ("OMIT", "NO_RPATH"):
                with self.subTest(runtime=runtime, failure=failure):
                    result = self.run_script(script, **{failure: f"Vendor/{runtime}/{library}"})
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn(library, result.stderr)

    def test_sherpa_checks_each_architecture_and_compares_version_components(self):
        self.prepare("sherpa-onnx")
        self.assertEqual(self.run_script("fetch-sherpa.sh", TEST_MINOS="14.10.1").returncode, 0)
        self.assertNotEqual(self.run_script("fetch-sherpa.sh", TEST_MINOS="15.0.1").returncode, 0)
        result = self.run_script("fetch-sherpa.sh", BAD_ARCH="Vendor/sherpa-onnx/libonnxruntime.dylib")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("arm64", result.stderr)

    def test_missing_llama_dependency_does_not_pass_cached_marker(self):
        destination = self.prepare("llama-cpp")
        (destination / "libggml-metal.1.dylib").unlink()
        self.assertNotEqual(self.run_script("fetch-llama.sh").returncode, 0)

    def test_changed_llama_content_does_not_pass_cached_marker(self):
        destination = self.prepare("llama-cpp")
        (destination / "libllama-server-impl.dylib").write_text("changed runtime\n")
        result = self.run_script("fetch-llama.sh")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("failed verification", result.stderr)

    def test_unlisted_llama_artifact_does_not_pass_cached_marker(self):
        destination = self.prepare("llama-cpp")
        extra = destination / "libunexpected.dylib"
        extra.write_text("unlisted runtime artifact\n")
        result = self.run_script("fetch-llama.sh")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("inventory does not match", result.stderr)

    def test_rewritten_manifest_is_not_accepted_without_matching_marker(self):
        destination = self.prepare("llama-cpp")
        runtime = destination / "libllama-server-impl.dylib"
        runtime.write_text("changed runtime\n")
        manifest = destination / ".lokalbot-runtime.sha256"
        manifest.write_text(manifest.read_text().replace(
            next(line for line in manifest.read_text().splitlines()
                 if line.endswith("./libllama-server-impl.dylib")),
            f"{hashlib.sha256(runtime.read_bytes()).hexdigest()}  ./libllama-server-impl.dylib"
        ))
        result = self.run_script("fetch-llama.sh")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("does not match its build marker", result.stderr)

    def test_llama_build_isolates_cargo_target_dir(self):
        cmake_log = self.root / "cmake-env.log"
        fetch_text = (self.root / "Scripts" / "build" / "fetch-llama.sh").read_text()
        source_sha = next(
            line.split("=", 1)[1].strip()
            for line in fetch_text.splitlines()
            if line.startswith("SOURCE_SHA256=")
        )
        self.stub("curl", "#!/bin/sh\ntouch \"$3\"\n")
        self.stub("shasum", f"#!/bin/sh\necho '{source_sha}  source.tar.gz'\n")
        self.stub("tar", "#!/bin/sh\nexit 0\n")
        self.stub("cmake", f'''#!/bin/sh
printf '%s|%s|%s|%s\\n' "$1" "$4" "${{CARGO_TARGET_DIR:-}}" "${{CARGO_BUILD_TARGET_DIR:-}}" >> "{cmake_log}"
if [ "$1" = "--build" ]; then
  exit 42
fi
exit 0
''')
        result = self.run_script(
            "fetch-llama.sh",
            CARGO_TARGET_DIR="/tmp/external-cargo-target",
            CARGO_BUILD_TARGET_DIR="/tmp/external-cargo-build-target",
        )
        self.assertEqual(result.returncode, 42, result.stderr)
        entries = [line.split("|") for line in cmake_log.read_text().splitlines()]
        self.assertEqual(len(entries), 2)
        configure_flag, build_dir, configure_target, configure_build_target = entries[0]
        self.assertEqual(configure_flag, "-S")
        self.assertEqual(configure_target, f"{build_dir}/llguidance/source/target")
        self.assertEqual(configure_build_target, "")
        build_flag, _, build_target, build_build_target = entries[1]
        self.assertEqual(build_flag, "--build")
        self.assertEqual(build_target, f"{build_dir}/llguidance/source/target")
        self.assertEqual(build_build_target, "")

    def test_llama_build_pin_stays_aligned_across_platforms(self):
        repo_root = Path(__file__).resolve().parents[2]
        fetch_text = (repo_root / "Scripts" / "build" / "fetch-llama.sh").read_text()
        build_number = next(
            line.split("=", 1)[1].strip()
            for line in fetch_text.splitlines()
            if line.startswith("BUILD_NUMBER=")
        )
        expected = f"b{build_number}"
        swift_text = (repo_root / "LokalBot" / "Engines" / "UnifiedInferClient.swift").read_text()
        runtime_text = (repo_root / "LinuxWindows" / "crates" / "lokalbot-ai" / "src" / "runtime.rs").read_text()
        ffi_text = (repo_root / "LinuxWindows" / "crates" / "lokalbot-infer-ggml" / "src" / "ffi.rs").read_text()
        self.assertIn(f'expectedLlamaBuild = "{expected}"', swift_text)
        self.assertIn(f'pub const LLAMA_BUILD: &str = "{expected}";', runtime_text)
        self.assertIn(f'pub const PINNED_LLAMA_BUILD: &str = "{expected}";', ffi_text)

    def test_sherpa_rechecks_compatibility_and_required_options(self):
        destination = self.prepare("sherpa-onnx")
        self.assertNotEqual(self.run_script("fetch-sherpa.sh", TEST_MINOS="26.0").returncode, 0)
        self.assertEqual(self.run_script("fetch-sherpa.sh").returncode, 0)
        recognizer = destination / "sherpa-onnx-offline"
        recognizer.write_text(recognizer.read_text().replace("--joiner", ""))
        self.assertNotEqual(self.run_script("fetch-sherpa.sh").returncode, 0)
        (destination / "sherpa-onnx-offline").write_text("#!/bin/sh\necho obsolete-options\n")
        self.assertNotEqual(self.run_script("fetch-sherpa.sh").returncode, 0)


if __name__ == "__main__":
    unittest.main()
