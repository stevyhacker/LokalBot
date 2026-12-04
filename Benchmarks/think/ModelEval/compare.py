#!/usr/bin/env python3
from __future__ import annotations

import argparse
import json
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import scoring


def load_json(path: Path):
    return json.loads(path.read_text(encoding="utf-8")) if path.exists() else None


def extract_model_summary(public_dir: Path, private_dir: Path | None) -> dict:
    env = load_json(public_dir / "runtime_env.json") or {}
    pub = load_json(public_dir / "public_overview.json") or {}
    notes = load_json(public_dir / "notes_overview.json") or {}
    lb = load_json(public_dir / "llama_bench.json")
    suites = pub.get("suites", {})
    bench = {}
    if isinstance(lb, list):
        for row in lb:
            if row.get("n_prompt") == 512 and row.get("n_gen") == 0:
                bench["pp512_tok_s"] = round(float(row["avg_ts"]), 1)
            elif row.get("n_prompt") == 4096 and row.get("n_gen") == 0:
                bench["pp4096_tok_s"] = round(float(row["avg_ts"]), 1)
            elif row.get("n_prompt") == 0 and row.get("n_gen") == 128:
                bench["tg128_tok_s"] = round(float(row["avg_ts"]), 1)
    return {
        "label": public_dir.name,
        "env": {
            "llama_version": env.get("llama_version"),
            "model_sha256": env.get("model_sha256"),
            "model_size_bytes": env.get("model_size_bytes"),
            "gpu_loaded": env.get("gpu_loaded"),
            "startup_seconds": env.get("startup_seconds"),
        },
        "llama_bench": bench,
        "compat": suites.get("compat"),
        "sparkx26": suites.get("sparkx26"),
        "memory120": suites.get("memory120"),
        "daydigest": suites.get("daydigest"),
        "ask_agent": suites.get("ask_agent"),
        "notes": notes,
        "private_dir": str(private_dir) if private_dir else None,
    }


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--public-root", type=Path, required=True)
    ap.add_argument("--private-root", type=Path, default=None)
    ap.add_argument("--models", nargs="+", required=True)
    ap.add_argument("--baseline", default="")
    ap.add_argument("--out-json", type=Path, required=True)
    args = ap.parse_args()

    summaries = {}
    for m in args.models:
        pdir = (args.private_root / m) if args.private_root else None
        summaries[m] = extract_model_summary(args.public_root / m, pdir)

    mcnemar = {}
    if args.baseline and args.baseline in summaries and args.private_root:
        base_priv = args.private_root / args.baseline
        for cand in args.models:
            if cand == args.baseline:
                continue
            cand_priv = args.private_root / cand
            for suite_file in sorted(cand_priv.glob("*/*_ref_hits.json")):
                rel_suite = suite_file.parent.name
                suite_stem = suite_file.name.replace("_ref_hits.json", "")
                cand_bmp = {k: bool(v) for k, v in json.loads(suite_file.read_text(encoding="utf-8")).items()}
                for base_file in sorted(base_priv.glob(f"{suite_stem}_*/{suite_stem}_ref_hits.json")):
                    base_rel = base_file.parent.name
                    base_bmp = {k: bool(v) for k, v in json.loads(base_file.read_text(encoding="utf-8")).items()}
                    key = f"{args.baseline}:{base_rel}_to_{cand}:{rel_suite}"
                    mcnemar[key] = scoring.exact_mcnemar(base_bmp, cand_bmp)

    bundle = {"models": summaries, "mcnemar": mcnemar}
    args.out_json.parent.mkdir(parents=True, exist_ok=True)
    args.out_json.write_text(json.dumps(bundle, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(f"Wrote comparison bundle to {args.out_json}", flush=True)


if __name__ == "__main__":
    main()
