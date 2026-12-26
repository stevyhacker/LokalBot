import importlib.util
from pathlib import Path
import tempfile
import unittest
from unittest.mock import Mock, call


ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("unit_vad", ROOT / "Scripts/test/prepare-unit-vad.py")
vad = importlib.util.module_from_spec(spec)
spec.loader.exec_module(vad)


class PrepareUnitVADTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.destination = Path(temp.name) / "FluidAudio" / "Models" / "silero-vad"
        self.snapshot = dict(repository="example/vad", revision="a" * 40, files=[
            dict(path="vad.mlmodelc/model.mil", bytes=5, isGitBlob=True,
                 digest="b6fc4c620b67d95f953a5c1c1230aaab5db5a1b0"),
            dict(path="vad.mlmodelc/weights/weight.bin", bytes=5, isGitBlob=False,
                 digest="486ea46224d1bb4fb680f34f7c9ad96a8f24ec88be73ea8e5a6c65260e9cb8a7"),
        ])

    def test_installs_both_digest_types_from_the_pinned_revision(self):
        download = Mock(side_effect=[b"hello", b"world"])
        vad.prepare(self.destination, self.snapshot, download)
        base = "https://huggingface.co/example/vad/resolve/" + "a" * 40 + "/"
        self.assertEqual(download.call_args_list, [call(base + f["path"], 5) for f in self.snapshot["files"]])
        self.assertEqual((self.destination / "vad.mlmodelc/model.mil").read_bytes(), b"hello")
        self.assertEqual((self.destination / "vad.mlmodelc/weights/weight.bin").read_bytes(), b"world")
        with self.assertRaises(FileExistsError):
            vad.prepare(self.destination, self.snapshot, download)

    def test_no_partial_model_survives_corruption_or_a_failed_download(self):
        for data in ([b"HELLO"], [b"hello", b"WORLD"], [b"hello", OSError()]):
            with self.subTest(data=data), self.assertRaises((ValueError, OSError)):
                vad.prepare(self.destination, self.snapshot, Mock(side_effect=data))
            self.assertEqual(list(self.destination.parent.iterdir()), [])

    def test_requires_the_pinned_size_even_when_the_digest_matches(self):
        self.snapshot["files"][1]["bytes"] += 1
        with self.assertRaisesRegex(ValueError, "integrity"):
            vad.prepare(self.destination, self.snapshot, Mock(side_effect=[b"hello", b"world"]))
        self.assertFalse(self.destination.exists())

    def test_rejects_escaping_paths_and_unpinned_revisions_before_downloading(self):
        download = Mock()
        for path in ("/tmp/vad.mlmodelc/foo", "vad.mlmodelc/../../escape", "unrelated/file"):
            self.snapshot["files"][0]["path"] = path
            with self.assertRaises(ValueError):
                vad.prepare(self.destination, self.snapshot, download)
        with self.assertRaisesRegex(ValueError, "revision"):
            vad.prepare(self.destination, dict(self.snapshot, revision="main"), download)
        download.assert_not_called()

    def test_preparation_finishes_before_the_workday_and_xctest(self):
        workflow = (ROOT / ".github/workflows/build.yml").read_text().split("\n  tests:\n", 1)[1]
        start = workflow.index("prepare-unit-vad.py")
        wait = workflow.index("wait: silero")
        self.assertIn('"$HOME/Library/Application Support/FluidAudio/Models/silero-vad"', workflow)
        self.assertLess(start, wait)
        self.assertLess(wait, workflow.index("Scripts/test/day-in-the-life.sh"))
        self.assertLess(wait, workflow.index("xcodebuild test-without-building"))

    def test_failed_setup_preserves_checks_with_independent_prerequisites(self):
        workflow = (ROOT / ".github/workflows/build.yml").read_text().split("\n  tests:\n", 1)[1]
        before, after = workflow.split("wait: silero", 1)
        preparing, ready = before.split("wait: bun", 1)
        for probe in ("audio-recovery", "macos-helpers"):
            self.assertIn(f"id: {probe}\n        background: true", preparing)
        for setup in ("silero", "bun"):
            self.assertNotIn("continue-on-error:", preparing.split(f"id: {setup}\n", 1)[1].split("run:", 1)[0])
        for section, probe in ((ready, "pi-runtime"), (after, "workday")):
            step = section.split(f"id: {probe}\n", 1)[1].split("      - name:", 1)[0]
            self.assertIn("background: true", step)
            self.assertIn("if: ${{ !cancelled() && steps.restore.outcome == 'success' }}", step)
        restore = preparing.split("test-products.py unpack unit", 1)[0].rsplit("      - name:", 1)[1]
        self.assertIn("id: restore\n", restore)
        self.assertLess(preparing.index("test-products.py unpack unit"), preparing.index("id: bun\n"))
        xctest = after.split("Run unit tests without rebuilding\n", 1)[1].split("run:", 1)[0]
        self.assertIn("id: xctest\n", xctest)
        self.assertIn("if: ${{ !cancelled() && steps.restore.outcome == 'success' "
                      "&& steps.silero.outcome == 'success' }}", xctest)
        audit = after.split("Require every skipped test to be a listed opt-in test\n", 1)[1].split("run:", 1)[0]
        self.assertIn("if: ${{ !cancelled() && steps.xctest.outcome == 'success' }}", audit)
