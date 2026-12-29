import argparse
import json
import math
from pathlib import Path
import re
import statistics


DIRECT = ["bold", "italic", "underline"] * 12
STEPS = {
    "writer": DIRECT + ["live-show", "live-on", "live-off"],
    "previous": DIRECT,
    "viewer": ["zoom-in", "zoom-out"] * 18,
    "motion": ["live-select", "live-make", "live-off", "live-clear"] * 12,
    "editor": ["insert", "live-ignored", "live-refuse", "live-refuseedit", "approve"]
    + ["insert", "approve"] * 11
    + ["insert", "live-cancel"],
    "draft": ["yesterday", "first", "approve-draft"] * 12,
    "grounded": [
        "live-start",
        "live-all",
        "live-end",
        "read-editor",
        "live-answer",
        "approve-answer",
        "ambiguous",
    ]
    * 12,
    "ocr": ["live-point"] + ["ocr-read"] * 12,
    "canvas": ["live-point"]
    + ["live-colors", "live-change", "live-question", "live-read"] * 12,
    **{f"interrupt-{n}": ["vision-start"] for n in range(1, 7)},
}
CLOCKS = (
    "ms",
    "voiced_ms",
    "player_to_onset_ms",
    "max_monitor_gap_ms",
    "duration_error_ms",
    "end_to_paint_ms",
    "voice_to_paint_ms",
)
OPTIONAL = {
    "activation_to_paint_ms",
    "press_to_paint_ms",
    "release_to_paint_ms",
    "attribute_ms",
    "reading_card_ms",
    "end_to_text_ms",
    "flow_to_verified_paint_ms",
}
FIELDS = {
    "case",
    "command",
    "success",
    "index",
    "voice",
    "cold",
    "endpoint",
    "while_reading",
    *CLOCKS,
    *OPTIONAL,
}


def require(ok, where):
    if not ok:
        raise ValueError(where)


def collect(directory):
    records = {}
    for key in STEPS:
        lines = (directory / f"{key}.log").read_text().splitlines()
        require(
            lines
            and lines[-1] == "Replay passed"
            and "LokalBot exit before cleanup None" in lines,
            key,
        )
        records[key] = [
            json.loads(line[6:]) for line in lines if line.startswith("Trial ")
        ]
    hashes = [
        line.split()[0]
        for line in (directory / "binaries.sha256").read_text().splitlines()
    ]
    require(len(hashes) == 2, "binary count")
    return dict(binary_sha256=dict(live=hashes[0], previous=hashes[1]), runs=records)


def validate(data):
    require(set(data) == {"binary_sha256", "runs"}, "dataset")
    hashes = data["binary_sha256"]
    require(
        set(hashes) == {"live", "previous"} and len(set(hashes.values())) == 2,
        "build identity",
    )
    require(
        all(re.fullmatch("[0-9a-f]{64}", x) for x in hashes.values()), "invalid hash"
    )
    runs = data["runs"]
    require(set(runs) == set(STEPS), "run list")
    for key, steps in STEPS.items():
        rows = runs[key]
        live = key != "previous"
        expected = ["activate", *steps, "stop"] if live else steps
        require([r["command"] for r in rows] == expected, key)
        for i, row in enumerate(rows, 0 if live else 1):
            name = row["command"]
            where = f"{key} {i} {name}"
            require(
                row["success"] is True and row["case"] == ("live" if live else "hold"),
                where,
            )
            require(not (row.keys() - FIELDS), where)
            require(
                all(
                    type(row[k]) in (int, float)
                    and math.isfinite(row[k])
                    and (k == "duration_error_ms" or row[k] >= 0)
                    for k in row.keys() & (set(CLOCKS) | OPTIONAL)
                ),
                where,
            )
            require(row["ms"] > 0, where)
            if name == "activate":
                require(set(row) == {"case", "command", "success", "ms"}, where)
                continue
            require(row["index"] == i and row["voice"] in ("Samantha", "Karen"), where)
            require(
                all(k in row for k in CLOCKS) and row["ms"] == row["end_to_paint_ms"],
                where,
            )
            require(
                abs(row["voice_to_paint_ms"] - row["voiced_ms"] - row["ms"]) < 0.002,
                where,
            )
            require(row["voiced_ms"] > 0 and row["max_monitor_gap_ms"] > 0, where)
            if i == 1 and live:
                require(
                    row["activation_to_paint_ms"]
                    >= row["voice_to_paint_ms"] + rows[0]["ms"],
                    where,
                )
            if name in DIRECT:
                require(
                    row["voice"] == ("Samantha", "Karen")[(i - 1) % 2]
                    and row["attribute_ms"] > 0,
                    where,
                )
            if not live:
                require(
                    0 < row["release_to_paint_ms"] < row["ms"]
                    and row["press_to_paint_ms"] >= row["voice_to_paint_ms"],
                    where,
                )
            if name.startswith("approve"):
                require(
                    row["end_to_text_ms"] > 0
                    and row["flow_to_verified_paint_ms"] > row["voice_to_paint_ms"],
                    where,
                )
            if name.startswith("zoom"):
                require(row["endpoint"] == "accessibility_zoom_value", where)
            if "endpoint" in row:
                require(name.startswith("zoom"), where)
            if name == "live-colors":
                require(0 < row["reading_card_ms"] < row["ms"], where)
            if name in ("live-colors", "yesterday", "read-editor", "ocr-read"):
                require(row["cold"] is (i == expected.index(name)), where)
            if key.startswith("interrupt") and name == "stop":
                require(row["while_reading"] is True, where)
    return runs


def summarize(values):
    nums = sorted(values)
    return dict(
        n=len(nums),
        p50=round(statistics.median(nums), 3),
        p95=nums[math.ceil(0.95 * len(nums)) - 1],
        maximum=max(nums),
    )


def metrics(runs):
    result = {}

    def group(name, rows, *fields):
        if not fields:
            fields = ("ms", "voice_to_paint_ms")
        result[name] = {key: summarize(r[key] for r in rows) for key in fields}

    def commands(key, *names):
        return [r for r in runs[key] if r["command"] in names]

    def answers(name, key, command):
        all_rows = commands(key, command)
        group("first_" + name, all_rows[:1])
        group(name, all_rows[1:])

    group("activate", [v[0] for k, v in runs.items() if k != "previous"], "ms")
    group(
        "first_turn",
        [v[1] for k, v in runs.items() if k != "previous"],
        "activation_to_paint_ms",
    )
    for k in ["writer", "previous"]:
        rows = commands(k, *DIRECT)
        group("first_" + k, rows[:1])
        extra = ("press_to_paint_ms", "release_to_paint_ms") if k == "previous" else ()
        group(k, rows[1:], "ms", "voice_to_paint_ms", "attribute_ms", *extra)
        group(k + "_all", rows)
    group("zoom", commands("viewer", "zoom-in", "zoom-out"))
    group("select", commands("motion", "live-select"))
    group("format_followup", commands("motion", "live-make", "live-off"))
    group("clear", commands("motion", "live-clear"))
    group("literal", commands("editor", "insert"))
    group(
        "approval",
        commands("editor", "approve"),
        "ms",
        "voice_to_paint_ms",
        "end_to_text_ms",
    )
    group(
        "literal_flow", commands("editor", "approve")[1:], "flow_to_verified_paint_ms"
    )
    answers("meeting", "draft", "yesterday")
    group("revision", commands("draft", "first"))
    group(
        "meeting_insert",
        commands("draft", "approve-draft"),
        "ms",
        "voice_to_paint_ms",
        "end_to_text_ms",
    )
    group(
        "meeting_flow",
        commands("draft", "approve-draft")[1:],
        "flow_to_verified_paint_ms",
    )
    group(
        "first_meeting_flow",
        commands("draft", "approve-draft")[:1],
        "flow_to_verified_paint_ms",
    )
    answers("editor_read", "grounded", "read-editor")
    group("answer_review", commands("grounded", "live-answer"))
    group(
        "answer_insert",
        commands("grounded", "approve-answer"),
        "ms",
        "voice_to_paint_ms",
        "end_to_text_ms",
    )
    group(
        "answer_flow",
        commands("grounded", "approve-answer")[1:],
        "flow_to_verified_paint_ms",
    )
    answers("text_only", "ocr", "ocr-read")
    answers("color", "canvas", "live-colors")
    group("change", commands("canvas", "live-change"))
    group("followup", commands("canvas", "live-question"))
    group("name", commands("canvas", "live-read"))
    group(
        "stop",
        [
            rows[-1]
            for k, rows in runs.items()
            if k not in ("previous",) and not k.startswith("interrupt")
        ],
    )
    group(
        "interrupt", [rows[-1] for k, rows in runs.items() if k.startswith("interrupt")]
    )
    speech = [r for rows in runs.values() for r in rows if "voiced_ms" in r]
    group("monitor", speech, "max_monitor_gap_ms")
    result["monitor"]["absolute_error_ms"] = summarize(
        abs(r["duration_error_ms"]) for r in speech
    )
    return result


def serialize(data):
    groups = []
    for name, rows in data["runs"].items():
        trials = ",\n".join(f"      {json.dumps(row)}" for row in rows)
        groups.append(f"    {json.dumps(name)}: [\n{trials}\n    ]")
    hashes = json.dumps(data["binary_sha256"])
    runs = ",\n".join(groups)
    return f'{{\n  "binary_sha256": {hashes},\n  "runs": {{\n{runs}\n  }}\n}}\n'


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument(
        "path",
        type=Path,
        nargs="?",
        default=Path(__file__).with_name("live-results.json"),
    )
    parser.add_argument("--save", type=Path)
    args = parser.parse_args()
    data = (
        collect(args.path) if args.path.is_dir() else json.loads(args.path.read_text())
    )
    summary = metrics(validate(data))
    if args.save:
        args.save.write_text(serialize(data))
    print(json.dumps(summary, indent=2))


if __name__ == "__main__":
    main()
