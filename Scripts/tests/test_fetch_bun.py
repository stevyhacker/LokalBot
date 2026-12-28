"""fetch-bun.sh must keep finding the pins AgentRuntimeManifest trusts."""
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import textwrap
import unittest
import zipfile

ROOT = Path(__file__).resolve().parents[2]


class FetchBunPinTests(unittest.TestCase):
    def test_pins_are_parsed_from_the_runtime_manifest(self):
        output = subprocess.check_output(["bash", str(ROOT / "Scripts/ci/fetch-bun.sh"), "--print-pins"], text=True)
        version, zip_sha, bin_sha = output.split()
        source = (ROOT / "LokalBot/Agent/AgentRuntime.swift").read_text()
        self.assertIn(f'static let bunVersion = "{version}"', source)
        self.assertRegex(zip_sha, r"^[0-9a-f]{64}$")
        self.assertRegex(bin_sha, r"^[0-9a-f]{64}$")
        self.assertIn(zip_sha, source)
        self.assertIn(bin_sha, source)


class BuildBunTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.bin = self.root / "runner tools"
        self.bin.mkdir()
        for tool in ("awk", "bash", "cp", "dirname", "install", "mkdir", "rm", "sed", "shasum", "tail", "unzip"):
            (self.bin / tool).symlink_to(shutil.which(tool))
        self.bun = self.bin / "bun"
        self.bun.touch(mode=0o755)
        self.curl = self.bin / "curl"
        self.curl.write_text("#!/bin/bash\nexit 22\n")
        self.curl.chmod(0o755)
        (self.root / "Scripts/ci").mkdir(parents=True)
        shutil.copy(ROOT / "Scripts/ci/fetch-bun.sh", self.root / "Scripts/ci")
        self.manifest = self.root / "LokalBot/Agent/AgentRuntime.swift"
        self.manifest.parent.mkdir(parents=True)
        shutil.copy(ROOT / "LokalBot/Agent/AgentRuntime.swift", self.manifest)
        self.env = self.root / "env"
        self.env.touch()

    def run_step(self, script=None):
        if script is None:
            workflow = (ROOT / ".github/workflows/build.yml").read_text()
            step = workflow.split("        id: bun\n", 1)[1].split("      - name:", 1)[0]
            script = textwrap.dedent(step.split("        run: |\n", 1)[1])
        return subprocess.run(["bash", "-eo", "pipefail", "-c", script], cwd=self.root, text=True,
                              env=dict(os.environ, PATH=str(self.bin), GITHUB_ENV=str(self.env)), capture_output=True)

    def serve_archive(self, binary=b"pinned bun"):
        archive = self.root / "fixture.zip"
        with zipfile.ZipFile(archive, "w") as fixture:
            fixture.writestr("bun-darwin-aarch64/bun", binary)
        _, zip_sha, bin_sha = self.run_step("bash Scripts/ci/fetch-bun.sh --print-pins").stdout.split()
        source = self.manifest.read_text().replace(zip_sha, hashlib.sha256(archive.read_bytes()).hexdigest())
        self.manifest.write_text(source.replace(bin_sha, hashlib.sha256(b"pinned bun").hexdigest()))
        self.curl.write_text('#!/bin/bash\nset -eu\nwhile [[ "$1" != -o ]]; do shift; done\ncp fixture.zip "$2"\n')

    def test_build_prefers_the_verified_download(self):
        self.serve_archive()
        result = self.run_step()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn("::warning::", result.stderr)
        self.assertEqual(self.env.read_text(), f"TEST_RUNNER_LOKALBOT_TEST_BUN={self.root}/.build/bun/bun\n")

    def test_build_exports_installed_bun_when_download_fails(self):
        result = self.run_step()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("::warning::", result.stderr)
        self.assertEqual(self.env.read_text(), f"TEST_RUNNER_LOKALBOT_TEST_BUN={self.bun}\n")

    def test_download_failure_without_an_executable_stops_build(self):
        self.bun.chmod(0o644)
        self.assertNotEqual(self.run_step().returncode, 0)
        self.assertEqual(self.env.read_text(), "")

    def test_neither_checksum_failure_can_fall_back_to_path(self):
        for corrupt in ("binary", "archive"):
            with self.subTest(corrupt=corrupt):
                self.serve_archive(binary=b"wrong bun")
                if corrupt == "archive":
                    (self.root / "fixture.zip").write_bytes(b"corrupt")
                result = self.run_step()
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("checksum", result.stderr)
                self.assertEqual(self.env.read_text(), "")

    def test_other_callers_still_require_the_download(self):
        result = self.run_step("bash Scripts/ci/fetch-bun.sh")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(result.stdout, "")


if __name__ == "__main__":
    unittest.main()
