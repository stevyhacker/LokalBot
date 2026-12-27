#!/usr/bin/env python3
"""Compare pinned speech models with their GitHub releases and Hugging Face revisions.

The pins exist so a replaced asset can't silently change an installed model, which
also means a replaced or missing upstream file stops downloads for everyone. Most
sherpa-onnx speech models pin commit-addressed files on csukuangfj's Hugging Face
repos; Silero VAD and Kokoro still pin GitHub release assets. This runs nightly so
any drift or disappeared revision is caught before users hit it.

    check-model-pins.py [--report drift.md]
"""

import argparse
from collections import defaultdict
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys
from typing import NamedTuple
import urllib.error
import urllib.request

ROOT = Path(__file__).resolve().parents[2]
KOKORO = "LokalBot/Engines/KokoroSpeechEngine.swift"
ONNX = "LokalBot/Engines/OnnxTranscriptionEngine.swift"
SWIFT_TINYASR = "LokalBot/Engines/TinyASREngine.swift"
RUST = "LinuxWindows/crates/lokalbot-speech/src/models.rs"
RUST_TINYASR = "LinuxWindows/crates/lokalbot-speech/src/tinyasr_catalog.rs"
RELEASE_URL = re.compile(
    r"https://github\.com/([\w.-]+/[\w.-]+)/releases/download/([^/\"]+)/([^\"]+)"
)
HF_URL = re.compile(
    r"https://huggingface\.co/([\w.-]+/[\w.-]+)/resolve/([0-9a-f]{40})/([^\"]+)"
)


class Pin(NamedTuple):
    source: str
    url: str
    size: int
    sha256: str

    @property
    def release(self):
        match = RELEASE_URL.fullmatch(self.url)
        if not match:
            return None
        repository, tag, _ = match.groups()
        return repository, tag

    @property
    def hf(self):
        match = HF_URL.fullmatch(self.url)
        if not match:
            return None
        repository, revision, path = match.groups()
        return repository, revision, path

    @property
    def asset(self):
        if self.hf:
            repository, _, path = self.hf
            return f"{repository}/{path}"
        return self.url.rsplit("/", 1)[1]


def number(text):
    return int(text.replace("_", ""))


def swift_cases(source, name):
    """The `case .x: value` lines of one computed property."""
    body = re.search(rf"var {name}: [^{{]+ \{{(.*?)\n        \}}", source, re.S)[1]
    return dict(re.findall(r'case \.(\w+): "?([^"\n]+)"?', body))


def swift_case_blocks(source, name):
    """The body of each `case .x:` inside a Swift switch computed property."""
    body = re.search(rf"var {name}: [^{{]+ \{{(.*?)\n        \}}", source, re.S)[1]
    matches = list(re.finditer(r"case \.(\w+):", body))
    blocks = {}
    for index, match in enumerate(matches):
        end = matches[index + 1].start() if index + 1 < len(matches) else len(body)
        blocks[match[1]] = body[match.end():end]
    return blocks


def kokoro_pins(source):
    return [Pin(
        KOKORO,
        re.search(r'archiveURL = URL\(\s*string: "([^"]+)"', source)[1],
        number(re.search(r"archiveBytes: Int64 = ([\d_]+)", source)[1]),
        re.search(r'archiveSHA256 = "([0-9a-f]{64})"', source)[1],
    )]


def onnx_pins(source):
    repo_template = re.search(r'var repository: String \{\s*"([^"]+)\\\(folderName\)"', source)
    folders = swift_cases(source, "folderName")
    revisions = swift_cases(source, "revision")
    file_blocks = swift_case_blocks(source, "pinnedFiles")
    pins = []
    for case, folder in folders.items():
        repo = f"{repo_template[1]}{folder}"
        revision = revisions[case]
        for name, size, digest in re.findall(
            r'PinnedFile\(\s*name:\s*"([^"]+)",\s*bytes:\s*([\d_]+),\s*sha256:\s*"([0-9a-f]{64})"',
            file_blocks[case],
            re.S,
        ):
            url = f"https://huggingface.co/{repo}/resolve/{revision}/{name}"
            pins.append(Pin(ONNX, url, number(size), digest))
    return pins


def tinyasr_swift_pins(source):
    repo = re.search(r'static let repository = "([^"]+)"', source)[1]
    revision = re.search(r'static let revision = "([0-9a-f]{40})"', source)[1]
    pins = []
    for name, size, digest in re.findall(
        r'PinnedFile\(\s*name:\s*"([^"]+)",\s*bytes:\s*([\d_]+),\s*sha256:\s*"([0-9a-f]{64})"',
        source,
        re.S,
    ):
        url = f"https://huggingface.co/{repo}/resolve/{revision}/{name}"
        pins.append(Pin(SWIFT_TINYASR, url, number(size), digest))
    return pins


def rust_pins(source, source_path=RUST):
    constants = dict(re.findall(r'const (\w+): &str =\s*"([0-9a-f]{64})"', source))
    pins = []
    for url, digest, size in re.findall(
        r'url: "([^"]+)",\s*sha256: ("[0-9a-f]{64}"|\w+),\s*size: ([\d_]+)', source
    ):
        if RELEASE_URL.fullmatch(url):
            pins.append(Pin(source_path, url, number(size), constants.get(digest, digest.strip('"'))))
    for repo, revision, files_body in re.findall(
        r'HuggingFaceFiles\s*\{\s*repo:\s*"([^"]+)",\s*revision:\s*"([0-9a-f]{40})",\s*files:\s*&\[(.*?)\],\s*\}',
        source,
        re.S,
    ):
        for path, size, digest in re.findall(
            r'PinnedFile\s*\{\s*path:\s*"([^"]+)",\s*size:\s*([\d_]+),\s*sha256:\s*("[0-9a-f]{64}"|\w+),?\s*\}',
            files_body,
            re.S,
        ):
            url = f"https://huggingface.co/{repo}/resolve/{revision}/{path}"
            pins.append(Pin(source_path, url, number(size), constants.get(digest, digest.strip('"'))))
    return pins


def all_pins(root=ROOT):
    return (
        kokoro_pins((root / KOKORO).read_text())
        + onnx_pins((root / ONNX).read_text())
        + tinyasr_swift_pins((root / SWIFT_TINYASR).read_text())
        + rust_pins((root / RUST).read_text())
        + rust_pins((root / RUST_TINYASR).read_text(), source_path=RUST_TINYASR)
    )


def disagreements(pins):
    """Both apps pin some models. Their pins for one URL have to match."""
    by_url = defaultdict(set)
    for pin in pins:
        by_url[pin.url].add((pin.size, pin.sha256))
    return [
        f"`{url.rsplit('/', 1)[1]}`: {' and '.join(sorted(pin.source for pin in pins if pin.url == url))} pin different files."
        for url, values in sorted(by_url.items())
        if len(values) > 1
    ]


def compare(pin, asset):
    """What's wrong with one GitHub release pin, given its release asset, or None."""
    where = f"`{pin.asset}` ({pin.source})"
    if asset is None:
        return f"{where}: upstream no longer has this asset."
    problems = []
    if asset["size"] != pin.size:
        problems.append(f"{pin.size} bytes pinned, {asset['size']} served")
    digest = (asset.get("digest") or "").removeprefix("sha256:")
    if digest and digest != pin.sha256:
        problems.append(f"SHA-256 {pin.sha256} pinned, {digest} served")
    if not problems:
        return None
    return f"{where}: {'; '.join(problems)}. Updated {asset.get('updated_at', 'at an unknown time')}."


def compare_hf(pin, entry, fetch_bytes=None):
    """What's wrong with one Hugging Face pin, given its tree entry, or None."""
    where = f"`{pin.asset}` ({pin.source})"
    if entry is None:
        return f"{where}: upstream no longer has this file at the pinned revision."
    problems = []
    if entry.get("size") != pin.size:
        problems.append(f"{pin.size} bytes pinned, {entry.get('size')} served")
    lfs = entry.get("lfs") or {}
    digest = lfs.get("oid")
    if digest:
        if digest != pin.sha256:
            problems.append(f"SHA-256 {pin.sha256} pinned, {digest} served")
    elif fetch_bytes is not None:
        actual = hashlib.sha256(fetch_bytes(pin.url)).hexdigest()
        if actual != pin.sha256:
            problems.append(f"SHA-256 {pin.sha256} pinned, {actual} served")
    if not problems:
        return None
    return f"{where}: {'; '.join(problems)}."


def fetch_assets(repository, tag):
    """Every asset in a release. A release's own `assets` list can be cut short."""
    run = lambda path, *flags: subprocess.run(
        ["gh", "api", *flags, path], check=True, capture_output=True, text=True
    ).stdout
    release = json.loads(run(f"repos/{repository}/releases/tags/{tag}"))
    pages = run(f"repos/{repository}/releases/{release['id']}/assets?per_page=100", "--paginate", "--slurp")
    return {asset["name"]: asset for page in json.loads(pages) for asset in page}


def fetch_hf_tree(repository, revision):
    """Every file in a pinned Hugging Face revision."""
    url = f"https://huggingface.co/api/models/{repository}/tree/{revision}?recursive=true"
    request = urllib.request.Request(url, headers={"User-Agent": "LokalBot-CI"})
    try:
        with urllib.request.urlopen(request, timeout=30) as response:
            entries = json.loads(response.read().decode("utf-8"))
    except urllib.error.HTTPError as error:
        if error.code in (401, 404):
            return {}
        raise
    return {entry["path"]: entry for entry in entries if entry.get("type") == "file"}


def fetch_url_bytes(url):
    request = urllib.request.Request(url, headers={"User-Agent": "LokalBot-CI"})
    with urllib.request.urlopen(request, timeout=30) as response:
        return response.read()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--report", type=Path)
    args = parser.parse_args()

    pins = all_pins()
    problems = disagreements(pins)
    releases = {}
    hf_trees = {}
    unverified = []
    for pin in pins:
        if pin.release is not None:
            if pin.release not in releases:
                releases[pin.release] = fetch_assets(*pin.release)
            asset = releases[pin.release].get(pin.asset)
            problem = compare(pin, asset)
            if problem:
                problems.append(problem)
            elif not asset.get("digest"):
                unverified.append(pin.asset)
        elif pin.hf is not None:
            repository, revision, path = pin.hf
            key = (repository, revision)
            if key not in hf_trees:
                hf_trees[key] = fetch_hf_tree(repository, revision)
            problem = compare_hf(pin, hf_trees[key].get(path), fetch_bytes=fetch_url_bytes)
            if problem:
                problems.append(problem)
        else:
            problems.append(f"`{pin.url}` ({pin.source}): unsupported pin URL.")
    problems = [problem for problem in problems if problem]

    if not problems:
        print(f"All {len(pins)} pins match upstream.")
        if unverified:
            print(f"Upstream publishes no digest for these, so only their size was compared: {', '.join(unverified)}")
        return 0
    report = "\n".join(
        ["A pinned model no longer matches its upstream source. Its download fails until the pin moves.",
         "Review what changed in the asset before updating the pin.", ""]
        + [f"- {problem}" for problem in problems]
    )
    print(report, file=sys.stderr)
    if args.report:
        args.report.write_text(report + "\n")
    return 1


if __name__ == "__main__":
    sys.exit(main())
