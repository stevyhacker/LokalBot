#!/usr/bin/env python3
"""Decide whether a pull request needs the UI suite, and flag oversized PRs.

Every pull request runs ui-tests.yml so its aggregate `XCUITest (macOS)` check
always reports. Changes that cannot affect the app or its UI tests skip the
expensive jobs and pass the aggregate gate. So do draft pull requests: the
suite runs when one is marked ready for review (`ready_for_review`), and that
run's pending check blocks merging until it passes. Drafts cannot be merged.
"""
import fnmatch
import os
from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
INFER_BUILD_SCRIPT = ROOT / "Scripts/build/build-infer-xcframework.sh"


def infer_crate_patterns(script_path=INFER_BUILD_SCRIPT):
    text = Path(script_path).read_text(encoding="utf-8")
    match = re.search(r"for\s+crate\s+in\s+([^;\n]+);\s*do", text)
    if not match:
        raise RuntimeError(f"Could not find infer crate list in {script_path}")
    crates = match.group(1).split()
    if not crates:
        raise RuntimeError(f"Empty infer crate list in {script_path}")
    return [f"LinuxWindows/crates/{crate}/**" for crate in crates]


UI_PATTERNS = [
    "LokalBot/**", "LokalBotUITests/**", "CLI/**", "project.yml", "Scripts/test/ui-tests.sh",
    "LokalBot.xcodeproj/project.xcworkspace/xcshareddata/swiftpm/Package.resolved",
    "Scripts/ci/**", "Scripts/build/**",
    "LinuxWindows/Cargo.toml", "LinuxWindows/Cargo.lock", "LinuxWindows/rust-toolchain.toml",
    "LinuxWindows/crates/lokalbot-sync/**", "LinuxWindows/crates/lokalbot-retrieval/**", ".github/actions/lokalbot-sync/**",
    *infer_crate_patterns(), ".github/actions/lokalbot-infer/**",
    "LinuxWindows/crates/lokalbot-tinyasr-ffi/**", ".github/actions/lokalbot-tinyasr/**",
    "LokalBotTests/Fixtures/stub-openai.ts",
    ".agents/skills/lokalbot-cli/SKILL.md",
    "LICENSE", "PRIVACY.md", "THIRD_PARTY_NOTICES.md", "LICENSES/**",
    ".github/workflows/ui-tests.yml",
]
SIZE_WARNING_FILES = 60


def matches(path, pattern):
    if pattern.endswith("/**"):
        return path.startswith(pattern[:-2])
    return fnmatch.fnmatchcase(path, pattern)


def relevant(paths):
    if not paths:
        return True
    return any(matches(path, pattern) for path in paths for pattern in UI_PATTERNS)


def size_warning(paths):
    if len(paths) <= SIZE_WARNING_FILES:
        return None
    return (f"::warning::This PR touches {len(paths)} files (over {SIZE_WARNING_FILES}). "
            "Consider splitting it into smaller pull requests.")


def changed_paths(base, head, cwd=None):
    output = subprocess.check_output(["git", "diff", "--no-renames", "--name-only", "-z", f"{base}...{head}", "--"],
                                     cwd=cwd)
    return [os.fsdecode(path) for path in output.split(b"\0") if path]


def write_output(value):
    line = f"relevant={'true' if value else 'false'}\n"
    target = os.environ.get("GITHUB_OUTPUT")
    if target:
        with open(target, "a", encoding="utf-8") as stream:
            stream.write(line)
    print(line, end="")


def main(argv):
    if os.environ.get("GITHUB_EVENT_NAME") != "pull_request":
        write_output(True)
        return 0
    if os.environ.get("PULL_REQUEST_DRAFT") == "true":
        print("Draft pull request: the UI suite runs when it is marked ready for review.")
        write_output(False)
        return 0
    paths = changed_paths(argv[1], argv[2])
    warning = size_warning(paths)
    if warning:
        print(warning)
    write_output(relevant(paths))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
