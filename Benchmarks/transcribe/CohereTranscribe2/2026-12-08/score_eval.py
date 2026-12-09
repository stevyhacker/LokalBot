from __future__ import annotations

import argparse
from collections import defaultdict
import json
import random
import re
import statistics
import tarfile
import unicodedata
from pathlib import Path

from rapidfuzz.distance import Levenshtein
from transformers.models.whisper.english_normalizer import EnglishTextNormalizer

REPO = Path(__file__).resolve().parents[4]
SPELLING_PATH = REPO / "Benchmarks/think/ModelAlternatives/2026-09-07/english-spelling.json"
EN_NORM = EnglishTextNormalizer(json.loads(SPELLING_PATH.read_text(encoding="utf-8")))

CYRL_DIGRAPHS = {"Љ": "Lj", "љ": "lj", "Њ": "Nj", "њ": "nj", "Џ": "Dž", "џ": "dž"}
CYRL_MAP = str.maketrans(
    "АБВГДЂЕЖЗИЈКЛМНОПРСТЋУФХЦЧШабвгдђежзијклмнопрстћуфхцчш",
    "ABVGDĐEŽZIJKLMNOPRSTĆUFHCČŠabvgdđežzijklmnoprstćufhcčš",
)
WORD_RE = re.compile(r"[^\W_]+(?:'[^\W_]+)?", re.UNICODE)
LATIN_RE = re.compile(r"[A-Za-zÀ-ÖØ-öø-ÿĀ-ž]")
FILLERS = {"uh", "um", "umm", "uhh", "er", "erm", "ah", "mm", "hmm", "mhm", "mmhmm", "uhhuh"}
LONG_BUCKETS = [(0, 45, "30 s"), (45, 75, "60 s"), (75, 105, "90 s"), (105, 1e9, "120 s")]


def sr_cyrl_to_latn(text: str) -> str:
    s = text
    for k, v in CYRL_DIGRAPHS.items():
        s = s.replace(k, v)
    return s.translate(CYRL_MAP)


def normalize_eval_asr(text: str, *, fold_cyrillic: bool = False) -> list[str]:
    s = unicodedata.normalize("NFC", text or "")
    if fold_cyrillic:
        s = sr_cyrl_to_latn(s)
    s = s.lower().replace("’", "'")
    return WORD_RE.findall(s)


def normalize_whisper_en(text: str) -> list[str]:
    s = unicodedata.normalize("NFC", text or "").lower()
    s = re.sub(r"\b(\d{1,2}):([0-5]\d)\b", r"\1\2", s)
    return EN_NORM(s).split()


def edit_ops_counts(ref: list[str], hyp: list[str]) -> tuple[int, int, int, int]:
    ops = Levenshtein.editops(ref, hyp)
    sub = sum(1 for op in ops if op.tag == "replace")
    ins = sum(1 for op in ops if op.tag == "insert")
    dele = sum(1 for op in ops if op.tag == "delete")
    return len(ops), sub, dele, ins


def non_latin_letters(text: str) -> tuple[int, int]:
    total, non_lat = 0, 0
    for ch in text:
        if ch.isalpha():
            total += 1
            if not LATIN_RE.match(ch):
                non_lat += 1
    return non_lat, total


def read_jsonl(path: Path) -> list[dict]:
    rows = []
    with path.open("r", encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if line:
                rows.append(json.loads(line))
    return rows


def read_jsonl_from_tar(tar_path: Path, member_name: str) -> list[dict]:
    rows = []
    with tarfile.open(tar_path, "r:gz") as tf:
        with tf.extractfile(member_name) as f:
            for raw in f:
                line = raw.decode("utf-8").strip()
                if line:
                    rows.append(json.loads(line))
    return rows


def paired_wer_bootstrap(
    cand: dict[str, tuple[int, int]],
    base: dict[str, tuple[int, int]],
    keys: list[str],
    draws: int = 2000,
    seed: int = 7,
) -> dict:
    def ratio(pairs: list[tuple[int, int]]) -> float:
        rw = sum(p[1] for p in pairs)
        return 100.0 * sum(p[0] for p in pairs) / rw if rw else 0.0

    cand_wer = ratio([cand[k] for k in keys])
    base_wer = ratio([base[k] for k in keys])
    delta = cand_wer - base_wer
    rng = random.Random(seed)
    diffs = []
    for _ in range(draws):
        sample = [rng.choice(keys) for _ in keys]
        diffs.append(ratio([cand[k] for k in sample]) - ratio([base[k] for k in sample]))
    diffs.sort()
    wins = sum(1 for k in keys if cand[k][0] < base[k][0])
    losses = sum(1 for k in keys if cand[k][0] > base[k][0])
    ties = len(keys) - wins - losses
    return {
        "n": len(keys),
        "cand_wer_pct": round(cand_wer, 2),
        "base_wer_pct": round(base_wer, 2),
        "delta_pp": round(delta, 2),
        "ci95_pp": [round(diffs[int(0.025 * draws)], 2), round(diffs[int(0.975 * draws)], 2)],
        "wins": wins,
        "ties": ties,
        "losses": losses,
    }


def score_row_eval_asr(r: dict) -> dict:
    lang = r["lang"]
    fold_cyrl = lang in ("sr", "hr", "bs", "sr_en")
    ref_w = normalize_eval_asr(r["reference"], fold_cyrillic=fold_cyrl)
    hyp = r["hypothesis"]
    hyp_w = normalize_eval_asr(hyp, fold_cyrillic=fold_cyrl)
    ed, sub, dele, ins = edit_ops_counts(ref_w, hyp_w)
    nl, tl = (
        non_latin_letters(hyp)
        if lang in ("sr", "hr", "bs", "en", "de", "fr", "es", "sr_en", "en_de")
        else (0, 0)
    )
    hyp_low = sr_cyrl_to_latn(hyp).lower() if fold_cyrl else hyp.lower()
    tgt_terms = r.get("target_terms") or []
    forb_terms = r.get("forbidden_terms") or []
    tgt_hits = sum(1 for t in tgt_terms if t.lower() in hyp_low)
    forb_hits = sum(1 for t in forb_terms if t.lower() in hyp_low)
    w_ref = normalize_whisper_en(r["reference"]) if lang == "en" else []
    w_hyp = normalize_whisper_en(hyp) if lang == "en" else []
    w_ed, w_sub, w_del, w_ins = edit_ops_counts(w_ref, w_hyp) if lang == "en" else (0, 0, 0, 0)
    return {
        "id": r["id"],
        "pillar": r["pillar"],
        "lang": lang,
        "mode": r["mode"],
        "duration": r["duration"],
        "reference": r["reference"],
        "hypothesis": hyp,
        "ref_words": len(ref_w),
        "hyp_words": len(hyp_w),
        "edits": ed,
        "sub": sub,
        "del": dele,
        "ins": ins,
        "w_ref_words": len(w_ref),
        "w_hyp_words": len(w_hyp),
        "w_edits": w_ed,
        "w_sub": w_sub,
        "w_del": w_del,
        "w_ins": w_ins,
        "non_latin": nl,
        "total_letters": tl,
        "tgt_hits": tgt_hits,
        "tgt_total": len(tgt_terms),
        "forb_hits": forb_hits,
        "forb_total": len(forb_terms),
        "empty": not bool(hyp.strip()),
        "gen_ms": r.get("gen_ms", r.get("latency_ms", 0.0)),
        "align_ms": r.get("align_ms", 0.0),
        "timestamps": r.get("timestamps"),
    }


def summarize_group(grp: list[dict], *, use_whisper: bool = False) -> dict:
    if use_whisper:
        rw = sum(x["w_ref_words"] for x in grp)
        ed = sum(x["w_edits"] for x in grp)
        sub = sum(x["w_sub"] for x in grp)
        dele = sum(x["w_del"] for x in grp)
        ins = sum(x["w_ins"] for x in grp)
    else:
        rw = sum(x["ref_words"] for x in grp)
        ed = sum(x["edits"] for x in grp)
        sub = sum(x["sub"] for x in grp)
        dele = sum(x["del"] for x in grp)
        ins = sum(x["ins"] for x in grp)
    nl = sum(x["non_latin"] for x in grp)
    tl = sum(x["total_letters"] for x in grp)
    tt = sum(x["tgt_total"] for x in grp)
    th = sum(x["tgt_hits"] for x in grp)
    fh = sum(x["forb_hits"] for x in grp)
    return {
        "n": len(grp),
        "ref_words": rw,
        "hyp_words": sum(x["w_hyp_words"] if use_whisper else x["hyp_words"] for x in grp),
        "edits": ed,
        "wer_pct": round(100.0 * ed / rw, 2) if rw else 0.0,
        "sub_pct": round(100.0 * sub / rw, 2) if rw else 0.0,
        "del_pct": round(100.0 * dele / rw, 2) if rw else 0.0,
        "ins_pct": round(100.0 * ins / rw, 2) if rw else 0.0,
        "non_latin_pct": round(100.0 * nl / tl, 2) if tl else 0.0,
        "empty_count": sum(1 for x in grp if x["empty"]),
        "empty_rate_pct": round(100.0 * sum(1 for x in grp if x["empty"]) / len(grp), 2) if grp else 0.0,
        "halluc_words": sum(x["hyp_words"] for x in grp if x["ref_words"] == 0),
        "tgt_recall_pct": round(100.0 * th / tt, 2) if tt else None,
        "tgt_hits": th,
        "tgt_total": tt,
        "forb_hits": fh,
    }


def analyze_timestamps(rows: list[dict]) -> dict:
    total = len(rows)
    non_empty = [r for r in rows if (r.get("hypothesis") or r.get("source_text") or "").strip()]
    aligned_clips = 0
    error_clips = 0
    aligned_words = 0
    unaligned_words = 0
    mono_v = 0
    neg_dur = 0
    oob = 0
    gen_ms_list = []
    align_ms_list = []
    enc_ms_list = []
    max_tokens = 0
    over_251 = 0
    errors = []
    for r in rows:
        ts = r.get("timestamps") or {}
        if r.get("max_chunk_tokens", 0) > max_tokens:
            max_tokens = r["max_chunk_tokens"]
        if r.get("max_chunk_tokens", 0) > 251:
            over_251 += 1
        if "gen_ms" in r:
            gen_ms_list.append(r["gen_ms"])
        if "enc_ms" in r:
            enc_ms_list.append(r["enc_ms"])
        if "align_ms" in r:
            align_ms_list.append(r["align_ms"])
        aw = ts.get("aligned_words", 0)
        uw = ts.get("unaligned_words", 0)
        err = ts.get("alignment_error")
        aligned_words += aw
        unaligned_words += uw
        mono_v += ts.get("mono_violations", 0)
        neg_dur += ts.get("neg_dur", 0)
        oob += ts.get("oob_words", 0)
        if err:
            error_clips += 1
            if len(errors) < 5:
                errors.append({"id": r["id"], "error": err})
        if aw > 0:
            aligned_clips += 1
    total_words = aligned_words + unaligned_words
    return {
        "total_clips": total,
        "non_empty_clips": len(non_empty),
        "aligned_clips": aligned_clips,
        "error_clips": error_clips,
        "aligned_words": aligned_words,
        "unaligned_words": unaligned_words,
        "word_align_rate_pct": round(100.0 * aligned_words / total_words, 2) if total_words else 0.0,
        "mono_violations": mono_v,
        "neg_dur_words": neg_dur,
        "oob_words": oob,
        "max_chunk_tokens": max_tokens,
        "clips_over_251_tokens": over_251,
        "median_gen_ms": round(statistics.median(gen_ms_list), 2) if gen_ms_list else None,
        "median_enc_ms": round(statistics.median(enc_ms_list), 2) if enc_ms_list else None,
        "median_align_ms": round(statistics.median(align_ms_list), 2) if align_ms_list else None,
        "sample_errors": errors,
    }


def analyze_clean_vs_verbatim(verb_rows: list[dict], clean_rows: list[dict]) -> dict:
    by_id_v = {r["id"]: r for r in verb_rows}
    by_id_c = {r["id"]: r for r in clean_rows}
    keys = sorted(set(by_id_v) & set(by_id_c))
    changed = 0
    filler_removed = 0
    non_filler_removed = 0
    non_filler_added = 0
    samples = []
    for k in keys:
        vt = by_id_v[k]["hypothesis"]
        ct = by_id_c[k]["hypothesis"]
        if vt != ct:
            changed += 1
        vw = normalize_eval_asr(vt)
        cw = normalize_eval_asr(ct)
        ops = Levenshtein.editops(vw, cw)
        del_toks = [vw[op.src_pos] for op in ops if op.tag == "delete"]
        ins_toks = [cw[op.dest_pos] for op in ops if op.tag == "insert"]
        for tok in del_toks:
            if tok in FILLERS:
                filler_removed += 1
            else:
                non_filler_removed += 1
        for tok in ins_toks:
            if tok not in FILLERS:
                non_filler_added += 1
        if vt != ct and len(samples) < 12:
            samples.append({
                "id": k,
                "pillar": by_id_v[k]["pillar"],
                "ref": by_id_v[k]["reference"],
                "verbatim": vt,
                "clean": ct,
            })
    return {
        "clips": len(keys),
        "changed_clips": changed,
        "changed_pct": round(100.0 * changed / len(keys), 2) if keys else 0.0,
        "filler_words_removed": filler_removed,
        "non_filler_words_removed": non_filler_removed,
        "non_filler_words_added": non_filler_added,
        "samples": samples,
    }


def score_long_dictation(cohere_dir: Path) -> dict:
    cases_ref: dict[str, dict] = {}
    cohere_models: dict[str, dict[str, dict[str, dict]]] = {}
    for tag in ("cohere-2.0", "cohere-2.0-nano"):
        rows = read_jsonl(cohere_dir / tag / "long_dictation_rows.jsonl")
        by_mode: dict[str, dict[str, dict]] = defaultdict(dict)
        for r in rows:
            cid = r["id"]
            if cid not in cases_ref:
                cases_ref[cid] = {
                    "id": cid,
                    "subset": r["subset"],
                    "seconds": r["duration"],
                    "targetSeconds": r["targetSeconds"],
                    "reference": r["reference"],
                }
            ref_w = normalize_whisper_en(r["reference"])
            hyp_w = normalize_whisper_en(r["hypothesis"])
            ed, sub, dele, ins = edit_ops_counts(ref_w, hyp_w)
            bkt = next(name for lo, hi, name in LONG_BUCKETS if lo <= r["duration"] < hi)
            by_mode[r["mode"]][cid] = {
                "refWords": len(ref_w),
                "errors": ed,
                "sub": sub,
                "del": dele,
                "ins": ins,
                "subset": r["subset"],
                "bucket": bkt,
                "audioSeconds": r["duration"],
                "gen_ms": r["gen_ms"],
                "align_ms": r["align_ms"],
                "n_chunks": r["n_chunks"],
                "max_chunk_tokens": r["max_chunk_tokens"],
                "text": r["hypothesis"],
                "timestamps": r.get("timestamps"),
            }
        cohere_models[tag] = dict(by_mode)

    baselines_raw: dict[str, dict[str, dict]] = {}
    tar_25 = REPO / "Benchmarks/transcribe/DictationSpeech/results/2026-11-25/raw-runs.tar.gz"
    tar_21 = REPO / "Benchmarks/transcribe/DictationSpeech/results/2026-11-21/raw-runs.tar.gz"
    for bname, tar_p, member in (
        ("qwen3_v3_en", tar_25, "runs/english/replay.jsonl"),
        ("qwen3_v3_auto", tar_25, "runs/after/replay.jsonl"),
        ("qwen3_stock_en", tar_21, "runs/qwen-en/replay.jsonl"),
        ("parakeet_ultra", tar_21, "runs/parakeet-ultra/replay.jsonl"),
        ("parakeet_v3", tar_21, "runs/parakeet-v3/replay.jsonl"),
    ):
        brows = read_jsonl_from_tar(tar_p, member)
        first = {r["id"]: r for r in brows if r.get("pass") == 0 and "id" in r}
        scored = {}
        for cid, c in cases_ref.items():
            ref_w = normalize_whisper_en(c["reference"])
            hyp_w = normalize_whisper_en(first[cid]["text"])
            ed, sub, dele, ins = edit_ops_counts(ref_w, hyp_w)
            bkt = next(name for lo, hi, name in LONG_BUCKETS if lo <= c["seconds"] < hi)
            scored[cid] = {
                "refWords": len(ref_w),
                "errors": ed,
                "sub": sub,
                "del": dele,
                "ins": ins,
                "subset": c["subset"],
                "bucket": bkt,
                "text": first[cid]["text"],
            }
        baselines_raw[bname] = scored

    keys = sorted(cases_ref)

    def summarize_long(per_case: dict[str, dict]) -> dict:
        def agg(ks: list[str]) -> dict:
            rw = sum(per_case[k]["refWords"] for k in ks)
            ed = sum(per_case[k]["errors"] for k in ks)
            return {"wer_pct": round(100.0 * ed / rw, 2), "ref_words": rw, "errors": ed}

        out = {"all": agg(keys)}
        for sub in ("test-clean", "test-other"):
            out[sub] = agg([k for k in keys if per_case[k]["subset"] == sub])
        for _, _, bname in LONG_BUCKETS:
            bks = [k for k in keys if per_case[k]["bucket"] == bname]
            if bks:
                out[bname] = agg(bks)
        return out

    summary = {"baselines": {}, "candidates": {}, "paired_vs_baselines": {}, "timestamps": {}}
    for bname, per_case in baselines_raw.items():
        summary["baselines"][bname] = summarize_long(per_case)

    for tag, modes in cohere_models.items():
        summary["candidates"][tag] = {}
        summary["paired_vs_baselines"][tag] = {}
        for mname, per_case in modes.items():
            summary["candidates"][tag][mname] = summarize_long(per_case)
            cand_pairs = {k: (per_case[k]["errors"], per_case[k]["refWords"]) for k in keys}
            summary["paired_vs_baselines"][tag][mname] = {}
            for bname, b_case in baselines_raw.items():
                base_pairs = {k: (b_case[k]["errors"], b_case[k]["refWords"]) for k in keys}
                summary["paired_vs_baselines"][tag][mname][bname] = paired_wer_bootstrap(
                    cand_pairs, base_pairs, keys
                )
        en_rows = read_jsonl(cohere_dir / tag / "long_dictation_rows.jsonl")
        en_verb_rows = [r for r in en_rows if r["mode"] == "pinned_en_verbatim"]
        summary["timestamps"][tag] = analyze_timestamps(en_verb_rows)
    return summary


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--colab-results", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()

    qwen_root = REPO / "Local/qwen3-asr-finetune-2026-11-20"
    holdout_baselines_paths = {
        "qwen3_1.7b_v3": qwen_root / "runs/v3/sweep/holdout_Qwen3-ASR-1.7B-v3_s1.15/rows.jsonl",
        "qwen3_1.7b_stock": qwen_root / "eval_stock_holdout/rows.jsonl",
        "qwen3_0.6b_v1": qwen_root / "runs/asr06b_v1/sweep/holdout_Qwen3-ASR-0.6B-v1_s1/rows.jsonl",
        "qwen3_0.6b_stock": qwen_root / "eval_stock_06b_holdout/rows.jsonl",
    }
    ami_baselines_paths = {
        "qwen3_1.7b_v3": qwen_root / "runs/v3/sweep/ami_large_Qwen3-ASR-1.7B-v3_s1.15/rows.jsonl",
        "qwen3_1.7b_stock": qwen_root / "runs/eval_stock_ami_large/rows.jsonl",
        "qwen3_0.6b_v1": qwen_root / "runs/asr06b_v1/sweep/ami_large_Qwen3-ASR-0.6B-v1_s1/rows.jsonl",
        "qwen3_0.6b_stock": qwen_root / "runs/eval_stock_06b_ami_large/rows.jsonl",
    }

    holdout_baselines = {
        k: [score_row_eval_asr(r) for r in read_jsonl(p)]
        for k, p in holdout_baselines_paths.items()
    }
    ami_baselines = {
        k: [score_row_eval_asr(r) for r in read_jsonl(p)]
        for k, p in ami_baselines_paths.items()
    }

    cohere_holdout = {}
    cohere_ami = {}
    cohere_fa = {}
    for tag in ("cohere-2.0", "cohere-2.0-nano"):
        cohere_holdout[tag] = [
            score_row_eval_asr(r) for r in read_jsonl(args.colab_results / tag / "holdout_rows.jsonl")
        ]
        cohere_ami[tag] = [
            score_row_eval_asr(r) for r in read_jsonl(args.colab_results / tag / "ami_large_rows.jsonl")
        ]
        cohere_fa[tag] = read_jsonl(args.colab_results / tag / "ami_forced_align_qwen_v3.jsonl")

    def group_ami(rows: list[dict], mode: str | None) -> dict:
        sel = [r for r in rows if mode is None or r["mode"] == mode]
        out = {}
        for pillar in ("ami_ihm", "ami_sdm"):
            p_rows = [r for r in sel if r["pillar"] == pillar]
            out[pillar] = {
                "eval_asr_norm": summarize_group(p_rows, use_whisper=False),
                "whisper_en_norm": summarize_group(p_rows, use_whisper=True),
                "short_lt4s_eval_asr": summarize_group([r for r in p_rows if r["duration"] < 4.0], use_whisper=False),
                "long_ge4s_eval_asr": summarize_group([r for r in p_rows if r["duration"] >= 4.0], use_whisper=False),
                "short_lt4s_whisper": summarize_group([r for r in p_rows if r["duration"] < 4.0], use_whisper=True),
                "long_ge4s_whisper": summarize_group([r for r in p_rows if r["duration"] >= 4.0], use_whisper=True),
            }
        return out

    ami_summary = {
        "baselines": {k: group_ami(v, None) for k, v in ami_baselines.items()},
        "candidates": {},
        "paired_vs_baselines": {},
        "clean_vs_verbatim": {},
        "timestamps": {},
        "standalone_forced_align_qwen_v3": {},
    }

    for tag in ("cohere-2.0", "cohere-2.0-nano"):
        rows = cohere_ami[tag]
        ami_summary["candidates"][tag] = {
            m: group_ami(rows, m) for m in ("pinned_en_verbatim", "auto_verbatim", "pinned_en_clean")
        }
        ami_summary["paired_vs_baselines"][tag] = {}
        for m in ("pinned_en_verbatim", "auto_verbatim", "pinned_en_clean"):
            m_rows = {r["id"]: r for r in rows if r["mode"] == m}
            ami_summary["paired_vs_baselines"][tag][m] = {}
            for bname, brows in ami_baselines.items():
                b_map = {r["id"]: r for r in brows}
                ami_summary["paired_vs_baselines"][tag][m][bname] = {}
                for pillar in ("ami_ihm", "ami_sdm"):
                    p_ids = sorted(k for k, r in b_map.items() if r["pillar"] == pillar)
                    ami_summary["paired_vs_baselines"][tag][m][bname][pillar] = {
                        "eval_asr_norm": paired_wer_bootstrap(
                            {k: (m_rows[k]["edits"], m_rows[k]["ref_words"]) for k in p_ids},
                            {k: (b_map[k]["edits"], b_map[k]["ref_words"]) for k in p_ids},
                            p_ids,
                        ),
                        "whisper_en_norm": paired_wer_bootstrap(
                            {k: (m_rows[k]["w_edits"], m_rows[k]["w_ref_words"]) for k in p_ids},
                            {k: (b_map[k]["w_edits"], b_map[k]["w_ref_words"]) for k in p_ids},
                            p_ids,
                        ),
                    }
        ami_summary["clean_vs_verbatim"][tag] = analyze_clean_vs_verbatim(
            [r for r in rows if r["mode"] == "pinned_en_verbatim"],
            [r for r in rows if r["mode"] == "pinned_en_clean"],
        )
        raw_ami = read_jsonl(args.colab_results / tag / "ami_large_rows.jsonl")
        ami_summary["timestamps"][tag] = analyze_timestamps(
            [r for r in raw_ami if r["mode"] == "pinned_en_verbatim"]
        )
        ami_summary["standalone_forced_align_qwen_v3"][tag] = analyze_timestamps(cohere_fa[tag])

    def summarize_holdout(rows: list[dict], is_cohere: bool) -> dict:
        by_key: dict[tuple[str, str, str], list[dict]] = defaultdict(list)
        for r in rows:
            by_key[(r["pillar"], r["lang"], r["mode"])].append(r)

        def pool(items: list[tuple[str, str, str]], *, use_whisper: bool = False) -> dict:
            merged = []
            for k in items:
                merged.extend(by_key.get(k, []))
            return summarize_group(merged, use_whisper=use_whisper)

        out = {
            "guard_supported_auto_en_de_fr_es": pool(
                [("guard_lang", lg, "auto") for lg in ("en", "de", "fr", "es")]
            ),
            "guard_per_lang_auto": {
                lg: summarize_group(by_key.get(("guard_lang", lg, "auto"), []))
                for lg in ("en", "de", "fr", "es", "ru")
            },
            "guard_en_whisper_auto": summarize_group(
                by_key.get(("guard_lang", "en", "auto"), []), use_whisper=True
            ),
            "south_slavic_auto": pool(
                [("south_slavic", lg, "auto") for lg in ("sr", "hr", "bs")]
            ),
            "south_slavic_per_lang_auto": {
                lg: summarize_group(by_key.get(("south_slavic", lg, "auto"), []))
                for lg in ("sr", "hr", "bs")
            },
            "ood_voxpopuli_hr_auto": summarize_group(by_key.get(("ood_voxpopuli_hr", "hr", "auto"), [])),
            "code_switch_en_de_auto": summarize_group(by_key.get(("code_switch", "en_de", "auto"), [])),
            "code_switch_sr_en_auto": summarize_group(by_key.get(("code_switch", "sr_en", "auto"), [])),
            "ami_ihm_pinned_en": summarize_group(by_key.get(("ami_ihm", "en", "pinned_en"), [])),
            "ami_sdm_pinned_en": summarize_group(by_key.get(("ami_sdm", "en", "pinned_en"), [])),
            "dictation_silence_auto": summarize_group(by_key.get(("dictation_silence", "none", "auto"), [])),
            "dictation_vocab_bias_en_auto": summarize_group(by_key.get(("dictation_vocab_bias", "en", "auto"), [])),
            "dictation_vocab_bias_sr_auto": summarize_group(by_key.get(("dictation_vocab_bias", "sr", "auto"), [])),
            "dictation_distractor_en_auto": summarize_group(by_key.get(("dictation_distractor", "en", "auto"), [])),
            "dictation_distractor_sr_auto": summarize_group(by_key.get(("dictation_distractor", "sr", "auto"), [])),
        }
        if is_cohere:
            out["guard_supported_pinned_en_de_fr_es"] = pool(
                [("guard_lang", lg, f"pinned_{lg}") for lg in ("en", "de", "fr", "es")]
            )
            out["guard_per_lang_pinned"] = {
                lg: summarize_group(by_key.get(("guard_lang", lg, f"pinned_{lg}"), []))
                for lg in ("en", "de", "fr", "es")
            }
            out["guard_en_whisper_pinned"] = summarize_group(
                by_key.get(("guard_lang", "en", "pinned_en"), []), use_whisper=True
            )
            out["ami_ihm_auto"] = summarize_group(by_key.get(("ami_ihm", "en", "auto"), []))
            out["ami_sdm_auto"] = summarize_group(by_key.get(("ami_sdm", "en", "auto"), []))
            out["dictation_silence_pinned_en"] = summarize_group(
                by_key.get(("dictation_silence", "none", "pinned_en"), [])
            )
            out["dictation_vocab_bias_en_pinned"] = summarize_group(
                by_key.get(("dictation_vocab_bias", "en", "pinned_en"), [])
            )
            out["dictation_distractor_en_pinned"] = summarize_group(
                by_key.get(("dictation_distractor", "en", "pinned_en"), [])
            )
            out["unsupported_samples"] = {
                key: [
                    {"id": r["id"], "ref": r["reference"][:120], "hyp": r["hypothesis"][:120]}
                    for r in by_key.get(key_t, [])[:3]
                ]
                for key, key_t in (
                    ("ru", ("guard_lang", "ru", "auto")),
                    ("sr", ("south_slavic", "sr", "auto")),
                    ("hr", ("south_slavic", "hr", "auto")),
                    ("sr_en", ("code_switch", "sr_en", "auto")),
                    ("en_de", ("code_switch", "en_de", "auto")),
                )
            }
        return out

    holdout_summary = {
        "baselines": {k: summarize_holdout(v, False) for k, v in holdout_baselines.items()},
        "candidates": {k: summarize_holdout(v, True) for k, v in cohere_holdout.items()},
        "paired_guard_supported_vs_qwen_v3": {},
    }
    qv3_guard = {
        r["id"]: r
        for r in holdout_baselines["qwen3_1.7b_v3"]
        if r["pillar"] == "guard_lang" and r["lang"] in ("en", "de", "fr", "es") and r["mode"] == "auto"
    }
    q06_guard = {
        r["id"]: r
        for r in holdout_baselines["qwen3_0.6b_v1"]
        if r["pillar"] == "guard_lang" and r["lang"] in ("en", "de", "fr", "es") and r["mode"] == "auto"
    }
    g_ids = sorted(qv3_guard)
    for tag in ("cohere-2.0", "cohere-2.0-nano"):
        c_auto = {
            r["id"]: r
            for r in cohere_holdout[tag]
            if r["pillar"] == "guard_lang" and r["lang"] in ("en", "de", "fr", "es") and r["mode"] == "auto"
        }
        c_pin = {
            r["id"]: r
            for r in cohere_holdout[tag]
            if r["pillar"] == "guard_lang" and r["lang"] in ("en", "de", "fr", "es") and r["mode"] == f"pinned_{r['lang']}"
        }
        holdout_summary["paired_guard_supported_vs_qwen_v3"][tag] = {
            "auto_vs_qwen1.7b_v3": paired_wer_bootstrap(
                {k: (c_auto[k]["edits"], c_auto[k]["ref_words"]) for k in g_ids},
                {k: (qv3_guard[k]["edits"], qv3_guard[k]["ref_words"]) for k in g_ids},
                g_ids,
            ),
            "pinned_vs_qwen1.7b_v3": paired_wer_bootstrap(
                {k: (c_pin[k]["edits"], c_pin[k]["ref_words"]) for k in g_ids},
                {k: (qv3_guard[k]["edits"], qv3_guard[k]["ref_words"]) for k in g_ids},
                g_ids,
            ),
            "auto_vs_qwen0.6b_v1": paired_wer_bootstrap(
                {k: (c_auto[k]["edits"], c_auto[k]["ref_words"]) for k in g_ids},
                {k: (q06_guard[k]["edits"], q06_guard[k]["ref_words"]) for k in g_ids},
                g_ids,
            ),
        }

    run_meta = json.loads((args.colab_results / "run_meta.json").read_text(encoding="utf-8"))
    long_summary = score_long_dictation(args.colab_results)

    report_data = {
        "run_meta": run_meta,
        "ami_large_400": ami_summary,
        "holdout_466": holdout_summary,
        "long_dictation_32": long_summary,
    }
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(report_data, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(f"Wrote {args.out}")


if __name__ == "__main__":
    main()
