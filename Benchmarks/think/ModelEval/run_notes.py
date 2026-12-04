#!/usr/bin/env python3
from __future__ import annotations

import argparse
import concurrent.futures
import hashlib
import json
from pathlib import Path
import statistics
import subprocess
import sys
import threading

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
sys.path.insert(0, str(HERE))
import proxy
import scoring

DEFAULT_NOTES_REPLAY = REPO / "LinuxWindows/target/release/examples/notes_replay"
DEFAULT_FT_AUDIT = REPO / "Local/qwen35-4b-finetune-2026-11-20/audit"
VALID_REASONING_LEVELS = ("off", "minimal", "low", "medium", "high", "automatic")
DEFAULT_REASONING_LEVELS = ["low", "medium", "high"]

GOLDEN_FIXTURES = {
    "release-handoff": REPO / "Local/nemotron-bolt-2026-11-18/fixtures/release-handoff/transcript.json",
    "vault-risk": REPO / "Local/nemotron-bolt-2026-11-18/fixtures/vault-risk/transcript.json",
    "multilingual-corrections": REPO / "Local/nemotron-bolt-2026-11-18/fixtures/multilingual-corrections/transcript.json",
    "atlas": REPO / "Benchmarks/think/MiniCPM5/2026-09-10/fixtures/transcript.json",
    "incident-en": REPO / "Local/qwen35-4b-2026-11-18/fixtures/incident-en/transcript.json",
    "staging-sr": REPO / "Local/qwen35-4b-2026-11-18/fixtures/staging-sr/transcript.json",
}


def save_json(path: Path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(data, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")


def sha256_file(p: Path) -> str:
    h = hashlib.sha256()
    with p.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def verify_and_load_manifest(audit_dir: Path, suite_name: str) -> list[dict]:
    manifest_path = audit_dir / f"{suite_name}_frozen_manifest.json"
    sha_path = audit_dir / f"{suite_name}_content.sha256"
    assert manifest_path.exists() and sha_path.exists(), f"Missing frozen manifest for {suite_name} in {audit_dir}"
    expected = sha_path.read_text(encoding="utf-8").strip().split()[0]
    m = json.loads(manifest_path.read_text(encoding="utf-8"))
    file_hashes = []
    entries = []
    for e in m["entries"]:
        eid = e["eval_id"]
        fdir = audit_dir / "frozen_eval_snapshots" / suite_name / eid
        for fn, exp_h in e["content_sha256"].items():
            fp = fdir / fn
            assert fp.exists(), f"Frozen file missing: {fp}"
            got_h = sha256_file(fp)
            assert got_h == exp_h, f"Frozen content mismatch on {fp}: {got_h} != {exp_h}"
            file_hashes.append(f"{eid}/{fn}:{got_h}")
        entries.append(dict(e, folder=str(fdir)))
    bundle_h = hashlib.sha256("\n".join(sorted(file_hashes)).encode()).hexdigest()
    assert bundle_h == expected == m["content_bundle_sha256"], f"Bundle SHA mismatch for {suite_name}"
    print(f"VERIFIED frozen snapshot {suite_name}: {len(entries)} meetings, SHA-256={bundle_h}", flush=True)
    return entries


def run_one_meeting(
    notes_replay_bin: Path,
    name: str,
    transcript_path: Path,
    endpoint: str,
    token: str,
    dest: Path,
    model_id: str,
    reasoning_level: str,
    timeout_sec: int = 1200,
) -> dict:
    dest.mkdir(parents=True, exist_ok=True)
    rp = dest / "replay.json"
    mp = dest / "notes-generation-metrics.json"
    if rp.exists() and mp.exists():
        try:
            rep = json.loads(rp.read_text(encoding="utf-8"))
            if rep.get("outcome") == "complete":
                metrics = scoring.parse_notes_generation_metrics(dest)
                o = json.loads((dest / "outcomes.json").read_text(encoding="utf-8")) if (dest / "outcomes.json").exists() else {}
                return {
                    "name": name,
                    "complete": True,
                    "test_exit": 0,
                    "elapsed_seconds": round(float(rep.get("seconds") or 0.0), 2),
                    "actions_count": len(o.get("actionItems", [])),
                    "decisions_count": len(o.get("decisionRecords", [])),
                    "metrics": metrics,
                }
        except Exception:
            pass

    log_path = dest / "replay.log"
    exit_code = 0
    with log_path.open("w", encoding="utf-8", errors="replace") as lf:
        try:
            res = subprocess.run(
                [
                    str(notes_replay_bin),
                    str(transcript_path),
                    str(dest),
                    endpoint.rstrip("/") + "/v1",
                    token,
                    model_id,
                    reasoning_level,
                ],
                stdout=lf,
                stderr=subprocess.STDOUT,
                timeout=timeout_sec,
            )
            exit_code = res.returncode
        except subprocess.TimeoutExpired:
            lf.write(f"\nTIMEOUT after {timeout_sec}s\n")
            exit_code = -9

    rep = json.loads(rp.read_text(encoding="utf-8")) if rp.exists() else {}
    o = json.loads((dest / "outcomes.json").read_text(encoding="utf-8")) if (dest / "outcomes.json").exists() else {}
    metrics = scoring.parse_notes_generation_metrics(dest)
    return {
        "name": name,
        "complete": rep.get("outcome") == "complete",
        "test_exit": exit_code,
        "elapsed_seconds": round(float(rep.get("seconds") or 0.0), 2) if rep.get("seconds") is not None else None,
        "actions_count": len(o.get("actionItems", [])),
        "decisions_count": len(o.get("decisionRecords", [])),
        "error": rep.get("error"),
        "metrics": metrics,
    }


def summarize_proxy_log(log_path: Path) -> dict:
    if not log_path.exists():
        return {"requests": 0}
    rows = []
    with log_path.open("r", encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if line:
                try:
                    rows.append(json.loads(line))
                except Exception:
                    pass
    if not rows:
        return {"requests": 0}
    statuses = {}
    finishes = {}
    for r in rows:
        st = str(r.get("status"))
        statuses[st] = statuses.get(st, 0) + 1
        fn = str(r.get("finish_reason"))
        finishes[fn] = finishes.get(fn, 0) + 1
    decode_rates = [
        r["timings"]["predicted_per_second"]
        for r in rows
        if isinstance(r.get("timings"), dict) and r["timings"].get("predicted_per_second")
    ]
    prefill_rates = [
        r["timings"]["prompt_per_second"]
        for r in rows
        if isinstance(r.get("timings"), dict) and r["timings"].get("prompt_per_second")
    ]
    return {
        "requests": len(rows),
        "status_counts": statuses,
        "finish_counts": finishes,
        "requests_with_reasoning": sum(1 for r in rows if (r.get("reasoning_chars") or 0) > 0),
        "think_tag_leaks_in_content": sum(1 for r in rows if r.get("has_think_tag_in_content")),
        "raw_zero_action_schema_calls": sum(1 for r in rows if r.get("has_schema") and r.get("raw_actions") == 0),
        "raw_nonzero_action_schema_calls": sum(1 for r in rows if r.get("has_schema") and (r.get("raw_actions") or 0) > 0),
        "median_decode_tok_s": round(statistics.median(decode_rates), 2) if decode_rates else None,
        "median_prefill_tok_s": round(statistics.median(prefill_rates), 2) if prefill_rates else None,
    }


def run_suite(
    *,
    notes_replay_bin: Path,
    suite_name: str,
    items: list[tuple[str, Path]],
    upstream_endpoint: str,
    token: str,
    out_dir: Path,
    model_id: str,
    reasoning_level: str,
    workers: int,
    overrides: dict,
    ensure_endpoint=None,
) -> tuple[list[dict], dict]:
    out_dir.mkdir(parents=True, exist_ok=True)
    proxy_log = out_dir / "proxy_telemetry.jsonl"
    print_lock = threading.Lock()
    done = [0]

    with proxy.LoggingProxyServer(upstream_endpoint, proxy_log, overrides=overrides) as lp:
        def one(item):
            name, tpath = item
            if ensure_endpoint:
                ensure_endpoint()
            r = run_one_meeting(
                notes_replay_bin,
                name,
                tpath,
                lp.endpoint,
                token,
                out_dir / name,
                model_id,
                reasoning_level,
            )
            m = r["metrics"]
            with print_lock:
                done[0] += 1
                print(
                    f"  [{suite_name}/{reasoning_level} {done[0]}/{len(items)}] {name:<24} "
                    f"ok={r['complete']} raw_act={m['raw_actions']} acc_act={r['actions_count']} "
                    f"dec={r['decisions_count']} req={m['requests']} rep={m['repair_calls']} "
                    f"rej={m['total_rejections']} t={r['elapsed_seconds']}s",
                    flush=True,
                )
            return r

        with concurrent.futures.ThreadPoolExecutor(max_workers=workers) as ex:
            rows = list(ex.map(one, items))

        for i, (r, (name, tpath)) in enumerate(zip(rows, items)):
            if not r["complete"] or r["test_exit"] != 0:
                if ensure_endpoint:
                    ensure_endpoint()
                r2 = run_one_meeting(
                    notes_replay_bin,
                    name,
                    tpath,
                    lp.endpoint,
                    token,
                    out_dir / name,
                    model_id,
                    reasoning_level,
                )
                rows[i] = r2
                m = r2["metrics"]
                print(
                    f"  [{suite_name}/{reasoning_level} retry] {name:<24} "
                    f"ok={r2['complete']} raw_act={m['raw_actions']} acc_act={r2['actions_count']} "
                    f"rej={m['total_rejections']} t={r2['elapsed_seconds']}s",
                    flush=True,
                )

    proxy_summary = summarize_proxy_log(proxy_log)
    save_json(out_dir / "proxy_summary.json", proxy_summary)
    save_json(out_dir / "run_summary.json", {
        "suite": suite_name,
        "reasoning_level": reasoning_level,
        "overrides": overrides,
        "completed": sum(1 for r in rows if r["complete"]),
        "total": len(rows),
        "proxy": proxy_summary,
        "rows": rows,
    })
    return rows, proxy_summary


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--endpoint", required=True)
    ap.add_argument("--token", default="eval-token")
    ap.add_argument("--model-id", required=True)
    ap.add_argument("--public-out", type=Path, required=True)
    ap.add_argument("--private-out", type=Path, required=True)
    ap.add_argument("--suites", nargs="+", default=["golden6", "private28"])
    ap.add_argument("--reasoning-levels", nargs="+", default=list(DEFAULT_REASONING_LEVELS))
    ap.add_argument("--workers", type=int, default=2)
    ap.add_argument("--overrides-json", default="{}")
    ap.add_argument("--notes-replay", type=Path, default=DEFAULT_NOTES_REPLAY)
    ap.add_argument("--audit-dir", type=Path, default=DEFAULT_FT_AUDIT)
    args = ap.parse_args()

    for lv in args.reasoning_levels:
        if lv not in VALID_REASONING_LEVELS:
            raise ValueError(f"Unknown reasoning level {lv!r}; expected one of {VALID_REASONING_LEVELS}")

    assert args.notes_replay.exists(), f"Missing notes_replay binary: {args.notes_replay}"
    overrides = json.loads(args.overrides_json)
    golden_rubric = json.loads((HERE / "suites/golden6_rubric.json").read_text(encoding="utf-8"))
    manifests = {
        s: verify_and_load_manifest(args.audit_dir, s)
        for s in args.suites
        if s != "golden6"
    }

    overview = {}
    for level in args.reasoning_levels:
        level_key = f"reasoning_{level}"
        overview[level_key] = {}
        for suite in args.suites:
            if suite == "golden6":
                gdir = args.public_out / f"golden6_{level}"
                items = [(nm, tp) for nm, tp in GOLDEN_FIXTURES.items()]
                rows, psum = run_suite(
                    notes_replay_bin=args.notes_replay,
                    suite_name="golden6",
                    items=items,
                    upstream_endpoint=args.endpoint,
                    token=args.token,
                    out_dir=gdir,
                    model_id=args.model_id,
                    reasoning_level=level,
                    workers=min(args.workers, 3),
                    overrides=overrides,
                )
                rubric_scored = scoring.score_golden6_rubric(gdir, golden_rubric)
                rubric_scored["proxy"] = psum
                rubric_scored["total_raw_actions"] = sum(r["metrics"]["raw_actions"] for r in rows)
                rubric_scored["total_actions"] = sum(r["actions_count"] for r in rows)
                rubric_scored["total_rejections"] = sum(r["metrics"]["total_rejections"] for r in rows)
                save_json(gdir / "rubric_scored.json", rubric_scored)
                overview[level_key]["golden6"] = rubric_scored
            else:
                manifest = manifests[suite]
                pdir = args.private_out / f"{suite}_{level}"
                items = [(m["eval_id"], Path(m["folder"]) / "transcript.json") for m in manifest]
                _, psum = run_suite(
                    notes_replay_bin=args.notes_replay,
                    suite_name=suite,
                    items=items,
                    upstream_endpoint=args.endpoint,
                    token=args.token,
                    out_dir=pdir,
                    model_id=args.model_id,
                    reasoning_level=level,
                    workers=args.workers,
                    overrides=overrides,
                )
                scored, bitmap = scoring.score_notes_suite_with_metrics(pdir, manifest)
                scored["proxy"] = psum
                save_json(pdir / f"{suite}_scored.json", scored)
                save_json(pdir / f"{suite}_ref_hits.json", bitmap)
                save_json(args.public_out / f"{suite}_{level}_aggregate_scored.json", scored)
                overview[level_key][suite] = scored

    save_json(args.public_out / "notes_overview.json", overview)
    print("=== NOTES EVAL DONE ===", flush=True)


if __name__ == "__main__":
    main()
