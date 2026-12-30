"""Static regression checks for the release signing-authority boundary."""

import json
from pathlib import Path
import re
import unittest
import xml.etree.ElementTree as ET


ROOT = Path(__file__).resolve().parents[2]
WORKFLOW = (ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")
WINDOWS_SIGN = (ROOT / ".github/workflows/windows-sign.yml").read_text(encoding="utf-8")


def step(name: str) -> str:
    marker = f"      - name: {name}\n"
    start = WORKFLOW.index(marker)
    end = WORKFLOW.find("\n      - name: ", start + len(marker))
    return WORKFLOW[start:end if end >= 0 else None]


class ReleaseSigningBoundaryTests(unittest.TestCase):
    def test_build_and_native_validation_finish_before_developer_id_import(self):
        archive = step("Archive release payload without Developer ID authority")
        signing = step("Export and seal app with short-lived Developer ID authority")
        self.assertLess(WORKFLOW.index("Build lokalbot-infer"), WORKFLOW.index(signing))
        self.assertLess(WORKFLOW.index("Build lokalbot-tinyasr"), WORKFLOW.index(signing))
        self.assertLess(WORKFLOW.index("Fetch llama.cpp vendor"), WORKFLOW.index(signing))
        self.assertLess(WORKFLOW.index("Fetch sherpa-onnx vendor"), WORKFLOW.index(signing))
        self.assertLess(WORKFLOW.index("Resolve Swift packages before unlocking signing authority"),
                        WORKFLOW.index(signing))
        self.assertLess(WORKFLOW.index(archive), WORKFLOW.index(signing))
        self.assertIn('CODE_SIGN_IDENTITY="-"', archive)
        self.assertNotIn("MACOS_CERTIFICATE", archive)
        self.assertNotIn("Developer ID Application", archive)

    def test_app_keychain_is_destroyed_before_validation_or_other_tools(self):
        signing = step("Export and seal app with short-lived Developer ID authority")
        self.assertIn("xcodebuild -exportArchive", signing)
        self.assertNotIn("fetch-sherpa", signing)
        self.assertNotIn("fetch-llama", signing)
        inferd_sign = signing.index("Contents/Helpers/lokalbot-inferd")
        final_sign = signing.rindex("build/export/LokalBot.app")
        cleanup = signing.rindex("cleanup_signing_authority")
        self.assertLess(inferd_sign, final_sign)
        self.assertGreater(cleanup, final_sign)
        verify = WORKFLOW.index("      - name: Verify exported signatures and secure timestamps")
        self.assertGreater(verify, WORKFLOW.index(signing) + cleanup)

    def test_release_cli_keeps_its_signed_identity_across_builds(self):
        signing = step("Export and seal app with short-lived Developer ID authority")
        verify = step("Verify exported signatures and secure timestamps")
        cli = "build/export/LokalBot.app/Contents/Helpers/lokalbot-cli"
        identifier = "me.dotenv.LokalBot.cli"
        commands = re.sub(r"\\\n\s*", "", signing)
        sign_cli = (
            '/usr/bin/codesign --force --sign "$identity_hash" --keychain "$keychain" '
            f'--timestamp --options runtime --preserve-metadata=entitlements --identifier {identifier} {cli}'
        )
        self.assertIn(sign_cli, commands)
        self.assertLess(commands.index("xcodebuild -exportArchive"), commands.index(sign_cli))
        self.assertLess(commands.index(sign_cli), commands.index("--entitlements LokalBot/LokalBot.entitlements"))
        self.assertNotIn("steps.prepared.outputs.reused", verify)
        self.assertIn(f"cli={cli}", verify)
        self.assertIn(f"codesign --verify --strict -R='identifier \"{identifier}\"' \"$cli\"", verify)
        self.assertIn('codesign --display --verbose=2 "$cli" 2>&1 | grep -Fx "TeamIdentifier=$APPLE_TEAM_ID"', verify)

    def test_dmg_keychain_is_destroyed_before_notarization(self):
        signing = step("Sign, notarize + staple the DMG")
        signature = signing.index("--timestamp build/LokalBot.dmg")
        cleanup = signing.rindex("cleanup_signing_authority")
        verification = signing.index("codesign --verify")
        notarization = signing.index("notarytool submit")
        self.assertLess(signature, cleanup)
        self.assertLess(cleanup, verification)
        self.assertLess(cleanup, notarization)

    def test_signing_keychains_are_searchable_while_codesign_runs(self):
        for name, signature in (
            ("Export and seal app with short-lived Developer ID authority", "xcodebuild -exportArchive"),
            ("Sign, notarize + staple the DMG", "--timestamp build/LokalBot.dmg"),
        ):
            signing = step(name)
            searchable = signing.index('security list-keychains -d user -s "$keychain" login.keychain-db')
            self.assertLess(signing.index("security set-key-partition-list"), searchable, name)
            self.assertLess(searchable, signing.index(signature), name)
            self.assertIn("security list-keychains -d user -s login.keychain-db",
                          signing[signing.index("cleanup_signing_authority() {"):], name)

    def test_dmgbuild_install_uses_hashed_requirements_and_wheels_only(self):
        dmg_step = step("Build styled DMG")
        self.assertIn("--require-hashes", dmg_step)
        self.assertIn("--only-binary=:all:", dmg_step)
        self.assertIn("-r Scripts/release/dmgbuild-requirements.txt", dmg_step)
        self.assertNotIn("'dmgbuild==", dmg_step)
        req_text = (ROOT / "Scripts/release/dmgbuild-requirements.txt").read_text(encoding="utf-8")
        joined = re.sub(r"\\\n\s*", " ", req_text)
        entries = [line.strip() for line in joined.splitlines() if line.strip()]
        self.assertGreaterEqual(len(entries), 3)
        packages = set()
        for entry in entries:
            name_ver = entry.split()[0]
            self.assertIn("==", name_ver)
            packages.add(name_ver.split("==", 1)[0])
            hashes = re.findall(r"--hash=sha256:([0-9a-f]{64})", entry)
            self.assertTrue(hashes, entry)
        self.assertTrue({"dmgbuild", "ds-store", "mac-alias"}.issubset(packages))

    def test_sparkle_key_file_has_exit_trap_before_write(self):
        sparkle_step = step("Sparkle-sign + generate appcast")
        trap_idx = sparkle_step.index("""trap 'rm -f "$key_file"' EXIT""")
        write_idx = sparkle_step.index('printf \'%s\' "$SPARKLE_PRIVATE_KEY" > "$key_file"')
        self.assertLess(trap_idx, write_idx)

    def test_release_lint_and_nightly_permissions_and_checkouts(self):
        top_release = WORKFLOW.split("\njobs:\n", 1)[0]
        self.assertIn("permissions:\n  contents: read\n", top_release)
        self.assertNotIn("contents: write", top_release)
        release_job = WORKFLOW.split("\n  release:\n", 1)[1].split("\n    steps:\n", 1)[0]
        self.assertIn("      contents: write\n", release_job)
        self.assertIn("      actions: read\n", release_job)
        self.assertIn("      pull-requests: read\n", release_job)

        lint = (ROOT / ".github/workflows/lint.yml").read_text(encoding="utf-8")
        top_lint = lint.split("\njobs:\n", 1)[0]
        self.assertIn("permissions:\n  contents: read\n", top_lint)
        self.assertNotIn(": write", lint)

        for rel in (
            ".github/workflows/release.yml",
            ".github/workflows/lint.yml",
            ".github/workflows/windows-sign.yml",
            ".github/workflows/microsoft-store.yml",
            ".github/workflows/mcp-registry.yml",
        ):
            text = (ROOT / rel).read_text(encoding="utf-8")
            checkouts = re.split(r"(?m)^(?=[ \t]+- uses: actions/checkout@)", text)[1:]
            self.assertTrue(checkouts, rel)
            for block in checkouts:
                first_nl = block.find("\n")
                rest = block[first_nl + 1:] if first_nl >= 0 else ""
                chunk = re.split(r"(?m)^[ \t]+- (?:name|uses|id):|^[ \t]{2}[a-z0-9-]+:\s*$", rest, maxsplit=1)[0]
                self.assertIn("persist-credentials: false", chunk, f"{rel}: {block[:120]}")

        nightly = (ROOT / ".github/workflows/nightly.yml").read_text(encoding="utf-8")
        top_nightly = nightly.split("\njobs:\n", 1)[0]
        self.assertIn("permissions:\n  contents: read\n", top_nightly)
        self.assertNotIn("issues: write", top_nightly)
        jobs_text = nightly.split("\njobs:\n", 1)[1]
        job_blocks = re.split(r"(?m)^(?=\s{2}[a-z0-9-]+:\s*$)", jobs_text)
        write_jobs = set()
        for block in job_blocks:
            match = re.match(r"^\s{2}([a-z0-9-]+):\s*$", block.splitlines()[0]) if block.strip() else None
            if not match:
                continue
            name = match.group(1)
            header = block.split("\n    steps:\n", 1)[0]
            if "issues: write" in header:
                write_jobs.add(name)
                self.assertTrue(
                    "github.event_name == 'schedule'" in header
                    or "github.event_name != 'pull_request'" in header,
                    f"{name} grants issues: write without excluding pull_request",
                )
        self.assertEqual(
            write_jobs,
            {"build-failed", "model-drift-report", "day-in-the-life-real", "scale", "model-pins-failed"},
        )

    def test_mcpb_script_uses_integrity_locked_npm_ci_without_npx(self):
        script = (ROOT / "Scripts/release/build-mcpb.sh").read_text(encoding="utf-8")
        self.assertNotIn("npx ", script)
        self.assertIn("npm ci --ignore-scripts", script)
        self.assertIn("Scripts/release/mcpb/package-lock.json", script)
        lock = json.loads((ROOT / "Scripts/release/mcpb/package-lock.json").read_text(encoding="utf-8"))
        packages = lock["packages"]
        self.assertEqual(packages["node_modules/@anthropic-ai/mcpb"]["version"], "2.1.2")
        for pkg_path, meta in packages.items():
            if not pkg_path:
                continue
            self.assertTrue(meta.get("integrity", "").startswith("sha512-"), pkg_path)

    def test_rustup_actions_verify_pinned_installer_without_pipe_to_shell(self):
        for rel in (
            ".github/actions/lokalbot-infer/action.yml",
            ".github/actions/lokalbot-sync/action.yml",
            ".github/actions/lokalbot-tinyasr/action.yml",
        ):
            text = (ROOT / rel).read_text(encoding="utf-8")
            self.assertNotIn("sh.rustup.rs", text, rel)
            self.assertNotRegex(text, r"curl[^\n]*\|\s*sh\b", rel)
            self.assertIn("https://static.rust-lang.org/rustup/archive/", text, rel)
            self.assertIn("shasum -a 256 --check", text, rel)
            self.assertLess(text.index("shasum -a 256 --check"), text.index('chmod +x "$installer"'), rel)

    def test_windows_sign_leaves_time_for_work_outside_both_signpath_waits(self):
        sign = WINDOWS_SIGN.split("\n  sign:\n", 1)[1]
        minutes = int(re.search(r"^    timeout-minutes: (\d+)$", sign, re.M).group(1))
        waits = [int(t) for t in re.findall(r'wait-for-completion-timeout-in-seconds: "(\d+)"', sign)]
        self.assertEqual(waits, [1800, 1800])
        self.assertGreaterEqual(minutes * 60 - sum(waits), 30 * 60)

    def test_windows_sign_reserves_production_for_enabled_stable_tags(self):
        dispatch = WINDOWS_SIGN.split("  workflow_dispatch:\n", 1)[1].split("\npermissions:", 1)[0]
        self.assertIn("default: test-signing", dispatch)
        self.assertNotIn("release-signing", dispatch)
        sign = WINDOWS_SIGN.split("\n  sign:\n", 1)[1].split("    steps:", 1)[0]
        self.assertIn("inputs.signing_policy_slug == 'test-signing'", sign)
        self.assertIn("inputs.signing_policy_slug == 'release-signing'", sign)
        caller = WORKFLOW.split("\n  windows-sign:\n", 1)[1].split("\n\n", 1)[0]
        self.assertIn("github.event_name == 'push'", caller)
        self.assertIn("!contains(github.ref_name, '-')", caller)
        self.assertIn("vars.SIGNPATH_ENABLED == 'true'", caller)
        publish = WORKFLOW.split("\n  linux-windows-publish:\n", 1)[1].split("    steps:", 1)[0]
        self.assertIn("needs.windows-sign.result == 'success'", publish)
        self.assertIn("needs.windows-sign.result == 'skipped'", publish)
        self.assertIn("vars.SIGNPATH_ENABLED != 'true' || contains(github.ref_name, '-')", publish)

    def test_windows_sign_and_signpath_config_cover_lokalbot_inferd(self):
        expected = ("lokalbot.exe", "lokalbot-cli.exe", "lokalbot-inferd.exe")
        stage = WINDOWS_SIGN.split("- name: Stage unsigned LokalBot executables\n", 1)[1].split("- name: ", 1)[0]
        verify = WINDOWS_SIGN.split("- name: Verify signed executables, repack archive, and build installer\n", 1)[1].split("- name: ", 1)[0]
        for exe in expected:
            self.assertIn(f"'{exe}'", stage)
            self.assertIn(f"'{exe}'", verify)
        configs = ROOT / "LinuxWindows/packaging/windows/signpath"
        ns = {"sp": "http://signpath.io/artifact-configuration/v1"}
        for slug, rules in (
            ("windows-binaries", {exe: "LokalBot" for exe in expected}),
            ("windows-installer", {"LokalBot-*-windows-x86_64-setup.exe": None}),
        ):
            self.assertIn(f"artifact-configuration-slug: {slug}\n", WINDOWS_SIGN)
            tree = ET.parse(configs / f"{slug}.xml")
            files = tree.findall("sp:zip-file/sp:pe-file", ns)
            self.assertEqual({f.attrib["path"]: f.get("product-name") for f in files}, rules)
            for file in files:
                self.assertIsNotNone(file.find("sp:authenticode-sign", ns), file.attrib["path"])

    def test_aur_package_installs_and_checks_lokalbot_inferd(self):
        pkgbuild = (ROOT / "LinuxWindows/packaging/aur/lokalbot-bin/PKGBUILD").read_text(encoding="utf-8")
        srcinfo = (ROOT / "LinuxWindows/packaging/aur/lokalbot-bin/.SRCINFO").read_text(encoding="utf-8")
        check = (ROOT / "LinuxWindows/scripts/ci/check-aur-package.sh").read_text(encoding="utf-8")
        self.assertRegex(pkgbuild, r"install -Dm755[^\n]*\blokalbot\b[^\n]*\blokalbot-cli\b[^\n]*\blokalbot-inferd\b")
        pkgver = re.search(r"^pkgver=(.+)$", pkgbuild, re.M).group(1)
        sha = re.search(r"^sha256sums_x86_64=\('([0-9a-f]{64})'\)$", pkgbuild, re.M).group(1)
        self.assertIn(f"\tpkgver = {pkgver}\n", srcinfo)
        self.assertIn(f"\tsha256sums_x86_64 = {sha}\n", srcinfo)
        self.assertIn("test -x /usr/bin/lokalbot-inferd", check)
        self.assertIn("/usr/bin/lokalbot-inferd", check.split('echo "== libraries"', 1)[1])
        self.assertIn("lokalbot-inferd --help", check)


if __name__ == "__main__":
    unittest.main()
