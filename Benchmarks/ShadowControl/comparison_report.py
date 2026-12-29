import json
import math
import re
import statistics
import sys
from collections import Counter
from pathlib import Path

MODELS = ("qwen3.5-2b", "qwen4-35b-a3b")
TASKS = [
    "lookup",
    "reply",
    "notes",
    "revise",
    "color",
    "change",
    "follow-up",
    "pdf-lookup",
]
WRITER_TASKS = ["manager", "delivery", "quantity", "quote", "brief"]
FIELDS = (
    "case",
    "command",
    "voice",
    "cold",
    "success",
    "ms",
    "voice_to_paint_ms",
    "end_to_text_ms",
    "flow_ms",
    "max_monitor_gap_ms",
    "duration_error_ms",
    "expected",
    "peak_rss_kib",
    "observed",
    "inserted",
    "model",
)


def collect(folder):
    labels = (
        ("briefing",)
        if (folder / f"briefing-{MODELS[0]}-0.log").is_file()
        else ("compare", "motion", "viewer", "audit")
    )
    for label in labels:
        models = MODELS if label != "audit" else ("automatic", MODELS[1])
        for model in models:
            for variant in range(8 if label in ("compare", "briefing") else 1):
                path = folder / f"{label}-{model}-{variant}.log"
                body = path.read_text()
                assert (
                    "Replay finished" in body
                    and "LokalBot exit before cleanup None" in body
                ), path
                if label == "audit":
                    assert (
                        "Check network" in body
                        and "Check clipboard, audio files and logs" in body
                    )
                for line in body.splitlines():
                    if not line.startswith("Trial "):
                        continue
                    row = json.loads(line[6:])
                    if row["case"] == "live" and label in (
                        "compare",
                        "briefing",
                        "audit",
                    ):
                        assert row["success"]
                        continue
                    if row["command"] in ("activate", "stop"):
                        continue
                    yield dict(
                        suite=label,
                        preference=model,
                        variant=variant,
                        **{k: row[k] for k in FIELDS if k in row},
                    )


def select(rows, **filters):
    return [row for row in rows if all(row[k] == v for k, v in filters.items())]


def verify(rows):
    suite = rows[0]["suite"]
    assert suite in ("compare", "briefing")
    writer = suite == "briefing"
    scored = WRITER_TASKS if writer else TASKS
    writes = ["brief"] if writer else ["lookup", "reply", "notes"]
    assert len(rows) == (96 if writer else 246)
    pairs = {}
    for model in MODELS:
        runs = select(rows, preference=model)
        for i in range(8):
            both = select(runs, suite=suite, variant=i)
            tasks = select(both, case="model")
            assert Counter(r["command"] for r in tasks) == Counter(scored)
            assert [r["cold"] for r in tasks] == [True] + [False] * (len(scored) - 1)
            assert all(
                (r["model"] == model and r["peak_rss_kib"] > 0)
                or (not r["success"] and r["model"] is None)
                for r in tasks
            )
            assert Counter(
                r["command"] for r in select(both, case="workflow")
            ) == Counter(writes)
            for r in both:
                key = i, r["case"], r["command"]
                match = r["voice"], r.get("expected"), r.get("cold")
                assert match == pairs.setdefault(key, match)
        if writer:
            continue
        for direct, commands in (
            ("motion", ["live-select", "live-make", "live-off", "live-clear"] * 4),
            ("viewer", ["zoom-in", "zoom-out"] * 4),
        ):
            assert [r["command"] for r in select(runs, suite=direct)] == commands
    checks = () if writer else (("automatic", MODELS[0]), (MODELS[1], MODELS[1]))
    for name, resolved in checks:
        audit = select(rows, suite="audit", preference=name, case="model")
        assert len(audit) == len(TASKS) and all(r["model"] == resolved for r in audit)
    for r in rows:
        if r["ms"] is None:
            assert not r["success"]
        else:
            assert 0 < r["ms"] < r["voice_to_paint_ms"]
        if r["case"] == "workflow" and r["success"]:
            assert r["inserted"] and r["end_to_text_ms"] > 0
            assert re.search(r"\b(inserted|verified)\b", r["observed"])


def show(name, rows, metric="ms"):
    times = sorted(r[metric] for r in rows if r.get(metric) is not None)
    if not times:
        print(f"{name:22} No timed observations")
        return
    p95 = times[math.ceil(0.95 * len(times)) - 1]
    correct = sum(r["success"] for r in rows)
    print(
        f"{name:22} {correct:2}/{len(rows):2} {metric:18} n={len(times):2} median={statistics.median(times):7.1f} p95={p95:7.1f}"
    )


def matched(rows):
    by_model = [
        {
            (r["variant"], r["command"]): r
            for r in select(
                rows, suite=rows[0]["suite"], case="model", preference=model
            )
        }
        for model in MODELS
    ]
    small, large = by_model
    pairs = [(small[key], large[key]) for key in small]
    print(
        "Matched passes (2B, Qwen4)",
        Counter((a["success"], b["success"]) for a, b in pairs),
    )
    for name, cold in (("first", True), ("warm", False)):
        timed = [(a, b) for a, b in pairs if a["cold"] == cold and a["ms"] and b["ms"]]
        faster = sum(a["ms"] < b["ms"] for a, b in timed)
        delta = statistics.median(b["ms"] - a["ms"] for a, b in timed)
        print(
            f"{name} 2B faster {faster}/{len(timed)} median Qwen4 minus 2B {delta:.1f} ms"
        )


def report(rows):
    verify(rows)
    matched(rows)
    writer = rows[0]["suite"] == "briefing"
    for model in MODELS:
        runs = [r for r in rows if r["preference"] == model and r["suite"] != "audit"]
        tasks = select(runs, case="model")
        workflows = select(runs, case="workflow")
        print(model)
        for label, group in (
            ("first", select(tasks, cold=True)),
            ("warm", select(tasks, cold=False)),
        ):
            show(label, group)
            show(label, group, "voice_to_paint_ms")
        for task in WRITER_TASKS if writer else TASKS:
            show(task, select(tasks, command=task))
            if not writer and task in ("lookup", "color"):
                show(task + " warm", select(tasks, command=task, cold=False))
        high_water = [
            max(t.get("peak_rss_kib") or 0 for t in select(tasks, variant=v)) / 1048576
            for v in range(8)
        ]
        print(f"Model server peak RSS, median {statistics.median(high_water):.2f} GiB")
        show("all model turns", tasks)
        show("model turns passed", select(tasks, success=True))
        show("warm turns passed", select(tasks, success=True, cold=False))
        show("all model turns", tasks, "voice_to_paint_ms")
        show("approved writes", workflows, "end_to_text_ms")
        show("full workflows", workflows, "flow_ms")
        for task in ["brief"] if writer else ["lookup", "reply", "notes"]:
            show(task, select(workflows, command=task), "flow_ms")
        for suite in () if writer else ("motion", "viewer"):
            show(suite, select(runs, suite=suite))
        print(
            "Largest audio packet gap",
            max(r.get("max_monitor_gap_ms", 0) for r in runs),
        )


if __name__ == "__main__":
    source = Path(sys.argv[1])
    if source.is_dir():
        result = list(collect(source))
        verify(result)
        filename = (
            "briefing-results.jsonl"
            if result[0]["suite"] == "briefing"
            else "comparison-results.jsonl"
        )
        (source / filename).write_text(
            "".join(json.dumps(row, ensure_ascii=False) + "\n" for row in result)
        )
    else:
        result = [json.loads(line) for line in source.read_text().splitlines()]
    report(result)
