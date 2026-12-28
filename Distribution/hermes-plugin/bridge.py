import json
import os
from pathlib import Path
import re
import subprocess
import sys
import threading
import time

from hermes_sdk import ToolError


LOCAL_ONLY = "Use a private interactive Hermes chat on the computer running LokalBot."
BUDGET = 12 * 1024
TIMEOUT = 10
NATIVE = {
    "linux": (b"\x7fELF",),
    "darwin": (b"\xcf\xfa\xed\xfe", b"\xca\xfe\xba\xbe", b"\xca\xfe\xba\xbf"),
    "win32": (b"MZ",),
}


class Failure(Exception):
    def __init__(self, reason, message):
        self.reason = reason
        super().__init__(message)


def permission():
    setting = (
        "Allow external agents to read your LokalBot data → Meetings"
        if sys.platform == "darwin" else "Allow external agents to read your meeting library"
    )
    return f"To grant access, open LokalBot → Settings → AI agents → {setting}."


def local(session):
    return bool(
        session.session_id and session.platform == "local"
        and (session.surface, session.source) in {("cli", "cli"), ("tui", "tui"), ("desktop", "gui")}
        and session.origin is None and session.cron is None and not session.fork_origin
        and session.turn_origin is None and session.webhook_delivery_platforms is None
        and not session.kanban_task_id and not session.in_delegated_child(include_subprocesses=True)
        and len(session.viewers) <= 1
    )


def candidates():
    if sys.platform == "win32":
        base = os.environ.get("LOCALAPPDATA")
        if base:
            yield Path(base) / "Programs/LokalBot/bin/lokalbot-cli.exe"
        return
    if sys.platform == "darwin":
        yield Path("/Applications/LokalBot.app/Contents/Helpers/lokalbot-cli")
    yield Path.home() / ".local/bin/lokalbot-cli"
    trusted = {Path("/usr/bin"), Path("/usr/local/bin"), Path("/opt/homebrew/bin"), Path.home() / "bin"}
    for entry in os.get_exec_path():
        if Path(entry) in trusted:
            yield Path(entry) / "lokalbot-cli"


def executable(policy):
    cwd = Path.cwd().resolve()
    for path in candidates():
        if not path.is_absolute() or path.parent == cwd:
            continue
        try:
            target = path.resolve(strict=True)
            if target.parent == cwd or target.name != path.name:
                continue
            if not target.is_file() or not os.access(target, os.X_OK):
                continue
            if policy.check_read(target) is not None:
                raise Failure("policy", "Hermes policy blocked the LokalBot helper.")
            with target.open("rb") as binary:
                if binary.read(4).startswith(NATIVE.get(sys.platform, ())):
                    return target
        except (OSError, RuntimeError):
            continue
    return None


def environment():
    keys = ("HOME", "USER", "LANG", "LC_ALL", "TZ", "XDG_DATA_HOME",
            "SystemRoot", "USERPROFILE", "LOCALAPPDATA", "APPDATA")
    return {k: os.environ[k] for k in keys if k in os.environ}


def run(binary, args, ctx):
    stdout, stderr = bytearray(), bytearray()
    overflow = threading.Event()

    def drain(stream, buffer, size):
        try:
            buffer.extend(stream.read(size + 1))
            if len(buffer) > size:
                overflow.set()
        except OSError:
            overflow.set()

    if ctx.interrupted:
        raise Failure("cancelled", "LokalBot read cancelled.")
    deadline = time.monotonic() + TIMEOUT
    with subprocess.Popen(
        [str(binary), *args], cwd=binary.parent, env=environment(), stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, shell=False,
    ) as process:
        readers = [
            threading.Thread(target=drain, args=(process.stdout, stdout, 1024 * 1024)),
            threading.Thread(target=drain, args=(process.stderr, stderr, 16 * 1024)),
        ]
        try:
            for reader in readers:
                reader.start()
            while process.poll() is None:
                if overflow.is_set() or ctx.interrupted:
                    break
                if time.monotonic() >= deadline:
                    raise Failure("timeout", "LokalBot timed out. Try a narrower search.")
                try:
                    process.wait(timeout=0.05)
                except subprocess.TimeoutExpired:
                    pass
        finally:
            if process.poll() is None:
                process.kill()
            process.wait()
            for reader in readers:
                if reader.ident is not None:
                    reader.join()
    if ctx.interrupted:
        raise Failure("cancelled", "LokalBot read cancelled.")
    if overflow.is_set():
        raise Failure("overflow", "LokalBot output exceeded the limit. Narrow the request.")
    if process.returncode:
        error = stderr.lower()
        if b"[access_disabled]" in error:
            raise Failure("access_disabled", permission())
        if b"no meeting" in error:
            raise Failure("not_found", "Meeting ID missing or ambiguous. Search again.")
        if any(token in error for token in (b"unknown option", b"unexpected argument", b"unrecognized subcommand")):
            raise Failure("unsupported", "Update LokalBot and reinstall Agent CLI.")
        raise Failure("failed", "LokalBot could not complete this request.")
    return json.loads(stdout.decode("utf-8"))


def project(row, required, optional=()):
    if not isinstance(row, dict):
        raise ValueError
    result = {}
    for key, size in (*required, *optional):
        value = row.get(key)
        if value is None and (key, size) in optional:
            continue
        if not isinstance(value, str):
            raise ValueError
        if key in ("id", "meeting_id") and not re.fullmatch("[0-9a-fA-F]{8}", value):
            raise ValueError
        if len(value) > size:
            result["truncated"] = True
        result[key] = value[:size]
    return result


REFERENCE = (("id", 8), ("title", 200), ("date", 40))


def hit(row):
    result = project(row, (("meeting_id", 8), ("meeting_title", 200), ("match_kind", 16), ("snippet", 500)),
                     (("timestamp", 20),))
    result["sample"] = row.get("sample") is True
    return result


def summary(row):
    result = project(row, REFERENCE, (("summary", 3000),))
    result["sample"] = row.get("sample") is True
    result.setdefault("truncated", False)
    return result


def action(row):
    if not isinstance(row, dict) or type(row.get("for_user")) is not bool:
        raise ValueError
    if not row["for_user"]:
        return None
    result = project(row, (("text", 500), ("status", 32)), (("due", 120), ("due_date", 10)))
    references = row["meetings"]
    if not isinstance(references, list):
        raise ValueError
    result["meetings"] = [project(ref, REFERENCE) for ref in references[:3]]
    if len(references) > 3:
        result["truncated"] = True
    return result


def fits(payload):
    return len(json.dumps(payload, ensure_ascii=False).encode()) <= BUDGET


def read(ctx, args, convert, limit=None):
    try:
        if not local(ctx.session):
            return ToolError(LOCAL_ONLY, {"reason": "session"})
        binary = executable(ctx.services.policy)
        if binary is None:
            return ToolError("Install Agent CLI in LokalBot → Settings → AI agents. See /lokalbot setup.",
                             {"reason": "missing_cli"})
        data = run(binary, args, ctx)
        if limit is None:
            result = convert(data)
            if result["id"].lower() != args[1]:
                raise ValueError
            while not fits(result):
                if not result.get("summary"):
                    raise ValueError
                result["summary"] = result["summary"][:-256]
                result["truncated"] = True
            return result
        if not isinstance(data, list):
            raise ValueError
        result = {"results": [], "truncated": len(data) > limit}
        for row in data[:limit]:
            item = convert(row)
            if item is None:
                continue
            result["results"].append(item)
            if not fits(result):
                result["results"].pop()
                result["truncated"] = True
                break
        return result
    except Failure as error:
        return ToolError(str(error), {"reason": error.reason})
    except (OSError, RuntimeError, subprocess.SubprocessError):
        return ToolError("Check LokalBot's Agent CLI installation and Hermes policy.", {"reason": "unavailable"})
    except (KeyError, TypeError, ValueError):
        return ToolError("Unexpected LokalBot data. Check the app version.", {"reason": "invalid_response"})
