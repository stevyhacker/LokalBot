import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


SCRIPT = Path(__file__).resolve().parents[1] / "ci/capture-linux-pages.sh"


class CaptureGroupsTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.script = shutil.copy(SCRIPT, self.root)
        self.app = self.executable("seed", """
test "$1" = --seed-demo
mkdir "$LOKALBOT_STORAGE_ROOT"
echo '{"seeded":true}' > "$LOKALBOT_STORAGE_ROOT/settings.json"
""")
        self.executable("capture-linux.sh", """
test "$CAPTURE_DISPLAY" = auto
test "$CAPTURE_WAIT" = 10
test "$TMPDIR" = "$XDG_RUNTIME_DIR"
test "$2" = "$TMPDIR/library"
grep -q seeded "$2/settings.json"
if [ -n "${CAPTURE_SUFFIX:-}" ]; then
  grep -q dark "$2/settings.json"
else
  ! grep -q dark "$2/settings.json" || exit 1
fi
out="$3"
shift 3
printf '%s\\n' "$TMPDIR" >> "$out/directories"
for page in "$@"; do
  echo "$page${CAPTURE_SUFFIX:-}" >> "$out/pages"
  if [ "$page" = "${FAIL_PAGE:-}" ]; then exit 1; fi
done
""")

    def executable(self, name, body):
        path = self.root / name
        path.write_text("#!/usr/bin/env bash\nset -eu\n" + body)
        path.chmod(0o700)
        return path

    def capture(self, fail_page=""):
        return subprocess.run(
            [self.script, self.app, self.root],
            env=dict(os.environ, FAIL_PAGE=fail_page, CAPTURE_SUFFIX=""),
            timeout=10,
        )

    def test_isolated_groups_cover_every_page_once(self):
        self.assertEqual(self.capture().returncode, 0)
        directories = (self.root / "directories").read_text().splitlines()
        self.assertEqual(len(set(directories)), 4)
        self.assertFalse(any(Path(d).exists() for d in directories))
        self.assertCountEqual(
            (self.root / "pages").read_text().splitlines(),
            "today actions meetings timeline people projects ask agent quick-recall settings "
            "settings-models settings-files settings-devices settings-personal-context "
            "today-dark meetings-dark ask-dark".split(),
        )

    def test_one_failed_group_fails_the_job_and_waits_for_the_rest(self):
        self.assertNotEqual(self.capture("actions").returncode, 0)
        pages = (self.root / "pages").read_text().splitlines()
        self.assertIn("ask-dark", pages)
        self.assertIn("settings-personal-context", pages)
        self.assertIn("quick-recall", pages)
