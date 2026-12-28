"""Pull requests that cannot affect the UI still report a passing UI gate."""
import importlib.util
import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest
from unittest.mock import patch

SOURCE = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("relevance", SOURCE / "Scripts/ci/ui-relevance.py")
relevance = importlib.util.module_from_spec(spec)
spec.loader.exec_module(relevance)


class UIRelevanceTests(unittest.TestCase):
    def test_docs_and_web_changes_do_not_need_the_ui_suite(self):
        self.assertFalse(relevance.relevant(["README.md", "Docs/plan.md", "Website/public/index.html"]))

    def test_app_ui_test_and_ci_changes_need_the_ui_suite(self):
        for path in ["LokalBot/AppState.swift", "LokalBotUITests/MainWindowUITests.swift",
                     "CLI/LokalBotCLI.swift", "project.yml", "Scripts/ci/ui-shards.py",
                     "Scripts/test/ui-tests.sh", ".github/workflows/ui-tests.yml",
                     "Scripts/build/fetch-llama.sh", "Scripts/build/build-sync-xcframework.sh",
                     "Scripts/build/sign-bundled-native-code.sh",
                     "LinuxWindows/crates/lokalbot-sync/src/lib.rs",
                     "LinuxWindows/crates/lokalbot-retrieval/src/lib.rs",
                     ".github/actions/lokalbot-sync/action.yml",
                     "Scripts/build/build-tinyasr-xcframework.sh",
                     "LinuxWindows/crates/lokalbot-tinyasr-ffi/src/lib.rs",
                     ".github/actions/lokalbot-tinyasr/action.yml",
                     "LokalBotTests/Fixtures/stub-openai.ts",
                     ".agents/skills/lokalbot-cli/SKILL.md",
                     "PRIVACY.md", "LICENSE", "THIRD_PARTY_NOTICES.md", "LICENSES/AGPL-3.0.txt",
                     "LokalBot.xcodeproj/project.xcworkspace/xcshareddata/swiftpm/Package.resolved"]:
            with self.subTest(path=path):
                self.assertTrue(relevance.relevant([path]))

    def test_move_to_docs_keeps_the_removed_app_path_and_unquoted_names(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)

            def git(*args):
                subprocess.run(["git", "-c", "user.name=Test", "-c", "user.email=test@example.com",
                                "-c", "commit.gpgSign=false", *args], cwd=root, check=True, capture_output=True)

            git("init")
            (root / "LokalBot").mkdir()
            (root / "Docs").mkdir()
            source = "LokalBot/Über.swift"
            target = "Docs/Über.md"
            (root / source).write_text("sample")
            git("add", source)
            git("commit", "-m", "base")
            git("mv", source, target)
            git("commit", "-m", "move")
            paths = relevance.changed_paths("HEAD^", "HEAD", cwd=root)
            self.assertCountEqual(paths, [source, target])
            self.assertTrue(relevance.relevant(paths))

    def test_empty_path_list_fails_closed(self):
        self.assertTrue(relevance.relevant([]))

    def test_prefix_patterns_do_not_match_sibling_names(self):
        self.assertFalse(relevance.relevant(["LokalBotTests/Foo.swift"]))
        self.assertFalse(relevance.relevant(["LokalBot-notes.md"]))

    def test_draft_pull_requests_wait_for_ready_for_review(self):
        with tempfile.NamedTemporaryFile("r") as output, patch.dict(os.environ, {
                "GITHUB_EVENT_NAME": "pull_request", "PULL_REQUEST_DRAFT": "true", "GITHUB_OUTPUT": output.name}), \
                patch.object(relevance, "changed_paths", return_value=["LokalBot/AppState.swift"]):
            self.assertEqual(relevance.main(["ui-relevance.py", "base", "head"]), 0)
            self.assertEqual(Path(output.name).read_text(), "relevant=false\n")
        workflow = (SOURCE / ".github/workflows/ui-tests.yml").read_text()
        trigger = workflow.split("\n  pull_request:\n", 1)[1].split("\n  schedule:", 1)[0]
        self.assertIn("ready_for_review", trigger)
        self.assertIn("PULL_REQUEST_DRAFT: ${{ github.event.pull_request.draft }}", workflow)

    def test_size_warning_only_above_sixty_files(self):
        self.assertIsNone(relevance.size_warning([f"f{i}" for i in range(60)]))
        warning = relevance.size_warning([f"f{i}" for i in range(61)])
        self.assertTrue(warning.startswith("::warning::"))
        self.assertIn("61 files", warning)

    def test_every_mac_infer_crate_and_workspace_manifest_triggers_ui_suite(self):
        expected = [
            "LinuxWindows/Cargo.toml",
            "LinuxWindows/Cargo.lock",
            "LinuxWindows/rust-toolchain.toml",
            "LinuxWindows/crates/lokalbot-infer-proto/src/lib.rs",
            "LinuxWindows/crates/lokalbot-infer-core/src/lib.rs",
            "LinuxWindows/crates/lokalbot-infer-ggml/src/lib.rs",
            "LinuxWindows/crates/lokalbot-infer-ipc/src/lib.rs",
            "LinuxWindows/crates/lokalbot-infer-ffi/src/lib.rs",
            "LinuxWindows/crates/lokalbot-inferd/src/main.rs",
            ".github/actions/lokalbot-infer/action.yml",
        ]
        for path in expected:
            with self.subTest(path=path):
                self.assertTrue(relevance.relevant([path]))
        self.assertFalse(relevance.relevant(["LinuxWindows/crates/lokalbot-app/src/main.rs"]))

    def test_infer_crate_patterns_follow_build_script(self):
        build_script = (SOURCE / "Scripts/build/build-infer-xcframework.sh").read_text(encoding="utf-8")
        match = re.search(r"for\s+crate\s+in\s+([^;\n]+);\s*do", build_script)
        self.assertIsNotNone(match)
        crates = match.group(1).split()
        for crate in crates:
            self.assertIn(f"LinuxWindows/crates/{crate}/**", relevance.UI_PATTERNS)
            self.assertTrue(relevance.relevant([f"LinuxWindows/crates/{crate}/Cargo.toml"]))
        with tempfile.TemporaryDirectory() as tmp:
            sample = Path(tmp) / "build.sh"
            sample.write_text("for crate in lokalbot-infer-proto lokalbot-infer-future; do\n  echo $crate\ndone\n", encoding="utf-8")
            self.assertEqual(
                relevance.infer_crate_patterns(sample),
                ["LinuxWindows/crates/lokalbot-infer-proto/**", "LinuxWindows/crates/lokalbot-infer-future/**"],
            )
            broken = Path(tmp) / "broken.sh"
            broken.write_text("#!/bin/bash\necho nope\n", encoding="utf-8")
            with self.assertRaises(RuntimeError):
                relevance.infer_crate_patterns(broken)


if __name__ == "__main__":
    unittest.main()
