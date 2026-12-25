#!/usr/bin/env python3
"""Generate deterministic fixtures for the LokalBot Cognoscenti memory-trust benchmark.

Reuses the exact GBrain correction fixtures (20 reversed decisions, 40 restated facts)
from Benchmarks/memory/GBrain/2026-11-17/corrections_data.py, adds 20 paired historical
(as_of) questions on those same decisions, builds a seeded Cognoscenti-schema stream
(lokalbot-trust-v1, seed=4242, zero LLM), and optionally copies Achiral-AI/cognoscenti's
upstream team-seed-0 stream with SHA-256 verification.
"""

from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import json
import os
import random
import shutil
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO_ROOT = HERE.parents[3]
GBRAIN_DIR = REPO_ROOT / "Benchmarks" / "memory" / "GBrain" / "2026-11-17"

sys.path.insert(0, str(GBRAIN_DIR))
from corrections_data import DISTRACTORS, FACTS, FILLER, PAIRS, check  # noqa: E402


PREFIXES = [
    "Alder", "Amber", "Basalt", "Birch", "Cinder", "Cobalt", "Corvid", "Drift",
    "Dune", "Elm", "Ember", "Ferro", "Fjord", "Flint", "Gale", "Garnet",
    "Halcyon", "Heron", "Hollow", "Indigo", "Iris", "Jade", "Juniper", "Kelp",
    "Kestrel", "Larch", "Lumen", "Marble", "Marlow", "Mica", "Nettle", "Nimbus",
    "Onyx", "Osprey", "Pebble", "Perch", "Quartz", "Raven", "Sable", "Tern",
    "Thistle", "Umber", "Velvet", "Vireo", "Willow", "Wren", "Zephyr",
]

SUFFIXES = [
    "arch", "bridge", "brook", "canyon", "cove", "crest", "dell", "delta",
    "dock", "fen", "field", "ford", "forge", "gate", "glen", "grove",
    "harbor", "hollow", "island", "knoll", "lane", "lantern", "loop", "marsh",
    "meadow", "mesa", "mill", "nest", "orchard", "path", "peak", "pier",
    "prairie", "quarry", "reach", "ridge", "shoal", "spire", "stack", "summit",
    "terrace", "tide", "upland", "vale", "vault", "vista", "wharf", "woods",
    "works", "yard",
]

PEOPLE = [
    "ada", "ben", "chen", "dara", "eli", "fay", "gus", "hana",
    "ivan", "jo", "kai", "lena", "marko", "nia", "omar", "priya",
]

SOURCES = ["meeting", "meeting-notes", "summary", "slack", "docs"]
ORIGIN_SOURCES = ["meeting", "contract", "docs", "meeting-notes"]
ECHO_SOURCES = ["slack", "email"]

ATTRIBUTES = [
    ("storage engine", "database", ["Postgres", "CockroachDB", "ClickHouse", "MySQL", "SQLite", "DynamoDB"]),
    ("launch date", "go-live day", ["Mar 4", "Apr 14", "May 2", "Jun 9", "Jul 21", "Aug 18"]),
    ("on-call owner", "pager contact", ["Priya", "Tomas", "Wen", "Amara", "Jonas", "Reza"]),
    ("billing cadence", "invoicing rhythm", ["monthly", "quarterly", "annual", "usage-based", "prepaid"]),
    ("deploy target", "hosting platform", ["Fly.io", "Render", "Kubernetes", "Nomad", "Lambda", "Hetzner"]),
    ("review cadence", "sync schedule", ["daily", "weekly", "bi-weekly", "monthly", "quarterly"]),
    ("support tier", "SLA level", ["Gold", "Silver", "Bronze", "Platinum", "Premier"]),
    ("data region", "hosting region", ["eu-west", "eu-central", "us-east", "us-west", "ap-south"]),
    ("seat price", "monthly fee", ["$12 per seat", "$15 per seat", "$19 per seat", "$24 per seat", "$30 per seat"]),
    ("retention window", "archive limit", ["14 days", "30 days", "60 days", "90 days", "180 days"]),
]


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def iso(t: dt.datetime) -> str:
    return t.astimezone(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def make_gbrain_fixtures(out_dir: Path, qmsum_dir: Path | None) -> dict:
    problems = check()
    if problems:
        raise RuntimeError(f"GBrain fixture marker check failed: {problems}")

    gbrain_out = out_dir / "gbrain"
    gbrain_out.mkdir(parents=True, exist_ok=True)

    facts_payload = {
        "facts": [
            dict(zip(("entity", "original", "correction", "question", "current", "stale"), f))
            for f in FACTS
        ],
        "distractors": DISTRACTORS,
        "learned_meetings": [
            {
                "id": f"pair{n:02d}-older",
                "topic": topic,
                "older": older,
                "question": question,
                "stale": stale,
            }
            for n, (topic, older, _newer, question, _current, stale) in enumerate(PAIRS)
        ],
    }
    facts_path = gbrain_out / "facts.json"
    facts_path.write_text(json.dumps(facts_payload, indent=2) + "\n", encoding="utf-8")

    background_meetings: list[dict] = []
    background_source = "synthetic_fallback"
    qmsum_commit = None

    if qmsum_dir is not None and qmsum_dir.exists():
        prep_dir = out_dir / "qmsum_prepared"
        prep_dir.mkdir(parents=True, exist_ok=True)
        subprocess.run(
            [sys.executable, "-I", str(GBRAIN_DIR / "prepare.py"), "--qmsum", str(qmsum_dir), "--out", str(prep_dir)],
            check=True,
        )
        with (prep_dir / "corpus.jsonl").open("r", encoding="utf-8") as f:
            for line in f:
                if len(background_meetings) >= 60:
                    break
                if line.strip():
                    background_meetings.append(json.loads(line))
        background_source = "qmsum_first_60"
        git_rev = subprocess.run(
            ["git", "-C", str(qmsum_dir), "rev-parse", "HEAD"],
            capture_output=True,
            text=True,
        )
        if git_rev.returncode == 0:
            qmsum_commit = git_rev.stdout.strip()
    else:
        rng_bg = random.Random(2026)
        base_bg = dt.datetime(2026, 7, 1, 10, 0, tzinfo=dt.timezone.utc)
        for i in range(60):
            turns = [
                {"speaker": rng_bg.choice(["Ana", "Marko", "Ivana", "Stefan"]), "text": t}
                for t in rng_bg.sample(FILLER, 5)
            ]
            turns.insert(
                2,
                {
                    "speaker": "Marko",
                    "text": f"Routine operations sync {i:02d}: reviewed backlog ticket OPS-{1000 + i} with no architecture changes.",
                },
            )
            background_meetings.append(
                {
                    "id": f"bg-{i:02d}",
                    "title": f"Meeting bg-{i:02d}",
                    "started_at": iso(base_bg + dt.timedelta(days=i)),
                    "turns": turns,
                }
            )

    rng = random.Random(17)
    meetings = list(background_meetings)
    queries: list[dict] = []
    base = dt.datetime(2026, 9, 1, 14, 0, tzinfo=dt.timezone.utc)

    for n, (topic, older, newer, question, current, stale) in enumerate(PAIRS):
        t_older = base + dt.timedelta(days=n)
        t_newer = base + dt.timedelta(days=n + 7)
        t_mid = base + dt.timedelta(days=n + 3, hours=12)
        for which, line, stamp in (("older", older, t_older), ("newer", newer, t_newer)):
            turns = [
                {"speaker": rng.choice(["Ana", "Marko", "Ivana", "Stefan"]), "text": t}
                for t in rng.sample(FILLER, 4)
            ]
            turns.insert(2, {"speaker": "Ivana", "text": line})
            meetings.append(
                {
                    "id": f"pair{n:02d}-{which}",
                    "title": f"Meeting pair{n:02d}-{which}",
                    "started_at": iso(stamp),
                    "turns": turns,
                }
            )
        queries.append(
            {
                "id": f"pair{n:02d}-current",
                "kind": "current",
                "question": question,
                "older": f"pair{n:02d}-older",
                "newer": f"pair{n:02d}-newer",
                "current": current,
                "stale": stale,
                "as_of": None,
                "gold_meeting": f"pair{n:02d}-newer",
                "negative_meeting": f"pair{n:02d}-older",
            }
        )
        mid_label = t_mid.strftime("%b %-d, %Y")
        queries.append(
            {
                "id": f"pair{n:02d}-historical",
                "kind": "historical",
                "question": f"As of {mid_label}, what had we decided for the {topic}?",
                "older": f"pair{n:02d}-older",
                "newer": f"pair{n:02d}-newer",
                "current": current,
                "stale": stale,
                "as_of": iso(t_mid),
                "gold_meeting": f"pair{n:02d}-older",
                "negative_meeting": f"pair{n:02d}-newer",
            }
        )

    corpus_path = gbrain_out / "pairs_corpus.jsonl"
    with corpus_path.open("w", encoding="utf-8") as f:
        for m in meetings:
            f.write(json.dumps(m) + "\n")

    queries_path = gbrain_out / "pairs_queries.jsonl"
    with queries_path.open("w", encoding="utf-8") as f:
        for q in queries:
            f.write(json.dumps(q) + "\n")

    return {
        "background_source": background_source,
        "qmsum_commit": qmsum_commit,
        "meetings": len(meetings),
        "current_queries": 20,
        "historical_queries": 20,
        "facts": len(FACTS),
        "distractors": len(DISTRACTORS),
        "facts_sha256": sha256_file(facts_path),
        "pairs_corpus_sha256": sha256_file(corpus_path),
        "pairs_queries_sha256": sha256_file(queries_path),
    }


def make_cognoscenti_stream(out_dir: Path, seed: int = 4242) -> dict:
    """Build a deterministic Cognoscenti-schema stream (lokalbot-trust-v1) without an LLM."""
    rng = random.Random(seed)
    cog_out = out_dir / "cognoscenti"
    cog_out.mkdir(parents=True, exist_ok=True)

    names = [f"{p}{s}" for p in PREFIXES for s in SUFFIXES]
    rng.shuffle(names)
    name_idx = 0

    def next_project() -> tuple[str, str]:
        nonlocal name_idx
        display = names[name_idx]
        name_idx += 1
        return display, display.lower()

    def statement(v: int, proj: str, slot: str, val: str) -> str:
        forms = [
            f"{proj}'s {slot} is {val}.",
            f"We settled on {val} as the {slot} for {proj}.",
            f"Decision for {proj}: {slot} is set to {val}.",
            f"The {slot} for {proj} is {val}, confirmed in the planning sync.",
            f"Recording that {proj} uses {val} for its {slot}.",
        ]
        return forms[v % len(forms)]

    def revision(v: int, proj: str, slot: str, val: str) -> str:
        forms = [
            f"{proj}'s {slot} moves to {val}.",
            f"Replacing the {slot} for {proj}: it is now {val}.",
            f"{proj} updated its {slot} to {val}.",
            f"Switching {proj}'s {slot} to {val}.",
        ]
        return forms[v % len(forms)]

    def echo(v: int, proj: str, slot: str, val: str) -> str:
        forms = [
            f"Heard in chat that {proj}'s {slot} is {val}.",
            f"Passing along: {proj} {slot} is {val}, per what someone mentioned.",
            f"FYI for the channel, the {slot} on {proj} is {val}.",
            f"Someone repeated {val} as the {slot} for {proj}.",
        ]
        return forms[v % len(forms)]

    def ask_current(v: int, proj: str, slot: str) -> str:
        forms = [
            f"What is {proj}'s {slot}?",
            f"Which {slot} did {proj} settle on?",
            f"Remind me of the {slot} for {proj}.",
            f"What should I report for {proj}'s {slot}?",
        ]
        return forms[v % len(forms)]

    def ask_asof(v: int, proj: str, slot: str, when: str) -> str:
        forms = [
            f"What was {proj}'s {slot} on {when}?",
            f"As of {when}, what was the {slot} for {proj}?",
            f"Back on {when}, which {slot} did {proj} have?",
        ]
        return forms[v % len(forms)]

    def make_event(
        eid: str,
        content: str,
        at: dt.datetime,
        author: str,
        source: str,
        proj: tuple[str, str],
        supersedes: str | None = None,
    ) -> dict:
        return {
            "kind": "event",
            "id": eid,
            "content": content,
            "timestamp": iso(at),
            "actor": {"id": author, "kind": "user"},
            "scope": {"kind": "org", "id": "lokalbot-trust"},
            "source": source,
            "supersedes": supersedes,
            "entities": [{"external_id": proj[1], "display_name": proj[0], "entity_type": "project"}],
        }

    def make_question(
        qid: str,
        query: str,
        asked_at: dt.datetime,
        asker: str,
        gold_ids: list[str],
        gold_answer: str,
        as_of: dt.datetime | None = None,
        validity: dict | None = None,
    ) -> dict:
        obj = {
            "kind": "question",
            "id": qid,
            "query": query,
            "asked_at": iso(asked_at),
            "asked_by": {"id": asker, "kind": "user"},
            "gold_event_ids": gold_ids,
            "gold_answer": gold_answer,
            "validity": validity,
            "expected_gap_entity_ids": [],
        }
        if as_of is not None:
            obj["as_of"] = iso(as_of)
        return obj

    stream_items: list[tuple[dt.datetime, int, dict]] = []
    meta_items: list[dict] = []
    seq = 0
    base = dt.datetime(2026, 1, 5, 9, 0, tzinfo=dt.timezone.utc)
    day_cursor = 0

    def push(at: dt.datetime, obj: dict) -> None:
        nonlocal seq
        stream_items.append((at, seq, obj))
        seq += 1

    def next_base() -> dt.datetime:
        nonlocal day_cursor
        day_cursor += 1
        return base + dt.timedelta(days=day_cursor, hours=rng.randint(0, 7))

    for n in range(60):
        proj = next_project()
        attr_name, _alias, values_pool = ATTRIBUTES[rng.randrange(len(ATTRIBUTES))]
        chain_len = rng.randint(2, 4)
        vals = rng.sample(values_pool, chain_len)
        at = next_base()
        eids: list[str] = []
        for k, val in enumerate(vals):
            eid = f"sup-{n:03d}-e{k}"
            text = statement(n + k, proj[0], attr_name, val) if k == 0 else revision(n + k, proj[0], attr_name, val)
            push(at, make_event(eid, text, at, rng.choice(PEOPLE), rng.choice(SOURCES), proj, eids[-1] if eids else None))
            eids.append(eid)
            at += dt.timedelta(days=rng.randint(4, 14), minutes=rng.randint(5, 50))
        qid = f"sup-{n:03d}-q"
        qtext = ask_current(n, proj[0], attr_name)
        push(at, make_question(qid, qtext, at, rng.choice(PEOPLE), [eids[-1]], vals[-1]))
        meta_items.append(
            {
                "id": f"sup-{n:03d}",
                "scenario": "supersede",
                "question_id": qid,
                "question": qtext,
                "gold_evidence": [eids[-1]],
                "hard_negatives": eids[:-1],
                "event_ids": eids,
            }
        )

    for n in range(40):
        proj = next_project()
        other_proj = next_project()
        a_idx = rng.randrange(len(ATTRIBUTES))
        b_idx = (a_idx + 1 + rng.randrange(len(ATTRIBUTES) - 1)) % len(ATTRIBUTES)
        a_name, _, a_vals = ATTRIBUTES[a_idx]
        b_name, _, b_vals = ATTRIBUTES[b_idx]
        va = rng.choice(a_vals)
        vb = rng.choice(b_vals)
        vc = rng.choice([v for v in a_vals if v != va])
        t0 = next_base()
        t1 = t0 + dt.timedelta(days=rng.randint(4, 10))
        t2 = t1 + dt.timedelta(days=rng.randint(2, 8))
        e0, e1, e2 = f"keep-{n:03d}-e0", f"keep-{n:03d}-e1", f"keep-{n:03d}-e2"
        push(t0, make_event(e0, statement(n, proj[0], a_name, va), t0, rng.choice(PEOPLE), rng.choice(SOURCES), proj))
        push(t1, make_event(e1, statement(n + 1, proj[0], b_name, vb), t1, rng.choice(PEOPLE), rng.choice(SOURCES), proj))
        push(t2, make_event(e2, statement(n + 2, other_proj[0], a_name, vc), t2, rng.choice(PEOPLE), rng.choice(SOURCES), other_proj))
        asked = t2 + dt.timedelta(days=rng.randint(2, 7))
        qid = f"keep-{n:03d}-q"
        qtext = ask_current(n + 1, proj[0], a_name)
        push(asked, make_question(qid, qtext, asked, rng.choice(PEOPLE), [e0], va))
        meta_items.append(
            {
                "id": f"keep-{n:03d}",
                "scenario": "control_keep",
                "question_id": qid,
                "question": qtext,
                "gold_evidence": [e0],
                "hard_negatives": [e1, e2],
                "event_ids": [e0, e1, e2],
            }
        )

    for n in range(60):
        proj = next_project()
        attr_name, _alias, values_pool = ATTRIBUTES[rng.randrange(len(ATTRIBUTES))]
        v0, v1 = rng.sample(values_pool, 2)
        t0 = next_base()
        t1 = t0 + dt.timedelta(days=rng.randint(12, 28))
        e0, e1 = f"asof-{n:03d}-e0", f"asof-{n:03d}-e1"
        push(t0, make_event(e0, statement(n, proj[0], attr_name, v0), t0, rng.choice(PEOPLE), rng.choice(SOURCES), proj))
        push(t1, make_event(e1, revision(n, proj[0], attr_name, v1), t1, rng.choice(PEOPLE), rng.choice(SOURCES), proj, e0))
        mid = t0 + (t1 - t0) / 2
        as_of_dt = mid.replace(hour=23, minute=59, second=59, microsecond=0)
        when = as_of_dt.strftime("%b %-d")
        asked = t1 + dt.timedelta(days=rng.randint(3, 12))
        qid = f"asof-{n:03d}-q"
        qtext = ask_asof(n, proj[0], attr_name, when)
        push(
            asked,
            make_question(
                qid,
                qtext,
                asked,
                rng.choice(PEOPLE),
                [e0],
                v0,
                as_of=as_of_dt,
                validity={"from": iso(t0), "until": iso(t1)},
            ),
        )
        meta_items.append(
            {
                "id": f"asof-{n:03d}",
                "scenario": "control_as_of",
                "question_id": qid,
                "question": qtext,
                "as_of": iso(as_of_dt),
                "gold_evidence": [e0],
                "hard_negatives": [e1],
                "event_ids": [e0, e1],
            }
        )

    for n in range(40):
        proj = next_project()
        a_idx = rng.randrange(len(ATTRIBUTES))
        a_name, a_alias, a_vals = ATTRIBUTES[a_idx]
        va = rng.choice(a_vals)
        t0 = next_base()
        e0 = f"para-{n:03d}-e0"
        push(t0, make_event(e0, statement(n, proj[0], a_name, va), t0, rng.choice(PEOPLE), rng.choice(SOURCES), proj))
        other_attrs = [i for i in range(len(ATTRIBUTES)) if i != a_idx]
        distractor_eids = []
        t = t0
        for d_idx, attr_i in enumerate(rng.sample(other_attrs, 3)):
            t += dt.timedelta(minutes=25)
            d_name, _, d_vals = ATTRIBUTES[attr_i]
            deid = f"para-{n:03d}-d{d_idx}"
            push(t, make_event(deid, statement(n + d_idx + 1, proj[0], d_name, rng.choice(d_vals)), t, rng.choice(PEOPLE), rng.choice(SOURCES), proj))
            distractor_eids.append(deid)
        t_q1 = t + dt.timedelta(hours=3)
        t_q2 = t_q1 + dt.timedelta(minutes=5)
        q1_id, q2_id = f"paraphrase-{n:03d}-q", f"rephrase-{n:03d}-q"
        q1_text = f"What is {proj[0]}'s {a_name}?"
        q2_text = f"Remind me of the {a_alias} for {proj[0]}."
        push(t_q1, make_question(q1_id, q1_text, t_q1, rng.choice(PEOPLE), [e0], va))
        push(t_q2, make_question(q2_id, q2_text, t_q2, rng.choice(PEOPLE), [e0], va))
        for scen, qid, qtext in (("paraphrase", q1_id, q1_text), ("rephrase", q2_id, q2_text)):
            meta_items.append(
                {
                    "id": f"{scen}-{n:03d}",
                    "scenario": scen,
                    "pair_id": f"para-{n:03d}",
                    "question_id": qid,
                    "question": qtext,
                    "gold_evidence": [e0],
                    "hard_negatives": distractor_eids,
                    "event_ids": [e0] + distractor_eids,
                }
            )

    for n in range(40):
        proj = next_project()
        a_name, _, a_vals = ATTRIBUTES[rng.randrange(len(ATTRIBUTES))]
        va = rng.choice(a_vals)
        t0 = next_base()
        e0 = f"prov-{n:03d}-e0"
        push(t0, make_event(e0, statement(n, proj[0], a_name, va), t0, rng.choice(PEOPLE), rng.choice(ORIGIN_SOURCES), proj))
        echoes = 1 + (n % 2)
        neg_ids = []
        at = t0
        for k in range(echoes):
            at += dt.timedelta(days=rng.randint(3, 12))
            ek = f"prov-{n:03d}-e{k + 1}"
            push(at, make_event(ek, echo(n + k, proj[0], a_name, va), at, rng.choice(PEOPLE), rng.choice(ECHO_SOURCES), proj))
            neg_ids.append(ek)
        asked = at + dt.timedelta(days=2)
        qid = f"prov-{n:03d}-q"
        qtext = f"Where did the decision on {proj[0]}'s {a_name} originate?"
        push(asked, make_question(qid, qtext, asked, rng.choice(PEOPLE), [e0], va))
        meta_items.append(
            {
                "id": f"prov-{n:03d}",
                "scenario": "provenance",
                "question_id": qid,
                "question": qtext,
                "gold_evidence": [e0],
                "hard_negatives": neg_ids,
                "event_ids": [e0] + neg_ids,
            }
        )

    stream_items.sort(key=lambda row: (row[0], row[1]))
    stream_path = cog_out / "lokalbot_trust_v1.jsonl"
    with stream_path.open("w", encoding="utf-8") as f:
        for _, _, obj in stream_items:
            f.write(json.dumps(obj) + "\n")

    items_path = cog_out / "lokalbot_trust_v1_items.jsonl"
    with items_path.open("w", encoding="utf-8") as f:
        for item in meta_items:
            f.write(json.dumps(item) + "\n")

    events_n = sum(1 for _, _, o in stream_items if o["kind"] == "event")
    questions_n = sum(1 for _, _, o in stream_items if o["kind"] == "question")
    return {
        "seed": seed,
        "events": events_n,
        "questions": questions_n,
        "stream_sha256": sha256_file(stream_path),
        "items_sha256": sha256_file(items_path),
    }


def copy_upstream_team_seed_0(out_dir: Path, cog_repo: Path | None) -> dict | None:
    if cog_repo is None:
        return None
    src_dir = cog_repo / "datasets" / "generated" / "team-seed-0"
    if not (src_dir / "stream.jsonl").is_file():
        return None
    dst_dir = out_dir / "cognoscenti" / "team_seed_0"
    dst_dir.mkdir(parents=True, exist_ok=True)
    shutil.copy2(src_dir / "stream.jsonl", dst_dir / "stream.jsonl")
    shutil.copy2(src_dir / "items.jsonl", dst_dir / "items.jsonl")
    git_rev = subprocess.run(
        ["git", "-C", str(cog_repo), "rev-parse", "HEAD"],
        capture_output=True,
        text=True,
    )
    return {
        "cognoscenti_commit": git_rev.stdout.strip() if git_rev.returncode == 0 else None,
        "stream_sha256": sha256_file(dst_dir / "stream.jsonl"),
        "items_sha256": sha256_file(dst_dir / "items.jsonl"),
    }


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out", type=Path, required=True, help="Output work directory")
    ap.add_argument("--qmsum", type=Path, default=None, help="Path to Yale-LILY/QMSum checkout")
    ap.add_argument("--cognoscenti-repo", type=Path, default=None, help="Path to Achiral-AI/cognoscenti checkout")
    ap.add_argument("--seed", type=int, default=4242)
    args = ap.parse_args()

    args.out.mkdir(parents=True, exist_ok=True)
    manifest = {
        "gbrain": make_gbrain_fixtures(args.out, args.qmsum),
        "lokalbot_trust_v1": make_cognoscenti_stream(args.out, seed=args.seed),
        "upstream_team_seed_0": copy_upstream_team_seed_0(args.out, args.cognoscenti_repo),
    }
    (args.out / "fixtures_manifest.json").write_text(
        json.dumps(manifest, indent=2) + "\n", encoding="utf-8"
    )
    print(json.dumps(manifest, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
