import argparse
import subprocess
from pathlib import Path
from zipfile import ZipFile


NOTICES = ("PhoneSummary/llama.cpp.txt", "PhoneSummary/Qwen.txt", "TinyASR/Apache-2.0.txt")
BINDINGS = (
    "lb_summary_url", "lb_summary_size", "lb_summary_digest",
    "lb_summary_run", "lb_cleanup_run", "lb_draft_count",
    "lb_draft_source", "lb_draft_text", "lb_draft_free",
)


def check_files(names):
    for name in names:
        if name.lower().endswith(".gguf"):
            raise SystemExit(f"Model weights must be downloaded separately: {name}")


def check_bindings(data, name):
    for symbol in BINDINGS:
        if symbol.encode() + b"\0" not in data:
            raise SystemExit(f"{name} is missing {symbol}")


def android(path):
    base = "base/" if path.suffix == ".aab" else ""
    with ZipFile(path) as package:
        check_files(package.namelist())
        for notice in NOTICES:
            if not package.read(base + "assets/" + notice).strip():
                raise SystemExit(f"Empty notice: {notice}")
        for abi in ("arm64-v8a", "x86_64"):
            library = f"{base}lib/{abi}/liblb_summary.so"
            check_bindings(package.read(library), library)
        dex = b"".join(package.read(n) for n in package.namelist() if n.endswith(".dex"))
        check_bindings(dex, f"{path} JNA interface after R8")


def ios(path):
    if path.suffix == ".xcarchive":
        app = path / "Products/Applications/LokalBot.app"
        symbols = path / "dSYMs/LokalBot.app.dSYM/Contents/Resources/DWARF/LokalBot"
    else:
        app = path
        symbols = app / "LokalBot"
    check_files(p.name for p in app.rglob("*"))
    for notice in NOTICES:
        if not (app / notice).read_bytes().strip():
            raise SystemExit(f"Empty notice: {notice}")
    names = set(subprocess.check_output(["xcrun", "nm", "-jU", symbols], text=True).splitlines())
    for symbol in BINDINGS:
        if "_" + symbol not in names:
            raise SystemExit(f"{path} is missing {symbol}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Check the local model runtime in unsigned Companion release builds.")
    parser.add_argument("packages", type=Path, nargs="+")
    for artifact in parser.parse_args().packages:
        if artifact.suffix in (".app", ".xcarchive"):
            ios(artifact)
        else:
            android(artifact)
        print(f"Verified local cleanup and summary runtime in {artifact}")
