import json
from pathlib import Path
import re
import subprocess
import unittest

ROOT = Path(__file__).resolve().parents[2]
ADR_0026 = ROOT / "Docs/decisions/0026-repository-size-and-media-storage.md"
ADR_INDEX = ROOT / "Docs/decisions/README.md"
NPM_MANIFEST = ROOT / "Distribution/npm/package.json"


class RepoHygieneTests(unittest.TestCase):
    def test_gitignore_blocks_new_benchmark_archives_and_archived_video_media(self):
        samples = [
            "Benchmarks/new-run/raw-runs.tar.gz",
            "Benchmarks/new-run/bundle.tgz",
            "Benchmarks/new-run/export.zip",
            "Benchmarks/new-run/capture.mp4",
            "Benchmarks/new-run/capture.mov",
            "Benchmarks/new-run/sample.wav",
            "Benchmarks/new-run/weights.gguf",
            "Benchmarks/top-level.tar.gz",
            "Video/archive/draft-2026/cut.mp4",
            "Video/archive/draft-2026/cut.mov",
            "Video/archive/draft-2026/narration.wav",
            "Video/archive/draft-2026/raw.tar.gz",
            "Video/archive/draft-2026/raw.tgz",
            "Video/archive/draft-2026/raw.zip",
            "Video/archive/draft-2026/model.gguf",
            "dist/LokalBot.mcpb",
        ]
        for sample in samples:
            with self.subTest(sample=sample):
                result = subprocess.run(
                    ["git", "check-ignore", "--no-index", "-q", sample],
                    cwd=ROOT,
                    check=False,
                )
                self.assertEqual(result.returncode, 0, f"expected .gitignore to ignore {sample}")

    def test_gitignore_keeps_markdown_and_small_json_reports_trackable(self):
        allowed = [
            "Benchmarks/new-run/REPORT.md",
            "Benchmarks/new-run/summary.json",
            "Video/archive/new-film/README.md",
        ]
        for sample in allowed:
            with self.subTest(sample=sample):
                result = subprocess.run(
                    ["git", "check-ignore", "--no-index", "-q", sample],
                    cwd=ROOT,
                    check=False,
                )
                self.assertEqual(result.returncode, 1, f"expected .gitignore to allow {sample}")

    def test_adr_0026_is_indexed_and_where_paths_exist(self):
        self.assertTrue(ADR_0026.is_file())
        index_text = ADR_INDEX.read_text(encoding="utf-8")
        self.assertIn("[0026](0026-repository-size-and-media-storage.md)", index_text)
        body = ADR_0026.read_text(encoding="utf-8")
        where_lines = [line for line in body.splitlines() if line.startswith("Where:")]
        self.assertGreaterEqual(len(where_lines), 4)
        checked = 0
        for line in where_lines:
            for token in re.findall(r"`([^`]+)`", line):
                target = ROOT / token
                self.assertTrue(target.exists(), f"missing Where: path {token}")
                checked += 1
        self.assertGreaterEqual(checked, 6)

    def test_npm_package_description_distinguishes_agent_wrapped_from_lokalbot_cli(self):
        manifest = json.loads(NPM_MANIFEST.read_text(encoding="utf-8"))
        description = manifest["description"]
        self.assertIn("Agent Wrapped", description)
        self.assertIn("lokalbot-cli", description)


if __name__ == "__main__":
    unittest.main()
