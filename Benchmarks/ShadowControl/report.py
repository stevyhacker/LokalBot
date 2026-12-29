import argparse
from collections import Counter, defaultdict
import json
from math import ceil, isfinite
from pathlib import Path
from statistics import median


def label(row):
    case = row["case"]
    if "paint_ms" in row:
        return "writer.frame." + case
    if "approval_ms" in row:
        return "draft." + case
    if case == "speech_to_draft":
        return "mac.draft"
    if case == "recognition":
        return "mac.recognition"
    return "direct." + case


def mac_rows(lines):
    first_draft = True
    for line in lines:
        if line.startswith("Shadow model "):
            print(f"Mac speech model preparation {float(line.split()[-1]):.3f} ms")
        elif line.startswith("Shadow sample "):
            _, _, n, clip, elapsed, ok = line.split()
            voice, command = clip.split("-", 1)
            yield dict(
                case="recognition",
                round=int(n),
                voice=voice,
                command=command,
                ms=round(float(elapsed), 3),
                success=ok == "true",
            )
        elif line.startswith("Shadow draft "):
            _, _, n, voice, asr, total, ok, edit, revision, revised = line.split()
            yield dict(
                case="speech_to_draft",
                round=int(n),
                voice=voice,
                asr_ms=round(float(asr), 3),
                ms=round(float(total), 3),
                cold=first_draft,
                success=ok == "true",
                edit=edit,
                revision_ms=round(float(revision), 3),
                revision_success=revised == "true",
            )
            first_draft = False


def load(path):
    if path.suffix != ".json":
        lines = path.read_text(errors="replace").splitlines()
        rows = [
            json.loads(line.removeprefix("Trial "))
            for line in lines
            if line.startswith("Trial {")
        ]
        if not rows:
            rows = list(mac_rows(lines))
        if not rows:
            raise ValueError(f"No trial records in {path}")
        return rows
    data = json.loads(path.read_text())
    if isinstance(data, list):
        return data
    if data["version"] != 1:
        raise ValueError("Unsupported benchmark version")
    rows = data["linux"]["trials"] + data["macos"]["trials"]
    counts = Counter(label(row) for row in rows)
    if counts != data["expected"]:
        raise ValueError(f"Incomplete or extra groups in {path}: {counts}")
    preparation = data["macos"]["prepare_ms"]
    if not isfinite(preparation) or preparation <= 0:
        raise ValueError("Invalid Mac model preparation")
    metrics = {}
    for row in rows:
        if not row["success"] or not row.get("revision_success", True):
            continue
        name = label(row)
        fields = {k for k in row if k == "ms" or k.endswith("_ms")}
        if fields != metrics.setdefault(name, fields):
            raise ValueError(f"Inconsistent timing fields for {name}")
        if name.startswith("draft.") and (
            row["ms"] > row["preview_paint_ms"]
            or row["press_to_preview_paint_ms"] + row["approval_ms"]
            > row["press_to_change_ms"]
            or row.get("revision_ms", 0) > row.get("revision_paint_ms", 0)
        ):
            raise ValueError(f"Invalid preview timing for {name}")
    print(f"Mac speech model preparation {preparation:.3f} ms")
    return rows


def intervals(row):
    if "revision_hold_ms" not in row:
        return row
    holds = row["hold_ms"] + row["revision_hold_ms"]
    waits = row["preview_paint_ms"] + row["revision_paint_ms"] + row["approval_ms"]
    return {
        **row,
        "both_holds_ms": holds,
        "response_waits_ms": waits,
        "review_and_input_ms": row["press_to_change_ms"] - holds - waits,
    }


def values(rows, cold):
    groups = defaultdict(list)
    for row in rows:
        if not row["success"] or not row.get("revision_success", True):
            continue
        name = label(row)
        if not isfinite(row["ms"]) or row["ms"] <= 0:
            raise ValueError("Invalid primary timing")
        for key, ms in intervals(row).items():
            if key != "ms" and not key.endswith("_ms"):
                continue
            if not isfinite(ms) or ms < 0:
                raise ValueError(f"Invalid {key} for {name}")
            is_mac_revision = name == "mac.draft" and key == "revision_ms"
            first = row.get("cold", False) and not is_mac_revision
            if first != cold:
                continue
            metric = "mac." + row["edit"] if is_mac_revision else name
            groups[(metric, key)].append(ms)
            if key == "approval_ms":
                groups[("draft.all", key)].append(ms)
    return groups


def main():
    parser = argparse.ArgumentParser(
        description="Recompute Local Shadow latency in milliseconds."
    )
    parser.add_argument(
        "files",
        type=Path,
        nargs="*",
        help="results.json, trials.json, saved run output or the Mac xcodebuild log",
    )
    paths = parser.parse_args().files or [Path(__file__).with_name("results.json")]
    rows = [row for path in paths for row in load(path)]
    if not rows:
        raise ValueError("No benchmark rows")
    failed = sum(
        not row["success"] or not row.get("revision_success", True) for row in rows
    )
    print(f"{len(rows) - failed} passed, {failed} failed")
    for cold in (False, True):
        groups = values(rows, cold)
        if not groups:
            continue
        print("\n" + ("First in each model run" if cold else "Warm or model-free"))
        print(
            f"{'Group':<23} {'Interval':<26} {'n':>4} {'p50':>10} {'p95':>10} {'max':>10}"
        )
        for (group, metric), timings in sorted(groups.items()):
            ordered = sorted(timings)
            n = len(timings)
            p95 = ordered[ceil(n * 0.95) - 1]
            print(
                f"{group:<23} {metric:<26} {n:4} {median(ordered):10.3f} {p95:10.3f} {max(ordered):10.3f}"
            )
    if failed:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
