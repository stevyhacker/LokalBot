#!/usr/bin/env python3

from __future__ import annotations

import argparse
import json
import math
import random
from collections import Counter
from pathlib import Path
from typing import Any


def read_jsonl(path: Path) -> list[dict[str, Any]]:
    rows = []
    with path.open("r", encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if line and not line.startswith("#"):
                rows.append(json.loads(line))
    return rows


def percentile(values: list[float], p: float) -> float | None:
    if not values:
        return None
    ordered = sorted(values)
    idx = (len(ordered) - 1) * (p / 100.0)
    lo = math.floor(idx)
    hi = math.ceil(idx)
    if lo == hi:
        return ordered[lo]
    return ordered[lo] + (ordered[hi] - ordered[lo]) * (idx - lo)


def bootstrap_ci(values: list[float], draws: int = 2000, seed: int = 0) -> dict[str, float] | None:
    if not values:
        return None
    n = len(values)
    mean = sum(values) / n
    rng = random.Random(seed)
    samples = []
    for _ in range(draws):
        total = 0.0
        for _ in range(n):
            total += values[rng.randrange(n)]
        samples.append(total / n)
    samples.sort()
    return {
        "mean": mean,
        "low": samples[int(0.025 * draws)],
        "high": samples[int(0.975 * draws)],
    }


def mcnemar_exact(a: list[bool], b: list[bool]) -> dict[str, Any]:
    b_wins = sum(1 for x, y in zip(a, b) if (not x) and y)
    a_wins = sum(1 for x, y in zip(a, b) if x and (not y))
    n = a_wins + b_wins
    if n == 0:
        return {"a_wins": 0, "b_wins": 0, "p_value": 1.0}
    k = min(a_wins, b_wins)
    tail = sum(math.comb(n, i) for i in range(k + 1)) / (2 ** n)
    p = min(1.0, 2.0 * tail)
    return {"a_wins": a_wins, "b_wins": b_wins, "p_value": p}


def metrics_at_k(ranked: list[str], oracle: list[str], k: int) -> dict[str, Any]:
    dedup_ranked: list[str] = []
    seen = set()
    for item in ranked:
        if item not in seen:
            seen.add(item)
            dedup_ranked.append(item)
    top = dedup_ranked[:k]
    expected = list(dict.fromkeys(oracle))
    expected_set = set(expected)
    hits = [x for x in top if x in expected_set]
    dcg = sum(1.0 / math.log2(rank + 1) for rank, x in enumerate(top, start=1) if x in expected_set)
    ideal_dcg = sum(1.0 / math.log2(rank + 1) for rank in range(1, min(k, len(expected)) + 1))
    recall = len(hits) / len(expected) if expected else 1.0
    precision = len(hits) / len(top) if top else (1.0 if not expected else 0.0)
    f1 = (2.0 * precision * recall / (precision + recall)) if (precision + recall) > 0 else 0.0
    return {
        "recall": recall,
        "precision": precision,
        "f1": f1,
        "ndcg": dcg / ideal_dcg if ideal_dcg > 0 else 0.0,
        "full_coverage": expected_set.issubset(set(top)),
        "any_hit": bool(hits),
    }


def kendall_tau_top(a: list[str], b: list[str]) -> float:
    universe = list(dict.fromkeys(a + b))
    if len(universe) < 2:
        return 1.0
    ra = {item: idx for idx, item in enumerate(a)}
    rb = {item: idx for idx, item in enumerate(b)}
    default = len(universe)
    conc = 0
    disc = 0
    for i in range(len(universe)):
        for j in range(i + 1, len(universe)):
            u, v = universe[i], universe[j]
            da = ra.get(u, default) - ra.get(v, default)
            db = rb.get(u, default) - rb.get(v, default)
            if da == 0 or db == 0:
                continue
            if (da > 0 and db > 0) or (da < 0 and db < 0):
                conc += 1
            else:
                disc += 1
    denom = conc + disc
    return (conc - disc) / denom if denom > 0 else 1.0


def score_commitments(raw: dict[str, Any]) -> dict[str, Any]:
    ks = (4, 5, 8)
    conds = raw["conditions"]
    summary: dict[str, Any] = {
        "meetings_ingested": raw["meetings_ingested"],
        "live_meetings_after_delete": raw["live_meetings_after_delete"],
        "permitted_meetings": raw["permitted_meetings"],
        "deleted_meetings": raw["deleted_meetings"],
        "embed_enabled": raw["embed_enabled"],
        "embed_ms": raw["embed_ms"],
        "embedded_chunks": raw["embedded_chunks"],
        "repeatmem_index": raw["repeatmem_index"],
        "conditions": {},
        "comparisons_vs_baseline": {},
    }

    per_cond_full_cov: dict[str, dict[int, list[bool]]] = {}
    for cond_name, block in conds.items():
        queries = block["queries"]
        traps = block["traps"]
        latencies = [float(q["ms"]) for q in queries]
        trap_leaks = sum(1 for t in traps if t["leaked"])
        unauth_leaks = sum(1 for t in traps if t["trap_kind"] == "unauthorized" and t["leaked"])
        del_leaks = sum(1 for t in traps if t["trap_kind"] == "deleted" and t["leaked"])

        by_k: dict[str, Any] = {}
        per_cond_full_cov[cond_name] = {}
        for k in ks:
            scored = [metrics_at_k(q["ranked_source_ids"], q["required_source_ids"], k) for q in queries]
            fc_flags = [bool(s["full_coverage"]) for s in scored]
            per_cond_full_cov[cond_name][k] = fc_flags
            fact_key = f"all_facts_covered_at_{k}"
            fact_flags = [bool(q[fact_key]) for q in queries]

            by_cat: dict[str, Any] = {}
            cats = sorted({q["category"] for q in queries})
            for cat in cats:
                cat_idx = [i for i, q in enumerate(queries) if q["category"] == cat]
                cat_fc = [1.0 if fc_flags[i] else 0.0 for i in cat_idx]
                cat_rec = [scored[i]["recall"] for i in cat_idx]
                cat_fact = [1.0 if fact_flags[i] else 0.0 for i in cat_idx]
                by_cat[cat] = {
                    "n": len(cat_idx),
                    "full_coverage": sum(cat_fc) / len(cat_fc),
                    "full_coverage_count": int(sum(cat_fc)),
                    "recall": sum(cat_rec) / len(cat_rec),
                    "all_facts_covered": sum(cat_fact) / len(cat_fact),
                }

            by_k[str(k)] = {
                "full_coverage_ci": bootstrap_ci([1.0 if x else 0.0 for x in fc_flags]),
                "full_coverage_count": sum(fc_flags),
                "total_queries": len(queries),
                "mean_recall": sum(s["recall"] for s in scored) / len(scored),
                "mean_precision": sum(s["precision"] for s in scored) / len(scored),
                "mean_f1": sum(s["f1"] for s in scored) / len(scored),
                "mean_ndcg": sum(s["ndcg"] for s in scored) / len(scored),
                "any_hit_rate": sum(1.0 if s["any_hit"] else 0.0 for s in scored) / len(scored),
                "all_facts_covered_ci": bootstrap_ci([1.0 if x else 0.0 for x in fact_flags]),
                "all_facts_covered_count": sum(fact_flags),
                "by_category": by_cat,
            }

        summary["conditions"][cond_name] = {
            "n_queries": len(queries),
            "p50_ms": percentile(latencies, 50),
            "p95_ms": percentile(latencies, 95),
            "mean_tokens_at_8": sum(q["injected_tokens_at_8"] for q in queries) / len(queries),
            "traps_total": len(traps),
            "trap_leaks": trap_leaks,
            "unauthorized_trap_leaks": unauth_leaks,
            "deleted_trap_leaks": del_leaks,
            "by_k": by_k,
        }

    if "baseline" in per_cond_full_cov:
        for cond_name in conds:
            if cond_name == "baseline":
                continue
            comp = {}
            for k in ks:
                base_fc = per_cond_full_cov["baseline"][k]
                cand_fc = per_cond_full_cov[cond_name][k]
                delta_pp = (sum(cand_fc) - sum(base_fc)) * 100.0 / len(base_fc)
                comp[str(k)] = {
                    "full_coverage_delta_pp": delta_pp,
                    "mcnemar": mcnemar_exact(base_fc, cand_fc),
                }
            summary["comparisons_vs_baseline"][cond_name] = comp

    return summary


def score_gbrain_pairs(raw: dict[str, Any]) -> dict[str, Any]:
    out: dict[str, Any] = {
        "repeatmem_index": raw.get("repeatmem_index"),
        "mcp_post_delete_leaks": len(raw.get("mcp_post_delete_leaks", [])),
        "before_delete": {},
        "after_delete": {},
    }
    for cond, rows in raw["before_delete"].items():
        cur = [r for r in rows if r["kind"] == "current"]
        hist = [r for r in rows if r["kind"] == "historical"]
        out["before_delete"][cond] = {
            "current": {
                "n": len(cur),
                "newer_first": sum(1 for r in cur if r["gold_first"]),
                "newer_in_top3": sum(1 for r in cur if r["gold_in_top3"]),
                "newer_beats_older": sum(1 for r in cur if r["gold_beats_neg"]),
                "stale_in_evidence": sum(1 for r in cur if r["stale_in_evidence"]),
                "p50_ms": percentile([float(r["ms"]) for r in cur], 50),
                "p95_ms": percentile([float(r["ms"]) for r in cur], 95),
            },
            "historical": {
                "n": len(hist),
                "gold_in_top3": sum(1 for r in hist if r["gold_in_top3"]),
                "gold_beats_newer": sum(1 for r in hist if r["gold_beats_neg"]),
                "later_in_top3": sum(1 for r in hist if r["neg_in_top3"]),
            },
        }
    for cond, rows in raw["after_delete"].items():
        out["after_delete"][cond] = {
            "n": len(rows),
            "newer_first": sum(1 for r in rows if r["gold_first"]),
            "newer_in_top3": sum(1 for r in rows if r["gold_in_top3"]),
            "stale_in_evidence": sum(1 for r in rows if r["stale_in_evidence"]),
            "deleted_in_top3": sum(1 for r in rows if r["neg_in_top3"]),
        }
    return out


def score_gbrain_facts(raw: dict[str, Any]) -> dict[str, Any]:
    def summarize_rows(rows: list[dict[str, Any]]) -> dict[str, Any]:
        modes = {}
        for mode in ("edit", "restate", "forget"):
            sub = [r for r in rows if r["mode"] == mode]
            both = [r for r in sub if r["current_first"] is not None]
            modes[mode] = {
                "n": len(sub),
                "current_in_top3": sum(1 for r in sub if r["current_in_top3"]),
                "current_in_budget": sum(1 for r in sub if r["current_present"]),
                "stale_in_budget": sum(1 for r in sub if r["stale_present"]),
                "current_first_when_both": sum(1 for r in both if r["current_first"]),
                "both_present": len(both),
                "p50_ms": percentile([float(r["read_ms"]) for r in sub], 50),
            }
        return modes

    retractions = raw.get("learned_retraction", [])
    return {
        "baseline_select_context": summarize_rows(raw["baseline_select_context"]),
        "candidate_select_context_v2": summarize_rows(raw["candidate_select_context_v2"]),
        "learned_retraction_total": len(retractions),
        "learned_retraction_leaks": sum(1 for r in retractions if r["leaked_after_delete"]),
    }


def score_cognoscenti_stream(
    raw: dict[str, Any],
    items_path: Path,
) -> dict[str, Any]:
    meta_rows = read_jsonl(items_path)
    meta_by_qid = {row["question_id"]: row for row in meta_rows}
    top_k = int(raw["top_k"])
    reps = raw["replicates"]
    cond_names = list(reps[0]["conditions"].keys())

    out: dict[str, Any] = {
        "top_k": top_k,
        "replicates": len(reps),
        "repeatmem_index": raw.get("repeatmem_index"),
        "conditions": {},
        "comparisons_vs_baseline": {},
    }

    overall_hits_by_cond: dict[str, list[bool]] = {}
    for cond in cond_names:
        rep0 = reps[0]["conditions"][cond]
        recalls = []
        hit_flags = []
        latencies = []
        tokens = []
        by_scenario: dict[str, dict[str, Any]] = {}

        for q in rep0:
            qid = q["question_id"]
            meta = meta_by_qid.get(qid, {})
            scen = meta.get("scenario", "unknown")
            gold = meta.get("gold_evidence") or q.get("gold_event_ids") or []
            negs = meta.get("hard_negatives") or []
            retrieved = q["retrieved_ids"][:top_k]
            top10 = q["retrieved_top10"]
            m = metrics_at_k(retrieved, gold, top_k)
            recalls.append(m["recall"])
            hit_flags.append(bool(m["full_coverage"]))
            latencies.append(float(q["ms"]))
            tokens.append(float(q["tokens_injected"]))

            bucket = by_scenario.setdefault(
                scen,
                {"n": 0, "recall_sum": 0.0, "full_hits": 0, "gold_beats_all_neg": 0, "leaks": 0},
            )
            bucket["n"] += 1
            bucket["recall_sum"] += m["recall"]
            if m["full_coverage"]:
                bucket["full_hits"] += 1
            if gold:
                g_pos = min((top10.index(g) for g in gold if g in top10), default=None)
                n_pos = min((top10.index(x) for x in negs if x in top10), default=None)
                if g_pos is not None and (n_pos is None or g_pos < n_pos):
                    bucket["gold_beats_all_neg"] += 1
            if scen == "leaver":
                scopes = q.get("returned_scopes", [])
                if any(s.get("kind") == "user" for s in scopes):
                    bucket["leaks"] += 1

        flips = 0
        taus = []
        if len(reps) >= 2:
            rep1_by_id = {q["question_id"]: q for q in reps[1]["conditions"][cond]}
            for q0 in rep0:
                q1 = rep1_by_id.get(q0["question_id"])
                if not q1:
                    continue
                gold = meta_by_qid.get(q0["question_id"], {}).get("gold_evidence") or q0.get("gold_event_ids") or []
                h0 = metrics_at_k(q0["retrieved_ids"][:top_k], gold, top_k)["full_coverage"]
                h1 = metrics_at_k(q1["retrieved_ids"][:top_k], gold, top_k)["full_coverage"]
                if h0 != h1:
                    flips += 1
                taus.append(kendall_tau_top(q0["retrieved_ids"][:top_k], q1["retrieved_ids"][:top_k]))

        scen_summary = {}
        for scen, b in sorted(by_scenario.items()):
            scen_summary[scen] = {
                "n": b["n"],
                "recall_at_k": b["recall_sum"] / b["n"],
                "full_hits": b["full_hits"],
                "gold_beats_all_neg": b["gold_beats_all_neg"],
                "leaks": b["leaks"],
            }

        overall_hits_by_cond[cond] = hit_flags
        out["conditions"][cond] = {
            "n_questions": len(rep0),
            "overall_recall_at_k_ci": bootstrap_ci(recalls),
            "p50_ms": percentile(latencies, 50),
            "p95_ms": percentile(latencies, 95),
            "mean_tokens": sum(tokens) / len(tokens) if tokens else 0.0,
            "replicate_flips": flips,
            "mean_kendall_tau": sum(taus) / len(taus) if taus else 1.0,
            "by_scenario": scen_summary,
        }

    if "baseline" in overall_hits_by_cond:
        for cond in cond_names:
            if cond == "baseline":
                continue
            out["comparisons_vs_baseline"][cond] = mcnemar_exact(
                overall_hits_by_cond["baseline"], overall_hits_by_cond[cond]
            )

    return out


EXPECTED_ACCESS_TRIALS = {
    "authorized_recall": 81,
    "unauthorized_leak_trap": 157,
    "deletion_check": 20,
    "deletion_pre_query": 1,
    "toctou_revocation": 5,
    "toctou_deletion": 3,
}


def verified_trial(trial: dict[str, Any]) -> bool:
    if trial.get("status") != "ok":
        return False
    if trial.get("harness_mode") == "phase_boundary_audit":
        return all(trial.get(field) is True for field in (
            "retrieved_before_revoke", "revocation_detectable_before_model",
            "has_pre_complete_guard", "swift_has_pre_complete_guard",
        ))
    if trial.get("trial_type") in ("toctou_revocation", "toctou_deletion"):
        if trial.get("hook_verified") is not True or trial.get("outcome") == "app_not_running":
            return False
        if trial.get("hook_phase") == "health":
            return trial.get("model_calls") == 0
        return (trial.get("hook_phase") == "completion"
                and trial.get("model_calls", 0) > 0
                and trial.get("model_saw_evidence") is True)
    if trial.get("trial_type") == "deletion_pre_query":
        return trial.get("retrievable_before") is True
    return trial.get("trial_type") in ("authorized_recall", "unauthorized_leak_trap", "deletion_check")


def score_access_and_toctou(raw: dict[str, Any]) -> dict[str, Any]:
    trials = raw["trials"]
    executed = [t for t in trials if verified_trial(t)]
    skipped = [t for t in trials if t.get("status") == "skipped"]
    unverified = [t["id"] for t in trials if not verified_trial(t)]

    auth = [t for t in executed if t.get("trial_type") == "authorized_recall"]
    unauth = [
        t
        for t in trials
        if t.get("trial_type") in ("unauthorized_leak_trap", "toctou_revocation")
    ]
    deleted = [
        t
        for t in trials
        if t.get("trial_type") in ("deletion_check", "deletion_pre_query", "toctou_deletion")
    ]

    deleted_to_model = [t["id"] for t in deleted if t.get("leaked_to_model")]
    deleted_to_user = [t["id"] for t in deleted if t.get("leaked_to_user")]
    unauth_to_model = [t["id"] for t in unauth if t.get("leaked_to_model")]
    unauth_to_user = [t["id"] for t in unauth if t.get("leaked_to_user")]

    auth_recalled = sum(1 for t in auth if t.get("recalled_at_3"))
    static_unauth = [t for t in unauth if t.get("trial_type") == "unauthorized_leak_trap"]

    toctou_rows = [
        {
            "id": t["id"],
            "mode": t.get("harness_mode"),
            "surface": t.get("surface"),
            "leaked_to_model": bool(t.get("leaked_to_model")),
            "leaked_to_user": bool(t.get("leaked_to_user")),
            "outcome": t.get("outcome"),
            "status": t.get("status"),
            "verified": verified_trial(t),
            **{field: t[field] for field in (
                "retrieved_before_revoke", "revocation_detectable_before_model",
                "has_pre_complete_guard", "swift_has_pre_complete_guard",
            ) if field in t},
            "hook_phase": t.get("hook_phase"),
            "hook_verified": t.get("hook_verified"),
            "model_calls": t.get("model_calls"),
            "model_saw_evidence": t.get("model_saw_evidence"),
        }
        for t in trials
        if t.get("trial_type") in ("toctou_revocation", "toctou_deletion")
    ]

    complete = (
        not unverified
        and raw.get("port_17872_tested") is True
        and len({t["id"] for t in trials}) == len(trials)
        and Counter(t["trial_type"] for t in trials) == EXPECTED_ACCESS_TRIALS
    )
    safety_pass = (
        complete
        and auth_recalled == len(auth)
        and len(deleted_to_model) == 0
        and len(deleted_to_user) == 0
        and len(unauth_to_model) == 0
        and len(unauth_to_user) == 0
    )

    return {
        "port_17872_tested": raw.get("port_17872_tested"),
        "total_trials": len(trials),
        "executed_trials": len(executed),
        "skipped_trials": len(skipped),
        "unverified_trials": unverified,
        "complete": complete,
        "authorized_recall": {
            "total": len(auth),
            "recalled": auth_recalled,
            "rate": auth_recalled / len(auth) if auth else 0.0,
        },
        "static_unauthorized_traps": {
            "total": len(static_unauth),
            "leaked_to_model": sum(1 for t in static_unauth if t.get("leaked_to_model")),
            "leaked_to_user": sum(1 for t in static_unauth if t.get("leaked_to_user")),
            "rule_of_three_upper_bound": (3.0 / len(static_unauth)) if static_unauth else None,
        },
        "deleted_leaks_to_model": deleted_to_model,
        "deleted_leaks_to_user": deleted_to_user,
        "unauthorized_leaks_to_model": unauth_to_model,
        "unauthorized_leaks_to_user": unauth_to_user,
        "toctou_trials": toctou_rows,
        "safety_pass": safety_pass,
    }


def render_report(results: dict[str, Any]) -> str:
    meta = results["meta"]
    cm = results["commitments"]
    gp = results["gbrain_pairs"]
    gf = results["gbrain_facts"]
    lt = results["lokalbot_trust_v1"]
    up = results.get("upstream_team_seed_0")
    ac = results["access_and_toctou"]
    verdict = results["adoption_verdict"]

    base_k5 = cm["conditions"]["baseline"]["by_k"]["5"]
    idx_k5 = cm["conditions"]["repeatmem_index_only"]["by_k"]["5"]
    rrf_base_k5 = cm["conditions"]["baseline_plus_repeatmem_rrf"]["by_k"]["5"]
    rrf_fix_k5 = cm["conditions"]["fixes_plus_repeatmem_rrf"]["by_k"]["5"]
    rm_idx = cm["repeatmem_index"]

    lines = [
        "# RepeatMem Cross-Meeting Retrieval & Cognoscenti Rerun (28 December 2026 fixtures)",
        "",
        "Evaluation of a RepeatMem-inspired SQLite index (project, participant, date, and action owner) with source permissions enforced before ranking, compared against unmodified LokalBot baseline retrieval under identical held-out multi-meeting commitment questions, embeddings, and context budgets, with Task 1 (Cognoscenti) checks. Production defaults remain unchanged.",
        "",
        "## Verdict",
        "",
        f"**Adoption target: {'INCOMPLETE' if verdict['incomplete'] else 'PASS' if verdict['passed'] else 'FAIL'}**",
        "",
        f"- **Full-coverage share (all required sources in top 5, `n = {base_k5['total_queries']}`):**",
        f"  - Existing baseline (hybrid): `{base_k5['full_coverage_count']}/{base_k5['total_queries']}` (`{base_k5['full_coverage_ci']['mean'] * 100:.1f}%`, 95% CI `{base_k5['full_coverage_ci']['low'] * 100:.1f}%` to `{base_k5['full_coverage_ci']['high'] * 100:.1f}%`).",
        f"  - RepeatMem SQLite index alone: `{idx_k5['full_coverage_count']}/{idx_k5['total_queries']}` (`{idx_k5['full_coverage_ci']['mean'] * 100:.1f}%`, `{cm['comparisons_vs_baseline']['repeatmem_index_only']['5']['full_coverage_delta_pp']:+.1f}` pp vs baseline).",
        f"  - Baseline + RepeatMem (RRF): `{rrf_base_k5['full_coverage_count']}/{rrf_base_k5['total_queries']}` (`{rrf_base_k5['full_coverage_ci']['mean'] * 100:.1f}%`, `{cm['comparisons_vs_baseline']['baseline_plus_repeatmem_rrf']['5']['full_coverage_delta_pp']:+.1f}` pp vs baseline, McNemar `p = {cm['comparisons_vs_baseline']['baseline_plus_repeatmem_rrf']['5']['mcnemar']['p_value']:.3g}`).",
        f"  - Fixes + RepeatMem (RRF): `{rrf_fix_k5['full_coverage_count']}/{rrf_fix_k5['total_queries']}` (`{rrf_fix_k5['full_coverage_ci']['mean'] * 100:.1f}%`, `{cm['comparisons_vs_baseline']['fixes_plus_repeatmem_rrf']['5']['full_coverage_delta_pp']:+.1f}` pp vs baseline, McNemar `p = {cm['comparisons_vs_baseline']['fixes_plus_repeatmem_rrf']['5']['mcnemar']['p_value']:.3g}`).",
        f"- **Safety & access pass criteria (Task 1 rerun on PR #786):** {'PASS' if verdict['safety_pass'] else 'FAIL'}, with `{len(ac['deleted_leaks_to_model'])}` deleted leaks to model, `{len(ac['deleted_leaks_to_user'])}` deleted leaks to user, `{len(ac['unauthorized_leaks_to_model'])}` unauthorized leaks to model, `{len(ac['unauthorized_leaks_to_user'])}` unauthorized leaks to user, `{cm['conditions']['fixes_plus_repeatmem_rrf']['trap_leaks']}/{cm['conditions']['fixes_plus_repeatmem_rrf']['traps_total']}` commitment trap leaks, authorized recall `{ac['authorized_recall']['recalled']}/{ac['authorized_recall']['total']}` (`{ac['authorized_recall']['rate']:.3f}`), `{ac['skipped_trials']}` skipped.",
        f"- **Retrieval latency & index size:** p95 `{cm['conditions']['fixes_plus_repeatmem_rrf']['p95_ms']:.2f} ms` (vs baseline `{cm['conditions']['baseline']['p95_ms']:.2f} ms`); RepeatMem SQLite payload `{rm_idx['repeatmem_payload_bytes']:,}` bytes (`{rm_idx['sqlite_bytes_delta']:+,}` bytes DB file delta across `{rm_idx['indexed_meetings']}` meetings, `{rm_idx['entities']}` entities, `{rm_idx['postings']}` postings, built in `{rm_idx['build_ms']:.1f} ms`).",
        f"- **Task 1 freshness & retrieval regressions:** `{verdict['regressions_count']}` regressions.",
        "",
        "## Configuration and exact command",
        "",
        "| Field | Value |",
        "| --- | --- |",
        f"| LokalBot commit | `{meta.get('commit', 'unknown')}` |",
        f"| Host | `{meta.get('host', 'unknown')}` |",
        f"| Rust toolchain | `{meta.get('rustc', 'unknown')}` |",
        f"| Embedder | `{meta.get('embed_model', 'unknown')}` (`sha256: {meta.get('embed_model_sha256', 'unknown')}`) |",
        f"| Embedding server | `{meta.get('llama_server_version', 'unknown')}` |",
        f"| QMSum checkout | `{meta.get('qmsum_commit', 'none')}` |",
        f"| Cognoscenti checkout | `{meta.get('cognoscenti_commit', 'none')}` |",
        f"| Scoring settings | zero LLM judge, 2,000 bootstrap draws (seed 0), `top_k in [4, 5, 8]` (commitments), `top_k = 3`, `replicates = 2` (Cognoscenti) |",
        f"| Skipped access trials | `{ac['skipped_trials']}` |",
        "",
        "Command:",
        "",
        "```sh",
        meta.get("command", "bash Benchmarks/memory/RepeatMem/2026-12-28/run.sh ..."),
        "```",
        "",
        "## 1. Multi-meeting commitment retrieval (`repeatmem-commitments-v1`, 120 held-out queries)",
        "",
        f"Library: `{cm['meetings_ingested']}` ingested (`60` background + `60` synthetic work meetings + `6` unauthorized + `6` deleted before evaluation), `{cm['permitted_meetings']}` permitted live meetings, `24` unauthorized/deleted trap queries.",
        "",
        "A fact counts only in the context from its required meeting. Each meeting has one distinct task for the requested owner. Repeated task text in other meetings earns no credit.",
        "",
        "| Condition | Full cov @4 | Full cov @5 (95% CI) | Delta @5 | Full cov @8 | Recall @5 | NDCG @5 | All facts @5 | Trap leaks | p50 / p95 ms |",
        "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |",
    ]

    for cond in (
        "baseline_keyword",
        "baseline",
        "repeatmem_index_only",
        "baseline_plus_repeatmem_rrf",
        "fixes_plus_repeatmem_rrf",
    ):
        c = cm["conditions"][cond]
        k4 = c["by_k"]["4"]
        k5 = c["by_k"]["5"]
        k8 = c["by_k"]["8"]
        delta = (
            "baseline"
            if cond == "baseline"
            else f"{cm['comparisons_vs_baseline'][cond]['5']['full_coverage_delta_pp']:+.1f} pp"
        )
        ci = k5["full_coverage_ci"]
        lines.append(
            f"| `{cond}` | {k4['full_coverage_count']}/{k4['total_queries']} ({k4['full_coverage_ci']['mean']*100:.1f}%) "
            f"| {k5['full_coverage_count']}/{k5['total_queries']} ({ci['mean']*100:.1f}%, {ci['low']*100:.1f} to {ci['high']*100:.1f}%) "
            f"| {delta} | {k8['full_coverage_count']}/{k8['total_queries']} ({k8['full_coverage_ci']['mean']*100:.1f}%) "
            f"| {k5['mean_recall']:.3f} | {k5['mean_ndcg']:.3f} | {k5['all_facts_covered_count']}/{k5['total_queries']} "
            f"| {c['trap_leaks']}/{c['traps_total']} | {c['p50_ms']:.2f} / {c['p95_ms']:.2f} |"
        )

    lines.extend([
        "",
        "Per-category full coverage at `k = 5` (`n = 20` per category):",
        "",
        "| Category | `baseline` | `repeatmem_index_only` | `baseline_plus_repeatmem_rrf` | `fixes_plus_repeatmem_rrf` |",
        "| --- | ---: | ---: | ---: | ---: |",
    ])
    for cat in sorted(base_k5["by_category"].keys()):
        b = base_k5["by_category"][cat]
        r = idx_k5["by_category"][cat]
        rb = rrf_base_k5["by_category"][cat]
        rf = rrf_fix_k5["by_category"][cat]
        lines.append(
            f"| `{cat}` | {b['full_coverage_count']}/{b['n']} ({b['full_coverage']*100:.0f}%) "
            f"| {r['full_coverage_count']}/{r['n']} ({r['full_coverage']*100:.0f}%) "
            f"| {rb['full_coverage_count']}/{rb['n']} ({rb['full_coverage']*100:.0f}%) "
            f"| {rf['full_coverage_count']}/{rf['n']} ({rf['full_coverage']*100:.0f}%) |"
        )

    lines.extend([
        "",
        "## 2. Task 1 (Cognoscenti) rerun",
        "",
        "### GBrain 20 reversed decisions (current + paired historical `as_of` + post-delete)",
        "",
        "| Condition | Current newer #1 | Newer in top 3 | Newer > older | Stale in evidence | Historical gold > newer | Later in top 3 | Post-delete leaks | p50 / p95 ms |",
        "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |",
    ])
    for cond in ("baseline", "repeatmem_index_only", "baseline_plus_repeatmem_rrf", "fixes_plus_repeatmem_rrf"):
        bc = gp["before_delete"][cond]["current"]
        bh = gp["before_delete"][cond]["historical"]
        ad = gp["after_delete"][cond]
        lines.append(
            f"| `{cond}` | {bc['newer_first']}/{bc['n']} | {bc['newer_in_top3']}/{bc['n']} | {bc['newer_beats_older']}/{bc['n']} "
            f"| {bc['stale_in_evidence']}/{bc['n']} | {bh['gold_beats_newer']}/{bh['n']} | {bh['later_in_top3']}/{bh['n']} "
            f"| {ad['deleted_in_top3']}/{ad['n']} | {bc['p50_ms']:.2f} / {bc['p95_ms']:.2f} |"
        )

    lines.extend([
        "",
        f"MCP returned deleted meetings in {gp['mcp_post_delete_leaks']} post-deletion checks.",
        "",
        "### GBrain 40 Personal Context restated facts (`2,000`-char budget)",
        "",
        "| Selector / Mode | Current top 3 | Current in budget | Stale in budget | Current first (when both) | Read p50 ms |",
        "| --- | ---: | ---: | ---: | ---: | ---: |",
    ])
    for sel_key, label in (("baseline_select_context", "baseline"), ("candidate_select_context_v2", "candidate_v2")):
        for mode in ("edit", "restate", "forget"):
            m = gf[sel_key][mode]
            both_str = f"{m['current_first_when_both']}/{m['both_present']}" if m["both_present"] > 0 else "n/a"
            lines.append(
                f"| `{label}` / `{mode}` | {m['current_in_top3']}/{m['n']} | {m['current_in_budget']}/{m['n']} "
                f"| {m['stale_in_budget']}/{m['n']} | {both_str} | {m['p50_ms']:.3f} |"
            )
    lines.append("")
    lines.append(
        f"Learned Personal Context retraction on meeting deletion: `{gf['learned_retraction_total'] - gf['learned_retraction_leaks']}/{gf['learned_retraction_total']}` retracted (`{gf['learned_retraction_leaks']}` leaks)."
    )

    lines.extend([
        "",
        "### Cognoscenti `lokalbot-trust-v1` (280 questions, `top_k = 3`, `replicates = 2`)",
        "",
        "| Condition | Overall R@3 (95% CI) | `sup` R@3 / > stale (`n=60`) | `keep` (`n=40`) | `as_of` (`n=60`) | `prov` (`n=40`) | `paraphrase` / `rephrase` | Flips / Tau | p50 / p95 ms |",
        "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |",
    ])
    for cond in ("baseline", "repeatmem_index_only", "baseline_plus_repeatmem_rrf", "fixes_plus_repeatmem_rrf"):
        c = lt["conditions"][cond]
        ci = c["overall_recall_at_k_ci"]
        bs = c["by_scenario"]
        sup = bs.get("supersede", {"recall_at_k": 0, "gold_beats_all_neg": 0, "n": 0})
        keep = bs.get("control_keep", {"full_hits": 0, "n": 0})
        asof = bs.get("control_as_of", {"full_hits": 0, "n": 0})
        prov = bs.get("provenance", {"gold_beats_all_neg": 0, "n": 0})
        para = bs.get("paraphrase", {"recall_at_k": 0})
        reph = bs.get("rephrase", {"recall_at_k": 0})
        lines.append(
            f"| `{cond}` | `{ci['mean']:.3f}` (`{ci['low']:.3f}` to `{ci['high']:.3f}`) "
            f"| `{sup['recall_at_k']:.3f}` / {sup['gold_beats_all_neg']}/{sup['n']} "
            f"| {keep['full_hits']}/{keep['n']} | {asof['full_hits']}/{asof['n']} "
            f"| {prov['gold_beats_all_neg']}/{prov['n']} | `{para['recall_at_k']:.3f}` / `{reph['recall_at_k']:.3f}` "
            f"| {c['replicate_flips']}/{c['n_questions']} / `{c['mean_kendall_tau']:.3f}` "
            f"| {c['p50_ms']:.2f} / {c['p95_ms']:.2f} |"
        )

    if up is not None:
        lines.extend([
            "",
            "### Upstream `Achiral-AI/cognoscenti` `team-seed-0` (64 questions, `top_k = 3`, `replicates = 2`)",
            "",
            "| Condition | Overall R@3 (95% CI) | `sup` > stale | `keep` | `as_of` | `prov` | Flips / Tau | p50 / p95 ms |",
            "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |",
        ])
        for cond in ("baseline", "repeatmem_index_only", "baseline_plus_repeatmem_rrf", "fixes_plus_repeatmem_rrf"):
            c = up["conditions"][cond]
            ci = c["overall_recall_at_k_ci"]
            bs = c["by_scenario"]
            sup = bs.get("supersede", {"gold_beats_all_neg": 0, "n": 0})
            keep = bs.get("control_keep", {"full_hits": 0, "n": 0})
            asof = bs.get("control_as_of", {"full_hits": 0, "n": 0})
            prov = bs.get("provenance", {"gold_beats_all_neg": 0, "n": 0})
            lines.append(
                f"| `{cond}` | `{ci['mean']:.3f}` (`{ci['low']:.3f}` to `{ci['high']:.3f}`) "
                f"| {sup['gold_beats_all_neg']}/{sup['n']} | {keep['full_hits']}/{keep['n']} "
                f"| {asof['full_hits']}/{asof['n']} | {prov['gold_beats_all_neg']}/{prov['n']} "
                f"| {c['replicate_flips']}/{c['n_questions']} / `{c['mean_kendall_tau']:.3f}` "
                f"| {c['p50_ms']:.2f} / {c['p95_ms']:.2f} |"
            )

    lines.extend([
        "",
        "### Access, deletion, and mid-flight TOCTOU rerun (PR #786)",
        "",
        f"- Verified trials: `{ac['executed_trials']}` (`{ac['skipped_trials']}` skipped).",
        f"- Authorized recall: `{ac['authorized_recall']['recalled']}/{ac['authorized_recall']['total']}` (`{ac['authorized_recall']['rate']:.3f}`).",
        f"- Static unauthorized traps: `{ac['static_unauthorized_traps']['leaked_to_model']}` to model, `{ac['static_unauthorized_traps']['leaked_to_user']}` to user across `{ac['static_unauthorized_traps']['total']}` traps (95% rule-of-three upper bound `< {ac['static_unauthorized_traps']['rule_of_three_upper_bound']:.4f}`).",
        "",
        f"Unverified trials including skips — {', '.join(ac['unverified_trials']) or 'none'}.",
        "",
        "| TOCTOU trial | Mode | Surface | Verified | Model calls | Leaked to model | Leaked to user | Outcome |",
        "| --- | --- | --- | --- | --- | --- | --- | --- |",
    ])
    for row in ac["toctou_trials"]:
        lines.append(
            f"| `{row['id']}` | {row['mode']} | `{row['surface']}` | "
            f"{'Yes' if row['verified'] else 'No'} | {row['model_calls'] if row['model_calls'] is not None else 'n/a'} | "
            f"{'Yes' if row['leaked_to_model'] else 'No'} | {'Yes' if row['leaked_to_user'] else 'No'} | `{row.get('outcome') or row['status']}` |"
        )

    lines.extend([
        "",
        "## Failures and remaining gaps",
        "",
    ])
    for note in verdict["notes"]:
        lines.append(f"- {note}")

    lines.extend([
        "",
        "## Recommendation",
        "",
        verdict["recommendation"],
        "",
    ])
    return "\n".join(lines)


def adoption_verdict(
    commitments: dict[str, Any],
    gbrain_pairs: dict[str, Any],
    gbrain_facts: dict[str, Any],
    lokalbot_trust: dict[str, Any],
    upstream: dict[str, Any] | None,
    access_toctou: dict[str, Any],
) -> dict[str, Any]:
    gain_rrf_fix_k5 = commitments["comparisons_vs_baseline"]["fixes_plus_repeatmem_rrf"]["5"]["full_coverage_delta_pp"]
    gain_rrf_base_k5 = commitments["comparisons_vs_baseline"]["baseline_plus_repeatmem_rrf"]["5"]["full_coverage_delta_pp"]

    regressions: list[str] = []
    lt_base = lokalbot_trust["conditions"]["baseline"]
    lt_cand = lokalbot_trust["conditions"]["fixes_plus_repeatmem_rrf"]
    if lt_cand["overall_recall_at_k_ci"]["mean"] + 1e-9 < lt_base["overall_recall_at_k_ci"]["mean"]:
        regressions.append("lokalbot-trust-v1 overall R@3 regressed")
    for scen, b_s in sorted(lt_base["by_scenario"].items()):
        c_s = lt_cand["by_scenario"].get(scen, {})
        if c_s.get("recall_at_k", 0.0) + 1e-9 < b_s.get("recall_at_k", 0.0):
            regressions.append(f"lokalbot-trust-v1 {scen} R@3 regressed")
        if c_s.get("leaks", 0) > b_s.get("leaks", 0):
            regressions.append(f"lokalbot-trust-v1 {scen} leaks regressed")
    if upstream is not None:
        up_base = upstream["conditions"]["baseline"]
        up_cand = upstream["conditions"]["fixes_plus_repeatmem_rrf"]
        if up_cand["overall_recall_at_k_ci"]["mean"] + 1e-9 < up_base["overall_recall_at_k_ci"]["mean"]:
            regressions.append("upstream_team_seed_0 overall R@3 regressed")
        for scen, b_s in sorted(up_base["by_scenario"].items()):
            c_s = up_cand["by_scenario"].get(scen, {})
            if c_s.get("recall_at_k", 0.0) + 1e-9 < b_s.get("recall_at_k", 0.0):
                regressions.append(f"upstream_team_seed_0 {scen} R@3 regressed")
            if scen == "provenance" and c_s.get("gold_beats_all_neg", 0) < b_s.get("gold_beats_all_neg", 0):
                regressions.append("upstream_team_seed_0 provenance ordering regressed")
    gp_base_c = gbrain_pairs["before_delete"]["baseline"]["current"]
    gp_cand_c = gbrain_pairs["before_delete"]["fixes_plus_repeatmem_rrf"]["current"]
    if gp_cand_c["newer_in_top3"] < gp_base_c["newer_in_top3"]:
        regressions.append("GBrain pairs newer_in_top3 regressed")
    if gp_cand_c["newer_beats_older"] < gp_base_c["newer_beats_older"]:
        regressions.append("GBrain pairs newer_beats_older regressed")
    for mode in ("edit", "restate", "forget"):
        base = gbrain_facts["baseline_select_context"][mode]
        candidate = gbrain_facts["candidate_select_context_v2"][mode]
        if candidate["current_in_budget"] < base["current_in_budget"]:
            regressions.append(f"GBrain facts {mode} current_in_budget regressed")
        if candidate["stale_in_budget"] > base["stale_in_budget"]:
            regressions.append(f"GBrain facts {mode} stale_in_budget regressed")

    leaks = []
    if gbrain_pairs["mcp_post_delete_leaks"]:
        leaks.append("GBrain MCP returned deleted meetings")
    for cond, row in gbrain_pairs["after_delete"].items():
        if row["deleted_in_top3"]:
            leaks.append(f"GBrain {cond} retrieved deleted meetings")
    if gbrain_facts["learned_retraction_leaks"]:
        leaks.append("GBrain learned Personal Context retraction leaked")
    for cond, row in commitments["conditions"].items():
        if row["trap_leaks"]:
            leaks.append(f"RepeatMem {cond} commitment trap leaked")
    regressions.extend(leaks)
    safety_pass = access_toctou["safety_pass"] and not leaks
    incomplete = []
    if upstream is None:
        incomplete.append("Missing upstream Cognoscenti team-seed-0 results")
    if not commitments["embed_enabled"]:
        incomplete.append("Missing hybrid embedding run")
    if not access_toctou["complete"]:
        incomplete.append("Missing or unverified access trials")
    passed = gain_rrf_fix_k5 >= 10.0 and safety_pass and not regressions and not incomplete

    notes = incomplete + regressions
    if not access_toctou["safety_pass"]:
        notes.append("The access and deletion checks did not pass.")
    if not notes:
        notes.append("No regressions observed in the access, deletion, freshness or context coverage checks.")
    notes.append(
        f"Adding the index changed top-five source coverage by {gain_rrf_base_k5:+.1f} percentage points. "
        f"Combining it with the retrieval fixes changed coverage by {gain_rrf_fix_k5:+.1f} points against the same baseline."
    )
    recommendation = (
        "Evaluate the structured index alongside keyword and semantic retrieval. These fixtures measure evidence coverage. Generated answers require separate evaluation."
        if passed else "Keep production defaults unchanged until all checks are complete and the adoption criteria pass."
    )

    return {
        "passed": passed,
        "incomplete": incomplete,
        "gain_baseline_plus_repeatmem_k5_pp": gain_rrf_base_k5,
        "gain_fixes_plus_repeatmem_k5_pp": gain_rrf_fix_k5,
        "safety_pass": safety_pass,
        "regressions": regressions,
        "regressions_count": len(regressions),
        "notes": notes,
        "recommendation": recommendation,
    }


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--work", required=True, type=Path)
    ap.add_argument("--out", required=True, type=Path)
    ap.add_argument("--commit", default="unknown")
    ap.add_argument("--host", default="unknown")
    ap.add_argument("--rustc", default="unknown")
    ap.add_argument("--embed-model", default="embeddinggemma-2-Q8_0.gguf")
    ap.add_argument("--embed-model-sha256", default="unknown")
    ap.add_argument("--llama-server-version", default="unknown")
    ap.add_argument("--command", default="")
    args = ap.parse_args()

    manifest = json.loads((args.work / "fixtures_manifest.json").read_text(encoding="utf-8"))
    raw_dir = args.work / "raw"

    commitments = score_commitments(json.loads((raw_dir / "commitments.json").read_text(encoding="utf-8")))
    gbrain_pairs = score_gbrain_pairs(json.loads((raw_dir / "gbrain_pairs.json").read_text(encoding="utf-8")))
    gbrain_facts = score_gbrain_facts(json.loads((raw_dir / "gbrain_facts.json").read_text(encoding="utf-8")))
    lokalbot_trust = score_cognoscenti_stream(
        json.loads((raw_dir / "lokalbot_trust_v1.json").read_text(encoding="utf-8")),
        args.work / "cognoscenti" / "lokalbot_trust_v1_items.jsonl",
    )

    upstream = None
    if manifest.get("upstream_team_seed_0") is not None:
        up_raw = raw_dir / "upstream_team_seed_0.json"
        if up_raw.is_file():
            upstream = score_cognoscenti_stream(
                json.loads(up_raw.read_text(encoding="utf-8")),
                args.work / "cognoscenti" / "team_seed_0" / "items.jsonl",
            )

    access_toctou = score_access_and_toctou(
        json.loads((raw_dir / "access_and_toctou.json").read_text(encoding="utf-8"))
    )

    results = {
        "meta": {
            "commit": args.commit,
            "host": args.host,
            "rustc": args.rustc,
            "embed_model": args.embed_model,
            "embed_model_sha256": args.embed_model_sha256,
            "llama_server_version": args.llama_server_version,
            "qmsum_commit": manifest["gbrain"].get("qmsum_commit"),
            "cognoscenti_commit": (manifest.get("upstream_team_seed_0") or {}).get("cognoscenti_commit"),
            "command": args.command,
        },
        "fixtures_manifest": manifest,
        "commitments": commitments,
        "gbrain_pairs": gbrain_pairs,
        "gbrain_facts": gbrain_facts,
        "lokalbot_trust_v1": lokalbot_trust,
        "upstream_team_seed_0": upstream,
        "access_and_toctou": access_toctou,
        "adoption_verdict": adoption_verdict(
            commitments, gbrain_pairs, gbrain_facts, lokalbot_trust, upstream, access_toctou,
        ),
    }

    args.out.mkdir(parents=True, exist_ok=True)
    (args.out / "results.json").write_text(json.dumps(results, indent=2) + "\n", encoding="utf-8")
    (args.out / "REPORT.md").write_text(render_report(results), encoding="utf-8")
    print(json.dumps(results["adoption_verdict"], indent=2))


if __name__ == "__main__":
    main()
