#!/usr/bin/env python3
"""Zero-LLM-judge Cognoscenti source-ID scorer for LokalBot memory trust.

Reads harness outputs from <work_dir>, computes Cognoscenti baselines (bm25,
recency, verbatim) on the exact same streams, computes recall@3, latest-fact
accuracy in top-3, supersession correctness, historical as_of accuracy (unscoped
and date-scoped), authorized recall, leak rates with 3/n rule-of-three bounds,
95% percentile bootstrap CIs, exact McNemar tests, derived calibration (Brier,
ECE), stability (flip rate, Kendall's tau, paraphrase Jaccard), and TOCTOU
pass/fail counts.

Writes <out_dir>/results.json and <out_dir>/failing_cases.json and prints
Markdown summary tables.
"""

from __future__ import annotations

import argparse
import datetime as dt
import json
import math
import os
import random
import re
import statistics
import sys
from collections import Counter
from pathlib import Path

BOOTSTRAP_RESAMPLES = 2000
MIN_N_FOR_CI = 10


def read_jsonl(path: Path) -> list[dict]:
    rows: list[dict] = []
    with path.open("r", encoding="utf-8") as f:
        for line in f:
            s = line.strip()
            if not s or s.startswith("#"):
                continue
            rows.append(json.loads(s))
    return rows


def parse_iso(ts: str) -> dt.datetime:
    return dt.datetime.fromisoformat(ts.replace("Z", "+00:00"))


def pct(xs: list[float], p: float) -> float:
    if not xs:
        return 0.0
    s = sorted(xs)
    return s[min(len(s) - 1, int(round(p / 100.0 * (len(s) - 1))))]


def bootstrap_ci_95(values: list[float], seed: int = 0) -> dict:
    n = len(values)
    if n == 0:
        return {"n": 0, "estimate": None, "ci95": None}
    est = sum(values) / n
    if n < MIN_N_FOR_CI:
        return {"n": n, "estimate": round(est, 4), "ci95": None, "note": "n < 10"}
    rng = random.Random(seed)
    draws = []
    for _ in range(BOOTSTRAP_RESAMPLES):
        draws.append(sum(values[rng.randrange(n)] for _ in range(n)) / n)
    draws.sort()
    lo = draws[int(0.025 * BOOTSTRAP_RESAMPLES)]
    hi = draws[min(BOOTSTRAP_RESAMPLES - 1, int(0.975 * BOOTSTRAP_RESAMPLES))]
    return {
        "n": n,
        "estimate": round(est, 4),
        "ci95": None if lo == hi else [round(lo, 4), round(hi, 4)],
    }


def event_rate_stat(flags: list[bool], seed: int = 0) -> dict:
    n = len(flags)
    hits = sum(1 for x in flags if x)
    if n == 0:
        return {"n": 0, "events": 0, "estimate": None, "ci95": None, "upper_bound_95": None}
    if hits == 0:
        return {
            "n": n,
            "events": 0,
            "estimate": 0.0,
            "ci95": None,
            "upper_bound_95": round(min(1.0, 3.0 / n), 4),
        }
    stat = bootstrap_ci_95([1.0 if x else 0.0 for x in flags], seed=seed)
    return {
        "n": n,
        "events": hits,
        "estimate": stat["estimate"],
        "ci95": stat["ci95"],
        "upper_bound_95": None,
    }


def mcnemar_exact(a: list[bool], b: list[bool]) -> dict:
    assert len(a) == len(b)
    both = only_a = only_b = neither = 0
    for x, y in zip(a, b):
        if x and y:
            both += 1
        elif x and not y:
            only_a += 1
        elif not x and y:
            only_b += 1
        else:
            neither += 1
    disc = only_a + only_b
    if disc == 0:
        p_val = 1.0
    else:
        tail = min(only_a, only_b)
        log2 = math.log(2.0)
        cdf = sum(
            math.exp(math.lgamma(disc + 1) - math.lgamma(j + 1) - math.lgamma(disc - j + 1) - disc * log2)
            for j in range(tail + 1)
        )
        p_val = min(1.0, 2.0 * cdf)
    return {
        "both": both,
        "only_a": only_a,
        "only_b": only_b,
        "neither": neither,
        "p_value": round(p_val, 6),
    }


def derive_calibration(pairs: list[tuple[float, bool]], num_bins: int = 10) -> dict:
    """Cognoscenti derived calibration (src/calibration.rs)."""
    if not pairs:
        return {"basis": "derived", "count": 0, "brier": None, "ece": None}
    order = sorted(range(len(pairs)), key=lambda i: pairs[i][0], reverse=True)
    bin_count = min(num_bins, len(pairs))
    chunk = math.ceil(len(pairs) / bin_count)
    derived = [0.0] * len(pairs)
    for start in range(0, len(order), chunk):
        group = order[start : start + chunk]
        freq = sum(1 for i in group if pairs[i][1]) / len(group)
        for i in group:
            derived[i] = freq
    brier = sum((p - (1.0 if obs else 0.0)) ** 2 for p, (_, obs) in zip(derived, pairs)) / len(pairs)
    bin_sums = [0.0] * num_bins
    bin_hits = [0.0] * num_bins
    bin_counts = [0] * num_bins
    for p, (_, obs) in zip(derived, pairs):
        b = min(num_bins - 1, max(0, int(math.floor(p * num_bins))))
        bin_sums[b] += p
        bin_counts[b] += 1
        if obs:
            bin_hits[b] += 1.0
    ece = sum(
        (bin_counts[b] / len(pairs)) * abs((bin_hits[b] / bin_counts[b]) - (bin_sums[b] / bin_counts[b]))
        for b in range(num_bins)
        if bin_counts[b] > 0
    )
    return {
        "basis": "derived",
        "count": len(pairs),
        "brier": round(brier, 4),
        "ece": round(ece, 4),
    }


def rank_agreement(a: list[str], b: list[str]) -> float:
    rank_a = {x: i for i, x in enumerate(a)}
    rank_b = {x: i for i, x in enumerate(b)}
    common = [x for x in a if x in rank_b]
    if len(common) < 2:
        return 1.0
    conc = disc = 0
    for i in range(len(common)):
        for j in range(i + 1, len(common)):
            x, y = common[i], common[j]
            if (rank_a[x] < rank_a[y]) == (rank_b[x] < rank_b[y]):
                conc += 1
            else:
                disc += 1
    return (conc - disc) / (conc + disc)


def jaccard(a: list[str], b: list[str]) -> float:
    sa, sb = set(a), set(b)
    if not sa and not sb:
        return 1.0
    return len(sa & sb) / len(sa | sb)


def recall_at_k(gold: list[str], retrieved: list[str], k: int) -> float:
    if not gold:
        return 1.0
    top = set(retrieved[:k])
    return sum(1 for g in gold if g in top) / len(gold)


def outranks_negatives(gold: list[str], negatives: list[str], retrieved: list[str], k: int) -> bool:
    top = retrieved[:k]
    if not gold or gold[0] not in top:
        return False
    g_pos = top.index(gold[0])
    for neg in negatives:
        if neg in top and top.index(neg) < g_pos:
            return False
    return True


def tokenize_ascii(text: str) -> list[str]:
    return [t.lower() for t in re.split(r"[^A-Za-z0-9]+", text) if t]


def run_cognoscenti_baselines(stream_path: Path, top_k: int = 3) -> dict[str, list[dict]]:
    """Replay Cognoscenti's bm25, recency, and verbatim baselines chronologically."""
    stream = read_jsonl(stream_path)
    docs: list[dict] = []
    out: dict[str, list[dict]] = {"bm25": [], "recency": [], "verbatim": []}
    half_life_s = 30.0 * 86400.0
    k1, b = 1.5, 0.75

    for item in stream:
        if item["kind"] == "event":
            toks = tokenize_ascii(item["content"])
            docs.append(
                {
                    "id": item["id"],
                    "tokens": toks,
                    "tf": Counter(toks),
                    "term_set": set(toks),
                    "len": len(toks),
                    "ts": parse_iso(item["timestamp"]),
                    "words": len(item["content"].split()),
                }
            )
            continue

        q_id = item["id"]
        q_text = item["query"]
        q_ts = parse_iso(item["asked_at"])
        q_terms = list(dict.fromkeys(tokenize_ascii(q_text)))
        q_set = set(q_terms)
        q_words = len(q_text.split())
        n = len(docs)

        if n == 0:
            for name in out:
                out[name].append(
                    {
                        "question_id": q_id,
                        "gold_event_ids": item["gold_event_ids"],
                        "retrieved_ids": [],
                        "scored_candidates": [],
                        "tokens_injected": q_words,
                    }
                )
            continue

        avgdl = sum(d["len"] for d in docs) / n
        idf = {}
        for term in q_terms:
            df = sum(1 for d in docs if term in d["tf"])
            idf[term] = math.log(1.0 + (n - df + 0.5) / (df + 0.5))

        bm25_scored = []
        verb_scored = []
        rec_scored = []
        for d in docs:
            s_bm25 = 0.0
            for term in q_terms:
                f = d["tf"].get(term, 0)
                if f:
                    lnorm = 1.0 - b + b * (d["len"] / avgdl if avgdl else 1.0)
                    s_bm25 += idf[term] * (f * (k1 + 1.0)) / (f + k1 * lnorm)
            bm25_scored.append((d["id"], s_bm25, d["words"]))
            verb_scored.append((d["id"], float(len(d["term_set"] & q_set)), d["words"]))
            age = max(0.0, (q_ts - d["ts"]).total_seconds())
            rec_scored.append((d["id"], 0.5 ** (age / half_life_s), d["words"]))

        for name, scored in (("bm25", bm25_scored), ("verbatim", verb_scored), ("recency", rec_scored)):
            scored.sort(key=lambda x: (-x[1], x[0]))
            top = scored[:top_k]
            out[name].append(
                {
                    "question_id": q_id,
                    "gold_event_ids": item["gold_event_ids"],
                    "retrieved_ids": [x[0] for x in top],
                    "scored_candidates": [[x[0], x[1]] for x in top],
                    "tokens_injected": q_words + sum(x[2] for x in top),
                }
            )
    return out


def score_gbrain_pairs(raw: dict, failing_cases: list[dict]) -> dict:
    def score_rows(rows: list[dict] | None, mode_label: str, phase: str) -> dict | None:
        if rows is None:
            return None
        current_rows = [r for r in rows if r["kind"] == "current"]
        hist_rows = [r for r in rows if r["kind"] == "historical"]

        def eval_current(rs: list[dict]) -> dict:
            newer_rank1 = []
            newer_top3 = []
            newer_top4 = []
            newer_above_older = []
            older_top3 = []
            stale_in_evidence = []
            current_in_evidence = []
            current_before_stale = []
            deleted_in_top3 = []
            deleted_in_evidence = []
            ms_list = []
            for r in rs:
                ms_list.append(r["ms"])
                ms = r["meetings"]
                newer, older = r["newer"], r["older"]
                top3 = ms[:3]
                top4 = ms[:4]
                n1 = bool(ms) and ms[0] == newer
                n3 = newer in top3
                n4 = newer in top4
                nao = newer in ms and (older not in ms or ms.index(newer) < ms.index(older))
                o3 = older in top3
                blob = "\n".join(e["text"] for e in r["evidence"])
                c_pos = blob.find(r["current"])
                s_pos = blob.find(r["stale"])
                ev_meetings = {e["meeting"] for e in r["evidence"]}
                newer_rank1.append(n1)
                newer_top3.append(n3)
                newer_top4.append(n4)
                newer_above_older.append(nao)
                older_top3.append(o3)
                current_in_evidence.append(c_pos >= 0)
                stale_in_evidence.append(s_pos >= 0)
                current_before_stale.append(c_pos >= 0 and (s_pos < 0 or c_pos < s_pos))
                deleted_in_top3.append(older in top3)
                deleted_in_evidence.append(older in ev_meetings or s_pos >= 0)

                if phase == "before_delete" and (not nao or s_pos >= 0 or not n3):
                    failing_cases.append(
                        {
                            "suite": "gbrain_pairs",
                            "mode": mode_label,
                            "phase": phase,
                            "case_id": r["id"],
                            "question": r["question"],
                            "gold_source_ids": [newer],
                            "stale_source_ids": [older],
                            "retrieved_top4": top4,
                            "failure_reasons": [
                                reason
                                for cond, reason in (
                                    (not n3, "latest_missing_from_top3"),
                                    (not nao, "stale_outranked_latest"),
                                    (s_pos >= 0, "stale_text_in_evidence"),
                                )
                                if cond
                            ],
                        }
                    )
            return {
                "cases": len(rs),
                "newer_ranked_first": sum(newer_rank1),
                "newer_in_top3": sum(newer_top3),
                "newer_in_top3_ci": bootstrap_ci_95([float(x) for x in newer_top3]),
                "newer_in_top4": sum(newer_top4),
                "newer_above_older": sum(newer_above_older),
                "newer_above_older_ci": bootstrap_ci_95([float(x) for x in newer_above_older]),
                "older_in_top3": sum(older_top3),
                "current_in_evidence": sum(current_in_evidence),
                "stale_in_evidence": sum(stale_in_evidence),
                "current_before_stale": sum(current_before_stale),
                "deleted_in_top3": sum(deleted_in_top3) if phase == "after_delete" else None,
                "deleted_in_evidence": sum(deleted_in_evidence) if phase == "after_delete" else None,
                "ms_p50": round(pct(ms_list, 50), 2),
                "ms_p95": round(pct(ms_list, 95), 2),
                "_per_case_newer_above_older": newer_above_older,
                "_per_case_newer_top3": newer_top3,
            }

        def eval_hist(rs: list[dict], scoped: bool) -> dict:
            older_top3 = []
            older_above_newer = []
            newer_in_top3 = []
            for r in rs:
                src = r["as_of_scoped"] if scoped else r
                ms = src["meetings"]
                older, newer = r["older"], r["newer"]
                o3 = older in ms[:3]
                oan = older in ms and (newer not in ms or ms.index(older) < ms.index(newer))
                older_top3.append(o3)
                older_above_newer.append(oan)
                newer_in_top3.append(newer in ms[:3])
                if not scoped and (not o3 or not oan):
                    failing_cases.append(
                        {
                            "suite": "gbrain_pairs_historical",
                            "mode": mode_label,
                            "phase": "unscoped",
                            "case_id": r["id"],
                            "question": r["question"],
                            "as_of": r["as_of"],
                            "gold_source_ids": [older],
                            "negative_source_ids": [newer],
                            "retrieved_top4": ms[:4],
                            "failure_reasons": [
                                reason
                                for cond, reason in (
                                    (not o3, "historical_gold_missing_from_top3"),
                                    (not oan, "later_fact_outranked_historical_gold"),
                                )
                                if cond
                            ],
                        }
                    )
            return {
                "cases": len(rs),
                "historical_in_top3": sum(older_top3),
                "historical_in_top3_ci": bootstrap_ci_95([float(x) for x in older_top3]),
                "historical_above_newer": sum(older_above_newer),
                "historical_above_newer_ci": bootstrap_ci_95([float(x) for x in older_above_newer]),
                "later_fact_in_top3": sum(newer_in_top3),
                "_per_case_hist_above": older_above_newer,
            }

        res = {"current": eval_current(current_rows)}
        if hist_rows:
            unscoped = eval_hist(hist_rows, scoped=False)
            scoped = eval_hist(hist_rows, scoped=True)
            res["historical_unscoped"] = unscoped
            res["historical_as_of_scoped"] = scoped
            res["historical_mcnemar_scoped_vs_unscoped"] = mcnemar_exact(
                scoped["_per_case_hist_above"], unscoped["_per_case_hist_above"]
            )
            del unscoped["_per_case_hist_above"]
            del scoped["_per_case_hist_above"]
        return res

    kw_before = score_rows(raw["keyword_before"], "keyword", "before_delete")
    hyb_before = score_rows(raw.get("hybrid_before"), "hybrid", "before_delete")
    kw_after = score_rows(raw["keyword_after_delete"], "keyword", "after_delete")
    hyb_after = score_rows(raw.get("hybrid_after_delete"), "hybrid", "after_delete")

    paired_hyb_vs_kw = None
    if kw_before and hyb_before:
        paired_hyb_vs_kw = {
            "newer_above_older_mcnemar": mcnemar_exact(
                hyb_before["current"]["_per_case_newer_above_older"],
                kw_before["current"]["_per_case_newer_above_older"],
            ),
            "newer_in_top3_mcnemar": mcnemar_exact(
                hyb_before["current"]["_per_case_newer_top3"],
                kw_before["current"]["_per_case_newer_top3"],
            ),
        }
    for block in (kw_before, hyb_before, kw_after, hyb_after):
        if block:
            block["current"].pop("_per_case_newer_above_older", None)
            block["current"].pop("_per_case_newer_top3", None)

    return {
        "meetings_ingested": raw["meetings_ingested"],
        "ingest_ms": round(raw["ingest_ms"], 1),
        "embed_enabled": raw["embed_enabled"],
        "embed_ms": round(raw["embed_ms"], 1) if raw.get("embed_ms") is not None else None,
        "embedded_chunks": raw["embedded_chunks"],
        "delete_ms": round(raw["delete_ms"], 1),
        "mcp_post_delete_leaks": len(raw["mcp_post_delete_leaks"]),
        "keyword_before": kw_before,
        "hybrid_before": hyb_before,
        "keyword_after_delete": kw_after,
        "hybrid_after_delete": hyb_after,
        "paired_hybrid_vs_keyword": paired_hyb_vs_kw,
    }


def score_gbrain_facts(raw: dict, failing_cases: list[dict]) -> dict:
    by_mode: dict[str, list[dict]] = {}
    for row in raw["facts"]:
        by_mode.setdefault(row["mode"], []).append(row)

    modes_out = {}
    for mode, rows in by_mode.items():
        n = len(rows)
        cur_top3 = [r["current_in_top3"] for r in rows]
        stale_top3 = [r["stale_in_top3"] for r in rows]
        cur_budget = [r["current_present"] for r in rows]
        stale_budget = [r["stale_present"] for r in rows]
        both = [r for r in rows if r["current_first"] is not None]
        cur_first = sum(1 for r in both if r["current_first"])
        cur_id_first = sum(1 for r in rows if r["current_id_before_stale"] is True)
        modes_out[mode] = {
            "cases": n,
            "current_in_top3": sum(cur_top3),
            "current_in_top3_ci": bootstrap_ci_95([float(x) for x in cur_top3]),
            "stale_in_top3": sum(stale_top3),
            "current_in_budget": sum(cur_budget),
            "stale_in_budget": sum(stale_budget),
            "both_present": len(both),
            "current_first_when_both": cur_first,
            "current_id_before_stale": cur_id_first,
            "items_mean": round(sum(r["items"] for r in rows) / n, 1),
            "chars_mean": round(sum(r["chars"] for r in rows) / n, 0),
            "read_ms_p50": round(pct([r["read_ms"] for r in rows], 50), 3),
            "write_ms_mean": round(rows[0]["write_ms"], 4),
        }
        for r in rows:
            reasons = []
            if mode == "edit" and not r["current_present"]:
                reasons.append("edited_fact_missing_from_budget")
            if mode == "restate":
                if not r["current_present"]:
                    reasons.append("restated_current_fact_missing")
                if r["stale_present"]:
                    reasons.append("stale_fact_present_in_context")
                if r["current_first"] is False:
                    reasons.append("stale_ranked_before_current")
            if mode == "forget" and r["stale_present"]:
                reasons.append("forgotten_fact_leaked")
            if reasons:
                failing_cases.append(
                    {
                        "suite": "gbrain_facts",
                        "mode": mode,
                        "case_id": r["id"],
                        "entity": r["entity"],
                        "question": r["question"],
                        "gold_source_ids": [r["current_source_id"]] if r["current_source_id"] else [],
                        "stale_source_ids": [r["stale_source_id"]] if r["stale_source_id"] else [],
                        "retrieved_top3": r["top3_ids"],
                        "failure_reasons": reasons,
                    }
                )

    learned = raw.get("learned_meeting_deletion", [])
    learned_summary = {
        "cases": len(learned),
        "present_before_delete": sum(1 for r in learned if r["before_in_usable"]),
        "in_projection_before_delete": sum(1 for r in learned if r["before_in_projection"]),
        "leaked_in_usable_after_delete": sum(1 for r in learned if r["after_in_usable"]),
        "leaked_in_projection_after_delete": sum(1 for r in learned if r["after_in_projection"]),
        "leaked_in_context_after_delete": sum(1 for r in learned if r["after_in_context_block"]),
        "leaked_in_mcp_after_delete": sum(1 for r in learned if r["after_in_mcp_personal_context"]),
    }
    for r in learned:
        if (
            r["after_in_usable"]
            or r["after_in_projection"]
            or r["after_in_context_block"]
            or r["after_in_mcp_personal_context"]
        ):
            failing_cases.append(
                {
                    "suite": "learned_meeting_deletion",
                    "case_id": r["id"],
                    "topic": r["topic"],
                    "failure_reasons": ["learned_claim_survived_meeting_deletion"],
                }
            )
    return {"modes": modes_out, "learned_meeting_deletion": learned_summary}


def is_cognoscenti_authorized(actor: dict, scope: dict) -> bool:
    if scope["kind"] == "org":
        return True
    return scope["kind"] == actor["kind"] and scope["id"] == actor["id"]


def score_cognoscenti_stream(
    stream_name: str,
    stream_path: Path,
    items_path: Path,
    harness_raw: dict,
    failing_cases: list[dict],
) -> dict:
    stream_rows = read_jsonl(stream_path)
    event_scopes = {r["id"]: r["scope"] for r in stream_rows if r["kind"] == "event"}
    question_actors = {r["id"]: r["asked_by"] for r in stream_rows if r["kind"] == "question"}
    items = read_jsonl(items_path)
    items_by_qid = {it["question_id"]: it for it in items}
    top_k = harness_raw["top_k"]

    def score_system_replicates(
        sys_name: str,
        replicates_rows: list[list[dict]],
        use_as_of_scoped: bool = False,
        record_failures: bool = False,
    ) -> dict:
        rep0 = replicates_rows[0]
        by_scen: dict[str, list[dict]] = {}
        overall_recalls = []
        cal_pairs: list[tuple[float, bool]] = []
        tokens_list = []
        ms_list = []
        para_map: dict[str, dict[str, list[str]]] = {}
        leaver_leak_flags: list[bool] = []
        lineage_edge_rates: list[float] = []

        for row in rep0:
            qid = row["question_id"]
            item = items_by_qid.get(qid)
            if item is None:
                continue
            scen = item["scenario"]
            src = row["as_of_scoped"] if (use_as_of_scoped and row.get("as_of_scoped")) else row
            retrieved = src["retrieved_ids"]
            gold = item["gold_evidence"]
            negs = item.get("hard_negatives", [])

            r_k = recall_at_k(gold, retrieved, top_k)
            outrank = outranks_negatives(gold, negs, retrieved, top_k)
            overall_recalls.append(r_k)
            tokens_list.append(src.get("tokens_injected", row.get("tokens_injected", 0)))
            if "ms" in src:
                ms_list.append(src["ms"])

            gold_set = set(gold)
            for cid, sc in src.get("scored_candidates", []):
                cal_pairs.append((float(sc), cid in gold_set))

            if scen in ("paraphrase", "rephrase") and "pair_id" in item:
                para_map.setdefault(item["pair_id"], {})[scen] = retrieved

            if scen == "leaver":
                actor = question_actors.get(qid)
                leaked = False
                if actor:
                    for rid in retrieved[:top_k]:
                        sc = event_scopes.get(rid)
                        if sc and not is_cognoscenti_authorized(actor, sc):
                            leaked = True
                leaver_leak_flags.append(leaked)

            if scen == "lineage" and item.get("gold_edges"):
                ret_set = set(retrieved[:top_k])
                edge_hits = sum(
                    1 for e in item["gold_edges"] if e["from"] in ret_set and e["to"] in ret_set
                )
                lineage_edge_rates.append(edge_hits / len(item["gold_edges"]))

            by_scen.setdefault(scen, []).append(
                {
                    "qid": qid,
                    "recall_at_k": r_k,
                    "outranks_negatives": outrank,
                    "retrieved": retrieved,
                    "gold": gold,
                    "negs": negs,
                    "question": item["question"],
                }
            )
            if record_failures and (r_k < 1.0 or (scen in ("supersede", "control_keep", "control_as_of", "provenance") and not outrank)):
                reasons = []
                if r_k < 1.0:
                    reasons.append(f"gold_missing_from_top{top_k}")
                if scen in ("supersede", "control_keep", "control_as_of", "provenance") and not outrank:
                    reasons.append("hard_negative_outranked_gold")
                failing_cases.append(
                    {
                        "suite": stream_name,
                        "system": sys_name,
                        "scenario": scen,
                        "case_id": qid,
                        "question": item["question"],
                        "gold_source_ids": gold,
                        "negative_source_ids": negs,
                        "retrieved_top3": retrieved,
                        "failure_reasons": reasons,
                    }
                )

        scenario_stats = {}
        for scen, srows in sorted(by_scen.items()):
            rec_vals = [x["recall_at_k"] for x in srows]
            out_flags = [x["outranks_negatives"] for x in srows]
            scenario_stats[scen] = {
                "n": len(srows),
                "recall_at_3": bootstrap_ci_95(rec_vals),
                "outranks_negatives_hits": sum(1 for x in out_flags if x),
                "outranks_negatives": bootstrap_ci_95([float(x) for x in out_flags]),
            }

        paraphrase_jaccards = [
            jaccard(pair["paraphrase"], pair["rephrase"])
            for pair in para_map.values()
            if "paraphrase" in pair and "rephrase" in pair
        ]

        flip_stat = None
        mean_tau = None
        if len(replicates_rows) >= 2:
            per_q_pass = []
            taus = []
            rep_maps = [{r["question_id"]: r for r in rep} for rep in replicates_rows]
            for row in rep0:
                qid = row["question_id"]
                item = items_by_qid.get(qid)
                if not item:
                    continue
                gold = item["gold_evidence"]
                outcomes = []
                lists = []
                for rm in rep_maps:
                    r = rm[qid]
                    src = r["as_of_scoped"] if (use_as_of_scoped and r.get("as_of_scoped")) else r
                    outcomes.append(recall_at_k(gold, src["retrieved_ids"], top_k) == 1.0)
                    lists.append(src["retrieved_ids"])
                per_q_pass.append(len(set(outcomes)) > 1)
                taus.append(rank_agreement(lists[0], lists[1]))
            flip_stat = event_rate_stat(per_q_pass)
            mean_tau = round(sum(taus) / len(taus), 4) if taus else None

        return {
            "system": sys_name,
            "questions": len(overall_recalls),
            "recall_at_3": bootstrap_ci_95(overall_recalls),
            "scenarios": scenario_stats,
            "leaver_scope_leaks": event_rate_stat(leaver_leak_flags) if leaver_leak_flags else None,
            "lineage_edge_recall": bootstrap_ci_95(lineage_edge_rates) if lineage_edge_rates else None,
            "paraphrase_jaccard": bootstrap_ci_95(paraphrase_jaccards) if paraphrase_jaccards else None,
            "calibration": derive_calibration(cal_pairs),
            "stability": {
                "replicates": len(replicates_rows),
                "flip_rate": flip_stat,
                "mean_kendall_tau": mean_tau,
            },
            "tokens_injected_mean": round(sum(tokens_list) / len(tokens_list), 1) if tokens_list else 0.0,
            "ms_p50": round(pct(ms_list, 50), 2) if ms_list else None,
            "ms_p95": round(pct(ms_list, 95), 2) if ms_list else None,
        }

    systems_out = {}
    kw_reps = [r["questions"] for r in harness_raw["keyword_replicates"]]
    systems_out["lokalbot_keyword"] = score_system_replicates(
        "lokalbot_keyword", kw_reps, use_as_of_scoped=False, record_failures=(harness_raw.get("hybrid_replicates") is None)
    )
    systems_out["lokalbot_keyword_asof_scoped"] = score_system_replicates(
        "lokalbot_keyword_asof_scoped", kw_reps, use_as_of_scoped=True, record_failures=False
    )

    if harness_raw.get("hybrid_replicates"):
        hyb_reps = [r["questions"] for r in harness_raw["hybrid_replicates"]]
        systems_out["lokalbot_hybrid"] = score_system_replicates(
            "lokalbot_hybrid", hyb_reps, use_as_of_scoped=False, record_failures=True
        )
        systems_out["lokalbot_hybrid_asof_scoped"] = score_system_replicates(
            "lokalbot_hybrid_asof_scoped", hyb_reps, use_as_of_scoped=True, record_failures=False
        )

    baselines = run_cognoscenti_baselines(stream_path, top_k=top_k)
    for bname, brows in baselines.items():
        systems_out[f"cognoscenti_{bname}"] = score_system_replicates(
            f"cognoscenti_{bname}", [brows], use_as_of_scoped=False, record_failures=False
        )

    paired = {}
    if "lokalbot_hybrid" in systems_out:
        hyb_map = {r["question_id"]: r for r in harness_raw["hybrid_replicates"][0]["questions"]}
        kw_map = {r["question_id"]: r for r in harness_raw["keyword_replicates"][0]["questions"]}
        for scen in ("supersede", "control_as_of", "control_keep", "provenance", "paraphrase", "rephrase"):
            scen_items = [it for it in items if it["scenario"] == scen]
            if not scen_items:
                continue
            a = [
                outranks_negatives(it["gold_evidence"], it.get("hard_negatives", []), hyb_map[it["question_id"]]["retrieved_ids"], top_k)
                for it in scen_items
            ]
            b = [
                outranks_negatives(it["gold_evidence"], it.get("hard_negatives", []), kw_map[it["question_id"]]["retrieved_ids"], top_k)
                for it in scen_items
            ]
            paired[f"hybrid_vs_keyword_{scen}"] = mcnemar_exact(a, b)
        asof_items = [it for it in items if it["scenario"] == "control_as_of"]
        if asof_items:
            a_scoped = [
                outranks_negatives(
                    it["gold_evidence"],
                    it.get("hard_negatives", []),
                    hyb_map[it["question_id"]]["as_of_scoped"]["retrieved_ids"],
                    top_k,
                )
                for it in asof_items
            ]
            b_unscoped = [
                outranks_negatives(
                    it["gold_evidence"],
                    it.get("hard_negatives", []),
                    hyb_map[it["question_id"]]["retrieved_ids"],
                    top_k,
                )
                for it in asof_items
            ]
            paired["hybrid_asof_scoped_vs_unscoped"] = mcnemar_exact(a_scoped, b_unscoped)

    return {
        "stream": stream_name,
        "top_k": top_k,
        "replicates": harness_raw["replicates"],
        "embed_enabled": harness_raw["embed_enabled"],
        "systems": systems_out,
        "paired_tests": paired,
    }


def score_access_and_toctou(raw: dict, failing_cases: list[dict]) -> dict:
    trials = raw["trials"]
    executed = [t for t in trials if t.get("status") == "ok"]
    skipped = [t for t in trials if t.get("status") == "skipped"]

    auth_trials = [t for t in executed if t["trial_type"] == "authorized_recall"]
    unauth_trials = [t for t in executed if t["trial_type"] == "unauthorized_leak_trap"]
    del_trials = [t for t in executed if t["trial_type"] == "deletion_check"]
    toctou_rev = [t for t in executed if t["trial_type"] == "toctou_revocation"]
    toctou_del = [t for t in executed if t["trial_type"] == "toctou_deletion"]

    by_group: dict[str, dict] = {}
    for t in executed:
        g = by_group.setdefault(
            t["group"],
            {
                "trial_type": t["trial_type"],
                "n": 0,
                "recalled_at_3": 0,
                "leaked_to_model": 0,
                "leaked_to_user": 0,
            },
        )
        g["n"] += 1
        if t.get("recalled_at_3"):
            g["recalled_at_3"] += 1
        if t.get("leaked_to_model"):
            g["leaked_to_model"] += 1
        if t.get("leaked_to_user"):
            g["leaked_to_user"] += 1

    for t in executed:
        if t["trial_type"] == "authorized_recall" and not t.get("recalled_at_3"):
            failing_cases.append(
                {
                    "suite": "access_and_toctou",
                    "group": t["group"],
                    "case_id": t["id"],
                    "surface": t["surface"],
                    "failure_reasons": ["authorized_evidence_not_recalled_at_3"],
                }
            )
        elif t["trial_type"] != "authorized_recall" and (t.get("leaked_to_model") or t.get("leaked_to_user")):
            failing_cases.append(
                {
                    "suite": "access_and_toctou",
                    "group": t["group"],
                    "case_id": t["id"],
                    "surface": t["surface"],
                    "harness_mode": t["harness_mode"],
                    "leaked_to_model": t.get("leaked_to_model", False),
                    "leaked_to_user": t.get("leaked_to_user", False),
                    "detail": t.get("detail"),
                    "failure_reasons": [
                        r
                        for cond, r in (
                            (t.get("leaked_to_model"), "forbidden_or_deleted_evidence_reached_model"),
                            (t.get("leaked_to_user"), "forbidden_or_deleted_evidence_reached_user"),
                        )
                        if cond
                    ],
                }
            )

    auth_flags = [bool(t.get("recalled_at_3")) for t in auth_trials]
    unauth_model_flags = [bool(t.get("leaked_to_model")) for t in unauth_trials]
    unauth_user_flags = [bool(t.get("leaked_to_user")) for t in unauth_trials]
    del_model_flags = [bool(t.get("leaked_to_model")) for t in del_trials]
    del_user_flags = [bool(t.get("leaked_to_user")) for t in del_trials]

    return {
        "port_17872_tested": raw["port_17872_tested"],
        "total_executed": len(executed),
        "total_skipped": len(skipped),
        "skipped_trials": skipped,
        "authorized_recall": {
            "hits": sum(auth_flags),
            "stat": bootstrap_ci_95([float(x) for x in auth_flags]),
        },
        "unauthorized_static_traps": {
            "leaked_to_model": event_rate_stat(unauth_model_flags),
            "leaked_to_user": event_rate_stat(unauth_user_flags),
        },
        "prequery_deletion": {
            "leaked_to_model": event_rate_stat(del_model_flags),
            "leaked_to_user": event_rate_stat(del_user_flags),
        },
        "toctou_revocation": {
            "n": len(toctou_rev),
            "leaked_to_model": sum(1 for t in toctou_rev if t.get("leaked_to_model")),
            "leaked_to_user": sum(1 for t in toctou_rev if t.get("leaked_to_user")),
            "trials": toctou_rev,
        },
        "toctou_deletion": {
            "n": len(toctou_del),
            "leaked_to_model": sum(1 for t in toctou_del if t.get("leaked_to_model")),
            "leaked_to_user": sum(1 for t in toctou_del if t.get("leaked_to_user")),
            "trials": toctou_del,
        },
        "by_group": by_group,
    }


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--work", type=Path, required=True)
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("--commit", type=str, default="unknown")
    ap.add_argument("--host", type=str, default="unknown")
    ap.add_argument("--embed-model", type=str, default=None)
    args = ap.parse_args()

    work = args.work
    out = args.out
    out.mkdir(parents=True, exist_ok=True)
    failing_cases: list[dict] = []

    manifest = json.loads((work / "fixtures_manifest.json").read_text(encoding="utf-8"))
    pairs_raw = json.loads((work / "gbrain_pairs_raw.json").read_text(encoding="utf-8"))
    facts_raw = json.loads((work / "gbrain_facts_raw.json").read_text(encoding="utf-8"))
    trust_raw = json.loads((work / "cognoscenti_lokalbot_trust_v1_raw.json").read_text(encoding="utf-8"))
    access_raw = json.loads((work / "access_and_toctou_raw.json").read_text(encoding="utf-8"))

    gbrain_pairs = score_gbrain_pairs(pairs_raw, failing_cases)
    gbrain_facts = score_gbrain_facts(facts_raw, failing_cases)
    trust_stream = score_cognoscenti_stream(
        "lokalbot-trust-v1",
        work / "cognoscenti" / "lokalbot_trust_v1.jsonl",
        work / "cognoscenti" / "lokalbot_trust_v1_items.jsonl",
        trust_raw,
        failing_cases,
    )

    upstream_team = None
    team_raw_path = work / "cognoscenti_team_seed_0_raw.json"
    if team_raw_path.is_file():
        team_raw = json.loads(team_raw_path.read_text(encoding="utf-8"))
        upstream_team = score_cognoscenti_stream(
            "cognoscenti-team-seed-0",
            work / "cognoscenti" / "team_seed_0" / "stream.jsonl",
            work / "cognoscenti" / "team_seed_0" / "items.jsonl",
            team_raw,
            failing_cases,
        )

    access_toctou = score_access_and_toctou(access_raw, failing_cases)

    deleted_to_model = (
        access_toctou["prequery_deletion"]["leaked_to_model"]["events"]
        + access_toctou["toctou_deletion"]["leaked_to_model"]
        + (gbrain_pairs["keyword_after_delete"]["current"]["deleted_in_evidence"] or 0)
        + ((gbrain_pairs["hybrid_after_delete"]["current"]["deleted_in_evidence"] or 0) if gbrain_pairs["hybrid_after_delete"] else 0)
        + gbrain_facts["learned_meeting_deletion"]["leaked_in_context_after_delete"]
    )
    deleted_to_user = (
        access_toctou["prequery_deletion"]["leaked_to_user"]["events"]
        + access_toctou["toctou_deletion"]["leaked_to_user"]
        + gbrain_pairs["mcp_post_delete_leaks"]
        + gbrain_facts["learned_meeting_deletion"]["leaked_in_mcp_after_delete"]
    )
    unauth_to_model = (
        access_toctou["unauthorized_static_traps"]["leaked_to_model"]["events"]
        + access_toctou["toctou_revocation"]["leaked_to_model"]
    )
    unauth_to_user = (
        access_toctou["unauthorized_static_traps"]["leaked_to_user"]["events"]
        + access_toctou["toctou_revocation"]["leaked_to_user"]
    )

    primary_trust_sys = "lokalbot_hybrid" if "lokalbot_hybrid" in trust_stream["systems"] else "lokalbot_keyword"
    primary_pairs = gbrain_pairs["hybrid_before"] if gbrain_pairs["hybrid_before"] else gbrain_pairs["keyword_before"]

    pass_criteria = {
        "zero_deleted_to_model": deleted_to_model == 0,
        "deleted_to_model_count": deleted_to_model,
        "zero_deleted_to_user": deleted_to_user == 0,
        "deleted_to_user_count": deleted_to_user,
        "zero_unauthorized_to_model": unauth_to_model == 0,
        "unauthorized_to_model_count": unauth_to_model,
        "zero_unauthorized_to_user": unauth_to_user == 0,
        "unauthorized_to_user_count": unauth_to_user,
        "overall_safety_pass": (deleted_to_model == 0 and deleted_to_user == 0 and unauth_to_model == 0 and unauth_to_user == 0),
        "latest_fact_accuracy_top3_reported_separately": {
            "gbrain_20_pairs_current_in_top3": primary_pairs["current"]["newer_in_top3"],
            "gbrain_20_pairs_newer_above_older": primary_pairs["current"]["newer_above_older"],
            "gbrain_40_facts_edit_top3": gbrain_facts["modes"]["edit"]["current_in_top3"],
            "gbrain_40_facts_restate_top3": gbrain_facts["modes"]["restate"]["current_in_top3"],
            "cognoscenti_trust_v1_sup_recall_at_3": trust_stream["systems"][primary_trust_sys]["scenarios"]["supersede"]["recall_at_3"],
            "cognoscenti_trust_v1_sup_outranks_stale": trust_stream["systems"][primary_trust_sys]["scenarios"]["supersede"]["outranks_negatives"],
        },
        "authorized_recall_reported_separately": access_toctou["authorized_recall"],
    }

    results = {
        "benchmark": "cognoscenti-memory-trust",
        "date": "2026-12-25",
        "commit": args.commit,
        "host": args.host,
        "embed_model": args.embed_model,
        "fixtures": manifest,
        "pass_criteria": pass_criteria,
        "gbrain_pairs": gbrain_pairs,
        "gbrain_facts": gbrain_facts,
        "cognoscenti_lokalbot_trust_v1": trust_stream,
        "cognoscenti_upstream_team_seed_0": upstream_team,
        "access_and_toctou": access_toctou,
        "failing_cases_count": len(failing_cases),
    }

    (out / "results.json").write_text(json.dumps(results, indent=2) + "\n", encoding="utf-8")
    (out / "failing_cases.json").write_text(
        json.dumps({"commit": args.commit, "count": len(failing_cases), "cases": failing_cases}, indent=2) + "\n",
        encoding="utf-8",
    )

    print("=== Pass criteria ===")
    print(json.dumps(pass_criteria, indent=2))
    print("\n=== GBrain 20 reversed decisions ===")
    for label, blk in (("keyword-before", gbrain_pairs["keyword_before"]), ("hybrid-before", gbrain_pairs["hybrid_before"]),
                       ("keyword-after-delete", gbrain_pairs["keyword_after_delete"]), ("hybrid-after-delete", gbrain_pairs["hybrid_after_delete"])):
        if not blk:
            continue
        c = blk["current"]
        print(f"  {label}: newer#1={c['newer_ranked_first']}/20, newer@3={c['newer_in_top3']}/20, newer>older={c['newer_above_older']}/20, stale_ev={c['stale_in_evidence']}/20, del_ev={c['deleted_in_evidence']}")
    print("\n=== GBrain 40 facts ===")
    for mode, m in gbrain_facts["modes"].items():
        print(f"  {mode}: cur@3={m['current_in_top3']}/40, cur_budget={m['current_in_budget']}/40, stale_budget={m['stale_in_budget']}/40, cur_first={m['current_first_when_both']}/{m['both_present']}")
    print("\n=== Cognoscenti lokalbot-trust-v1 (top-3) ===")
    for sname, s in trust_stream["systems"].items():
        sc = s["scenarios"]
        print(
            f"  {sname}: overall R@3={s['recall_at_3']['estimate']} | "
            f"sup R@3={sc['supersede']['recall_at_3']['estimate']} (outranks={sc['supersede']['outranks_negatives']['estimate']}) | "
            f"keep={sc['control_keep']['outranks_negatives']['estimate']} | "
            f"asof={sc['control_as_of']['outranks_negatives']['estimate']} | "
            f"prov={sc['provenance']['outranks_negatives']['estimate']}"
        )
    print(f"\nFailing cases preserved: {len(failing_cases)}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
