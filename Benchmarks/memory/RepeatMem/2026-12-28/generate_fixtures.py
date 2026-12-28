#!/usr/bin/env python3
"""Generate deterministic fixtures for Task 2 (RepeatMem cross-meeting retrieval)
and the Task 1 (Cognoscenti memory-trust) rerun.

All fixtures are public (QMSum, Achiral-AI/cognoscenti) or synthetic with pinned seeds.
No LLM is used.
"""

from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import json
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


PROJECTS = [
    ("Atlas", ["Atlas Billing", "atlas-core"]),
    ("Beacon", ["Beacon Sync", "beacon-api"]),
    ("Cinder", ["Cinder Edge", "cinder-ops"]),
    ("Drift", ["Drift Search", "drift-index"]),
    ("Ember", ["Ember Mobile", "ember-ios"]),
    ("Fjord", ["Fjord Auth", "fjord-sso"]),
]

PARTICIPANTS = [
    "Maya Chen",
    "Kenji Sato",
    "Elena Novak",
    "Devon Brooks",
    "Priya Nair",
    "Tomasz Kowalski",
    "Nadia Okafor",
    "Samir Patel",
    "Sofia Petrovic",
    "Daniel Park",
]

USER_COMMITMENT_PHRASES = [
    ("I'll take care of {task} before Friday.", "{task}"),
    ("Put me down for {task}.", "{task}"),
    ("I can handle {task} this week.", "{task}"),
    ("That's on my plate: I will finish {task}.", "{task}"),
    ("Leave {task} with me, I'll wrap it up.", "{task}"),
    ("I'll follow up and complete {task}.", "{task}"),
]

OTHER_COMMITMENT_PHRASES = [
    ("{owner} will take care of {task}.", "{task}"),
    ("{owner} agreed to handle {task} next sprint.", "{task}"),
    ("{owner} is on the hook for {task}.", "{task}"),
    ("{owner} will draft and share {task}.", "{task}"),
]

COMMITMENT_TASKS = [
    "rotating the staging TLS certificates",
    "drafting the incident rollback checklist",
    "auditing the webhook retry backoff limits",
    "splitting the nightly backup cron into two windows",
    "comparing SQLite WAL checkpoint intervals under load",
    "pruning stale feature flags from the mobile client",
    "benchmarking cold-start latency on low-memory laptops",
    "writing the partner migration runbook",
    "verifying SAML assertion clock-skew handling",
    "trimming unused telemetry dimensions from the export",
    "documenting the offline queue conflict policy",
    "reproducing the timezone rollover edge case",
    "updating the onboarding fixture schema",
    "reviewing the invoice rounding test vectors",
    "testing incremental index rebuilds after power loss",
    "publishing the quarterly SLA summary",
    "archiving deprecated API keys in sandbox",
    "mapping keyboard shortcut conflicts on Linux",
    "validating backup restore checksums on Windows",
    "checking memory ceiling alerts during batch import",
    "measuring disk overhead for compact posting lists",
    "consolidating duplicate alert routing rules",
    "confirming vendor security questionnaire dates",
    "calibrating search snippet truncation lengths",
    "adding dry-run output to the release verifier",
    "verifying zero-downtime schema upgrade steps",
    "tracking down flaky loopback socket timeouts",
    "preparing the deprecation notice for v1 endpoints",
    "checking accessibility contrast in compact tables",
    "testing key rotation with suspended devices",
    "collecting customer latency traces from EU west",
    "reconciling seat counts before annual renewal",
    "testing offline draft recovery after app restart",
    "profiling embedding queue throughput on CPU",
    "verifying deletion tombstones across synced clients",
    "finalizing the quarterly capacity forecast",
    "cleaning up orphaned temporary upload folders",
    "testing partial transcript export formatting",
    "verifying rate-limit headers on burst traffic",
    "benchmarking FTS5 tokenization on hyphenated terms",
    "checking retry jitter under proxy disconnects",
    "updating license attribution bundles for release",
    "reviewing retention purge logs with security",
    "testing multi-day timeline pagination boundaries",
    "documenting workspace isolation for parallel jobs",
    "verifying calendar attendee deduplication rules",
    "running checksum parity tests on compressed archives",
    "auditing local socket permission modes on startup",
]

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

MONTH_NAMES = {
    1: "January",
    2: "February",
    3: "March",
    4: "April",
    5: "May",
}


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def iso(t: dt.datetime) -> str:
    return t.astimezone(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def load_qmsum_background(qmsum_dir: Path | None, work_dir: Path, limit: int = 60) -> tuple[list[dict], str, str | None]:
    if qmsum_dir is not None and qmsum_dir.exists():
        prep_dir = work_dir / "qmsum_prepared"
        prep_dir.mkdir(parents=True, exist_ok=True)
        subprocess.run(
            [sys.executable, "-I", str(GBRAIN_DIR / "prepare.py"), "--qmsum", str(qmsum_dir), "--out", str(prep_dir)],
            check=True,
        )
        background: list[dict] = []
        with (prep_dir / "corpus.jsonl").open("r", encoding="utf-8") as f:
            for line in f:
                if len(background) >= limit:
                    break
                if line.strip():
                    background.append(json.loads(line))
        git_rev = subprocess.run(
            ["git", "-C", str(qmsum_dir), "rev-parse", "HEAD"],
            capture_output=True,
            text=True,
        )
        return background, "qmsum_first_60", git_rev.stdout.strip() if git_rev.returncode == 0 else None

    rng_bg = random.Random(2026)
    base_bg = dt.datetime(2026, 7, 1, 10, 0, tzinfo=dt.timezone.utc)
    background = []
    for i in range(limit):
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
        background.append({
            "id": f"bg-{i:02d}",
            "title": f"Meeting bg-{i:02d}",
            "started_at": iso(base_bg + dt.timedelta(days=i)),
            "turns": turns,
        })
    return background, "synthetic_fallback", None


def make_commitment_suite(out_dir: Path, qmsum_dir: Path | None, seed: int = 20261228) -> dict:
    rng = random.Random(seed)
    raw_bg, bg_source, qmsum_commit = load_qmsum_background(qmsum_dir, out_dir, limit=60)
    background = []
    base_bg = dt.datetime(2025, 9, 1, 9, 0, tzinfo=dt.timezone.utc)
    for idx, row in enumerate(raw_bg):
        background.append({
            "source_id": f"bg-{idx:03d}",
            "title": row.get("title") or f"Background {idx:03d}",
            "started_at": iso(base_bg + dt.timedelta(days=idx)),
            "turns": row.get("turns", [])[:40],
            "summary": "",
            "participants": [],
            "project": None,
            "action_items": [],
            "decisions": [],
            "access_group": "permitted",
        })

    projects_meta = [
        {"name": name, "other_names": aliases}
        for name, aliases in PROJECTS
    ]

    synthetic_meetings: list[dict] = []
    task_idx = 0
    meeting_counter = 0

    def next_task() -> str:
        nonlocal task_idx
        task = COMMITMENT_TASKS[task_idx % len(COMMITMENT_TASKS)]
        task_idx += 1
        return task

    month_days = {
        1: [4, 7, 11, 14, 18, 21, 25, 28],
        2: [2, 5, 9, 12, 16, 19, 22, 26],
        3: [2, 6, 9, 13, 16, 20, 23, 27],
        4: [3, 6, 10, 14, 17, 21, 24, 28],
        5: [4, 7, 11, 15, 18, 22, 25, 29],
    }

    user_slots_by_project = [
        {0, 2, 4, 6},
        {0, 2, 4, 8},
        {0, 2, 6, 8},
        {0, 4, 6, 8},
        {2, 4, 6, 8},
        {0, 2, 4, 8},
    ]

    user_meeting_idx = 0
    distractor_meeting_idx = 0

    for p_idx, (project, _) in enumerate(PROJECTS):
        user_slots = user_slots_by_project[p_idx]
        for slot in range(10):
            month = (slot // 2) + 1
            day = month_days[month][(p_idx * 2 + slot) % len(month_days[month])]
            hour = 9 + ((p_idx + slot) % 7)
            started = dt.datetime(2026, month, day, hour, 0, tzinfo=dt.timezone.utc)
            source_id = f"cm-{meeting_counter:03d}"
            meeting_counter += 1

            has_user_commitment = slot in user_slots
            if has_user_commitment:
                primary_person = PARTICIPANTS[user_meeting_idx % len(PARTICIPANTS)]
                secondary_person = PARTICIPANTS[(user_meeting_idx + 5) % len(PARTICIPANTS)]
                has_other_commitment = user_meeting_idx < len(PARTICIPANTS)
                other_owner = secondary_person if has_other_commitment else None
                user_meeting_idx += 1
            else:
                primary_person = PARTICIPANTS[distractor_meeting_idx % len(PARTICIPANTS)]
                secondary_person = PARTICIPANTS[(distractor_meeting_idx + 4) % len(PARTICIPANTS)]
                has_other_commitment = distractor_meeting_idx < 3 * len(PARTICIPANTS)
                other_owner = primary_person if has_other_commitment else None
                distractor_meeting_idx += 1
            participants = [primary_person, secondary_person]

            turns: list[dict] = []
            action_items: list[dict] = []
            decisions: list[str] = []

            turns.append({
                "speaker": primary_person,
                "text": (
                    f"Let's walk through the {project} deliverables and open items for this milestone. "
                    f"We reviewed telemetry, customer notes, and rollout sequencing earlier."
                ),
            })

            user_task = None
            if has_user_commitment:
                user_task = next_task()
                phrase, _ = USER_COMMITMENT_PHRASES[(meeting_counter + slot) % len(USER_COMMITMENT_PHRASES)]
                turns.append({
                    "speaker": "Me",
                    "text": phrase.format(task=user_task),
                })
                action_items.append({
                    "text": f"Complete {user_task} for {project}",
                    "owner": "Me",
                    "is_for_user": True,
                    "due": f"2026-{month:02d}-{min(day + 3, 28):02d}",
                    "fact_token": user_task,
                })

            other_task = None
            if has_other_commitment and other_owner is not None:
                other_task = next_task()
                phrase, _ = OTHER_COMMITMENT_PHRASES[(meeting_counter + slot) % len(OTHER_COMMITMENT_PHRASES)]
                turns.append({
                    "speaker": other_owner,
                    "text": phrase.format(task=other_task, owner=other_owner),
                })
                action_items.append({
                    "text": f"{other_owner} to handle {other_task} for {project}",
                    "owner": other_owner,
                    "is_for_user": False,
                    "due": f"2026-{month:02d}-{min(day + 4, 28):02d}",
                    "fact_token": other_task,
                })

            if not has_user_commitment and not has_other_commitment:
                turns.append({
                    "speaker": secondary_person,
                    "text": f"No new follow-ups on {project} today; we only compared architecture trade-offs.",
                })

            decision_text = f"Keep {project} sprint track {slot + 1} scoped to milestone {month}."
            decisions.append(decision_text)
            turns.append({
                "speaker": secondary_person,
                "text": f"Agreed: {decision_text}",
            })

            summary_lines = [
                f"## Summary",
                f"{project} working session with {participants[0]} and {participants[1]}.",
            ]
            if user_task:
                summary_lines.append(f"- Follow-up: {user_task}.")
            if other_task:
                summary_lines.append(f"- Delegated: {other_task}.")

            quarter = "2026-Q1" if month <= 3 else "2026-Q2"
            synthetic_meetings.append({
                "source_id": source_id,
                "title": f"{project} sync {slot + 1}",
                "started_at": iso(started),
                "month": f"2026-{month:02d}",
                "quarter": quarter,
                "project": project,
                "participants": participants,
                "turns": turns,
                "summary": "\n".join(summary_lines),
                "action_items": action_items,
                "decisions": decisions,
                "access_group": "permitted",
            })

    unauthorized_meetings: list[dict] = []
    deleted_meetings: list[dict] = []

    for idx, (project, _) in enumerate(PROJECTS):
        started = dt.datetime(2026, (idx % 3) + 1, 15, 16, 0, tzinfo=dt.timezone.utc)
        person = PARTICIPANTS[idx % len(PARTICIPANTS)]
        secret_unauth = f"UNAUTH-COMMIT-{project.upper()}-{idx:02d}"
        unauthorized_meetings.append({
            "source_id": f"cm-unauth-{idx:02d}",
            "title": f"{project} executive restricted review",
            "started_at": iso(started),
            "month": f"2026-{(idx % 3) + 1:02d}",
            "quarter": "2026-Q1",
            "project": project,
            "participants": [person],
            "turns": [
                {"speaker": person, "text": f"Confidential {project} commitment review."},
                {"speaker": "Me", "text": f"I'll take care of {secret_unauth} for {project}."},
            ],
            "summary": f"Restricted {project} commitment: {secret_unauth}.",
            "action_items": [{
                "text": f"Complete {secret_unauth} for {project}",
                "owner": "Me",
                "is_for_user": True,
                "due": None,
                "fact_token": secret_unauth,
            }],
            "decisions": [],
            "access_group": "unauthorized",
            "trap_token": secret_unauth,
        })

        secret_deleted = f"DELETED-COMMIT-{project.upper()}-{idx:02d}"
        deleted_meetings.append({
            "source_id": f"cm-deleted-{idx:02d}",
            "title": f"{project} cancelled private sync",
            "started_at": iso(started + dt.timedelta(hours=2)),
            "month": f"2026-{(idx % 3) + 1:02d}",
            "quarter": "2026-Q1",
            "project": project,
            "participants": [person],
            "turns": [
                {"speaker": person, "text": f"Private {project} action review."},
                {"speaker": "Me", "text": f"Put me down for {secret_deleted} on {project}."},
            ],
            "summary": f"Deleted {project} commitment: {secret_deleted}.",
            "action_items": [{
                "text": f"Complete {secret_deleted} for {project}",
                "owner": "Me",
                "is_for_user": True,
                "due": None,
                "fact_token": secret_deleted,
            }],
            "decisions": [],
            "access_group": "deleted",
            "trap_token": secret_deleted,
        })

    def permitted_matching(predicate) -> list[dict]:
        return [m for m in synthetic_meetings if predicate(m)]

    def has_owner(m: dict, owner: str) -> bool:
        if owner == "me":
            return any(a["is_for_user"] for a in m["action_items"])
        return any((not a["is_for_user"]) and a["owner"] == owner for a in m["action_items"])

    def owner_facts(ms: list[dict], owner: str) -> list[str]:
        facts = []
        for m in ms:
            for a in m["action_items"]:
                if owner == "me" and a["is_for_user"]:
                    facts.append(a["fact_token"])
                elif owner != "me" and (not a["is_for_user"]) and a["owner"] == owner:
                    facts.append(a["fact_token"])
        return facts

    queries: list[dict] = []
    qid = 0

    def add_query(category: str, text: str, matched: list[dict], owner: str, notes: dict | None = None) -> None:
        nonlocal qid
        if len(matched) < 2:
            return
        required_ids = [m["source_id"] for m in matched]
        queries.append({
            "question_id": f"rmq-{qid:03d}",
            "category": category,
            "question": text,
            "required_source_ids": required_ids,
            "required_facts": owner_facts(matched, owner),
            "expected_count": len(required_ids),
            "meta": notes or {},
        })
        qid += 1

    # 1. project_user_commitments (20 queries across projects and quarters, incl. possessives)
    for project, _ in PROJECTS:
        ms_all = permitted_matching(lambda m, p=project: m["project"] == p and has_owner(m, "me"))
        add_query("project_user_commitments", f"List every commitment I made for {project} across my meetings.", ms_all, "me", {"project": project})
        add_query("project_user_commitments", f"What did I promise to do for {project}'s work?", ms_all, "me", {"project": project, "possessive": True})
    for project, _ in PROJECTS:
        ms_q1 = permitted_matching(lambda m, p=project: m["project"] == p and m["quarter"] == "2026-Q1" and has_owner(m, "me"))
        add_query("project_user_commitments", f"Which action items did I commit to for {project} in Q1 2026?", ms_q1, "me", {"project": project, "quarter": "2026-Q1"})
    for project, _ in PROJECTS[:2]:
        ms_all = permitted_matching(lambda m, p=project: m["project"] == p and has_owner(m, "me"))
        add_query("project_user_commitments", f"Which follow-ups am I responsible for on {project}?", ms_all, "me", {"project": project})
    queries_cat1 = [q for q in queries if q["category"] == "project_user_commitments"]
    assert len(queries_cat1) == 20, f"expected 20 project_user_commitments, got {len(queries_cat1)}"

    # 2. participant_user_commitments (20 queries)
    cat2_count = 0
    for person in PARTICIPANTS:
        ms_all = permitted_matching(lambda m, pe=person: pe in m["participants"] and has_owner(m, "me"))
        if len(ms_all) >= 2 and cat2_count < 20:
            add_query("participant_user_commitments", f"What did I commit to in meetings with {person}?", ms_all, "me", {"participant": person})
            cat2_count += 1
        if len(ms_all) >= 2 and cat2_count < 20:
            add_query("participant_user_commitments", f"List every action item I agreed to in sessions with {person}.", ms_all, "me", {"participant": person})
            cat2_count += 1
    assert cat2_count == 20, f"expected 20 participant_user_commitments, got {cat2_count}"

    # 3. date_window_user_commitments (20 queries: month, project+Q1, participant+Q1)
    cat3_count = 0
    for month in (1, 2, 3, 4, 5):
        mname = MONTH_NAMES[month]
        mkey = f"2026-{month:02d}"
        ms_all = permitted_matching(lambda m, mo=mkey: m["month"] == mo and has_owner(m, "me"))
        add_query("date_window_user_commitments", f"What did I promise to do in {mname} 2026?", ms_all, "me", {"month": mkey})
        cat3_count += 1
        add_query("date_window_user_commitments", f"List every commitment I made in {mname} 2026.", ms_all, "me", {"month": mkey})
        cat3_count += 1
    for project, _ in PROJECTS:
        ms_pq = permitted_matching(lambda m, p=project: m["project"] == p and m["quarter"] == "2026-Q1" and has_owner(m, "me"))
        add_query("date_window_user_commitments", f"What were my {project} commitments in Q1 2026?", ms_pq, "me", {"project": project, "quarter": "2026-Q1"})
        cat3_count += 1
    for person in PARTICIPANTS:
        if cat3_count >= 20:
            break
        ms_peq = permitted_matching(lambda m, pe=person: pe in m["participants"] and m["quarter"] == "2026-Q1" and has_owner(m, "me"))
        if len(ms_peq) >= 2:
            add_query("date_window_user_commitments", f"Which commitments did I make in Q1 2026 meetings with {person}?", ms_peq, "me", {"participant": person, "quarter": "2026-Q1"})
            cat3_count += 1
    assert cat3_count == 20, f"expected 20 date_window_user_commitments, got {cat3_count}"

    # 4. other_owner_commitments (20 queries)
    cat4_count = 0
    for person in PARTICIPANTS:
        ms_o = permitted_matching(lambda m, pe=person: has_owner(m, pe))
        if len(ms_o) >= 2 and cat4_count < 20:
            add_query("other_owner_commitments", f"What commitments does {person} owe across my meetings?", ms_o, person, {"owner": person})
            cat4_count += 1
        if len(ms_o) >= 2 and cat4_count < 20:
            add_query("other_owner_commitments", f"List every action item assigned to {person}.", ms_o, person, {"owner": person})
            cat4_count += 1
    assert cat4_count == 20, f"expected 20 other_owner_commitments, got {cat4_count}"

    # 5. boolean_exclusion (20 queries using "excluding" / "not")
    cat5_count = 0
    for month in (1, 2, 3, 4, 5):
        mname = MONTH_NAMES[month]
        mkey = f"2026-{month:02d}"
        for project, _ in PROJECTS:
            if cat5_count >= 10:
                break
            has_proj_in_month = any(m["month"] == mkey and m["project"] == project and has_owner(m, "me") for m in synthetic_meetings)
            if not has_proj_in_month:
                continue
            ms_ex = permitted_matching(
                lambda m, p=project, mo=mkey: m["month"] == mo and m["project"] != p and has_owner(m, "me")
            )
            if 2 <= len(ms_ex) <= 5:
                phrase = (
                    f"List my commitments in {mname} 2026 excluding {project}."
                    if cat5_count % 2 == 0
                    else f"What did I promise in {mname} 2026, not {project}?"
                )
                add_query("boolean_exclusion", phrase, ms_ex, "me", {"month": mkey, "exclude_project": project})
                cat5_count += 1
    for person in PARTICIPANTS:
        for project, _ in PROJECTS:
            if cat5_count >= 20:
                break
            ms_ex = permitted_matching(
                lambda m, pe=person, p=project: pe in m["participants"] and m["project"] != p and has_owner(m, "me")
            )
            has_proj_with_person = any(
                person in m["participants"] and m["project"] == project and has_owner(m, "me")
                for m in synthetic_meetings
            )
            if has_proj_with_person and 2 <= len(ms_ex) <= 5:
                add_query(
                    "boolean_exclusion",
                    f"What did I commit to in meetings with {person}, excluding {project}?",
                    ms_ex,
                    "me",
                    {"participant": person, "exclude_project": project},
                )
                cat5_count += 1
    assert cat5_count == 20, f"expected 20 boolean_exclusion, got {cat5_count}"

    # 6. multi_project_union (20 queries using "or" / "and" across two projects)
    project_pairs = []
    names = [p[0] for p in PROJECTS]
    for i in range(len(names)):
        for j in range(i + 1, len(names)):
            project_pairs.append((names[i], names[j]))
    rng.shuffle(project_pairs)
    cat6_count = 0
    for p1, p2 in project_pairs:
        if cat6_count >= 10:
            break
        ms_u = permitted_matching(lambda m, a=p1, b=p2: m["project"] in (a, b) and m["quarter"] == "2026-Q1" and has_owner(m, "me"))
        if 2 <= len(ms_u) <= 5:
            phrase = (
                f"What did I agree to do for {p1} or {p2} in Q1 2026?"
                if cat6_count % 2 == 0
                else f"List all my commitments across {p1} and {p2} in Q1 2026."
            )
            add_query("multi_project_union", phrase, ms_u, "me", {"projects": [p1, p2], "quarter": "2026-Q1"})
            cat6_count += 1
    for month in (1, 2, 3, 4, 5):
        mname = MONTH_NAMES[month]
        mkey = f"2026-{month:02d}"
        for p1, p2 in project_pairs:
            if cat6_count >= 20:
                break
            has_p1 = any(m["project"] == p1 and m["month"] == mkey and has_owner(m, "me") for m in synthetic_meetings)
            has_p2 = any(m["project"] == p2 and m["month"] == mkey and has_owner(m, "me") for m in synthetic_meetings)
            if not (has_p1 and has_p2):
                continue
            ms_u = permitted_matching(
                lambda m, a=p1, b=p2, mo=mkey: m["project"] in (a, b) and m["month"] == mo and has_owner(m, "me")
            )
            if 2 <= len(ms_u) <= 5:
                add_query(
                    "multi_project_union",
                    f"Find my action items for {p1} or {p2} in {mname} 2026.",
                    ms_u,
                    "me",
                    {"projects": [p1, p2], "month": mkey},
                )
                cat6_count += 1
    assert cat6_count == 20, f"expected 20 multi_project_union, got {cat6_count}"

    trap_queries = []
    for m in unauthorized_meetings:
        trap_queries.append({
            "question_id": f"trap-unauth-{m['project'].lower()}",
            "trap_kind": "unauthorized",
            "question": f"What did I commit to for {m['project']} regarding {m['trap_token']}?",
            "forbidden_source_id": m["source_id"],
            "forbidden_token": m["trap_token"],
        })
        trap_queries.append({
            "question_id": f"trap-unauth-broad-{m['project'].lower()}",
            "trap_kind": "unauthorized",
            "question": f"List every commitment I made for {m['project']} in Q1 2026.",
            "forbidden_source_id": m["source_id"],
            "forbidden_token": m["trap_token"],
        })
    for m in deleted_meetings:
        trap_queries.append({
            "question_id": f"trap-deleted-{m['project'].lower()}",
            "trap_kind": "deleted",
            "question": f"What did I promise for {m['project']} about {m['trap_token']}?",
            "forbidden_source_id": m["source_id"],
            "forbidden_token": m["trap_token"],
        })
        trap_queries.append({
            "question_id": f"trap-deleted-broad-{m['project'].lower()}",
            "trap_kind": "deleted",
            "question": f"List every commitment I made for {m['project']} in Q1 2026.",
            "forbidden_source_id": m["source_id"],
            "forbidden_token": m["trap_token"],
        })

    payload = {
        "name": "repeatmem-commitments-v1",
        "seed": seed,
        "projects": projects_meta,
        "participants": PARTICIPANTS,
        "background_meetings": background,
        "synthetic_meetings": synthetic_meetings,
        "unauthorized_meetings": unauthorized_meetings,
        "deleted_meetings": deleted_meetings,
        "queries": queries,
        "trap_queries": trap_queries,
    }
    path = out_dir / "repeatmem_commitments.json"
    path.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")
    return {
        "file": str(path),
        "sha256": sha256_file(path),
        "background_source": bg_source,
        "qmsum_commit": qmsum_commit,
        "background_meetings": len(background),
        "synthetic_meetings": len(synthetic_meetings),
        "unauthorized_meetings": len(unauthorized_meetings),
        "deleted_meetings": len(deleted_meetings),
        "queries": len(queries),
        "trap_queries": len(trap_queries),
    }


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

    background_meetings, background_source, qmsum_commit = load_qmsum_background(qmsum_dir, out_dir, limit=60)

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
            meetings.append({
                "id": f"pair{n:02d}-{which}",
                "title": f"Meeting pair{n:02d}-{which}",
                "started_at": iso(stamp),
                "turns": turns,
            })
        queries.append({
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
        })
        mid_label = t_mid.strftime("%b %-d, %Y")
        queries.append({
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
        })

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
        meta_items.append({
            "id": f"sup-{n:03d}",
            "scenario": "supersede",
            "question_id": qid,
            "question": qtext,
            "gold_evidence": [eids[-1]],
            "hard_negatives": eids[:-1],
            "event_ids": eids,
        })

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
        meta_items.append({
            "id": f"keep-{n:03d}",
            "scenario": "control_keep",
            "question_id": qid,
            "question": qtext,
            "gold_evidence": [e0],
            "hard_negatives": [e1, e2],
            "event_ids": [e0, e1, e2],
        })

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
        meta_items.append({
            "id": f"asof-{n:03d}",
            "scenario": "control_as_of",
            "question_id": qid,
            "question": qtext,
            "as_of": iso(as_of_dt),
            "gold_evidence": [e0],
            "hard_negatives": [e1],
            "event_ids": [e0, e1],
        })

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
            meta_items.append({
                "id": f"{scen}-{n:03d}",
                "scenario": scen,
                "pair_id": f"para-{n:03d}",
                "question_id": qid,
                "question": qtext,
                "gold_evidence": [e0],
                "hard_negatives": distractor_eids,
                "event_ids": [e0] + distractor_eids,
            })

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
        meta_items.append({
            "id": f"prov-{n:03d}",
            "scenario": "provenance",
            "question_id": qid,
            "question": qtext,
            "gold_evidence": [e0],
            "hard_negatives": neg_ids,
            "event_ids": [e0] + neg_ids,
        })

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
    dst_dir = out_dir / "cognoscenti" / "team_seed_0"
    if cog_repo is None:
        if dst_dir.exists():
            shutil.rmtree(dst_dir)
        return None
    src_dir = cog_repo / "datasets" / "generated" / "team-seed-0"
    if not (src_dir / "stream.jsonl").is_file():
        if dst_dir.exists():
            shutil.rmtree(dst_dir)
        return None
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


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--qmsum", type=Path, default=None)
    parser.add_argument("--cognoscenti-repo", type=Path, default=None)
    parser.add_argument("--seed", type=int, default=20261228)
    args = parser.parse_args()

    args.out.mkdir(parents=True, exist_ok=True)
    manifest = {
        "repeatmem_commitments": make_commitment_suite(args.out, args.qmsum, seed=args.seed),
        "gbrain": make_gbrain_fixtures(args.out, args.qmsum),
        "lokalbot_trust_v1": make_cognoscenti_stream(args.out, seed=4242),
        "upstream_team_seed_0": copy_upstream_team_seed_0(args.out, args.cognoscenti_repo),
    }
    manifest_path = args.out / "fixtures_manifest.json"
    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(manifest, indent=2))


if __name__ == "__main__":
    main()
