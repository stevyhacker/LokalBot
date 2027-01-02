from __future__ import annotations

import argparse
import concurrent.futures
import json
import os
from pathlib import Path
import re
import threading
import time
import wave

import requests

API_URL = "https://api.mistral.ai/v1/audio/transcriptions"
KEY_REDACT_RE = re.compile(r"(Bearer\s+[A-Za-z0-9_\-\.]+|[A-Za-z0-9]{32,})")

_local = threading.local()
_pace_lock = threading.Lock()
_next_slot = 0.0


def load_api_key(repo_root: Path) -> str:
    env_key = os.environ.get("MISTRAL_API_KEY", "").strip()
    if env_key:
        return env_key
    env_path = repo_root / ".env"
    if env_path.exists():
        text = env_path.read_text(encoding="utf-8")
        match = re.search(r"^MISTRAL_API_KEY\s*=\s*['\"]?([^\s'\"]+)", text, re.M)
        if match:
            return match.group(1).strip()
    raise RuntimeError("MISTRAL_API_KEY not found in environment or .env")


def get_session() -> requests.Session:
    if not hasattr(_local, "session"):
        adapter = requests.adapters.HTTPAdapter(pool_connections=32, pool_maxsize=32)
        s = requests.Session()
        s.mount("https://", adapter)
        _local.session = s
    return _local.session


def wav_duration_s(path: Path) -> float:
    try:
        with wave.open(str(path), "rb") as w:
            fr = w.getframerate()
            return round(w.getnframes() / fr, 3) if fr else 0.0
    except Exception:
        return 0.0


def pace(rpm: float) -> None:
    global _next_slot
    if rpm <= 0:
        return
    interval = 60.0 / rpm
    with _pace_lock:
        now = time.monotonic()
        slot = max(now, _next_slot)
        _next_slot = slot + interval
    delay = slot - now
    if delay > 0:
        time.sleep(delay)


def call_mistral(
    api_key: str,
    job: dict,
    rpm: float,
    timeout: int,
    max_attempts: int,
) -> dict:
    wav_path = Path(job["wav"])
    audio_s = job.get("audio_s") or wav_duration_s(wav_path)
    fields: list[tuple[str, str]] = [
        ("model", job["model"]),
        ("temperature", str(job.get("temperature", 0))),
    ]
    if job.get("language"):
        fields.append(("language", job["language"]))
    for lg in job.get("languages") or []:
        fields.append(("languages", lg))
    if job.get("return_language"):
        fields.append(("return_language", "true"))
    for term in job.get("context_bias") or []:
        fields.append(("context_bias", term))
    if job.get("diarize"):
        fields.append(("diarize", "true"))
    for gran in job.get("timestamp_granularities") or []:
        fields.append(("timestamp_granularities", gran))

    headers = {"Authorization": f"Bearer {api_key}"}
    retries = 0
    last_err = None
    mime = "audio/wav" if wav_path.suffix.lower() == ".wav" else "application/octet-stream"

    for attempt in range(max_attempts):
        pace(rpm)
        t0 = time.perf_counter()
        try:
            with wav_path.open("rb") as fh:
                resp = get_session().post(
                    API_URL,
                    headers=headers,
                    files={"file": (wav_path.name, fh, mime)},
                    data=fields,
                    timeout=timeout,
                )
            elapsed_ms = round((time.perf_counter() - t0) * 1000.0, 1)
            if resp.status_code == 200:
                payload = resp.json()
                return {
                    "id": job["id"],
                    "clip_id": job["clip_id"],
                    "tag": job["tag"],
                    "model": job["model"],
                    "audio_s": audio_s,
                    "hypothesis": (payload.get("text") or "").strip(),
                    "detected_language": payload.get("language"),
                    "segments": payload.get("segments") or [],
                    "usage": payload.get("usage") or {},
                    "latency_ms": elapsed_ms,
                    "retries": retries,
                    "error": None,
                }
            status = resp.status_code
            body_preview = KEY_REDACT_RE.sub("<redacted>", resp.text[:400])
            last_err = f"HTTP {status}: {body_preview}"
            if status < 500 and status not in (408, 425, 429):
                break
            retries += 1
            ra = resp.headers.get("Retry-After") or resp.headers.get("retry-after")
            wait_s = float(ra) + 0.5 if ra and ra.replace(".", "", 1).isdigit() else min(60.0, 1.5 * (2 ** attempt))
            time.sleep(wait_s)
        except Exception as exc:
            last_err = KEY_REDACT_RE.sub("<redacted>", f"{type(exc).__name__}: {exc}")
            retries += 1
            time.sleep(min(60.0, 1.5 * (2 ** attempt)))

    return {
        "id": job["id"],
        "clip_id": job["clip_id"],
        "tag": job["tag"],
        "model": job["model"],
        "audio_s": audio_s,
        "hypothesis": "",
        "detected_language": None,
        "segments": [],
        "usage": {},
        "latency_ms": None,
        "retries": retries,
        "error": last_err,
    }


def load_done_ids(out_path: Path) -> set[str]:
    done: set[str] = set()
    if not out_path.exists():
        return done
    with out_path.open("r", encoding="utf-8") as fh:
        for line in fh:
            line = line.strip()
            if not line:
                continue
            try:
                row = json.loads(line)
                if row.get("error") is None and "id" in row:
                    done.add(row["id"])
            except json.JSONDecodeError:
                continue
    return done


def compact_jsonl(out_path: Path) -> None:
    if not out_path.exists():
        return
    latest: dict[str, dict] = {}
    order: list[str] = []
    with out_path.open("r", encoding="utf-8") as fh:
        for line in fh:
            line = line.strip()
            if not line:
                continue
            row = json.loads(line)
            rid = row["id"]
            if rid not in latest:
                order.append(rid)
            if rid not in latest or row.get("error") is None:
                latest[rid] = row
    tmp = out_path.with_suffix(out_path.suffix + ".tmp")
    with tmp.open("w", encoding="utf-8") as fh:
        for rid in order:
            fh.write(json.dumps(latest[rid], ensure_ascii=False) + "\n")
    tmp.replace(out_path)


def run_jobs(
    jobs: list[dict],
    out_path: Path,
    api_key: str,
    workers: int = 8,
    rpm: float = 540.0,
    timeout: int = 300,
    max_attempts: int = 6,
) -> dict:
    out_path.parent.mkdir(parents=True, exist_ok=True)
    done = load_done_ids(out_path)
    todo = [j for j in jobs if j["id"] not in done]
    print(
        f"[{out_path.name}] total={len(jobs)} already_done={len(done)} todo={len(todo)}",
        flush=True,
    )
    if not todo:
        compact_jsonl(out_path)
        return {"total": len(jobs), "ran": 0, "errors": 0, "audio_s": 0.0}

    write_lock = threading.Lock()
    completed = 0
    errors = 0
    billed_audio_s = 0.0
    t_start = time.perf_counter()

    with out_path.open("a", encoding="utf-8") as fh:
        with concurrent.futures.ThreadPoolExecutor(max_workers=workers) as pool:
            futs = [
                pool.submit(call_mistral, api_key, job, rpm, timeout, max_attempts)
                for job in todo
            ]
            for fut in concurrent.futures.as_completed(futs):
                rec = fut.result()
                with write_lock:
                    fh.write(json.dumps(rec, ensure_ascii=False) + "\n")
                    fh.flush()
                    completed += 1
                    if rec["error"] is not None:
                        errors += 1
                        print(f"  ERROR {rec['id']}: {rec['error'][:200]}", flush=True)
                    else:
                        billed_audio_s += float((rec.get("usage") or {}).get("prompt_audio_seconds") or rec["audio_s"])
                    if completed % 100 == 0 or completed == len(todo):
                        dt = time.perf_counter() - t_start
                        rate = completed / dt if dt > 0 else 0.0
                        print(
                            f"  progress {completed}/{len(todo)} errors={errors} "
                            f"audio_min={billed_audio_s/60:.1f} elapsed={dt:.1f}s ({rate:.1f} req/s)",
                            flush=True,
                        )

    compact_jsonl(out_path)
    return {
        "total": len(jobs),
        "ran": completed,
        "errors": errors,
        "audio_s": round(billed_audio_s, 1),
    }


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--jobs", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--workers", type=int, default=8)
    parser.add_argument("--rpm", type=float, default=540.0)
    parser.add_argument("--timeout", type=int, default=300)
    parser.add_argument("--max-attempts", type=int, default=6)
    args = parser.parse_args()

    repo_root = Path(__file__).resolve().parents[4]
    api_key = load_api_key(repo_root)
    jobs = []
    with args.jobs.open("r", encoding="utf-8") as fh:
        for line in fh:
            line = line.strip()
            if line:
                jobs.append(json.loads(line))
    summary = run_jobs(
        jobs,
        args.out,
        api_key,
        workers=args.workers,
        rpm=args.rpm,
        timeout=args.timeout,
        max_attempts=args.max_attempts,
    )
    print(json.dumps(summary), flush=True)


if __name__ == "__main__":
    main()
