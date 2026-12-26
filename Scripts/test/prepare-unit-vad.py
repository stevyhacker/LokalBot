import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile


CATALOG = Path(__file__).resolve().parents[2] / "LokalBot/Resources/ModelAssets/pinned-speech-models.json"
REDIRECT_ALLOWANCE = 16_384


def fetch(url, size):
    return subprocess.check_output([
        "curl", "--proto", "=https", "-fsSL", "--retry", "3", "--max-time", "30",
        "--max-filesize", str(max(size, REDIRECT_ALLOWANCE)), url,
    ])


def prepare(destination, snapshot, download=fetch):
    revision = snapshot["revision"]
    if not re.fullmatch(r"[a-f0-9]{40}", revision) or not snapshot["files"]:
        raise ValueError("Expected an immutable Silero revision and pinned files")
    base = f"https://huggingface.co/{snapshot['repository']}/resolve/{revision}/"
    destination.parent.mkdir(parents=True, exist_ok=True)
    if destination.exists():
        raise FileExistsError(destination)
    with tempfile.TemporaryDirectory(dir=destination.parent) as temp:
        for entry in snapshot["files"]:
            path = Path(entry["path"])
            if path.is_absolute() or ".." in path.parts or not path.parts or not path.parts[0].endswith(".mlmodelc"):
                raise ValueError(f"Invalid Silero model path {path}")
            remote = entry.get("remotePath", snapshot.get("remotePrefix", "") + entry["path"])
            data = download(base + remote, entry["bytes"])
            digest = (hashlib.sha1(f"blob {len(data)}\0".encode() + data)
                      if entry["isGitBlob"] else hashlib.sha256(data))
            if len(data) != entry["bytes"] or digest.hexdigest() != entry["digest"]:
                raise ValueError(f"Silero integrity check failed for {path}")
            output = Path(temp) / path
            output.parent.mkdir(parents=True, exist_ok=True)
            with output.open("xb") as file:
                file.write(data)
        Path(temp).rename(destination)


if __name__ == "__main__":
    silero, = (entry for entry in json.loads(CATALOG.read_text()) if entry["name"] == "sileroVAD")
    prepare(Path(sys.argv[1]), silero)
