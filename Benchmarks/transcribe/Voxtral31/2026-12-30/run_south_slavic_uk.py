from __future__ import annotations

import argparse
import io
import json
from pathlib import Path
import random
import shutil
import tarfile
import urllib.request

import numpy as np
import pyarrow.parquet as pq
import scipy.signal
import soundfile as sf

from run_voxtral import load_api_key, load_done_ids, run_jobs

REPO = Path(__file__).resolve().parents[4]
TINYASR_REFS = REPO / "Local/tinyasr-eval-2026-12-27/results/south_slavic_uk_refs.jsonl"

FLEURS_SPECS = [
    ("sr_rs", "sr", "sr", True),
    ("hr_hr", "hr", "hr", True),
    ("bs_ba", "bs", None, True),
    ("sl_si", "sl", "sl", False),
    ("bg_bg", "bg", "bg", False),
    ("mk_mk", "mk", "mk", False),
    ("uk_ua", "uk", "uk", True),
]


def write_wav_16k(path: Path, pcm: np.ndarray) -> None:
    sf.write(str(path), pcm.astype(np.float32), 16000, subtype="PCM_16")


def make_silence_suite(n: int = 50, seed: int = 20261222) -> list[dict]:
    rng = random.Random(seed)
    np_rng = np.random.default_rng(seed)
    clips = []
    for i in range(n):
        dur = rng.uniform(3.0, 12.0)
        n_s = int(dur * 16000)
        mode = i % 5
        if mode == 0:
            pcm = np.zeros(n_s, dtype=np.float32)
            kind = "digital_zero"
        elif mode == 1:
            pcm = (np_rng.normal(0, 1e-4, n_s)).astype(np.float32)
            kind = "white_minus80db"
        elif mode == 2:
            pcm = (np_rng.normal(0, 1.5e-3, n_s)).astype(np.float32)
            kind = "room_hiss_minus56db"
        elif mode == 3:
            t = np.arange(n_s, dtype=np.float32) / 16000.0
            pcm = (0.002 * np.sin(2 * np.pi * 50.0 * t) + np_rng.normal(0, 5e-4, n_s)).astype(np.float32)
            kind = "eu_50hz_hum"
        else:
            pcm = (np_rng.normal(0, 6e-4, n_s)).astype(np.float32)
            for _ in range(rng.randint(1, 3)):
                pos = rng.randint(1600, max(1601, n_s - 400))
                pcm[pos : pos + 80] += (np_rng.normal(0, 0.02, 80)).astype(np.float32)
            kind = "mic_click_room"
        clips.append({
            "id": f"sil_{i:03d}_{kind}",
            "suite": "silence_stress",
            "lang": "none",
            "pcm": pcm,
            "dur_s": round(dur, 2),
            "ref": "",
        })
    return clips


def load_expected_refs() -> dict[str, dict]:
    refs: dict[str, dict] = {}
    with TINYASR_REFS.open("r", encoding="utf-8") as fh:
        for line in fh:
            line = line.strip()
            if line:
                r = json.loads(line)
                refs[r["id"]] = r
    return refs


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--work-dir", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument(
        "--suites",
        nargs="+",
        default=["sr", "hr", "bs", "sl", "bg", "mk", "uk", "cnr", "silence"],
    )
    parser.add_argument("--workers", type=int, default=10)
    parser.add_argument("--rpm", type=float, default=560.0)
    args = parser.parse_args()

    api_key = load_api_key(REPO)
    expected_refs = load_expected_refs()
    selected = set(args.suites)
    args.work_dir.mkdir(parents=True, exist_ok=True)
    done_before = load_done_ids(args.out)

    small_model = "voxtral-small-transcribe-3-1"
    mini_model = "voxtral-mini-transcribe-3-1"

    for fcode, lang, supported_code, also_auto in FLEURS_SPECS:
        if lang not in selected:
            continue
        expected_ids = {
            cid for cid, r in expected_refs.items() if r["suite"] == f"fleurs_test_{lang}"
        }
        planned_tags = []
        if supported_code is not None:
            planned_tags.append("small_pinned")
        else:
            planned_tags.append("small_pinned_hr")
        if also_auto:
            planned_tags.append("small_auto")
        if all(f"{cid}||{t}" in done_before for cid in expected_ids for t in planned_tags):
            print(f"Skipping FLEURS {fcode}: all {len(expected_ids) * len(planned_tags)} jobs already done", flush=True)
            continue

        cdir = args.work_dir / fcode
        if cdir.exists():
            shutil.rmtree(cdir)
        cdir.mkdir(parents=True)
        tsv_p = cdir / "test.tsv"
        tar_p = cdir / "test.tar.gz"
        print(f"Downloading FLEURS {fcode}...", flush=True)
        urllib.request.urlretrieve(
            f"https://huggingface.co/datasets/google/fleurs/resolve/main/data/{fcode}/test.tsv",
            tsv_p,
        )
        urllib.request.urlretrieve(
            f"https://huggingface.co/datasets/google/fleurs/resolve/main/data/{fcode}/audio/test.tar.gz",
            tar_p,
        )
        refs = {}
        with tsv_p.open(encoding="utf-8") as f:
            for ln in f:
                parts = ln.rstrip("\r\n").split("\t")
                if len(parts) >= 3:
                    refs[parts[1].strip()] = parts[2].strip()

        wav_dir = cdir / "wavs"
        wav_dir.mkdir()
        jobs = []
        got = 0
        with tarfile.open(tar_p, "r:gz") as tf:
            for mem in tf.getmembers():
                if not mem.isfile() or not mem.name.endswith(".wav"):
                    continue
                fn = Path(mem.name).name
                if fn not in refs:
                    continue
                wav, sr = sf.read(io.BytesIO(tf.extractfile(mem).read()), dtype="float32")
                if wav.ndim > 1:
                    wav = wav.mean(axis=1)
                if sr != 16000:
                    wav = scipy.signal.resample_poly(wav, 16000, sr).astype(np.float32)
                dur = round(len(wav) / 16000.0, 2)
                if 0.5 <= dur <= 30.0:
                    cid = f"fleurs_{lang}_{fn}"
                    if cid not in expected_ids:
                        continue
                    wp = wav_dir / f"{got:05d}.wav"
                    write_wav_16k(wp, wav)
                    if supported_code is not None:
                        jobs.append({
                            "id": f"{cid}||small_pinned",
                            "clip_id": cid,
                            "tag": "small_pinned",
                            "model": small_model,
                            "wav": str(wp),
                            "audio_s": dur,
                            "language": supported_code,
                        })
                    else:
                        jobs.append({
                            "id": f"{cid}||small_pinned_hr",
                            "clip_id": cid,
                            "tag": "small_pinned_hr",
                            "model": small_model,
                            "wav": str(wp),
                            "audio_s": dur,
                            "language": "hr",
                        })
                    if also_auto:
                        jobs.append({
                            "id": f"{cid}||small_auto",
                            "clip_id": cid,
                            "tag": "small_auto",
                            "model": small_model,
                            "wav": str(wp),
                            "audio_s": dur,
                            "return_language": True,
                        })
                    got += 1

        tar_p.unlink(missing_ok=True)
        print(f"FLEURS {fcode}: matched {got}/{len(expected_ids)} clips ({len(jobs)} jobs)", flush=True)
        run_jobs(jobs, args.out, api_key, workers=args.workers, rpm=args.rpm)
        shutil.rmtree(cdir)
        done_before = load_done_ids(args.out)

    if "cnr" in selected:
        cnr_dir = args.work_dir / "cnr_me"
        if cnr_dir.exists():
            shutil.rmtree(cnr_dir)
        cnr_dir.mkdir(parents=True)
        cnr_pq = cnr_dir / "cnr_me_test_0.parquet"
        print("Downloading WorldSpeech cnr_me test parquet...", flush=True)
        req = urllib.request.Request(
            "https://huggingface.co/api/datasets/disco-eth/WorldSpeech/parquet",
            headers={"User-Agent": "Mozilla/5.0"},
        )
        with urllib.request.urlopen(req, timeout=30) as r:
            pq_map = json.load(r)
        urllib.request.urlretrieve(pq_map["cnr_me"]["test"][0], cnr_pq)

        pf = pq.ParquetFile(cnr_pq)
        snames = set(pf.schema_arrow.names)
        tcol = "human_transcript" if "human_transcript" in snames else ("text" if "text" in snames else "transcript")
        tbl = pf.read(columns=[c for c in ("audio", tcol, "cer", "dnsmos_ovr") if c in snames])
        wav_dir = cnr_dir / "wavs"
        wav_dir.mkdir()
        jobs = []
        got = 0
        for row in tbl.to_pylist():
            if row.get("cer") is not None and float(row["cer"]) > 0.15:
                continue
            if row.get("dnsmos_ovr") is not None and float(row["dnsmos_ovr"]) < 2.5:
                continue
            txt = (row.get(tcol) or "").strip()
            if len(txt.split()) < 4:
                continue
            ac = row.get("audio")
            if not isinstance(ac, dict) or not ac.get("bytes"):
                continue
            wav, sr = sf.read(io.BytesIO(ac["bytes"]), dtype="float32")
            if wav.ndim > 1:
                wav = wav.mean(axis=1)
            if sr != 16000:
                wav = scipy.signal.resample_poly(wav, 16000, sr).astype(np.float32)
            dur = round(len(wav) / 16000.0, 2)
            if 2.0 <= dur <= 24.0:
                cid = f"ws_cnr_{got:03d}"
                wp = wav_dir / f"{cid}.wav"
                write_wav_16k(wp, wav)
                for tag, mdl, extra in (
                    ("small_auto", small_model, {"return_language": True}),
                    ("small_pinned_hr", small_model, {"language": "hr"}),
                    ("small_pinned_sr", small_model, {"language": "sr"}),
                    ("mini_auto", mini_model, {"return_language": True}),
                    ("mini_pinned_hr", mini_model, {"language": "hr"}),
                ):
                    jobs.append({
                        "id": f"{cid}||{tag}",
                        "clip_id": cid,
                        "tag": tag,
                        "model": mdl,
                        "wav": str(wp),
                        "audio_s": dur,
                        **extra,
                    })
                got += 1
                if got >= 250:
                    break
        cnr_pq.unlink(missing_ok=True)
        print(f"WorldSpeech cnr_me: {got} clips ({len(jobs)} jobs)", flush=True)
        run_jobs(jobs, args.out, api_key, workers=args.workers, rpm=args.rpm)
        shutil.rmtree(cnr_dir)

    if "silence" in selected:
        sil_dir = args.work_dir / "silence_stress"
        if sil_dir.exists():
            shutil.rmtree(sil_dir)
        sil_dir.mkdir(parents=True)
        jobs = []
        for c in make_silence_suite(50):
            wp = sil_dir / f"{c['id']}.wav"
            write_wav_16k(wp, c["pcm"])
            for prefix, mdl in (("small", small_model), ("mini", mini_model)):
                for tag, extra in (
                    (f"{prefix}_plain_auto", {}),
                    (f"{prefix}_auto_retlang", {"return_language": True}),
                    (f"{prefix}_pinned_en", {"language": "en"}),
                    (f"{prefix}_pinned_sr", {"language": "sr"}),
                ):
                    jobs.append({
                        "id": f"{c['id']}||{tag}",
                        "clip_id": c["id"],
                        "tag": tag,
                        "model": mdl,
                        "wav": str(wp),
                        "audio_s": c["dur_s"],
                        **extra,
                    })
        print(f"silence_stress: 50 clips ({len(jobs)} jobs)", flush=True)
        run_jobs(jobs, args.out, api_key, workers=args.workers, rpm=args.rpm)
        shutil.rmtree(sil_dir)

    print("SOUTH SLAVIC + UK + CNR + SILENCE DONE", flush=True)


if __name__ == "__main__":
    main()
