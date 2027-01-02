from __future__ import annotations

import argparse
import concurrent.futures
import hashlib
import json
from pathlib import Path
import threading
import urllib.request
import wave

from pyannote.core import Annotation, Segment, Timeline
from pyannote.metrics.diarization import DiarizationErrorRate

from run_voxtral import call_mistral, load_api_key, load_done_ids

REPO = Path(__file__).resolve().parents[4]
CORPUS_REV = "722d8891643e1e4dc62cfd0d198fa05a1646c3cc"
REF_REV = "9527b7c64846fb38316a610f32e9d3466bd6d8b7"
MEETINGS = ["EN2002a", "ES2004a", "IS1009a", "TS3003a"]
NEMOTRON_DOWNLOADS = REPO / "Benchmarks/transcribe/NemotronDiarization/results/2026-09-23/downloads.json"


def annotation(segments: list[tuple[float, float, str]], uri: str) -> Annotation:
    result = Annotation(uri=uri)
    for i, (start, end, speaker) in enumerate(segments):
        if end > start:
            result[Segment(start, end), i] = speaker
    return result


def load_rttm(path: Path, uri: str) -> Annotation:
    rows = []
    for line in path.read_text(encoding="utf-8").splitlines():
        fields = line.split()
        if fields and fields[0] == "SPEAKER":
            start = float(fields[3])
            dur = float(fields[4])
            rows.append((start, start + dur, fields[7]))
    return annotation(rows, uri)


def download_verified(url: str, dst: Path, expected_sha: str | None) -> str:
    dst.parent.mkdir(parents=True, exist_ok=True)
    if not dst.exists():
        tmp = dst.with_suffix(dst.suffix + ".part")
        urllib.request.urlretrieve(url, tmp)
        tmp.rename(dst)
    h = hashlib.sha256()
    with dst.open("rb") as f:
        for blk in iter(lambda: f.read(1 << 20), b""):
            h.update(blk)
    digest = h.hexdigest()
    if expected_sha and digest != expected_sha:
        raise ValueError(f"SHA256 mismatch for {url}: {digest} != {expected_sha}")
    return digest


def wav_duration(path: Path) -> float:
    with wave.open(str(path), "rb") as w:
        return w.getnframes() / float(w.getframerate())


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--work-dir", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--models", nargs="+", default=["voxtral-small-transcribe-3-1", "voxtral-mini-transcribe-3-1"])
    parser.add_argument("--conditions", nargs="+", default=["mhm"])
    args = parser.parse_args()

    expected_map = {
        x["url"]: x["sha256"]
        for x in json.loads(NEMOTRON_DOWNLOADS.read_text(encoding="utf-8"))
    }
    api_key = load_api_key(REPO)
    rttm_dir = args.work_dir / "rttm"
    audio_dir = args.work_dir / "audio"
    rttm_dir.mkdir(parents=True, exist_ok=True)
    audio_dir.mkdir(parents=True, exist_ok=True)

    for m in MEETINGS:
        rttm_url = f"https://raw.githubusercontent.com/nttcslab-sp/diar-forced-alignment/{REF_REV}/AMI/test/{m}.rttm"
        rttm_path = rttm_dir / f"{m}.rttm"
        if not rttm_path.exists():
            urllib.request.urlretrieve(rttm_url, rttm_path)

    done = load_done_ids(args.out)
    args.out.parent.mkdir(parents=True, exist_ok=True)

    pending_tasks = []
    downloaded_wavs: list[Path] = []
    for meeting in MEETINGS:
        for condition in args.conditions:
            suffix = "Mix-Headset" if condition == "mhm" else "Array1-01"
            cid = f"{meeting}_{condition}"
            needed_models = [mdl for mdl in args.models if f"{cid}||{mdl}" not in done]
            if not needed_models:
                continue
            if condition == "mhm":
                url = f"https://huggingface.co/datasets/FluidInference/ami-corpus-mirror/resolve/{CORPUS_REV}/sdm/{meeting}.{suffix}.wav"
            else:
                url = f"https://groups.inf.ed.ac.uk/ami/AMICorpusMirror/amicorpus/{meeting}/audio/{meeting}.{suffix}.wav"
            wav_path = audio_dir / f"{meeting}.{suffix}.wav"
            print(f"Downloading {cid}...", flush=True)
            sha = download_verified(url, wav_path, expected_map.get(url))
            dur = wav_duration(wav_path)
            downloaded_wavs.append(wav_path)
            for mdl in needed_models:
                pending_tasks.append((meeting, condition, cid, sha, dur, wav_path, mdl))

    write_lock = threading.Lock()

    def run_one(item):
        meeting, condition, cid, sha, dur, wav_path, mdl = item
        job = {
            "id": f"{cid}||{mdl}",
            "clip_id": cid,
            "tag": mdl,
            "model": mdl,
            "wav": str(wav_path),
            "audio_s": round(dur, 3),
            "language": "en",
            "diarize": True,
            "timestamp_granularities": ["segment"],
        }
        print(f"Start {cid} {mdl} ({dur/60:.2f} min)...", flush=True)
        rec = call_mistral(api_key, job, rpm=60.0, timeout=900, max_attempts=4)
        rec["meeting"] = meeting
        rec["condition"] = condition
        rec["sha256"] = sha
        with write_lock:
            with args.out.open("a", encoding="utf-8") as fh:
                fh.write(json.dumps(rec, ensure_ascii=False) + "\n")
                fh.flush()
        print(
            f"Done {cid} {mdl} err={rec['error']} segs={len(rec['segments'])} "
            f"latency_s={round(rec['latency_ms']/1000.0, 1) if rec['latency_ms'] else None}",
            flush=True,
        )
        return rec

    if pending_tasks:
        with concurrent.futures.ThreadPoolExecutor(max_workers=min(6, len(pending_tasks))) as pool:
            list(pool.map(run_one, pending_tasks))
        for wp in downloaded_wavs:
            wp.unlink(missing_ok=True)

    rows_by_model: dict[str, list[dict]] = {}
    with args.out.open("r", encoding="utf-8") as fh:
        for line in fh:
            line = line.strip()
            if not line:
                continue
            r = json.loads(line)
            if r.get("error") is None:
                rows_by_model.setdefault(r["model"], []).append(r)

    summary: dict[str, dict] = {}
    for mdl, rows in rows_by_model.items():
        dedup = {r["clip_id"]: r for r in rows}
        metrics = {
            (cond, collar): DiarizationErrorRate(collar=collar, skip_overlap=False)
            for cond in ("all", "mhm", "sdm")
            for collar in (0.0, 0.25)
        }
        per_file = []
        for cid in sorted(dedup):
            r = dedup[cid]
            ref = load_rttm(rttm_dir / f"{r['meeting']}.rttm", cid)
            segs = [
                (float(s["start"]), float(s["end"]), str(s.get("speaker_id") or "speaker_0"))
                for s in r["segments"]
                if s.get("start") is not None and s.get("end") is not None
            ]
            mono_jumps = sum(1 for i in range(1, len(segs)) if segs[i][0] < segs[i - 1][0] - 1.0)
            hyp = annotation(segs, cid)
            uem = Timeline([Segment(0.0, float(r["audio_s"]))])
            entry = {
                "id": cid,
                "meeting": r["meeting"],
                "condition": r["condition"],
                "duration_s": r["audio_s"],
                "latency_s": round(r["latency_ms"] / 1000.0, 2) if r["latency_ms"] else None,
                "segment_count": len(segs),
                "max_end_s": round(max((s[1] for s in segs), default=0.0), 2),
                "monotonicity_jumps_gt1s": mono_jumps,
                "reference_speakers": len(ref.labels()),
                "predicted_speakers": len(hyp.labels()),
            }
            for collar in (0.0, 0.25):
                details = metrics[("all", collar)](ref, hyp, uem=uem, detailed=True)
                cm = metrics[(r["condition"], collar)]
                for k in cm.accumulated_:
                    cm.accumulated_[k] += details[k]
                entry[f"der_{int(collar*1000)}ms_pct"] = round(details["diarization error rate"] * 100.0, 2)
                entry[f"details_{int(collar*1000)}ms"] = {
                    k: round(float(v), 4) for k, v in details.items()
                }
            per_file.append(entry)

        agg = {}
        for cond in ("all", "mhm", "sdm"):
            sub = [x for x in per_file if cond == "all" or x["condition"] == cond]
            if not sub:
                continue
            comp0 = dict(metrics[(cond, 0.0)].accumulated_)
            total_ref = comp0.get("total", 0.0) or 1.0
            agg[cond] = {
                "files": len(sub),
                "audio_s": round(sum(x["duration_s"] for x in sub), 2),
                "correct_speaker_counts": sum(x["reference_speakers"] == x["predicted_speakers"] for x in sub),
                "der_0ms_pct": round(abs(metrics[(cond, 0.0)]) * 100.0, 2),
                "der_250ms_pct": round(abs(metrics[(cond, 0.25)]) * 100.0, 2),
                "missed_pct": round(100.0 * comp0.get("missed detection", 0.0) / total_ref, 2),
                "false_alarm_pct": round(100.0 * comp0.get("false alarm", 0.0) / total_ref, 2),
                "confusion_pct": round(100.0 * comp0.get("confusion", 0.0) / total_ref, 2),
                "rtfx": round(
                    sum(x["duration_s"] for x in sub) / max(0.01, sum(x["latency_s"] or 0.0 for x in sub)), 1
                ),
            }
        summary[mdl] = {"aggregate": agg, "per_file": per_file}

    score_path = args.out.with_suffix(".scores.json")
    score_path.write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(summary, indent=2), flush=True)


if __name__ == "__main__":
    main()
