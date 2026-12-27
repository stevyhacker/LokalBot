from __future__ import annotations

import io
import json
import random
import shutil
import subprocess
import tarfile
import urllib.request
from pathlib import Path

import numpy as np
import pyarrow.parquet as pq
import scipy.signal
import soundfile as sf

ROOT = Path("/tmp/tinyasr-eval-2026-12-27")
BIN = ROOT / "harness/target/release/tinyasr-eval"
MODELS = ROOT / "models"
WORK = ROOT / "south_slavic_work"
OUT = ROOT / "results/south_slavic_uk_tinyasr.jsonl"
REFS_OUT = ROOT / "results/south_slavic_uk_refs.jsonl"
CANDS = "en,ru,uk,es,it,pt,fr,de,bg,sr_latn,hr,bs,sl,mk"

PACK_ARGS = [
    "--pack", "en-ru-uk=en-ru-uk.tzf",
    "--pack", "en-es-it-pt=en-es-it-pt.tzf",
    "--pack", "fr-de=fr-de.tzf",
    "--pack", "bg-sr-hr-bs-sl-mk=bg-sr-hr-bs-sl-mk.tzf",
]


def run_batch(jobs_lines: list[str], out_part: Path) -> None:
    jobs_file = WORK / "batch.tsv"
    jobs_file.write_text("\n".join(jobs_lines) + "\n", encoding="utf-8")
    cmd = [
        str(BIN),
        "--models-dir", str(MODELS),
        *PACK_ARGS,
        "--lid-candidates", CANDS,
        "--threads", "4",
        "--cmd", "run",
        "--jobs", str(jobs_file),
        "--out", str(out_part),
    ]
    subprocess.run(cmd, check=True)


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


def main() -> None:
    WORK.mkdir(parents=True, exist_ok=True)
    all_out = OUT.open("w", encoding="utf-8")
    refs_out = REFS_OUT.open("w", encoding="utf-8")

    fleurs_specs = [
        ("sr_rs", "sr", "bg-sr-hr-bs-sl-mk", "sr_latn", True),
        ("hr_hr", "hr", "bg-sr-hr-bs-sl-mk", "hr", False),
        ("bs_ba", "bs", "bg-sr-hr-bs-sl-mk", "bs", False),
        ("sl_si", "sl", "bg-sr-hr-bs-sl-mk", "sl", False),
        ("bg_bg", "bg", "bg-sr-hr-bs-sl-mk", "bg", False),
        ("mk_mk", "mk", "bg-sr-hr-bs-sl-mk", "mk", False),
        ("uk_ua", "uk", "en-ru-uk", "uk", False),
    ]

    for fcode, lang, pack, pinned_code, also_cyrl in fleurs_specs:
        cdir = WORK / fcode
        if cdir.exists():
            shutil.rmtree(cdir)
        cdir.mkdir(parents=True)
        tsv_p = cdir / "test.tsv"
        tar_p = cdir / "test.tar.gz"
        print(f"Downloading FLEURS {fcode}...", flush=True)
        urllib.request.urlretrieve(f"https://huggingface.co/datasets/google/fleurs/resolve/main/data/{fcode}/test.tsv", tsv_p)
        urllib.request.urlretrieve(f"https://huggingface.co/datasets/google/fleurs/resolve/main/data/{fcode}/audio/test.tar.gz", tar_p)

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
                dur = len(wav) / 16000.0
                if 0.5 <= dur <= 30.0:
                    cid = f"fleurs_{lang}_{fn}"
                    wp = wav_dir / f"{got:05d}.wav"
                    write_wav_16k(wp, wav)
                    refs_out.write(json.dumps({
                        "id": cid,
                        "suite": f"fleurs_test_{lang}",
                        "lang": lang,
                        "dur_s": round(dur, 2),
                        "ref": refs[fn],
                    }, ensure_ascii=False) + "\n")
                    jobs.append(f"{cid}||pinned\t{wp}\t{pack}\t{pinned_code}\tfile\t4\tnone\t")
                    jobs.append(f"{cid}||auto_lid\t{wp}\tauto\tauto\tfile\t4\tnone\t")
                    if also_cyrl:
                        jobs.append(f"{cid}||pinned_cyrl\t{wp}\t{pack}\tsr\tfile\t4\tnone\t")
                    got += 1

        tar_p.unlink(missing_ok=True)
        print(f"Running tinyasr on FLEURS {fcode}: {got} clips ({len(jobs)} jobs)...", flush=True)
        part_out = cdir / "out.jsonl"
        run_batch(jobs, part_out)
        with part_out.open(encoding="utf-8") as pf:
            for ln in pf:
                all_out.write(ln)
        all_out.flush()
        refs_out.flush()
        shutil.rmtree(cdir)

    cnr_dir = WORK / "cnr_me"
    if cnr_dir.exists():
        shutil.rmtree(cnr_dir)
    cnr_dir.mkdir(parents=True)
    cnr_pq = cnr_dir / "cnr_me_test_0.parquet"
    print("Downloading WorldSpeech cnr_me test parquet...", flush=True)
    req = urllib.request.Request("https://huggingface.co/api/datasets/disco-eth/WorldSpeech/parquet", headers={"User-Agent": "Mozilla/5.0"})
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
        dur = len(wav) / 16000.0
        if 2.0 <= dur <= 24.0:
            cid = f"ws_cnr_{got:03d}"
            wp = wav_dir / f"{cid}.wav"
            write_wav_16k(wp, wav)
            refs_out.write(json.dumps({
                "id": cid,
                "suite": "worldspeech_cnr_test",
                "lang": "cnr",
                "dur_s": round(dur, 2),
                "ref": txt,
            }, ensure_ascii=False) + "\n")
            jobs.append(f"{cid}||pinned_sr_latn\t{wp}\tbg-sr-hr-bs-sl-mk\tsr_latn\tfile\t4\tnone\t")
            jobs.append(f"{cid}||pinned_hr\t{wp}\tbg-sr-hr-bs-sl-mk\thr\tfile\t4\tnone\t")
            jobs.append(f"{cid}||pinned_bs\t{wp}\tbg-sr-hr-bs-sl-mk\tbs\tfile\t4\tnone\t")
            jobs.append(f"{cid}||auto_lid\t{wp}\tauto\tauto\tfile\t4\tnone\t")
            got += 1
            if got >= 250:
                break
    cnr_pq.unlink(missing_ok=True)
    print(f"Running tinyasr on WorldSpeech cnr_me: {got} clips ({len(jobs)} jobs)...", flush=True)
    part_out = cnr_dir / "out.jsonl"
    run_batch(jobs, part_out)
    with part_out.open(encoding="utf-8") as pf_out:
        for ln in pf_out:
            all_out.write(ln)
    all_out.flush()
    refs_out.flush()
    shutil.rmtree(cnr_dir)

    sil_dir = WORK / "silence_stress"
    if sil_dir.exists():
        shutil.rmtree(sil_dir)
    sil_dir.mkdir(parents=True)
    jobs = []
    for c in make_silence_suite(50):
        wp = sil_dir / f"{c['id']}.wav"
        write_wav_16k(wp, c["pcm"])
        refs_out.write(json.dumps({
            "id": c["id"],
            "suite": "silence_stress",
            "lang": "none",
            "dur_s": c["dur_s"],
            "ref": "",
        }, ensure_ascii=False) + "\n")
        jobs.append(f"{c['id']}||auto_lid\t{wp}\tauto\tauto\tfile\t4\tnone\t")
        jobs.append(f"{c['id']}||pinned_en\t{wp}\ten-ru-uk\ten\tfile\t4\tnone\t")
        jobs.append(f"{c['id']}||pinned_sr_latn\t{wp}\tbg-sr-hr-bs-sl-mk\tsr_latn\tfile\t4\tnone\t")
    print(f"Running tinyasr on silence_stress: 50 clips ({len(jobs)} jobs)...", flush=True)
    part_out = sil_dir / "out.jsonl"
    run_batch(jobs, part_out)
    with part_out.open(encoding="utf-8") as pf_out:
        for ln in pf_out:
            all_out.write(ln)
    all_out.flush()
    refs_out.flush()
    shutil.rmtree(sil_dir)

    all_out.close()
    refs_out.close()
    print("ALL SOUTH SLAVIC + UKRAINIAN + SILENCE DONE", flush=True)


if __name__ == "__main__":
    main()
