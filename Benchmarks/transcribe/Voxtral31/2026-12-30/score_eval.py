from __future__ import annotations

import argparse
from collections import Counter, defaultdict
import json
from pathlib import Path
import random
import re
import statistics
import tarfile
import unicodedata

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
    if not path.exists():
        return rows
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


def score_row(
    cid: str,
    pillar: str,
    lang: str,
    duration: float,
    ref: str,
    hyp: str,
    *,
    target_terms: list[str] | None = None,
    forbidden_terms: list[str] | None = None,
    extra: dict | None = None,
) -> dict:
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
    lat = [x["latency_ms"] for x in grp if x.get("latency_ms") is not None]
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
        "median_latency_ms": round(statistics.median(lat), 1) if lat else None,
    }


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--results-dir", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()

    qwen_root = REPO / "Local/qwen3-asr-finetune-2026-11-20"
    v4_root = REPO / "Local/qwen3-asr-v4-cohere-2026-12-21/eval_results"
    cohere_root = REPO / "Local/cohere-transcribe-2-eval-2026-12-08/results"
    tiny_root = REPO / "Local/tinyasr-eval-2026-12-27/results"
    v5_preds_path = REPO / "Local/qwen3-asr-v5-balkan-2026-12-22/downloaded/eval/preds/qwen3_asr_1.7b_v5.jsonl"
    lb_preds_dir = REPO / "Local/south-slavic-asr-leaderboard-2026-12-22/results/leaderboard/preds"
    lb_h2h_dir = REPO / "Local/south-slavic-asr-leaderboard-2026-12-22/results/leaderboard/preds_h2h"

    holdout_cases = {
        c["id"]: c
        for c in json.loads((qwen_root / "eval_data/holdout_manifest.json").read_text(encoding="utf-8"))["cases"]
    }
    dev_cases = {
        c["id"]: c
        for c in json.loads((qwen_root / "eval_data/dev_manifest.json").read_text(encoding="utf-8"))["cases"]
    }
    ami_cases = {
        c["id"]: c
        for c in json.loads((qwen_root / "eval_data/ami_large_manifest.json").read_text(encoding="utf-8"))["cases"]
    }

    report: dict = {}

    ami_rows = [r for r in read_jsonl(args.results_dir / "ami_voxtral.jsonl") if r.get("error") is None]
    if ami_rows:
        vox_ami: dict[str, list[dict]] = defaultdict(list)
        for r in ami_rows:
            cid, tag = r["clip_id"], r["tag"]
            c = ami_cases[cid]
            vox_ami[tag].append(
                score_row(
                    cid,
                    c["pillar"],
                    "en",
                    r["audio_s"],
                    c["reference"],
                    r["hypothesis"],
                    extra={"detected_language": r.get("detected_language"), "latency_ms": r.get("latency_ms")},
                )
            )

        v5_all = read_jsonl(v5_preds_path)
        v5_ami_400 = [
            score_row(r["id"][5:], ami_cases[r["id"][5:]]["pillar"], "en", ami_cases[r["id"][5:]]["duration"], ami_cases[r["id"][5:]]["reference"], r["hyp"])
            for r in v5_all
            if r["id"].startswith("ami__")
        ]
        tiny_ami = [
            score_row(r["id"].split("||")[0], ami_cases[r["id"].split("||")[0]]["pillar"], "en", r["audio_s"], ami_cases[r["id"].split("||")[0]]["reference"], r["hypothesis"])
            for r in read_jsonl(tiny_root / "ami_tinyasr.jsonl")
            if r["id"].endswith("||enruuk_b4")
        ]
        ami_baselines: dict[str, list[dict]] = {
            "tinyasr_enruuk_b4": tiny_ami,
            "qwen3_1.7b_v5": v5_ami_400,
            "qwen3_1.7b_v4": [
                score_row(r["id"], r["pillar"], "en", r["duration"], r["reference"], r["hypothesis"])
                for r in read_jsonl(v4_root / "qwen3_asr_1.7b_v4/ami_large/rows.jsonl")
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
                }
            return out

        ami_lid = {}
        for tag in ("small_auto", "mini_auto"):
            if tag in vox_ami:
                ami_lid[tag] = {}
                for pillar in ("ami_ihm", "ami_sdm"):
                    cnt = Counter(r["detected_language"] for r in vox_ami[tag] if r["pillar"] == pillar)
                    ami_lid[tag][pillar] = dict(cnt.most_common())

        ami_paired: dict[str, dict] = {}
        for tag in ("small_pinned_en", "small_auto", "mini_pinned_en", "mini_auto"):
            if tag not in vox_ami:
                continue
            v_map = {r["id"]: r for r in vox_ami[tag]}
            ami_paired[tag] = {}
            for bname, brows in ami_baselines.items():
                b_map = {r["id"]: r for r in brows}
                ami_paired[tag][bname] = {}
                for pillar in ("ami_ihm", "ami_sdm"):
                    ids = sorted(k for k, r in b_map.items() if r["pillar"] == pillar and k in v_map)
                    ami_paired[tag][bname][pillar] = paired_wer_bootstrap(
                        {k: (v_map[k]["w_edits"], v_map[k]["w_ref_words"]) for k in ids},
                        {k: (b_map[k]["w_edits"], b_map[k]["w_ref_words"]) for k in ids},
                        ids,
                    )

        report["ami_large_400"] = {
            "voxtral": {tag: group_ami(rows) for tag, rows in sorted(vox_ami.items())},
            "baselines": {name: group_ami(rows) for name, rows in ami_baselines.items()},
            "lid_confusion": ami_lid,
            "paired_voxtral_minus_baseline": ami_paired,
        }

    holdout_rows = [r for r in read_jsonl(args.results_dir / "holdout_voxtral.jsonl") if r.get("error") is None]
    if holdout_rows:
        vox_hold: dict[str, list[dict]] = defaultdict(list)
        for r in holdout_rows:
            cid, tag = r["clip_id"], r["tag"]
            c = holdout_cases[cid]
            vox_hold[tag].append(
                score_row(
                    cid,
                    c["pillar"],
                    c["lang"],
                    r["audio_s"],
                    c["reference"],
                    r["hypothesis"],
                    target_terms=c.get("target_terms"),
                    forbidden_terms=c.get("forbidden_terms"),
                    extra={"detected_language": r.get("detected_language"), "latency_ms": r.get("latency_ms")},
                )
            )

        def summarize_holdout(rows: list[dict]) -> dict:
            by_pl: dict[tuple[str, str], list[dict]] = defaultdict(list)
            for r in rows:
                by_pl[(r["pillar"], r["lang"])].append(r)

            def pool(keys: list[tuple[str, str]]) -> dict:
                m = []
                for k in keys:
                    m.extend(by_pl.get(k, []))
                return summarize_group(m)

            return {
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

        hold_baselines: dict[str, list[dict]] = {
            "tinyasr_pinned": [
                score_row(r["id"].split("||")[0], holdout_cases[r["id"].split("||")[0]]["pillar"], holdout_cases[r["id"].split("||")[0]]["lang"], r["audio_s"], holdout_cases[r["id"].split("||")[0]]["reference"], r["hypothesis"],
                          target_terms=holdout_cases[r["id"].split("||")[0]].get("target_terms"),
                          forbidden_terms=holdout_cases[r["id"].split("||")[0]].get("forbidden_terms"))
                for r in read_jsonl(tiny_root / "holdout_tinyasr.jsonl")
                if r["id"].endswith("||pinned")
            ],
            "tinyasr_auto": [
                score_row(r["id"].split("||")[0], holdout_cases[r["id"].split("||")[0]]["pillar"], holdout_cases[r["id"].split("||")[0]]["lang"], r["audio_s"], holdout_cases[r["id"].split("||")[0]]["reference"], r["hypothesis"],
                          target_terms=holdout_cases[r["id"].split("||")[0]].get("target_terms"),
                          forbidden_terms=holdout_cases[r["id"].split("||")[0]].get("forbidden_terms"))
                for r in read_jsonl(tiny_root / "holdout_tinyasr.jsonl")
                if r["id"].endswith("||auto_lid")
            ],
            "qwen3_1.7b_v4": [
                score_row(r["id"], r["pillar"], r["lang"], r["duration"], r["reference"], r["hypothesis"],
                          target_terms=holdout_cases[r["id"]].get("target_terms"),
                          forbidden_terms=holdout_cases[r["id"]].get("forbidden_terms"))
                for r in read_jsonl(v4_root / "qwen3_asr_1.7b_v4/holdout/rows.jsonl")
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

        lid_hold: dict[str, dict] = {}
        for tag in ("small_auto", "mini_auto"):
            if tag in vox_hold:
                by_pl: dict[str, Counter] = defaultdict(Counter)
                for r in vox_hold[tag]:
                    by_pl[f"{r['pillar']}:{r['lang']}"][r["detected_language"]] += 1
                lid_hold[tag] = {k: dict(v.most_common()) for k, v in sorted(by_pl.items())}

        hold_paired: dict[str, dict] = {}
        for tag in ("small_auto", "small_multilang", "mini_auto", "mini_multilang"):
            if tag not in vox_hold:
                continue
            v_map = {r["id"]: r for r in vox_hold[tag]}
            hold_paired[tag] = {}
            for bname, brows in hold_baselines.items():
                b_map = {r["id"]: r for r in brows}
                hold_paired[tag][bname] = {}
                for sname, pred_fn in (
                    ("guard_eu4", lambda r: r["pillar"] == "guard_lang" and r["lang"] in ("en", "de", "fr", "es")),
                    ("south_slavic_sr_hr_bs", lambda r: r["pillar"] == "south_slavic"),
                    ("ood_voxpopuli_hr", lambda r: r["pillar"] == "ood_voxpopuli_hr"),
                    ("code_switch_sr_en", lambda r: r["pillar"] == "code_switch" and r["lang"] == "sr_en"),
                    ("code_switch_en_de", lambda r: r["pillar"] == "code_switch" and r["lang"] == "en_de"),
                ):
                    ids = sorted(k for k, r in b_map.items() if pred_fn(r) and k in v_map)
                    if ids:
                        hold_paired[tag][bname][sname] = paired_wer_bootstrap(
                            {k: (v_map[k]["edits"], v_map[k]["ref_words"]) for k in ids},
                            {k: (b_map[k]["edits"], b_map[k]["ref_words"]) for k in ids},
                            ids,
                        )

        report["holdout_466"] = {
            "voxtral": {tag: summarize_holdout(rows) for tag, rows in sorted(vox_hold.items())},
            "baselines": {name: summarize_holdout(rows) for name, rows in hold_baselines.items()},
            "lid_confusion": lid_hold,
            "paired_voxtral_minus_baseline": hold_paired,
        }

    dev_cs_rows = [r for r in read_jsonl(args.results_dir / "dev_cs_voxtral.jsonl") if r.get("error") is None]
    if dev_cs_rows:
        dev_by_tag: dict[str, list[dict]] = defaultdict(list)
        for r in dev_cs_rows:
            cid, tag = r["clip_id"], r["tag"]
            c = dev_cases[cid]
            dev_by_tag[tag].append(
                score_row(
                    cid,
                    c["pillar"],
                    c["lang"],
                    r["audio_s"],
                    c["reference"],
                    r["hypothesis"],
                    extra={"detected_language": r.get("detected_language"), "latency_ms": r.get("latency_ms")},
                )
            )
        combined: dict[str, dict] = {}
        for tag, drows in sorted(dev_by_tag.items()):
            hrows = [r for r in vox_hold.get(tag, []) if r["pillar"] == "code_switch"] if holdout_rows else []
            combined[tag] = {
                "dev_sr_en": summarize_group([r for r in drows if r["lang"] == "sr_en"]),
                "dev_en_de": summarize_group([r for r in drows if r["lang"] == "en_de"]),
                "combined_24_sr_en": summarize_group([r for r in (drows + hrows) if r["lang"] == "sr_en"]),
                "combined_11_en_de": summarize_group([r for r in (drows + hrows) if r["lang"] == "en_de"]),
            }
        report["expanded_code_switch"] = combined

    long_rows = [r for r in read_jsonl(args.results_dir / "long_dictation_voxtral.jsonl") if r.get("error") is None]
    if long_rows:
        long_ref_map: dict[str, dict] = {}
        for r in read_jsonl(cohere_root / "cohere-2.0/long_dictation_rows.jsonl"):
            if r["id"] not in long_ref_map:
                long_ref_map[r["id"]] = r

        vox_long: dict[str, dict[str, dict]] = defaultdict(dict)
        for r in long_rows:
            cid, tag = r["clip_id"], r["tag"]
            c = long_ref_map[cid]
            ref_w = normalize_whisper_en(c["reference"])
            hyp_w = normalize_whisper_en(r["hypothesis"])
            ed, sub, dele, ins = edit_ops_counts(ref_w, hyp_w)
            bkt = next(name for lo, hi, name in LONG_BUCKETS if lo <= r["audio_s"] < hi)
            vox_long[tag][cid] = {
                "refWords": len(ref_w),
                "errors": ed,
                "sub": sub,
                "del": dele,
                "ins": ins,
                "subset": c["subset"],
                "bucket": bkt,
                "audio_s": r["audio_s"],
                "latency_ms": r.get("latency_ms"),
            }

        long_baselines: dict[str, dict[str, dict]] = {}
        tar_25 = REPO / "Benchmarks/transcribe/DictationSpeech/results/2026-11-25/raw-runs.tar.gz"
        tar_21 = REPO / "Benchmarks/transcribe/DictationSpeech/results/2026-11-21/raw-runs.tar.gz"
        for bname, tar_p, member in (
            ("qwen3_v3_en", tar_25, "runs/english/replay.jsonl"),
            ("parakeet_ultra", tar_21, "runs/parakeet-ultra/replay.jsonl"),
            ("parakeet_v3", tar_21, "runs/parakeet-v3/replay.jsonl"),
        ):
            brows = read_jsonl_from_tar(tar_p, member)
            first = {r["id"]: r for r in brows if r.get("pass") == 0 and "id" in r}
            scored = {}
            for cid, c in long_ref_map.items():
                ref_w = normalize_whisper_en(c["reference"])
                hyp_w = normalize_whisper_en(first[cid]["text"])
                ed, _, _, _ = edit_ops_counts(ref_w, hyp_w)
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

        tiny_long_scored = {}
        for r in read_jsonl(tiny_root / "long_dictation_tinyasr.jsonl"):
            if not r["id"].endswith("||enruuk_b4"):
                continue
            cid = r["id"].split("||")[0]
            c = long_ref_map[cid]
            ref_w = normalize_whisper_en(c["reference"])
            hyp_w = normalize_whisper_en(r["hypothesis"])
            ed, _, _, _ = edit_ops_counts(ref_w, hyp_w)
            bkt = next(name for lo, hi, name in LONG_BUCKETS if lo <= r["audio_s"] < hi)
            tiny_long_scored[cid] = {"refWords": len(ref_w), "errors": ed, "subset": c["subset"], "bucket": bkt}
        long_baselines["tinyasr_enruuk_b4"] = tiny_long_scored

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

        long_paired = {}
        for tag, m in sorted(vox_long.items()):
            if len(m) != len(long_keys):
                continue
            cp = {k: (m[k]["errors"], m[k]["refWords"]) for k in long_keys}
            long_paired[tag] = {}
            for bname, bm in long_baselines.items():
                bp = {k: (bm[k]["errors"], bm[k]["refWords"]) for k in long_keys}
                long_paired[tag][bname] = paired_wer_bootstrap(cp, bp, long_keys)

        report["long_dictation_32"] = {
            "voxtral": {tag: summarize_long(m) for tag, m in sorted(vox_long.items()) if len(m) == len(long_keys)},
            "baselines": {bname: summarize_long(m) for bname, m in long_baselines.items()},
            "paired_voxtral_minus_baseline": long_paired,
        }

    ss_rows = [r for r in read_jsonl(args.results_dir / "south_slavic_uk_voxtral.jsonl") if r.get("error") is None]
    ss_refs_path = tiny_root / "south_slavic_uk_refs.jsonl"
    if ss_rows and ss_refs_path.exists():
        ss_refs = {r["id"]: r for r in read_jsonl(ss_refs_path)}
        vox_ss: dict[tuple[str, str], list[dict]] = defaultdict(list)
        vox_ss_lid: dict[str, Counter] = defaultdict(Counter)
        for r in ss_rows:
            cid, tag = r["clip_id"], r["tag"]
            if cid not in ss_refs:
                continue
            ri = ss_refs[cid]
            suite, lang = ri["suite"], ri["lang"]
            sr = score_row(
                cid,
                suite,
                lang,
                r["audio_s"],
                ri["ref"],
                r["hypothesis"],
                extra={"detected_language": r.get("detected_language"), "latency_ms": r.get("latency_ms")},
            )
            if suite == "worldspeech_cnr_test":
                t_ij, k_ij, r_ek = score_ijekavica(ri["ref"], r["hypothesis"])
                sr["total_ij"] = t_ij
                sr["kept_ij"] = k_ij
                sr["rewritten_ekav"] = r_ek
            vox_ss[(suite, tag)].append(sr)
            if tag.endswith("_auto"):
                vox_ss_lid[f"{suite}:{tag}"][r.get("detected_language")] += 1

        suite_scores: dict[str, dict] = defaultdict(dict)
        for (suite, tag), rows in sorted(vox_ss.items()):
            s = summarize_group(rows)
            if suite == "worldspeech_cnr_test":
                t_ij = sum(x["total_ij"] for x in rows)
                k_ij = sum(x["kept_ij"] for x in rows)
                r_ek = sum(x["rewritten_ekav"] for x in rows)
                s["ijekavica_words_scored"] = t_ij
                s["ijekavica_keep_pct"] = round(100.0 * k_ij / t_ij, 1) if t_ij else 0.0
                s["ekavica_rewrite_pct"] = round(100.0 * r_ek / t_ij, 1) if t_ij else 0.0
            suite_scores[suite][tag] = s

        tiny_ss_pinned: dict[str, dict] = {}
        tiny_ss_cnr_bs: dict[str, dict] = {}
        for r in read_jsonl(tiny_root / "south_slavic_uk_tinyasr.jsonl"):
            cid, ttag = r["id"].split("||")
            if cid not in ss_refs:
                continue
            ri = ss_refs[cid]
            if ttag == "pinned":
                tiny_ss_pinned[cid] = score_row(cid, ri["suite"], ri["lang"], r["audio_s"], ri["ref"], r["hypothesis"])
            elif ttag == "pinned_bs" and ri["suite"] == "worldspeech_cnr_test":
                tiny_ss_cnr_bs[cid] = score_row(cid, ri["suite"], ri["lang"], r["audio_s"], ri["ref"], r["hypothesis"])

        ss_models: dict[str, Path] = {
            "qwen3_asr_1.7b_v5": v5_preds_path,
            "cohere2_2b_balkan_v2": lb_h2h_dir / "cohere2_2b_balkan_v2.jsonl",
            "omniasr_llm_7b_v2": lb_preds_dir / "omniasr_llm_7b_v2.jsonl",
            "omniasr_ctc_7b_v2": lb_preds_dir / "omniasr_ctc_7b_v2.jsonl",
            "whisper_large_v3": lb_preds_dir / "whisper_large_v3.jsonl",
            "whisper_large_v3_turbo": lb_preds_dir / "whisper_large_v3_turbo.jsonl",
        }

        ss_baselines: dict[str, dict[str, dict]] = {"tinyasr_pinned": {**tiny_ss_pinned, **tiny_ss_cnr_bs}}
        for mname, mpath in ss_models.items():
            if not mpath.exists():
                continue
            b_by_id = {}
            for r in read_jsonl(mpath):
                if r["suite"].startswith("fleurs_test_") or r["suite"] == "worldspeech_cnr_test":
                    b_by_id[r["id"]] = score_row(r["id"], r["suite"], r["lang"], 0.0, r["ref"], r["hyp"])
            ss_baselines[mname] = b_by_id

        vox_maps: dict[str, dict[str, dict]] = {}
        for vtag in ("small_pinned", "small_auto", "mini_pinned", "mini_auto"):
            m = {}
            for lg in ("sr", "hr", "sl", "bg", "mk", "uk"):
                for r in vox_ss.get((f"fleurs_test_{lg}", vtag), []):
                    m[r["id"]] = r
            bs_tag = f"{vtag}_hr" if vtag.endswith("_pinned") else vtag
            for r in vox_ss.get(("fleurs_test_bs", bs_tag), []):
                m[r["id"]] = r
            if not m and vtag.endswith("_pinned"):
                for r in vox_ss.get(("fleurs_test_bs", vtag.replace("_pinned", "_auto")), []):
                    m[r["id"]] = r
            cnr_tag = f"{vtag}_hr" if vtag.endswith("_pinned") else vtag
            for r in vox_ss.get(("worldspeech_cnr_test", cnr_tag), []):
                m[r["id"]] = r
            if m:
                vox_maps[vtag] = m

        pooled_summary: dict[str, dict] = {}
        for vtag, vmap in vox_maps.items():
            pooled_summary[vtag] = {}
            for gname, sfilter in (
                ("supported5_fleurs", {"fleurs_test_sr", "fleurs_test_hr", "fleurs_test_sl", "fleurs_test_bg", "fleurs_test_mk"}),
                ("all6_fleurs", {"fleurs_test_sr", "fleurs_test_hr", "fleurs_test_bs", "fleurs_test_sl", "fleurs_test_bg", "fleurs_test_mk"}),
                ("sr_hr_bs", {"fleurs_test_sr", "fleurs_test_hr", "fleurs_test_bs"}),
                ("sl_bg_mk", {"fleurs_test_sl", "fleurs_test_bg", "fleurs_test_mk"}),
            ):
                grp = [r for r in vmap.values() if r["pillar"] in sfilter]
                if grp:
                    pooled_summary[vtag][gname] = summarize_group(grp)

        ss_paired: dict[str, dict] = {}
        for vtag, vmap in vox_maps.items():
            ss_paired[vtag] = {}
            for bname, bmap in ss_baselines.items():
                ss_paired[vtag][bname] = {}
                for gname, sfilter in (
                    ("supported5_fleurs", {"fleurs_test_sr", "fleurs_test_hr", "fleurs_test_sl", "fleurs_test_bg", "fleurs_test_mk"}),
                    ("all6_fleurs", {"fleurs_test_sr", "fleurs_test_hr", "fleurs_test_bs", "fleurs_test_sl", "fleurs_test_bg", "fleurs_test_mk"}),
                    ("sr_hr_bs", {"fleurs_test_sr", "fleurs_test_hr", "fleurs_test_bs"}),
                    ("sl_bg_mk", {"fleurs_test_sl", "fleurs_test_bg", "fleurs_test_mk"}),
                    ("uk_fleurs", {"fleurs_test_uk"}),
                    ("cnr", {"worldspeech_cnr_test"}),
                ):
                    ids = sorted(k for k in vmap if k in bmap and vmap[k]["pillar"] in sfilter)
                    if ids:
                        ss_paired[vtag][bname][gname] = paired_wer_bootstrap(
                            {k: (vmap[k]["edits"], vmap[k]["ref_words"]) for k in ids},
                            {k: (bmap[k]["edits"], bmap[k]["ref_words"]) for k in ids},
                            ids,
                        )

        report["south_slavic_uk"] = {
            "suites": dict(suite_scores),
            "pooled": pooled_summary,
            "lid_confusion": {k: dict(v.most_common()) for k, v in sorted(vox_ss_lid.items())},
            "paired_voxtral_minus_baseline": ss_paired,
        }

    diar_scores = args.results_dir / "ami_diarization_voxtral.scores.json"
    if diar_scores.exists():
        report["ami_diarization"] = json.loads(diar_scores.read_text(encoding="utf-8"))

    plain_auto_rows = [r for r in read_jsonl(args.results_dir / "ablation_plain_auto.jsonl") if r.get("error") is None]
    if plain_auto_rows:
        all_cases = {**holdout_cases, **dev_cases}
        grouped: dict[str, dict[str, list[dict]]] = defaultdict(lambda: defaultdict(list))
        for r in plain_auto_rows:
            c = all_cases[r["clip_id"]]
            split = "holdout" if r["clip_id"].startswith("holdout") else "dev"
            bucket = f"{split}_{c['pillar']}_{c['lang']}"
            grouped[r["tag"]][bucket].append(
                score_row(r["clip_id"], c["pillar"], c["lang"], r["audio_s"], c["reference"], r["hypothesis"])
            )
        plain_summary: dict[str, dict] = {}
        for tag, buckets in sorted(grouped.items()):
            plain_summary[tag] = {b: summarize_group(rows) for b, rows in sorted(buckets.items())}
            sr_comb = buckets.get("holdout_code_switch_sr_en", []) + buckets.get("dev_code_switch_sr_en", [])
            de_comb = buckets.get("holdout_code_switch_en_de", []) + buckets.get("dev_code_switch_en_de", [])
            if sr_comb:
                plain_summary[tag]["combined_24_sr_en"] = summarize_group(sr_comb)
            if de_comb:
                plain_summary[tag]["combined_11_en_de"] = summarize_group(de_comb)
        report["ablation_plain_auto"] = plain_summary

    cs_lang_rows = [r for r in read_jsonl(args.results_dir / "ablation_cs_langs.jsonl") if r.get("error") is None]
    if cs_lang_rows:
        all_cases = {**holdout_cases, **dev_cases}
        cs_grouped: dict[str, dict[str, list[dict]]] = defaultdict(lambda: defaultdict(list))
        for r in cs_lang_rows:
            c = all_cases[r["clip_id"]]
            split = "holdout" if r["clip_id"].startswith("holdout") else "dev"
            cs_grouped[r["tag"]][split].append(
                score_row(r["clip_id"], c["pillar"], c["lang"], r["audio_s"], c["reference"], r["hypothesis"])
            )
        report["ablation_cs_langs"] = {
            tag: {
                "holdout_12": summarize_group(splits.get("holdout", [])),
                "dev_12": summarize_group(splits.get("dev", [])),
                "combined_24": summarize_group(splits.get("holdout", []) + splits.get("dev", [])),
            }
            for tag, splits in sorted(cs_grouped.items())
        }

    price_per_s = {
        "voxtral-small-transcribe-3-1": 0.004 / 60.0,
        "voxtral-mini-transcribe-3-1": 0.0035 / 60.0,
    }
    ledger: dict[str, dict] = {}
    for p in sorted(args.results_dir.glob("*.jsonl")):
        for r in read_jsonl(p):
            m = r["model"]
            slot = ledger.setdefault(m, {"requests": 0, "errors": 0, "billed_audio_s": 0.0, "est_cost_usd": 0.0})
            slot["requests"] += 1
            if r.get("error") is not None:
                slot["errors"] += 1
            else:
                sec = float((r.get("usage") or {}).get("prompt_audio_seconds") or r["audio_s"])
                slot["billed_audio_s"] += sec
                slot["est_cost_usd"] += sec * price_per_s.get(m, 0.0)
    for slot in ledger.values():
        slot["billed_audio_min"] = round(slot["billed_audio_s"] / 60.0, 2)
        slot["billed_audio_s"] = round(slot["billed_audio_s"], 1)
        slot["est_cost_usd"] = round(slot["est_cost_usd"], 2)
    report["api_usage_ledger"] = ledger

    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(f"Wrote {args.out}")


if __name__ == "__main__":
    main()
