from __future__ import annotations

import argparse
from collections import Counter, defaultdict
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
LONG_BUCKETS = [(0, 45, "30 s"), (45, 75, "60 s"), (75, 105, "90 s"), (105, 1e9, "120 s")]

IJEK_TO_EKAV_STEMS = [
    ("nijesu", "nisu"), ("nijesam", "nisam"), ("nijesi", "nisi"), ("nijesmo", "nismo"), ("nijeste", "niste"),
    ("sjutra", "sutra"), ("mlijeko", "mleko"), ("vrijeme", "vreme"), ("dijete", "dete"), ("djeca", "deca"),
    ("riječ", "reč"), ("mjesto", "mesto"), ("mjesta", "mesta"), ("mjestu", "mestu"), ("gdje", "gde"),
    ("uvijek", "uvek"), ("lijep", "lep"), ("svijet", "svet"), ("cijel", "cel"), ("prijedlog", "predlog"),
    ("rješenj", "rešenj"), ("sljedeć", "sledeć"), ("posljednj", "poslednj"), ("vidjet", "videt"),
    ("htjet", "htet"), ("djelov", "delov"), ("djelo", "delo"), ("mjere", "mere"), ("mjera", "mera"),
    ("mjeru", "meru"), ("vjerov", "verov"), ("vjeruj", "veruj"), ("predsjednik", "predsednik"),
    ("sjednic", "sednic"), ("ovdje", "ovde"), ("negdje", "negde"), ("nigdje", "nigde"),
    ("promjen", "promen"), ("primjen", "primen"), ("izmjena", "izmena"), ("izmjen", "izmen"),
    ("razumij", "razum"), ("svjedok", "svedok"), ("odjelj", "odelj"), ("dijel", "del"),
    ("ljet", "let"), ("snijeg", "sneg"), ("bije", "be"), ("uspjeh", "uspeh"), ("uspješ", "uspeš"),
    ("prije", "pre"), ("poslije", "posle"), ("dvoje", "dvoje"), ("tijelo", "telo"), ("cijen", "cen"),
    ("ocjen", "ocen"), ("procjen", "procen"), ("savjet", "savet"), ("vijeć", "već"), ("izvještaj", "izveštaj"),
    ("rješav", "rešav"), ("utjecaj", "uticaj"), ("tjedan", "nedelj"), ("tjedno", "nedeljno"),
]


def sr_cyrl_to_latn(text: str) -> str:
    s = text or ""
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
    s = s.replace("…", " ")
    s = re.sub(r"\.{2,}", " ", s)
    s = re.sub(r"\b(\d{1,2}):([0-5]\d)\b", r"\1\2", s)
    return EN_NORM(s).split()


def edit_ops_counts(ref: list[str], hyp: list[str]) -> tuple[int, int, int, int]:
    ops = Levenshtein.editops(ref, hyp)
    sub = sum(1 for op in ops if op.tag == "replace")
    ins = sum(1 for op in ops if op.tag == "insert")
    dele = sum(1 for op in ops if op.tag == "delete")
    return len(ops), sub, dele, ins


def cer_counts(ref: str, hyp: str, *, fold_cyrillic: bool = False) -> tuple[int, int]:
    r_str = " ".join(normalize_eval_asr(ref, fold_cyrillic=fold_cyrillic))
    h_str = " ".join(normalize_eval_asr(hyp, fold_cyrillic=fold_cyrillic))
    return Levenshtein.distance(r_str, h_str), len(r_str)


def non_latin_letters(text: str) -> tuple[int, int]:
    total, non_lat = 0, 0
    for ch in text:
        if ch.isalpha():
            total += 1
            if not LATIN_RE.match(ch):
                non_lat += 1
    return non_lat, total


def score_ijekavica(ref: str, hyp: str) -> tuple[int, int, int]:
    rw = normalize_eval_asr(ref, fold_cyrillic=True)
    hw_counts = Counter(normalize_eval_asr(hyp, fold_cyrillic=True))
    targets = []
    for w in rw:
        for ij_stem, ek_stem in IJEK_TO_EKAV_STEMS:
            if ij_stem != ek_stem and w.startswith(ij_stem):
                targets.append((w, ij_stem, ek_stem, ek_stem + w[len(ij_stem):]))
                break
    status = [None] * len(targets)
    for idx, (w, _ij_stem, _ek_stem, _ek_word) in enumerate(targets):
        if hw_counts[w] > 0:
            hw_counts[w] -= 1
            status[idx] = "kept"
    for idx, (_w, _ij_stem, _ek_stem, ek_word) in enumerate(targets):
        if status[idx] is None and hw_counts[ek_word] > 0:
            hw_counts[ek_word] -= 1
            status[idx] = "ekav"
    for idx, (_w, ij_stem, ek_stem, _ek_word) in enumerate(targets):
        if status[idx] is not None:
            continue
        ij_match = next((h for h, count in hw_counts.items() if count > 0 and h.startswith(ij_stem)), None)
        if ij_match is not None:
            hw_counts[ij_match] -= 1
            status[idx] = "kept"
        elif len(ek_stem) >= 4:
            ek_match = next((h for h, count in hw_counts.items() if count > 0 and h.startswith(ek_stem)), None)
            if ek_match is not None:
                hw_counts[ek_match] -= 1
                status[idx] = "ekav"
    return len(targets), status.count("kept"), status.count("ekav")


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


def score_row(cid: str, pillar: str, lang: str, duration: float, ref: str, hyp: str, *,
              target_terms: list[str] | None = None, forbidden_terms: list[str] | None = None,
              extra: dict | None = None) -> dict:
    fold_cyrl = lang in ("sr", "hr", "bs", "cnr", "sr_en")
    ref_w = normalize_eval_asr(ref, fold_cyrillic=fold_cyrl)
    hyp_w = normalize_eval_asr(hyp, fold_cyrillic=fold_cyrl)
    ed, sub, dele, ins = edit_ops_counts(ref_w, hyp_w)
    ced, clen = cer_counts(ref, hyp, fold_cyrillic=fold_cyrl)
    nl, tl = (
        non_latin_letters(hyp)
        if lang in ("sr", "hr", "bs", "cnr", "en", "de", "fr", "es", "sr_en", "en_de")
        else (0, 0)
    )
    hyp_low = sr_cyrl_to_latn(hyp).lower() if fold_cyrl else (hyp or "").lower()
    tgt = target_terms or []
    forb = forbidden_terms or []
    tgt_hits = sum(1 for t in tgt if t.lower() in hyp_low)
    forb_hits = sum(1 for t in forb if t.lower() in hyp_low)
    w_ref = normalize_whisper_en(ref) if lang == "en" else []
    w_hyp = normalize_whisper_en(hyp) if lang == "en" else []
    w_ed, w_sub, w_del, w_ins = edit_ops_counts(w_ref, w_hyp) if lang == "en" else (0, 0, 0, 0)
    res = {
        "id": cid,
        "pillar": pillar,
        "lang": lang,
        "duration": duration,
        "reference": ref,
        "hypothesis": hyp,
        "ref_words": len(ref_w),
        "hyp_words": len(hyp_w),
        "edits": ed,
        "sub": sub,
        "del": dele,
        "ins": ins,
        "cer_edits": ced,
        "cer_chars": clen,
        "w_ref_words": len(w_ref),
        "w_hyp_words": len(w_hyp),
        "w_edits": w_ed,
        "w_sub": w_sub,
        "w_del": w_del,
        "w_ins": w_ins,
        "non_latin": nl,
        "total_letters": tl,
        "tgt_hits": tgt_hits,
        "tgt_total": len(tgt),
        "forb_hits": forb_hits,
        "forb_total": len(forb),
        "empty": not bool((hyp or "").strip()),
    }
    if extra:
        res.update(extra)
    return res


def summarize_group(grp: list[dict], *, use_whisper: bool = False) -> dict:
    if use_whisper:
        rw = sum(x["w_ref_words"] for x in grp)
        ed = sum(x["w_edits"] for x in grp)
        sub = sum(x["w_sub"] for x in grp)
        dele = sum(x["w_del"] for x in grp)
        ins = sum(x["w_ins"] for x in grp)
        hw = sum(x["w_hyp_words"] for x in grp)
    else:
        rw = sum(x["ref_words"] for x in grp)
        ed = sum(x["edits"] for x in grp)
        sub = sum(x["sub"] for x in grp)
        dele = sum(x["del"] for x in grp)
        ins = sum(x["ins"] for x in grp)
        hw = sum(x["hyp_words"] for x in grp)
    ced = sum(x["cer_edits"] for x in grp)
    clen = sum(x["cer_chars"] for x in grp)
    nl = sum(x["non_latin"] for x in grp)
    tl = sum(x["total_letters"] for x in grp)
    tt = sum(x["tgt_total"] for x in grp)
    th = sum(x["tgt_hits"] for x in grp)
    fh = sum(x["forb_hits"] for x in grp)
    non_empty = [x for x in grp if not x["empty"]]
    ne_rw = sum(x["w_ref_words"] if use_whisper else x["ref_words"] for x in non_empty)
    ne_ed = sum(x["w_edits"] if use_whisper else x["edits"] for x in non_empty)
    return {
        "n": len(grp),
        "ref_words": rw,
        "hyp_words": hw,
        "edits": ed,
        "wer_pct": round(100.0 * ed / rw, 2) if rw else 0.0,
        "cer_pct": round(100.0 * ced / clen, 2) if clen else 0.0,
        "non_empty_wer_pct": round(100.0 * ne_ed / ne_rw, 2) if ne_rw else 0.0,
        "sub_pct": round(100.0 * sub / rw, 2) if rw else 0.0,
        "del_pct": round(100.0 * dele / rw, 2) if rw else 0.0,
        "ins_pct": round(100.0 * ins / rw, 2) if rw else 0.0,
        "non_latin_pct": round(100.0 * nl / tl, 2) if tl else 0.0,
        "empty_count": sum(1 for x in grp if x["empty"]),
        "empty_rate_pct": round(100.0 * sum(1 for x in grp if x["empty"]) / len(grp), 2) if grp else 0.0,
        "halluc_words": sum(x["hyp_words"] for x in grp if x["ref_words"] == 0),
        "halluc_clips": sum(1 for x in grp if x["ref_words"] == 0 and not x["empty"]),
        "tgt_recall_pct": round(100.0 * th / tt, 2) if tt else None,
        "tgt_hits": th,
        "tgt_total": tt,
        "forb_hits": fh,
    }


def analyze_timestamps(rows: list[dict]) -> dict:
    total = len(rows)
    non_empty = [r for r in rows if (r.get("hypothesis") or "").strip()]
    aligned_clips = 0
    aligned_words = 0
    mono_v = 0
    neg_dur = 0
    oob = 0
    decode_ms = []
    lid_ms = []
    for r in rows:
        ts = r.get("timestamps") or {}
        aw = ts.get("aligned_words", 0)
        aligned_words += aw
        mono_v += ts.get("mono_violations", 0)
        neg_dur += ts.get("neg_dur", 0)
        oob += ts.get("oob_words", 0)
        if aw > 0:
            aligned_clips += 1
        if "decode_ms" in r:
            decode_ms.append(r["decode_ms"])
        if r.get("lid_ms", 0) > 0:
            lid_ms.append(r["lid_ms"])
    return {
        "total_clips": total,
        "non_empty_clips": len(non_empty),
        "aligned_clips": aligned_clips,
        "aligned_words": aligned_words,
        "mono_violations": mono_v,
        "neg_dur_words": neg_dur,
        "oob_words": oob,
        "median_decode_ms": round(statistics.median(decode_ms), 2) if decode_ms else None,
        "median_lid_ms": round(statistics.median(lid_ms), 2) if lid_ms else None,
    }


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--results-dir", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()

    qwen_root = REPO / "Local/qwen3-asr-finetune-2026-11-20"
    v4_root = REPO / "Local/qwen3-asr-v4-cohere-2026-12-21/eval_results"
    cohere_root = REPO / "Local/cohere-transcribe-2-eval-2026-12-08/results"
    v5_preds_path = REPO / "Local/qwen3-asr-v5-balkan-2026-12-22/downloaded/eval/preds/qwen3_asr_1.7b_v5.jsonl"
    lb_preds_dir = REPO / "Local/south-slavic-asr-leaderboard-2026-12-22/results/leaderboard/preds"
    lb_h2h_dir = REPO / "Local/south-slavic-asr-leaderboard-2026-12-22/results/leaderboard/preds_h2h"

    holdout_cases = {
        c["id"]: c
        for c in json.loads((qwen_root / "eval_data/holdout_manifest.json").read_text(encoding="utf-8"))["cases"]
    }
    ami_cases = {
        c["id"]: c
        for c in json.loads((qwen_root / "eval_data/ami_large_manifest.json").read_text(encoding="utf-8"))["cases"]
    }

    tiny_ami_by_tag: dict[str, list[dict]] = defaultdict(list)
    tiny_ami_raw_by_tag: dict[str, list[dict]] = defaultdict(list)
    for r in read_jsonl(args.results_dir / "ami_tinyasr.jsonl"):
        cid, tag = r["id"].split("||")
        c = ami_cases[cid]
        tiny_ami_raw_by_tag[tag].append(r)
        tiny_ami_by_tag[tag].append(score_row(
            cid, c["pillar"], "en", r["audio_s"], c["reference"], r["hypothesis"],
            extra={"lid_lang": r["lid_lang"], "lid_prob": r["lid_prob"], "decode_ms": r["decode_ms"]},
        ))

    v5_all = read_jsonl(v5_preds_path)
    v5_ami_400 = []
    for r in v5_all:
        if r["id"].startswith("ami__"):
            cid = r["id"][5:]
            c = ami_cases[cid]
            v5_ami_400.append(score_row(cid, c["pillar"], "en", c["duration"], c["reference"], r["hyp"]))

    ami_baselines: dict[str, list[dict]] = {
        "qwen3_1.7b_v5": v5_ami_400,
        "qwen3_1.7b_v4": [
            score_row(r["id"], r["pillar"], "en", r["duration"], r["reference"], r["hypothesis"])
            for r in read_jsonl(v4_root / "qwen3_asr_1.7b_v4/ami_large/rows.jsonl")
        ],
        "qwen3_1.7b_v3": [
            score_row(r["id"], r["pillar"], "en", r["duration"], r["reference"], r["hypothesis"])
            for r in read_jsonl(qwen_root / "runs/v3/sweep/ami_large_Qwen3-ASR-1.7B-v3_s1.15/rows.jsonl")
        ],
        "qwen3_0.6b_v2": [
            score_row(r["id"], r["pillar"], "en", r["duration"], r["reference"], r["hypothesis"])
            for r in read_jsonl(v4_root / "qwen3_asr_0.6b_v2/ami_large/rows.jsonl")
        ],
        "qwen3_0.6b_v1": [
            score_row(r["id"], r["pillar"], "en", r["duration"], r["reference"], r["hypothesis"])
            for r in read_jsonl(qwen_root / "runs/asr06b_v1/sweep/ami_large_Qwen3-ASR-0.6B-v1_s1/rows.jsonl")
        ],
        "cohere_2.0": [
            score_row(r["id"], r["pillar"], "en", r["duration"], r["reference"], r["hypothesis"])
            for r in read_jsonl(cohere_root / "cohere-2.0/ami_large_rows.jsonl")
            if r["mode"] == "pinned_en_verbatim"
        ],
        "cohere_2.0_nano": [
            score_row(r["id"], r["pillar"], "en", r["duration"], r["reference"], r["hypothesis"])
            for r in read_jsonl(cohere_root / "cohere-2.0-nano/ami_large_rows.jsonl")
            if r["mode"] == "pinned_en_verbatim"
        ],
    }

    def group_ami(rows: list[dict]) -> dict:
        out = {}
        for pillar in ("ami_ihm", "ami_sdm"):
            pr = [r for r in rows if r["pillar"] == pillar]
            out[pillar] = {
                "raw": summarize_group(pr, use_whisper=False),
                "whisper": summarize_group(pr, use_whisper=True),
                "short_lt4s_whisper": summarize_group([r for r in pr if r["duration"] < 4.0], use_whisper=True),
                "long_ge4s_whisper": summarize_group([r for r in pr if r["duration"] >= 4.0], use_whisper=True),
            }
        return out

    ami_summary = {
        "tinyasr": {tag: group_ami(rows) for tag, rows in sorted(tiny_ami_by_tag.items())},
        "baselines": {name: group_ami(rows) for name, rows in ami_baselines.items()},
        "timestamps": {tag: analyze_timestamps(rows) for tag, rows in sorted(tiny_ami_raw_by_tag.items())},
        "tinylid_ami_confusion": {},
        "paired_vs_baselines": {},
    }
    for pillar in ("ami_ihm", "ami_sdm"):
        cnt = Counter(r["lid_lang"] for r in tiny_ami_by_tag["enruuk_auto"] if r["pillar"] == pillar)
        ami_summary["tinylid_ami_confusion"][pillar] = dict(cnt.most_common())

    for tag in ("enruuk_b4", "enruuk_b1", "enruuk_auto", "enruuk_session_b4", "enesitpt_b4"):
        t_map = {r["id"]: r for r in tiny_ami_by_tag[tag]}
        ami_summary["paired_vs_baselines"][tag] = {}
        for bname, brows in ami_baselines.items():
            b_map = {r["id"]: r for r in brows}
            ami_summary["paired_vs_baselines"][tag][bname] = {}
            for pillar in ("ami_ihm", "ami_sdm"):
                ids = sorted(k for k, r in b_map.items() if r["pillar"] == pillar and k in t_map)
                ami_summary["paired_vs_baselines"][tag][bname][pillar] = {
                    "raw": paired_wer_bootstrap(
                        {k: (t_map[k]["edits"], t_map[k]["ref_words"]) for k in ids},
                        {k: (b_map[k]["edits"], b_map[k]["ref_words"]) for k in ids},
                        ids,
                    ),
                    "whisper": paired_wer_bootstrap(
                        {k: (t_map[k]["w_edits"], t_map[k]["w_ref_words"]) for k in ids},
                        {k: (b_map[k]["w_edits"], b_map[k]["w_ref_words"]) for k in ids},
                        ids,
                    ),
                }

    tiny_holdout_by_tag: dict[str, list[dict]] = defaultdict(list)
    for r in read_jsonl(args.results_dir / "holdout_tinyasr.jsonl"):
        cid, tag = r["id"].split("||")
        c = holdout_cases[cid]
        tiny_holdout_by_tag[tag].append(score_row(
            cid, c["pillar"], c["lang"], r["audio_s"], c["reference"], r["hypothesis"],
            target_terms=c.get("target_terms"), forbidden_terms=c.get("forbidden_terms"),
            extra={"lid_lang": r["lid_lang"], "lid_prob": r["lid_prob"], "lid_ms": r["lid_ms"], "decode_ms": r["decode_ms"]},
        ))

    holdout_baselines: dict[str, list[dict]] = {
        "qwen3_1.7b_v4": [
            score_row(r["id"], r["pillar"], r["lang"], r["duration"], r["reference"], r["hypothesis"],
                      target_terms=holdout_cases[r["id"]].get("target_terms"),
                      forbidden_terms=holdout_cases[r["id"]].get("forbidden_terms"))
            for r in read_jsonl(v4_root / "qwen3_asr_1.7b_v4/holdout/rows.jsonl")
        ],
        "qwen3_1.7b_v3": [
            score_row(r["id"], r["pillar"], r["lang"], r["duration"], r["reference"], r["hypothesis"],
                      target_terms=holdout_cases[r["id"]].get("target_terms"),
                      forbidden_terms=holdout_cases[r["id"]].get("forbidden_terms"))
            for r in read_jsonl(qwen_root / "runs/v3/sweep/holdout_Qwen3-ASR-1.7B-v3_s1.15/rows.jsonl")
        ],
        "qwen3_0.6b_v2": [
            score_row(r["id"], r["pillar"], r["lang"], r["duration"], r["reference"], r["hypothesis"],
                      target_terms=holdout_cases[r["id"]].get("target_terms"),
                      forbidden_terms=holdout_cases[r["id"]].get("forbidden_terms"))
            for r in read_jsonl(v4_root / "qwen3_asr_0.6b_v2/holdout/rows.jsonl")
        ],
        "qwen3_0.6b_v1": [
            score_row(r["id"], r["pillar"], r["lang"], r["duration"], r["reference"], r["hypothesis"],
                      target_terms=holdout_cases[r["id"]].get("target_terms"),
                      forbidden_terms=holdout_cases[r["id"]].get("forbidden_terms"))
            for r in read_jsonl(qwen_root / "runs/asr06b_v1/sweep/holdout_Qwen3-ASR-0.6B-v1_s1/rows.jsonl")
        ],
        "cohere_2.0_auto": [
            score_row(r["id"], r["pillar"], r["lang"], r["duration"], r["reference"], r["hypothesis"],
                      target_terms=holdout_cases[r["id"]].get("target_terms"),
                      forbidden_terms=holdout_cases[r["id"]].get("forbidden_terms"))
            for r in read_jsonl(cohere_root / "cohere-2.0/holdout_rows.jsonl")
            if r["mode"] == "auto"
        ],
        "cohere_2.0_nano_auto": [
            score_row(r["id"], r["pillar"], r["lang"], r["duration"], r["reference"], r["hypothesis"],
                      target_terms=holdout_cases[r["id"]].get("target_terms"),
                      forbidden_terms=holdout_cases[r["id"]].get("forbidden_terms"))
            for r in read_jsonl(cohere_root / "cohere-2.0-nano/holdout_rows.jsonl")
            if r["mode"] == "auto"
        ],
    }

    def summarize_holdout_bucket(rows: list[dict]) -> dict:
        by_pl: dict[tuple[str, str], list[dict]] = defaultdict(list)
        for r in rows:
            by_pl[(r["pillar"], r["lang"])].append(r)

        def pool(keys: list[tuple[str, str]]) -> dict:
            m = []
            for k in keys:
                m.extend(by_pl.get(k, []))
            return summarize_group(m)

        out = {
            "guard_eu4": pool([("guard_lang", lg) for lg in ("en", "de", "fr", "es")]),
            "guard_5lang": pool([("guard_lang", lg) for lg in ("en", "de", "fr", "es", "ru")]),
            "guard_per_lang": {lg: summarize_group(by_pl.get(("guard_lang", lg), [])) for lg in ("en", "de", "fr", "es", "ru")},
            "south_slavic": pool([("south_slavic", lg) for lg in ("sr", "hr", "bs")]),
            "south_slavic_per_lang": {lg: summarize_group(by_pl.get(("south_slavic", lg), [])) for lg in ("sr", "hr", "bs")},
            "ood_voxpopuli_hr": summarize_group(by_pl.get(("ood_voxpopuli_hr", "hr"), [])),
            "code_switch_en_de": summarize_group(by_pl.get(("code_switch", "en_de"), [])),
            "code_switch_sr_en": summarize_group(by_pl.get(("code_switch", "sr_en"), [])),
            "ami_ihm": summarize_group(by_pl.get(("ami_ihm", "en"), [])),
            "ami_sdm": summarize_group(by_pl.get(("ami_sdm", "en"), [])),
            "dictation_silence": summarize_group(by_pl.get(("dictation_silence", "none"), [])),
            "dictation_vocab_bias_en": summarize_group(by_pl.get(("dictation_vocab_bias", "en"), [])),
            "dictation_vocab_bias_sr": summarize_group(by_pl.get(("dictation_vocab_bias", "sr"), [])),
            "dictation_distractor_en": summarize_group(by_pl.get(("dictation_distractor", "en"), [])),
            "dictation_distractor_sr": summarize_group(by_pl.get(("dictation_distractor", "sr"), [])),
        }
        return out

    holdout_summary = {
        "tinyasr": {tag: summarize_holdout_bucket(rows) for tag, rows in sorted(tiny_holdout_by_tag.items())},
        "baselines": {name: summarize_holdout_bucket(rows) for name, rows in holdout_baselines.items()},
        "tinylid_holdout_accuracy": {},
        "paired_vs_baselines": {},
    }
    lid_by_pl: dict[str, Counter] = defaultdict(Counter)
    for r in tiny_holdout_by_tag["auto_lid"]:
        lid_by_pl[f"{r['pillar']}:{r['lang']}"][r["lid_lang"]] += 1
    holdout_summary["tinylid_holdout_accuracy"] = {k: dict(v.most_common()) for k, v in sorted(lid_by_pl.items())}

    for tag in ("pinned", "auto_lid"):
        t_map = {r["id"]: r for r in tiny_holdout_by_tag[tag]}
        holdout_summary["paired_vs_baselines"][tag] = {}
        for bname in ("qwen3_1.7b_v4", "qwen3_1.7b_v3", "qwen3_0.6b_v2", "cohere_2.0_nano_auto"):
            b_map = {r["id"]: r for r in holdout_baselines[bname]}
            holdout_summary["paired_vs_baselines"][tag][bname] = {}
            for sname, pred_fn in (
                ("guard_eu4", lambda r: r["pillar"] == "guard_lang" and r["lang"] in ("en", "de", "fr", "es")),
                ("guard_5lang", lambda r: r["pillar"] == "guard_lang"),
                ("south_slavic_sr_hr_bs", lambda r: r["pillar"] == "south_slavic"),
                ("ood_voxpopuli_hr", lambda r: r["pillar"] == "ood_voxpopuli_hr"),
            ):
                ids = sorted(k for k, r in b_map.items() if pred_fn(r) and k in t_map)
                holdout_summary["paired_vs_baselines"][tag][bname][sname] = paired_wer_bootstrap(
                    {k: (t_map[k]["edits"], t_map[k]["ref_words"]) for k in ids},
                    {k: (b_map[k]["edits"], b_map[k]["ref_words"]) for k in ids},
                    ids,
                )

    long_ref_map: dict[str, dict] = {}
    for r in read_jsonl(cohere_root / "cohere-2.0/long_dictation_rows.jsonl"):
        if r["id"] not in long_ref_map:
            long_ref_map[r["id"]] = r

    tiny_long_by_tag: dict[str, dict[str, dict]] = defaultdict(dict)
    tiny_long_raw_by_tag: dict[str, list[dict]] = defaultdict(list)
    for r in read_jsonl(args.results_dir / "long_dictation_tinyasr.jsonl"):
        cid, tag = r["id"].split("||")
        c = long_ref_map[cid]
        tiny_long_raw_by_tag[tag].append(r)
        ref_w = normalize_whisper_en(c["reference"])
        hyp_w = normalize_whisper_en(r["hypothesis"])
        ed, sub, dele, ins = edit_ops_counts(ref_w, hyp_w)
        bkt = next(name for lo, hi, name in LONG_BUCKETS if lo <= r["audio_s"] < hi)
        tiny_long_by_tag[tag][cid] = {
            "refWords": len(ref_w),
            "errors": ed,
            "sub": sub,
            "del": dele,
            "ins": ins,
            "subset": c["subset"],
            "bucket": bkt,
            "audio_s": r["audio_s"],
            "decode_ms": r["decode_ms"],
        }

    long_baselines: dict[str, dict[str, dict]] = {}
    tar_25 = REPO / "Benchmarks/transcribe/DictationSpeech/results/2026-11-25/raw-runs.tar.gz"
    tar_21 = REPO / "Benchmarks/transcribe/DictationSpeech/results/2026-11-21/raw-runs.tar.gz"
    for bname, tar_p, member in (
        ("qwen3_v3_en", tar_25, "runs/english/replay.jsonl"),
        ("qwen3_v3_auto", tar_25, "runs/after/replay.jsonl"),
        ("parakeet_ultra", tar_21, "runs/parakeet-ultra/replay.jsonl"),
        ("parakeet_v3", tar_21, "runs/parakeet-v3/replay.jsonl"),
    ):
        brows = read_jsonl_from_tar(tar_p, member)
        first = {r["id"]: r for r in brows if r.get("pass") == 0 and "id" in r}
        scored = {}
        for cid, c in long_ref_map.items():
            ref_w = normalize_whisper_en(c["reference"])
            hyp_w = normalize_whisper_en(first[cid]["text"])
            ed, sub, dele, ins = edit_ops_counts(ref_w, hyp_w)
            bkt = next(name for lo, hi, name in LONG_BUCKETS if lo <= c["duration"] < hi)
            scored[cid] = {"refWords": len(ref_w), "errors": ed, "subset": c["subset"], "bucket": bkt}
        long_baselines[bname] = scored

    for ctag, cname in (("cohere-2.0", "cohere_2.0_en"), ("cohere-2.0-nano", "cohere_2.0_nano_en")):
        scored = {}
        for r in read_jsonl(cohere_root / ctag / "long_dictation_rows.jsonl"):
            if r["mode"] != "pinned_en_verbatim":
                continue
            ref_w = normalize_whisper_en(r["reference"])
            hyp_w = normalize_whisper_en(r["hypothesis"])
            ed, _, _, _ = edit_ops_counts(ref_w, hyp_w)
            bkt = next(name for lo, hi, name in LONG_BUCKETS if lo <= r["duration"] < hi)
            scored[r["id"]] = {"refWords": len(ref_w), "errors": ed, "subset": r["subset"], "bucket": bkt}
        long_baselines[cname] = scored

    long_keys = sorted(long_ref_map)

    def summarize_long(per_case: dict[str, dict]) -> dict:
        def agg(ks: list[str]) -> dict:
            rw = sum(per_case[k]["refWords"] for k in ks)
            ed = sum(per_case[k]["errors"] for k in ks)
            return {"wer_pct": round(100.0 * ed / rw, 2), "ref_words": rw, "errors": ed}

        out = {"all": agg(long_keys)}
        for sub in ("test-clean", "test-other"):
            out[sub] = agg([k for k in long_keys if per_case[k]["subset"] == sub])
        for _, _, bname in LONG_BUCKETS:
            bks = [k for k in long_keys if per_case[k]["bucket"] == bname]
            if bks:
                out[bname] = agg(bks)
        return out

    long_summary = {
        "tinyasr": {tag: summarize_long(m) for tag, m in sorted(tiny_long_by_tag.items())},
        "baselines": {bname: summarize_long(m) for bname, m in long_baselines.items()},
        "timestamps": {tag: analyze_timestamps(rows) for tag, rows in sorted(tiny_long_raw_by_tag.items())},
        "paired_vs_baselines": {},
    }
    for tag in ("enruuk_b4", "enruuk_b1", "enruuk_session_b4", "enesitpt_b4"):
        cp = {k: (tiny_long_by_tag[tag][k]["errors"], tiny_long_by_tag[tag][k]["refWords"]) for k in long_keys}
        long_summary["paired_vs_baselines"][tag] = {}
        for bname, bm in long_baselines.items():
            bp = {k: (bm[k]["errors"], bm[k]["refWords"]) for k in long_keys}
            long_summary["paired_vs_baselines"][tag][bname] = paired_wer_bootstrap(cp, bp, long_keys)

    ss_summary = {}
    ss_path = args.results_dir / "south_slavic_uk_tinyasr.jsonl"
    ss_refs_path = args.results_dir / "south_slavic_uk_refs.jsonl"
    if ss_path.exists() and ss_refs_path.exists():
        ss_refs = {r["id"]: r for r in read_jsonl(ss_refs_path)}
        tiny_ss_by_suite_tag: dict[tuple[str, str], list[dict]] = defaultdict(list)
        tiny_ss_lid_by_suite: dict[str, Counter] = defaultdict(Counter)
        for r in read_jsonl(ss_path):
            cid, tag = r["id"].split("||")
            ref_info = ss_refs[cid]
            suite = ref_info["suite"]
            lang = ref_info["lang"]
            sr = score_row(
                cid, suite, lang, r["audio_s"], ref_info["ref"], r["hypothesis"],
                extra={"lid_lang": r["lid_lang"], "lid_prob": r["lid_prob"], "decode_ms": r["decode_ms"]},
            )
            if suite == "worldspeech_cnr_test":
                t_ij, k_ij, r_ek = score_ijekavica(ref_info["ref"], r["hypothesis"])
                sr["total_ij"] = t_ij
                sr["kept_ij"] = k_ij
                sr["rewritten_ekav"] = r_ek
            tiny_ss_by_suite_tag[(suite, tag)].append(sr)
            if tag == "auto_lid":
                tiny_ss_lid_by_suite[suite][r["lid_lang"]] += 1

        suite_scores: dict[str, dict] = defaultdict(dict)
        for (suite, tag), rows in sorted(tiny_ss_by_suite_tag.items()):
            s = summarize_group(rows)
            if suite == "worldspeech_cnr_test":
                t_ij = sum(x["total_ij"] for x in rows)
                k_ij = sum(x["kept_ij"] for x in rows)
                r_ek = sum(x["rewritten_ekav"] for x in rows)
                s["ijekavica_words_scored"] = t_ij
                s["ijekavica_keep_pct"] = round(100.0 * k_ij / t_ij, 1) if t_ij else 0.0
                s["ekavica_rewrite_pct"] = round(100.0 * r_ek / t_ij, 1) if t_ij else 0.0
            suite_scores[suite][tag] = s

        ss_models: dict[str, Path] = {
            "qwen3_asr_1.7b_v5": v5_preds_path,
            "qwen3_asr_1.7b_v4": lb_h2h_dir / "qwen3_asr_1.7b_v4.jsonl",
            "qwen3_asr_1.7b_v3": lb_h2h_dir / "qwen3_asr_1.7b_v3.jsonl",
            "qwen3_asr_0.6b_v2": lb_h2h_dir / "qwen3_asr_0.6b_v2.jsonl",
            "cohere2_2b_balkan_v2": lb_h2h_dir / "cohere2_2b_balkan_v2.jsonl",
            "cohere2_nano_balkan_v2": lb_h2h_dir / "cohere2_nano_balkan_v2.jsonl",
            "cohere2_nano_balkan_permissive": lb_preds_dir / "cohere2_nano_balkan_permissive.jsonl",
            "omniasr_llm_7b_v2": lb_preds_dir / "omniasr_llm_7b_v2.jsonl",
            "omniasr_ctc_7b_v2": lb_preds_dir / "omniasr_ctc_7b_v2.jsonl",
            "canary_1b_v2": lb_preds_dir / "canary_1b_v2.jsonl",
            "whisper_large_v3": lb_preds_dir / "whisper_large_v3.jsonl",
            "whisper_large_v3_turbo": lb_preds_dir / "whisper_large_v3_turbo.jsonl",
        }

        tiny_pinned_map: dict[str, dict] = {}
        tiny_auto_map: dict[str, dict] = {}
        for lg in ("sr", "hr", "bs", "sl", "bg", "mk"):
            for r in tiny_ss_by_suite_tag[(f"fleurs_test_{lg}", "pinned")]:
                tiny_pinned_map[r["id"]] = r
            for r in tiny_ss_by_suite_tag[(f"fleurs_test_{lg}", "auto_lid")]:
                tiny_auto_map[r["id"]] = r
        tiny_cnr_by_mode = {
            m: {r["id"]: r for r in tiny_ss_by_suite_tag[("worldspeech_cnr_test", m)]}
            for m in ("pinned_sr_latn", "pinned_hr", "pinned_bs", "auto_lid")
        }

        ss_paired: dict[str, dict] = {}
        for mname, mpath in ss_models.items():
            if not mpath.exists():
                continue
            b_by_id = {}
            for r in read_jsonl(mpath):
                if r["suite"].startswith("fleurs_test_") or r["suite"] == "worldspeech_cnr_test":
                    b_by_id[r["id"]] = score_row(r["id"], r["suite"], r["lang"], 0.0, r["ref"], r["hyp"])

            ss_paired[mname] = {}
            for group_name, suite_filter, t_source in (
                ("sr_hr_bs_pinned", {"fleurs_test_sr", "fleurs_test_hr", "fleurs_test_bs"}, tiny_pinned_map),
                ("sr_hr_bs_auto", {"fleurs_test_sr", "fleurs_test_hr", "fleurs_test_bs"}, tiny_auto_map),
                ("sl_bg_mk_pinned", {"fleurs_test_sl", "fleurs_test_bg", "fleurs_test_mk"}, tiny_pinned_map),
                ("sl_bg_mk_auto", {"fleurs_test_sl", "fleurs_test_bg", "fleurs_test_mk"}, tiny_auto_map),
                ("all6_fleurs_pinned", {"fleurs_test_sr", "fleurs_test_hr", "fleurs_test_bs", "fleurs_test_sl", "fleurs_test_bg", "fleurs_test_mk"}, tiny_pinned_map),
                ("cnr_pinned_hr", {"worldspeech_cnr_test"}, tiny_cnr_by_mode["pinned_hr"]),
                ("cnr_pinned_bs", {"worldspeech_cnr_test"}, tiny_cnr_by_mode["pinned_bs"]),
                ("cnr_pinned_sr_latn", {"worldspeech_cnr_test"}, tiny_cnr_by_mode["pinned_sr_latn"]),
                ("cnr_auto", {"worldspeech_cnr_test"}, tiny_cnr_by_mode["auto_lid"]),
            ):
                ids = sorted(k for k, r in b_by_id.items() if r["pillar"] in suite_filter and k in t_source)
                if not ids:
                    continue
                ss_paired[mname][group_name] = paired_wer_bootstrap(
                    {k: (t_source[k]["edits"], t_source[k]["ref_words"]) for k in ids},
                    {k: (b_by_id[k]["edits"], b_by_id[k]["ref_words"]) for k in ids},
                    ids,
                )

        ss_summary = {
            "suites": dict(suite_scores),
            "tinylid_confusion": {k: dict(v.most_common()) for k, v in sorted(tiny_ss_lid_by_suite.items())},
            "paired_tinyasr_minus_baseline": ss_paired,
        }

    report = {
        "ami_large_400": ami_summary,
        "holdout_466": holdout_summary,
        "long_dictation_32": long_summary,
        "south_slavic_uk": ss_summary,
    }
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(f"Wrote {args.out}")


if __name__ == "__main__":
    main()
