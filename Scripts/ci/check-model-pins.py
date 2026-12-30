#!/usr/bin/env python3
"""Compare pinned models and runtimes with their GitHub releases and Hugging Face revisions.

The pins exist so a replaced asset can't silently change an installed model or runtime,
which also means a replaced or missing upstream file stops downloads for everyone.
This covers speech models, GGUF LLMs, embeddings, multimodal projectors, llama.cpp
release archives, and Bun runtime archives across macOS, Linux, and Windows. It runs
nightly so any drift or disappeared revision is caught before users hit it.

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
SWIFT_QWEN_ASR = "LokalBot/Engines/QwenLlamaASR.swift"
SWIFT_CATALOG = "LokalBot/Engines/ModelCatalog.swift"
SWIFT_EMBEDDING = "LokalBot/Services/Search/EmbeddingIndex.swift"
SWIFT_EMBEDDING_PROJECTOR = "LokalBot/Services/FileSearch/FileMediaEmbedderRuntime.swift"
SWIFT_AGENT_RUNTIME = "LokalBot/Agent/AgentRuntime.swift"
RUST = "LinuxWindows/crates/lokalbot-speech/src/models.rs"
RUST_TINYASR = "LinuxWindows/crates/lokalbot-speech/src/tinyasr_catalog.rs"
RUST_CATALOG = "LinuxWindows/crates/lokalbot-ai/src/catalog.rs"
RUST_LLAMA_RUNTIME = "LinuxWindows/crates/lokalbot-ai/src/runtime.rs"
RUST_LLAMA_CUDA_RUNTIME = "LinuxWindows/crates/lokalbot-ai/src/runtime/cuda.rs"
RUST_AGENT_RUNTIME = "LinuxWindows/crates/lokalbot-agent/src/manifest.rs"
SINGLE_RELEASE_REPOS = frozenset({"oven-sh/bun", "ggml-org/llama.cpp"})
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


def balanced_block(source, open_index, opener, closer):
    depth = 0
    index = open_index
    in_string = False
    escaped = False
    length = len(source)
    while index < length:
        char = source[index]
        if in_string:
            if escaped:
                escaped = False
            elif char == "\\":
                escaped = True
            elif char == '"':
                in_string = False
        else:
            if char == '"':
                in_string = True
            elif char == opener:
                depth += 1
            elif char == closer:
                depth -= 1
                if depth == 0:
                    return source[open_index + 1:index], index + 1
        index += 1
    raise ValueError(f"Unclosed {opener} at offset {open_index}")


def strip_nested(text):
    out = []
    depth = 0
    in_string = False
    escaped = False
    for char in text:
        if in_string:
            if depth == 0:
                out.append(char)
            if escaped:
                escaped = False
            elif char == "\\":
                escaped = True
            elif char == '"':
                in_string = False
        else:
            if char == '"':
                in_string = True
                if depth == 0:
                    out.append(char)
            elif char in "([{":
                depth += 1
            elif char in ")]}":
                depth = max(0, depth - 1)
            elif depth == 0:
                out.append(char)
    return "".join(out)


def split_top_level_args(body):
    args = []
    current = []
    depth = 0
    in_string = False
    escaped = False
    for char in body:
        if in_string:
            current.append(char)
            if escaped:
                escaped = False
            elif char == "\\":
                escaped = True
            elif char == '"':
                in_string = False
        else:
            if char == '"':
                in_string = True
                current.append(char)
            elif char in "([{":
                depth += 1
                current.append(char)
            elif char in ")]}":
                depth = max(0, depth - 1)
                current.append(char)
            elif char == "," and depth == 0:
                arg = "".join(current).strip()
                if arg:
                    args.append(arg)
                current = []
            else:
                current.append(char)
    tail = "".join(current).strip()
    if tail:
        args.append(tail)
    return args


def unquote(literal):
    match = re.fullmatch(r'"([^"]*)"', literal.strip())
    return match[1] if match else None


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
    repositories = swift_cases(source, "repository")
    folders = swift_cases(source, "folderName")
    revisions = swift_cases(source, "revision")
    file_blocks = swift_case_blocks(source, "pinnedFiles")
    pins = []
    for case, folder in folders.items():
        repo = repositories[case].replace(r"\(folderName)", folder)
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


def swift_qwen_asr_pins(source, source_path=SWIFT_QWEN_ASR):
    pins = []
    for match in re.finditer(r"\bWeights\s*\(", source):
        body, _ = balanced_block(source, match.end() - 1, "(", ")")
        repo = re.search(r'repository:\s*"([^"]+)"', body)
        revision = re.search(r'revision:\s*"([0-9a-f]{40})"', body)
        if not (repo and revision):
            continue
        for name, size, digest in re.findall(
            r'File\(\s*name:\s*"([^"]+)",\s*bytes:\s*([\d_]+),\s*sha256:\s*"([0-9a-f]{64})"',
            body,
            re.S,
        ):
            url = f"https://huggingface.co/{repo[1]}/resolve/{revision[1]}/{name}"
            pins.append(Pin(source_path, url, number(size), digest))
    return pins


def swift_catalog_pins(source, source_path=SWIFT_CATALOG):
    pins = []
    for match in re.finditer(r"\bVisionProjector\s*\(", source):
        body, _ = balanced_block(source, match.end() - 1, "(", ")")
        url = re.search(r'\burl:\s*"(https://[^"]+)"', body)
        digest = re.search(r'\bsha256:\s*"([0-9a-f]{64})"', body)
        size = re.search(r"\bsizeBytes:\s*([\d_]+)", body)
        if url and digest:
            pins.append(Pin(source_path, url[1], number(size[1]) if size else 0, digest[1]))

    for match in re.finditer(r"\bEntry\s*\(", source):
        body, _ = balanced_block(source, match.end() - 1, "(", ")")
        top = strip_nested(body)
        url = re.search(r'\burl:\s*"(https://[^"]+)"', top)
        digest = re.search(r'\bsha256:\s*"([0-9a-f]{64})"', top)
        if not (url and digest):
            continue
        size_match = re.search(r"\bsizeBytes:\s*([\d_]+)", top)
        extra_bytes = 0
        additional_match = re.search(r"\badditionalFiles:\s*\[", body)
        if additional_match:
            additional_body, _ = balanced_block(body, additional_match.end() - 1, "[", "]")
            for shard_match in re.finditer(r"\bFileShard\s*\(", additional_body):
                shard_body, _ = balanced_block(additional_body, shard_match.end() - 1, "(", ")")
                shard_url = re.search(r'\burl:\s*"(https://[^"]+)"', shard_body)
                shard_digest = re.search(r'\bsha256:\s*"([0-9a-f]{64})"', shard_body)
                shard_size = re.search(r"\bsizeBytes:\s*([\d_]+)", shard_body)
                if shard_url and shard_digest:
                    shard_bytes = number(shard_size[1]) if shard_size else 0
                    extra_bytes += shard_bytes
                    pins.append(Pin(source_path, shard_url[1], shard_bytes, shard_digest[1]))
        optional_match = re.search(r"\boptionalDraftFile:\s*FileShard\s*\(", body)
        if optional_match:
            optional_body, _ = balanced_block(body, optional_match.end() - 1, "(", ")")
            opt_url = re.search(r'\burl:\s*"(https://[^"]+)"', optional_body)
            opt_digest = re.search(r'\bsha256:\s*"([0-9a-f]{64})"', optional_body)
            opt_size = re.search(r"\bsizeBytes:\s*([\d_]+)", optional_body)
            if opt_url and opt_digest:
                pins.append(Pin(source_path, opt_url[1], number(opt_size[1]) if opt_size else 0, opt_digest[1]))
        primary_bytes = number(size_match[1]) - extra_bytes if size_match else 0
        pins.append(Pin(source_path, url[1], primary_bytes, digest[1]))
    return pins


def swift_embedding_pins(source, source_path=SWIFT_EMBEDDING):
    url = re.search(r'static let modelURL\s*=\s*"([^"]+)"', source, re.S)[1]
    size = number(re.search(r"static let modelBytes:\s*Int64\s*=\s*([\d_]+)", source)[1])
    digest = re.search(r'static let modelSHA256\s*=\s*"([0-9a-f]{64})"', source)[1]
    return [Pin(source_path, url, size, digest)]


def swift_embedding_projector_pins(source, source_path=SWIFT_EMBEDDING_PROJECTOR):
    file_name = re.search(r'static let projectorFile\s*=\s*"([^"]+)"', source)[1]
    prefix = re.search(r'static let projectorURL\s*=\s*URL\(\s*string:\s*"([^"]+)"', source, re.S)[1]
    size = number(re.search(r"static let projectorBytes:\s*Int64\s*=\s*([\d_]+)", source)[1])
    digest = re.search(r'static let projectorSHA256\s*=\s*"([0-9a-f]{64})"', source)[1]
    return [Pin(source_path, prefix + file_name, size, digest)]


def swift_agent_runtime_pins(source, source_path=SWIFT_AGENT_RUNTIME):
    bun_version = re.search(r'static let bunVersion\s*=\s*"([^"]+)"', source)[1]
    pins = []
    for match in re.finditer(r"\bAgentRuntimeArtifact\s*\(", source):
        body, _ = balanced_block(source, match.end() - 1, "(", ")")
        url_match = re.search(r'url:\s*URL\(\s*string:\s*"([^"]+)"', body, re.S)
        digest_match = re.search(r'sha256:\s*"([0-9a-f]{64})"', body)
        size_match = re.search(r"\b(?:sizeBytes|bytes|size):\s*([\d_]+)", body)
        if url_match and digest_match:
            url = url_match[1].replace(r"\(bunVersion)", bun_version)
            pins.append(Pin(source_path, url, number(size_match[1]) if size_match else 0, digest_match[1]))
    return pins


def parse_rust_text_call(args_body):
    args = split_top_level_args(args_body)
    if len(args) < 8:
        return None
    repo = unquote(args[2])
    revision = unquote(args[3])
    file_name = unquote(args[4])
    digest = unquote(args[7])
    if not (repo and revision and file_name and digest):
        return None
    if not re.fullmatch(r"[0-9a-f]{40}", revision) or not re.fullmatch(r"[0-9a-f]{64}", digest):
        return None
    size_match = re.fullmatch(r"[\d_]+", args[6].strip())
    if not size_match:
        return None
    return repo, revision, file_name, number(size_match[0]), digest


def rust_catalog_pins(source, source_path=RUST_CATALOG):
    prod = source.split("#[cfg(test)]", 1)[0]
    pins = []
    covered_spans = []

    for match in re.finditer(r"\bModelEntry\s*\{", prod):
        body, end_index = balanced_block(prod, match.end() - 1, "{", "}")
        spread = re.search(r"\.\.\s*text\s*\(", body)
        if not spread:
            continue
        covered_spans.append((match.start(), end_index))
        text_body, _ = balanced_block(body, spread.end() - 1, "(", ")")
        parsed = parse_rust_text_call(text_body)
        if not parsed:
            continue
        repo, revision, file_name, total_size, digest = parsed
        header = body[:spread.start()]
        custom_url_match = re.search(r'\bcustom_url:\s*Some\(\s*"([^"]+)"\s*,?\s*\)', header, re.S)
        extra_bytes = 0
        shards_match = re.search(r"\badditional_shards:\s*&\s*\[", header)
        if shards_match:
            shards_body, _ = balanced_block(header, shards_match.end() - 1, "[", "]")
            for shard_match in re.finditer(r"\bModelShard\s*\{", shards_body):
                shard_body, _ = balanced_block(shards_body, shard_match.end() - 1, "{", "}")
                shard_file = re.search(r'\bfile:\s*"([^"]+)"', shard_body)
                shard_size = re.search(r"\bsize_bytes:\s*([\d_]+)", shard_body)
                shard_digest = re.search(r'\bsha256:\s*"([0-9a-f]{64})"', shard_body)
                if shard_file and shard_size and shard_digest:
                    shard_bytes = number(shard_size[1])
                    extra_bytes += shard_bytes
                    shard_url = f"https://huggingface.co/{repo}/resolve/{revision}/{shard_file[1]}"
                    pins.append(Pin(source_path, shard_url, shard_bytes, shard_digest[1]))
        optional_match = re.search(r"\boptional_draft_file:\s*Some\(\s*OptionalModelFile\s*\{", header, re.S)
        if optional_match:
            opt_body, _ = balanced_block(header, optional_match.end() - 1, "{", "}")
            opt_repo = re.search(r'\brepo:\s*"([^"]+)"', opt_body)
            opt_rev = re.search(r'\brevision:\s*"([0-9a-f]{40})"', opt_body)
            opt_file = re.search(r'\bfile:\s*"([^"]+)"', opt_body)
            opt_size = re.search(r"\bsize_bytes:\s*([\d_]+)", opt_body)
            opt_digest = re.search(r'\bsha256:\s*"([0-9a-f]{64})"', opt_body)
            if opt_repo and opt_rev and opt_file and opt_size and opt_digest:
                opt_url = f"https://huggingface.co/{opt_repo[1]}/resolve/{opt_rev[1]}/{opt_file[1]}"
                pins.append(Pin(source_path, opt_url, number(opt_size[1]), opt_digest[1]))
        primary_url = custom_url_match[1] if custom_url_match else f"https://huggingface.co/{repo}/resolve/{revision}/{file_name}"
        pins.append(Pin(source_path, primary_url, total_size - extra_bytes, digest))

    for match in re.finditer(r"(?<!fn )(?<!\.\.)\btext\s*\(", prod):
        if any(start <= match.start() < end for start, end in covered_spans):
            continue
        text_body, _ = balanced_block(prod, match.end() - 1, "(", ")")
        parsed = parse_rust_text_call(text_body)
        if parsed:
            repo, revision, file_name, size, digest = parsed
            url = f"https://huggingface.co/{repo}/resolve/{revision}/{file_name}"
            pins.append(Pin(source_path, url, size, digest))
    return pins


def llama_build_tag(source):
    return re.search(r'pub const LLAMA_BUILD:\s*&str\s*=\s*"([^"]+)"', source)[1]


def rust_llama_runtime_pins(source, build_tag, source_path=RUST_LLAMA_RUNTIME):
    prod = source.split("#[cfg(test)]", 1)[0]
    pins = []
    for match in re.finditer(r"\bRuntimeAsset\s*\{", prod):
        body, _ = balanced_block(prod, match.end() - 1, "{", "}")
        name = re.search(r'\bname:\s*"([^"]+)"', body)
        size = re.search(r"\bsize:\s*([\d_]+)", body)
        digest = re.search(r'\bsha256:\s*"([0-9a-f]{64})"', body)
        if name and size and digest:
            url = f"https://github.com/ggml-org/llama.cpp/releases/download/{build_tag}/{name[1]}"
            pins.append(Pin(source_path, url, number(size[1]), digest[1]))
    return pins


def rust_agent_runtime_pins(source, source_path=RUST_AGENT_RUNTIME):
    prod = source.split("#[cfg(test)]", 1)[0]
    bun_version = re.search(r'pub const BUN_VERSION:\s*&str\s*=\s*"([^"]+)"', prod)[1]
    pins = []
    for match in re.finditer(r"\bmod platform\s*\{", prod):
        body, _ = balanced_block(prod, match.end() - 1, "{", "}")
        asset = re.search(r'pub const ASSET:\s*&str\s*=\s*"([^"]+)"', body)
        digest = re.search(r'pub const ARCHIVE_SHA256:\s*&str\s*=\s*"([0-9a-f]{64})"', body, re.S)
        size = re.search(r"pub const ARCHIVE_SIZE:\s*u64\s*=\s*([\d_]+)", body)
        if asset and digest:
            url = f"https://github.com/oven-sh/bun/releases/download/bun-v{bun_version}/{asset[1]}.zip"
            pins.append(Pin(source_path, url, number(size[1]) if size else 0, digest[1]))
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
    for match in re.finditer(r"\bLlamaWeights\s*\{", source):
        body, _ = balanced_block(source, match.end() - 1, "{", "}")
        repo = re.search(r'repo:\s*"([^"]+)"', body)
        revision = re.search(r'revision:\s*"([0-9a-f]{40})"', body)
        if not (repo and revision):
            continue
        for file_name, size, digest in re.findall(
            r'GgufFile\s*\{\s*file:\s*"([^"]+)",\s*size:\s*([\d_]+),\s*sha256:\s*("[0-9a-f]{64}"|\w+),?\s*\}',
            body,
            re.S,
        ):
            url = f"https://huggingface.co/{repo[1]}/resolve/{revision[1]}/{file_name}"
            pins.append(Pin(source_path, url, number(size), constants.get(digest, digest.strip('"'))))
    return pins


def all_pins(root=ROOT):
    runtime_source = (root / RUST_LLAMA_RUNTIME).read_text()
    build_tag = llama_build_tag(runtime_source)
    return (
        kokoro_pins((root / KOKORO).read_text())
        + onnx_pins((root / ONNX).read_text())
        + tinyasr_swift_pins((root / SWIFT_TINYASR).read_text())
        + swift_qwen_asr_pins((root / SWIFT_QWEN_ASR).read_text())
        + swift_catalog_pins((root / SWIFT_CATALOG).read_text())
        + swift_embedding_pins((root / SWIFT_EMBEDDING).read_text())
        + swift_embedding_projector_pins((root / SWIFT_EMBEDDING_PROJECTOR).read_text())
        + swift_agent_runtime_pins((root / SWIFT_AGENT_RUNTIME).read_text())
        + rust_pins((root / RUST).read_text())
        + rust_pins((root / RUST_TINYASR).read_text(), source_path=RUST_TINYASR)
        + rust_catalog_pins((root / RUST_CATALOG).read_text())
        + rust_llama_runtime_pins(runtime_source, build_tag)
        + rust_llama_runtime_pins(
            (root / RUST_LLAMA_CUDA_RUNTIME).read_text(),
            build_tag,
            source_path=RUST_LLAMA_CUDA_RUNTIME,
        )
        + rust_agent_runtime_pins((root / RUST_AGENT_RUNTIME).read_text())
    )


def disagreements(pins):
    """Both apps pin some models and runtimes. Their pins have to match."""
    problems = []

    by_url = defaultdict(list)
    for pin in pins:
        by_url[pin.url].append(pin)
    for url, group in sorted(by_url.items()):
        digests = {pin.sha256 for pin in group}
        sizes = {pin.size for pin in group if pin.size > 0}
        if len(digests) > 1 or len(sizes) > 1:
            sources = " and ".join(sorted({pin.source for pin in group}))
            problems.append(f"`{url.rsplit('/', 1)[1]}`: {sources} pin different files.")

    by_hf_file = defaultdict(list)
    for pin in pins:
        if pin.hf is not None:
            repository, _, path = pin.hf
            by_hf_file[(repository, path)].append(pin)
    for (repository, path), group in sorted(by_hf_file.items()):
        revisions = {pin.hf[1] for pin in group}
        if len(revisions) > 1:
            sources = " and ".join(sorted({pin.source for pin in group}))
            problems.append(
                f"`{repository}/{path}`: {sources} pin different revisions ({', '.join(sorted(revisions))})."
            )

    by_release_repo = defaultdict(list)
    for pin in pins:
        if pin.release is not None and pin.release[0] in SINGLE_RELEASE_REPOS:
            by_release_repo[pin.release[0]].append(pin)
    for repository, group in sorted(by_release_repo.items()):
        tags = {pin.release[1] for pin in group}
        if len(tags) > 1:
            sources = " and ".join(sorted({pin.source for pin in group}))
            problems.append(
                f"`{repository}`: {sources} pin different releases ({', '.join(sorted(tags))})."
            )

    return problems


def compare(pin, asset):
    """What's wrong with one GitHub release pin, given its release asset, or None."""
    where = f"`{pin.asset}` ({pin.source})"
    if asset is None:
        return f"{where}: upstream no longer has this asset."
    problems = []
    if pin.size > 0 and asset["size"] != pin.size:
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
    if pin.size > 0 and entry.get("size") != pin.size:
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
    unverified_size_only = []
    unverified_no_digest_or_size = []
    for pin in pins:
        if pin.release is not None:
            if pin.release not in releases:
                releases[pin.release] = fetch_assets(*pin.release)
            asset = releases[pin.release].get(pin.asset)
            problem = compare(pin, asset)
            if problem:
                problems.append(problem)
            elif not asset.get("digest"):
                if pin.size > 0:
                    unverified_size_only.append(pin.asset)
                else:
                    unverified_no_digest_or_size.append(pin.asset)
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
        if unverified_size_only:
            print(
                "Upstream publishes no digest for these, so only their size was compared: "
                + ", ".join(unverified_size_only)
            )
        if unverified_no_digest_or_size:
            print(
                "Upstream publishes no digest and no size is pinned for these: "
                + ", ".join(unverified_no_digest_or_size)
            )
        return 0
    report = "\n".join(
        ["A pinned model or runtime no longer matches its upstream source. Its download fails until the pin moves.",
         "Review what changed in the asset before updating the pin.", ""]
        + [f"- {problem}" for problem in problems]
    )
    print(report, file=sys.stderr)
    if args.report:
        args.report.write_text(report + "\n")
    return 1


if __name__ == "__main__":
    sys.exit(main())
