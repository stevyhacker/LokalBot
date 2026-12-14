import importlib.util
import json
from pathlib import Path
import unittest

SOURCE = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("settings", SOURCE / "Scripts/test/upgrade-fixtures/settings.py")
settings = importlib.util.module_from_spec(spec)
spec.loader.exec_module(settings)


class UpgradeSettingsTests(unittest.TestCase):
    def test_every_profile_approves_the_remote_server_and_schedules_work(self):
        for version in settings.committed_versions():
            with self.subTest(version=version):
                value = json.loads(settings.profile(version))
                self.assertEqual(value["summarizerBackend"], "OpenAI-compatible server")
                self.assertIn("https://openrouter.ai", value["approvedRemoteInferenceOrigins"])
                self.assertTrue(value["dayDigestAutoEnabled"])
                self.assertTrue(value["dreamingEnabled"])

    def test_only_0_9_0_and_0_9_1_carry_the_old_automation_approval(self):
        for version in settings.committed_versions():
            with self.subTest(version=version):
                carried = "approvedRemoteAutomationOrigins" in json.loads(settings.profile(version))
                self.assertEqual(carried, version in {"0.9.0", "0.9.1"})

    def test_fixture_keys_are_deterministic_and_32_bytes(self):
        self.assertEqual(len(bytes.fromhex(settings.fixture_key_hex("screenshot-key"))), 32)
        self.assertEqual(settings.fixture_key_hex("chat-key"), settings.fixture_key_hex("chat-key"))

    def test_committed_versions_are_the_fixture_folders_in_release_order(self):
        versions = settings.committed_versions()
        folders = {path.name for path in (SOURCE / "LokalBotTests/Fixtures/upgrade").iterdir() if path.is_dir()}
        self.assertEqual(set(versions), folders)
        self.assertEqual(versions, sorted(versions, key=settings._tuple))
        self.assertEqual(versions[0], "0.6.2")
        self.assertLess(versions.index("0.10.9"), versions.index("0.10.10"))

    def test_plan_builds_the_requested_release_or_the_committed_fixtures(self):
        newest = settings.committed_versions()[-1]
        self.assertEqual(settings.plan("push", ["v0.11.2"]), ["0.11.2"])
        self.assertEqual(settings.plan("workflow_dispatch", ["0.10.9", "0.11.1"]), ["0.10.9", "0.11.1"])
        self.assertEqual(settings.plan("workflow_dispatch", []), settings.committed_versions())
        self.assertEqual(settings.plan("pull_request", []), [newest])

    def test_plan_refuses_anything_but_a_stable_version(self):
        for value in ["v1.0.0-beta", "0.11", "0.11.2; rm -rf /", ""]:
            with self.subTest(value=value):
                with self.assertRaises(ValueError):
                    settings.plan("workflow_dispatch", [value])

    def test_workflow_takes_its_matrix_from_the_plan(self):
        workflow = (SOURCE / ".github/workflows/upgrade-fixtures.yml").read_text()
        self.assertIn("version: ${{ fromJSON(needs.plan.outputs.versions) }}", workflow)
        self.assertNotIn('version: ["', workflow)

    def test_release_builds_its_own_fixture_after_publishing(self):
        release = (SOURCE / ".github/workflows/release.yml").read_text()
        job = release.split("\n  upgrade-fixture:\n", 1)[1].split("\n\n", 1)[0]
        self.assertIn("needs: release", job)
        self.assertIn("uses: ./.github/workflows/upgrade-fixtures.yml", job)
        self.assertIn("tag: ${{ github.ref_name }}", job)

    def test_generator_opens_new_releases_without_gated_headless_search(self):
        generator = (SOURCE / "Scripts/test/upgrade-fixtures/generate.sh").read_text()
        self.assertIn("--export-diagnostics", generator)
        self.assertIn("lokalbot-cli", generator)
        self.assertIn("--exclude .instance.lock", generator)

    def test_release_build_excludes_test_only_headless_flags(self):
        def strip_blocks(text, markers):
            out, depth, skipping = [], 0, False
            for line in text.splitlines():
                stripped = line.strip()
                if not skipping and stripped in {f"#if {m}" for m in markers}:
                    skipping = True
                    depth = 1
                elif skipping and stripped.startswith("#if "):
                    depth += 1
                elif skipping and stripped == "#endif":
                    depth -= 1
                    if depth == 0:
                        skipping = False
                elif not skipping:
                    out.append(line)
            return "\n".join(out)

        headless_release = strip_blocks(
            (SOURCE / "LokalBot/HeadlessCommands.swift").read_text(),
            {"LOKALBOT_TEST_HOOKS", "DEBUG"},
        )
        for flag in (
            "--chat", "--agent", "--search", "--record", "--shot-test",
            "--digest", "--dream", "--agent-sessions", "--process",
            "--set-boundaries", "--search-screen", "--record-capture",
        ):
            self.assertNotIn(f'"{flag}"', headless_release, f"{flag} must be excluded from Release")
        policy_release = strip_blocks(
            (SOURCE / "LokalBot/Agent/AgentApprovalPolicy.swift").read_text(),
            {"LOKALBOT_TEST_HOOKS", "DEBUG"},
        )
        self.assertNotIn("approveWorkspaceFileChangesForAutomation", policy_release)


if __name__ == "__main__":
    unittest.main()
