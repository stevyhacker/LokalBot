"""check-model-pins.py must keep finding every pin and flag a replaced asset."""
import hashlib
import importlib.util
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location("check_model_pins", ROOT / "Scripts/ci/check-model-pins.py")
pins = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(pins)

URL = "https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/model.tar.bz2"
PIN = pins.Pin("source", URL, 10, "a" * 64)
REV = "0123456789abcdef0123456789abcdef01234567"
OTHER_REV = "fedcba9876543210fedcba9876543210fedcba98"
HF_URL = f"https://huggingface.co/csukuangfj/example/resolve/{REV}/tokens.txt"
HF_PIN = pins.Pin("source", HF_URL, 5, hashlib.sha256(b"hello").hexdigest())


class ModelPinTests(unittest.TestCase):
    def test_every_source_yields_its_pins(self):
        found = pins.all_pins()
        sources = (
            pins.KOKORO,
            pins.ONNX,
            pins.SWIFT_TINYASR,
            pins.SWIFT_QWEN_ASR,
            pins.SWIFT_CATALOG,
            pins.SWIFT_EMBEDDING,
            pins.SWIFT_EMBEDDING_PROJECTOR,
            pins.SWIFT_AGENT_RUNTIME,
            pins.RUST,
            pins.RUST_TINYASR,
            pins.RUST_CATALOG,
            pins.RUST_LLAMA_RUNTIME,
            pins.RUST_LLAMA_CUDA_RUNTIME,
            pins.RUST_AGENT_RUNTIME,
        )
        by_source = {source: [pin for pin in found if pin.source == source] for source in sources}
        self.assertEqual([pin.asset for pin in by_source[pins.KOKORO]], ["kokoro-multi-lang-v1_0.tar.bz2"])
        self.assertEqual(len(by_source[pins.ONNX]), 8)
        self.assertTrue(all(pin.hf is not None for pin in by_source[pins.ONNX]))
        self.assertEqual(len(by_source[pins.SWIFT_TINYASR]), 39)
        self.assertTrue(all(pin.hf is not None for pin in by_source[pins.SWIFT_TINYASR]))
        self.assertEqual(len(by_source[pins.SWIFT_QWEN_ASR]), 10)
        self.assertTrue(all(pin.hf is not None for pin in by_source[pins.SWIFT_QWEN_ASR]))
        self.assertGreaterEqual(len(by_source[pins.SWIFT_CATALOG]), 34)
        self.assertTrue(all(pin.hf is not None for pin in by_source[pins.SWIFT_CATALOG]))
        self.assertEqual(len(by_source[pins.SWIFT_EMBEDDING]), 1)
        self.assertTrue(all(pin.hf is not None for pin in by_source[pins.SWIFT_EMBEDDING]))
        self.assertEqual(len(by_source[pins.SWIFT_EMBEDDING_PROJECTOR]), 1)
        self.assertTrue(all(pin.hf is not None for pin in by_source[pins.SWIFT_EMBEDDING_PROJECTOR]))
        self.assertEqual([pin.asset for pin in by_source[pins.SWIFT_AGENT_RUNTIME]], ["bun-darwin-aarch64.zip"])
        self.assertTrue(all(pin.release is not None for pin in by_source[pins.SWIFT_AGENT_RUNTIME]))
        self.assertGreaterEqual(len(by_source[pins.RUST]), 33)
        self.assertTrue(any(pin.release is not None for pin in by_source[pins.RUST]))
        self.assertTrue(any(pin.hf is not None for pin in by_source[pins.RUST]))
        self.assertEqual(len(by_source[pins.RUST_TINYASR]), 39)
        self.assertTrue(all(pin.hf is not None for pin in by_source[pins.RUST_TINYASR]))
        self.assertGreaterEqual(len(by_source[pins.RUST_CATALOG]), 29)
        self.assertTrue(all(pin.hf is not None for pin in by_source[pins.RUST_CATALOG]))
        self.assertEqual(len(by_source[pins.RUST_LLAMA_RUNTIME]), 4)
        self.assertTrue(all(pin.release is not None for pin in by_source[pins.RUST_LLAMA_RUNTIME]))
        self.assertEqual(len(by_source[pins.RUST_LLAMA_CUDA_RUNTIME]), 8)
        self.assertTrue(all(pin.release is not None for pin in by_source[pins.RUST_LLAMA_CUDA_RUNTIME]))
        self.assertCountEqual(
            [pin.asset for pin in by_source[pins.RUST_AGENT_RUNTIME]],
            ["bun-windows-x64.zip", "bun-linux-x64.zip"],
        )
        self.assertTrue(all(pin.release is not None for pin in by_source[pins.RUST_AGENT_RUNTIME]))
        for pin in found:
            self.assertRegex(pin.sha256, r"^[0-9a-f]{64}$", pin)
            if pin.source == pins.SWIFT_AGENT_RUNTIME:
                self.assertGreaterEqual(pin.size, 0, pin)
            else:
                self.assertGreater(pin.size, 0, pin)

    def test_a_rust_digest_held_in_a_constant_is_resolved(self):
        source = f'''const TURBO: &str =
            "{'b' * 64}";
            url: "{URL}",
            sha256: TURBO,
            size: 1_000,
        '''
        self.assertEqual(pins.rust_pins(source), [pins.Pin(pins.RUST, URL, 1000, "b" * 64)])

    def test_rust_huggingface_files_are_parsed(self):
        source = f'''HuggingFaceFiles {{
            repo: "csukuangfj/example",
            revision: "{REV}",
            files: &[
                PinnedFile {{
                    path: "tokens.txt",
                    size: 5,
                    sha256: "{HF_PIN.sha256}",
                }},
            ],
        }}'''
        self.assertEqual(pins.rust_pins(source), [pins.Pin(pins.RUST, HF_URL, 5, HF_PIN.sha256)])

    def test_rust_llama_weights_are_parsed(self):
        source = f'''LlamaWeights {{
            repo: "stevyhacker/example",
            revision: "{REV}",
            model: GgufFile {{
                file: "model.gguf",
                size: 1_000,
                sha256: "{'1' * 64}",
            }},
            projector: GgufFile {{
                file: "mmproj.gguf",
                size: 200,
                sha256: "{'2' * 64}",
            }},
        }}'''
        self.assertEqual(pins.rust_pins(source), [
            pins.Pin(pins.RUST, f"https://huggingface.co/stevyhacker/example/resolve/{REV}/model.gguf", 1000, "1" * 64),
            pins.Pin(pins.RUST, f"https://huggingface.co/stevyhacker/example/resolve/{REV}/mmproj.gguf", 200, "2" * 64),
        ])

    def test_both_apps_pin_the_same_files(self):
        self.assertEqual(pins.disagreements(pins.all_pins()), [])

    def test_swift_and_rust_catalog_pins_agree_and_adjust_multishard_primary_sizes(self):
        found = pins.all_pins()
        swift_models = {
            pin.url: (pin.size, pin.sha256)
            for pin in found
            if pin.source in (pins.SWIFT_CATALOG, pins.SWIFT_EMBEDDING, pins.SWIFT_EMBEDDING_PROJECTOR)
        }
        rust_models = {pin.url: (pin.size, pin.sha256) for pin in found if pin.source == pins.RUST_CATALOG}
        self.assertGreaterEqual(len(rust_models), 29)
        for url, expected in rust_models.items():
            self.assertIn(url, swift_models)
            self.assertEqual(swift_models[url], expected, url)
        by_name = {pin.url.rsplit("/", 1)[1]: pin for pin in found if pin.source == pins.SWIFT_CATALOG}
        self.assertEqual(by_name["Qwen4-35B-A3B-Q4_K_M-00001-of-00003.gguf"].size, 10_948_032)
        self.assertEqual(by_name["Muse-Glimmer-1.5-30B-INT4-Q4_K.gguf"].size, 15_686_273_440)
        self.assertEqual(by_name["Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf"].size, 2_741_241_952)
        self.assertEqual(by_name["mtp-Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf"].size, 607_067_488)

    def test_llama_cpp_and_bun_runtime_pins_align_on_release_tags(self):
        found = pins.all_pins()
        llama_pins = [pin for pin in found if pin.source in (pins.RUST_LLAMA_RUNTIME, pins.RUST_LLAMA_CUDA_RUNTIME)]
        self.assertEqual(len(llama_pins), 12)
        self.assertEqual({pin.release for pin in llama_pins}, {("ggml-org/llama.cpp", "b13604")})
        bun_pins = [pin for pin in found if pin.source in (pins.SWIFT_AGENT_RUNTIME, pins.RUST_AGENT_RUNTIME)]
        self.assertEqual(len(bun_pins), 3)
        self.assertEqual({pin.release[0] for pin in bun_pins}, {"oven-sh/bun"})
        self.assertEqual(len({pin.release[1] for pin in bun_pins}), 1)

    def test_peel_listen_uses_the_same_four_int8_files_on_all_desktops(self):
        found = pins.all_pins()
        for source in (pins.ONNX, pins.RUST):
            files = [pin for pin in found if pin.source == source and pin.hf
                     and pin.hf[0] == "BananaPeelLabs/peel-listen-1"]
            self.assertCountEqual([pin.hf[2] for pin in files], [
                "71mb/encoder.int8.onnx", "71mb/decoder.int8.onnx",
                "71mb/joiner.int8.onnx", "71mb/tokens.txt",
            ])
            self.assertEqual(sum(pin.size for pin in files), 70_734_559)
        self.assertEqual(len({pin.hf[1] for pin in found if pin.hf
                              and pin.hf[0] == "BananaPeelLabs/peel-listen-1"}), 1)

    def test_rust_parsers_ignore_cfg_test_fixtures(self):
        catalog_source = f'''
        ModelEntry {{
            custom_url: Some("https://huggingface.co/org/repo/resolve/{REV}/mmproj-F16.gguf"),
            ..text("id", "Name", "org/repo", "{REV}", "local.gguf", "F16", 500, "{'a' * 64}", "blurb", false, false)
        }}
        #[cfg(test)]
        mod tests {{
            fn fake() {{
                text("fake", "Fake", "o/r", "{OTHER_REV}", "fake.gguf", "Q4", 123, "{'b' * 64}", "", true, false);
            }}
        }}
        '''
        self.assertEqual(pins.rust_catalog_pins(catalog_source), [
            pins.Pin(pins.RUST_CATALOG, f"https://huggingface.co/org/repo/resolve/{REV}/mmproj-F16.gguf", 500, "a" * 64),
        ])
        runtime_source = f'''
        pub const LLAMA_BUILD: &str = "b9999";
        const A: RuntimeAsset = RuntimeAsset {{
            backend: LlamaBackend::Cpu,
            tag: "ubuntu-x64",
            name: "llama-b9999-bin-ubuntu-x64.tar.gz",
            size: 42,
            sha256: "{'c' * 64}",
        }};
        #[cfg(test)]
        mod tests {{
            const B: RuntimeAsset = RuntimeAsset {{
                backend: LlamaBackend::Cpu,
                tag: "test",
                name: "fake.tar.gz",
                size: 1,
                sha256: "{'d' * 64}",
            }};
        }}
        '''
        self.assertEqual(pins.rust_llama_runtime_pins(runtime_source, "b9999"), [
            pins.Pin(
                pins.RUST_LLAMA_RUNTIME,
                "https://github.com/ggml-org/llama.cpp/releases/download/b9999/llama-b9999-bin-ubuntu-x64.tar.gz",
                42,
                "c" * 64,
            ),
        ])

    def test_two_pins_for_one_url_must_agree(self):
        other = PIN._replace(source="other", sha256="b" * 64)
        self.assertIn("pin different files", pins.disagreements([PIN, other])[0])
        other_size = PIN._replace(source="other", size=11)
        self.assertIn("pin different files", pins.disagreements([PIN, other_size])[0])
        omitted_size = PIN._replace(source="other", size=0)
        self.assertEqual(pins.disagreements([PIN, omitted_size]), [])
        self.assertEqual(pins.disagreements([PIN, PIN._replace(source="other")]), [])

    def test_hf_revision_and_runtime_release_disagreements_are_caught(self):
        other_hf = pins.Pin(
            "other",
            f"https://huggingface.co/csukuangfj/example/resolve/{OTHER_REV}/tokens.txt",
            HF_PIN.size,
            HF_PIN.sha256,
        )
        self.assertIn("pin different revisions", pins.disagreements([HF_PIN, other_hf])[0])
        bun_mac = pins.Pin(
            pins.SWIFT_AGENT_RUNTIME,
            "https://github.com/oven-sh/bun/releases/download/bun-v1.4.5/bun-darwin-aarch64.zip",
            0,
            "a" * 64,
        )
        bun_linux = pins.Pin(
            pins.RUST_AGENT_RUNTIME,
            "https://github.com/oven-sh/bun/releases/download/bun-v1.4.6/bun-linux-x64.zip",
            51_000_000,
            "b" * 64,
        )
        self.assertIn("pin different releases", pins.disagreements([bun_mac, bun_linux])[0])
        bun_linux_same = bun_linux._replace(
            url="https://github.com/oven-sh/bun/releases/download/bun-v1.4.5/bun-linux-x64.zip"
        )
        self.assertEqual(pins.disagreements([bun_mac, bun_linux_same]), [])
        sherpa_asr = pins.Pin(
            pins.RUST,
            "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/silero_vad.onnx",
            100,
            "c" * 64,
        )
        self.assertEqual(pins.disagreements([PIN, sherpa_asr]), [])

    def test_a_matching_asset_passes(self):
        self.assertIsNone(pins.compare(PIN, {"size": 10, "digest": f"sha256:{'a' * 64}"}))

    def test_a_replaced_asset_is_reported(self):
        for asset, expected in (
            ({"size": 11, "digest": f"sha256:{'a' * 64}"}, "11 served"),
            ({"size": 10, "digest": f"sha256:{'b' * 64}"}, "b" * 64),
        ):
            self.assertIn(expected, pins.compare(PIN, asset))

    def test_an_asset_without_a_digest_is_still_checked_by_size(self):
        self.assertIsNone(pins.compare(PIN, {"size": 10, "digest": None}))
        self.assertIn("11 served", pins.compare(PIN, {"size": 11, "digest": None}))

    def test_a_pin_with_omitted_size_verifies_sha256_without_size_mismatch(self):
        no_size = PIN._replace(size=0)
        self.assertIsNone(pins.compare(no_size, {"size": 99_999, "digest": f"sha256:{'a' * 64}"}))
        self.assertIn("b" * 64, pins.compare(no_size, {"size": 99_999, "digest": f"sha256:{'b' * 64}"}))
        hf_no_size = HF_PIN._replace(size=0)
        self.assertIsNone(pins.compare_hf(hf_no_size, {"size": 99_999, "lfs": {"oid": HF_PIN.sha256}}))
        self.assertIn("d" * 64, pins.compare_hf(hf_no_size, {"size": 99_999, "lfs": {"oid": "d" * 64}}))
        self.assertIsNone(pins.compare_hf(hf_no_size, {"size": 99_999}, fetch_bytes=lambda _: b"hello"))
        self.assertIn("SHA-256", pins.compare_hf(hf_no_size, {"size": 99_999}, fetch_bytes=lambda _: b"wrong"))

    def test_a_removed_asset_is_reported(self):
        self.assertIn("no longer has", pins.compare(PIN, None))

    def test_hf_lfs_entry_passes_and_flags_mismatches(self):
        lfs_pin = pins.Pin("source", HF_URL, 10, "c" * 64)
        self.assertIsNone(pins.compare_hf(lfs_pin, {"size": 10, "lfs": {"oid": "c" * 64}}))
        self.assertIn("11 served", pins.compare_hf(lfs_pin, {"size": 11, "lfs": {"oid": "c" * 64}}))
        self.assertIn("d" * 64, pins.compare_hf(lfs_pin, {"size": 10, "lfs": {"oid": "d" * 64}}))
        self.assertIn("no longer has", pins.compare_hf(lfs_pin, None))

    def test_hf_git_blob_is_verified_by_bytes(self):
        self.assertIsNone(pins.compare_hf(HF_PIN, {"size": 5}, fetch_bytes=lambda _: b"hello"))
        self.assertIn("SHA-256", pins.compare_hf(HF_PIN, {"size": 5}, fetch_bytes=lambda _: b"wrong"))


if __name__ == "__main__":
    unittest.main()
