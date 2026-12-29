import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]


class UnitRunnerTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = root = Path(temp.name)
        for folder in ["Scripts/test", "Scripts/build", "Scripts/ci", "LokalBotBenchmarks"]:
            (root / folder).mkdir(parents=True)
        shutil.copyfile(ROOT / "Scripts/test/unit-tests.sh", root / "Scripts/test/unit-tests.sh")
        (root / "LokalBotBenchmarks/SpeedTests.swift").touch()
        for name in ("sync", "infer", "tinyasr"):
            self.stub(f"Scripts/build/build-{name}-xcframework.sh", f"echo {name} >> calls")
        self.stub("xcodebuild", """
echo xcodebuild >> calls
printf '%s\\n' "$@" > args
while [ "$1" != -resultBundlePath ]; do shift; done
mkdir "$2"
exit "${BUILD_STATUS:-0}"
""")
        (root / "Scripts/ci/unit-skips.py").write_text(
            'import os\nopen("calls", "a").write("skips\\n")\nraise SystemExit(int(os.getenv("SKIP_STATUS", "0")))\n'
        )

    def stub(self, name, body):
        path = self.root / name
        path.write_text("#!/bin/sh\nset -eu\n" + body + "\n")
        path.chmod(0o755)

    def runner(self, *filters, **env):
        return subprocess.run(["bash", "Scripts/test/unit-tests.sh", *filters], cwd=self.root,
                              env=dict(os.environ, PATH=f"{self.root}:{os.environ['PATH']}", **env),
                              capture_output=True, text=True)

    def lines(self, name):
        return (self.root / name).read_text().splitlines()

    def test_classes_and_methods_share_one_build_and_skip_check(self):
        self.assertEqual(self.runner("FirstTests", "LokalBotTests/SecondTests/testExample").returncode, 0)
        self.assertEqual(self.lines("calls"), ["sync", "infer", "tinyasr", "xcodebuild", "skips"])
        args = self.lines("args")
        self.assertIn("-skip-testing:LokalBotUITests", args)
        self.assertIn("-only-testing:LokalBotTests/FirstTests", args)
        self.assertIn("-only-testing:LokalBotTests/SecondTests/testExample", args)

    def test_no_filter_still_runs_only_unit_tests(self):
        self.assertEqual(self.runner().returncode, 0)
        self.assertIn("-skip-testing:LokalBotBenchmarks", self.lines("args"))
        self.assertIn("-skip-testing:LokalBotUITests", self.lines("args"))
        self.assertIn("skips", self.lines("calls"))

    def test_benchmarks_keep_their_own_bundle(self):
        self.assertEqual(self.runner("SpeedTests", "LokalBotBenchmarks/MoreTests").returncode, 0)
        self.assertIn("-only-testing:LokalBotBenchmarks/SpeedTests", self.lines("args"))
        self.assertIn("-only-testing:LokalBotBenchmarks/MoreTests", self.lines("args"))
        self.assertNotIn("skips", self.lines("calls"))

    def test_mixed_bundles_and_invalid_filters_stop_before_building(self):
        for invalid in ["SpeedTests", "LokalBotUITests/SmokeTests", "", "--derived-data-path"]:
            self.assertEqual(self.runner("FirstTests", invalid).returncode, 2)
        self.assertFalse((self.root / "calls").exists())

    def test_build_failure_takes_precedence_over_skip_failure(self):
        self.assertEqual(self.runner("FirstTests", "SecondTests", SKIP_STATUS="1").returncode, 1)
        self.assertEqual(self.runner("FirstTests", "SecondTests", SKIP_STATUS="1", BUILD_STATUS="65").returncode, 65)
