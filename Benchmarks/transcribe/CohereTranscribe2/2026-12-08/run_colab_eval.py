from __future__ import annotations

import argparse
import gc
import json
import os
import platform
import subprocess
import sys
import time
import wave
from pathlib import Path

import numpy as np
import torch
import transformers
from huggingface_hub import HfApi
from transformers import AutoModelForSpeechSeq2Seq, AutoProcessor

SUPPORTED_LANGS = {
    "ar", "de", "el", "en", "es", "fr", "it",
    "ja", "ko", "nl", "pl", "pt", "vi", "zh",
}


def load_wav_16k(path: Path) -> tuple[np.ndarray, float]:
    with wave.open(str(path), "rb") as w:
        assert w.getframerate() == 16000 and w.getnchannels() == 1, f"bad wav {path}"
        pcm = np.frombuffer(w.readframes(w.getnframes()), dtype="<i2").astype(np.float32) / 32768.0
    return pcm, len(pcm) / 16000.0


def inspect_timestamps(ts_entry: dict, duration: float) -> dict:
    chunks = ts_entry.get("chunks") or []
    unaligned = ts_entry.get("unaligned_words") or []
    err = ts_entry.get("alignment_error")
    mono_violations = 0
    neg_dur = 0
    oob = 0
    prev_start = -1.0
    max_end = 0.0
    for ch in chunks:
        t0, t1 = ch["timestamp"]
        if t0 is None or t1 is None:
            continue
        if t0 < prev_start - 1e-4:
            mono_violations += 1
        if t1 < t0 - 1e-4:
            neg_dur += 1
        if t1 > duration + 0.15:
            oob += 1
        prev_start = t0
        if t1 > max_end:
            max_end = t1
    return {
        "aligned_words": len(chunks),
        "unaligned_words": len(unaligned),
        "alignment_error": str(err) if err is not None else None,
        "mono_violations": mono_violations,
        "neg_dur": neg_dur,
        "oob_words": oob,
        "max_end_s": round(max_end, 3),
        "sample_words": [
            {"text": c["text"], "t": [round(float(c["timestamp"][0]), 3), round(float(c["timestamp"][1]), 3)]}
            for c in chunks[:5]
        ],
    }


def transcribe_one(
    model,
    processor,
    audio: np.ndarray,
    duration: float,
    language: str | None,
    transcript_mode: str,
    with_timestamps: bool,
) -> dict:
    inputs = processor.apply_transcription_request(
        audio,
        language=language,
        transcript_mode=transcript_mode,
    )
    chunk_index = inputs.get("audio_chunk_index")
    n_chunks = int(inputs["input_features"].shape[0])
    inputs_dev = inputs.to(model.device, dtype=model.dtype)
    if torch.cuda.is_available():
        torch.cuda.synchronize()
    t0 = time.perf_counter()
    with torch.inference_mode():
        if with_timestamps:
            outputs = model.generate(**inputs_dev, return_alignment_logits=True)
        else:
            outputs = model.generate(**inputs_dev)
    if torch.cuda.is_available():
        torch.cuda.synchronize()
    gen_ms = (time.perf_counter() - t0) * 1000.0

    seqs = outputs.sequences if with_timestamps else outputs
    max_chunk_tokens = int(seqs.shape[1])
    decode_kwargs = {"skip_special_tokens": True}
    if chunk_index is not None:
        decode_kwargs["audio_chunk_index"] = chunk_index
    full_text = processor.decode(seqs, **decode_kwargs)[0].strip()

    align_ms = 0.0
    ts_diag = None
    if with_timestamps:
        chunk_texts = processor.decode(seqs, skip_special_tokens=True)
        if not any(t.strip() for t in chunk_texts):
            ts_diag = inspect_timestamps({}, duration)
        else:
            t1 = time.perf_counter()
            try:
                ts_lang = language or "en"
                align_kwargs = {"language": ts_lang}
                if chunk_index is not None:
                    align_kwargs["audio_chunk_index"] = chunk_index
                ts_out = processor.align_word_timestamps(
                    chunk_texts,
                    outputs.alignment_logits,
                    inputs_dev["attention_mask"],
                    **align_kwargs,
                )
                align_ms = (time.perf_counter() - t1) * 1000.0
                ts_entry = ts_out[0] if isinstance(ts_out, list) else ts_out
                ts_diag = inspect_timestamps(ts_entry, duration)
            except Exception as exc:
                align_ms = (time.perf_counter() - t1) * 1000.0
                ts_diag = inspect_timestamps({"alignment_error": repr(exc)}, duration)

    return {
        "hypothesis": full_text,
        "gen_ms": round(gen_ms, 2),
        "align_ms": round(align_ms, 2),
        "total_ms": round(gen_ms + align_ms, 2),
        "n_chunks": n_chunks,
        "max_chunk_tokens": max_chunk_tokens,
        "timestamps": ts_diag,
    }


def forced_align_one(
    model,
    processor,
    audio: np.ndarray,
    duration: float,
    text: str,
    language: str,
) -> dict:
    if not text.strip():
        return {
            "enc_ms": 0.0,
            "align_ms": 0.0,
            "total_ms": 0.0,
            "timestamps": {
                "aligned_words": 0,
                "unaligned_words": 0,
                "alignment_error": None,
                "mono_violations": 0,
                "neg_dur": 0,
                "oob_words": 0,
                "max_end_s": 0.0,
                "sample_words": [],
            },
        }
    inputs = processor.apply_transcription_request(audio, language=language)
    chunk_index = inputs.get("audio_chunk_index")
    inputs_dev = inputs.to(model.device, dtype=model.dtype)
    if torch.cuda.is_available():
        torch.cuda.synchronize()
    t0 = time.perf_counter()
    with torch.inference_mode():
        enc_out = model.model.encoder(
            inputs_dev["input_features"],
            attention_mask=inputs_dev["attention_mask"],
            output_hidden_states=True,
        )
        alignment_logits = model.get_alignment_logits(
            enc_out,
            inputs_dev["input_features"],
            inputs_dev["attention_mask"],
        )
    if torch.cuda.is_available():
        torch.cuda.synchronize()
    enc_ms = (time.perf_counter() - t0) * 1000.0
    t1 = time.perf_counter()
    try:
        align_kwargs = {"language": language}
        if chunk_index is not None:
            align_kwargs["audio_chunk_index"] = chunk_index
        ts_out = processor.align_word_timestamps(
            text,
            alignment_logits,
            inputs_dev["attention_mask"],
            **align_kwargs,
        )
        align_ms = (time.perf_counter() - t1) * 1000.0
        ts_entry = ts_out[0] if isinstance(ts_out, list) else ts_out
        ts_diag = inspect_timestamps(ts_entry, duration)
    except Exception as exc:
        align_ms = (time.perf_counter() - t1) * 1000.0
        ts_diag = inspect_timestamps({"alignment_error": repr(exc)}, duration)
    return {
        "enc_ms": round(enc_ms, 2),
        "align_ms": round(align_ms, 2),
        "total_ms": round(enc_ms + align_ms, 2),
        "timestamps": ts_diag,
    }


def write_jsonl_row(fp, row: dict) -> None:
    fp.write(json.dumps(row, ensure_ascii=False) + "\n")
    fp.flush()


def prepare_long_dictation(bundle_dir: Path, work_dir: Path) -> Path:
    dl_dir = work_dir / "librispeech_dl"
    dl_dir.mkdir(parents=True, exist_ok=True)
    for subset in ("test-clean", "test-other"):
        tar_path = dl_dir / f"{subset}.tar.gz"
        if not tar_path.exists():
            url = f"https://www.openslr.org/resources/12/{subset}.tar.gz"
            print(f">>> Downloading {url} ...", flush=True)
            subprocess.run(["curl", "-fL", "-sS", "-o", str(tar_path), url], check=True)
    out_dir = work_dir / "long_dictation_data"
    if not (out_dir / "cases.json").exists():
        subprocess.run(
            [
                sys.executable,
                str(bundle_dir / "prepare.py"),
                "--downloads", str(dl_dir),
                "--manifest", str(bundle_dir / "long-dictation-v1.json"),
                "--out", str(out_dir),
            ],
            check=True,
        )
    return out_dir


def resolve_revision(model_id: str) -> str:
    try:
        info = HfApi().model_info(model_id)
        return info.sha or "unknown"
    except Exception:
        return "unknown"


def choose_dtype(model_id: str, processor, sample_audios: list[tuple[np.ndarray, float, str]]) -> tuple[torch.dtype, str]:
    if not torch.cuda.is_available():
        return torch.float32, "float32"
    cap = torch.cuda.get_device_capability(0)
    if cap[0] >= 8 and torch.cuda.is_bf16_supported():
        return torch.bfloat16, "bfloat16"
    print(f"GPU compute capability {cap} lacks native bf16; checking fp16 vs fp32 parity on 3 clips...", flush=True)
    m32 = AutoModelForSpeechSeq2Seq.from_pretrained(model_id, dtype=torch.float32, device_map="cuda")
    m32.eval()
    ref_texts = [transcribe_one(m32, processor, a, d, lg, "verbatim", False)["hypothesis"] for a, d, lg in sample_audios]
    del m32
    gc.collect()
    torch.cuda.empty_cache()

    m16 = AutoModelForSpeechSeq2Seq.from_pretrained(model_id, dtype=torch.float16, device_map="cuda")
    m16.eval()
    fp16_texts = [transcribe_one(m16, processor, a, d, lg, "verbatim", False)["hypothesis"] for a, d, lg in sample_audios]
    del m16
    gc.collect()
    torch.cuda.empty_cache()

    exact = sum(1 for a, b in zip(ref_texts, fp16_texts) if a == b)
    print(f"fp16 vs fp32 parity: {exact}/{len(ref_texts)} exact", flush=True)
    for i, (r, h) in enumerate(zip(ref_texts, fp16_texts)):
        print(f"  [{i}] fp32={r!r} | fp16={h!r}", flush=True)
    if exact == len(ref_texts) and all(t.strip() for t in fp16_texts):
        return torch.float16, "float16 (verified exact vs fp32)"
    return torch.float32, "float32 (fp16 differed)"


def eval_model(
    model_id: str,
    tag: str,
    bundle_dir: Path,
    long_dir: Path,
    out_dir: Path,
    qwen_ami_texts: dict[str, str],
) -> dict:
    model_out = out_dir / tag
    model_out.mkdir(parents=True, exist_ok=True)
    revision = resolve_revision(model_id)
    print(f"\n========== LOADING {model_id} (rev={revision}) ==========", flush=True)

    holdout_cases = json.loads((bundle_dir / "holdout_manifest.json").read_text())["cases"]
    ami_cases = json.loads((bundle_dir / "ami_large_manifest.json").read_text())["cases"]
    long_cases = json.loads((long_dir / "cases.json").read_text())["cases"]

    processor = AutoProcessor.from_pretrained(model_id)
    de_case = next(c for c in holdout_cases if c["pillar"] == "guard_lang" and c["lang"] == "de")
    sample_audios = [
        (*load_wav_16k(bundle_dir / ami_cases[0]["wav"]), "en"),
        (*load_wav_16k(bundle_dir / ami_cases[200]["wav"]), "en"),
        (*load_wav_16k(bundle_dir / de_case["wav"]), "de"),
    ]
    run_dtype, dtype_label = choose_dtype(model_id, processor, sample_audios)

    if torch.cuda.is_available():
        torch.cuda.empty_cache()
        torch.cuda.reset_peak_memory_stats()

    t_load = time.perf_counter()
    model = AutoModelForSpeechSeq2Seq.from_pretrained(
        model_id,
        dtype=run_dtype,
        device_map="cuda" if torch.cuda.is_available() else "cpu",
    )
    model.eval()
    load_s = time.perf_counter() - t_load
    param_count = sum(p.numel() for p in model.parameters())
    print(f"Loaded {model_id} ({param_count/1e6:.1f}M params, {dtype_label}) in {load_s:.1f}s", flush=True)

    warm_audio, warm_dur = load_wav_16k(bundle_dir / ami_cases[0]["wav"])
    smoke_v = transcribe_one(model, processor, warm_audio, warm_dur, "en", "verbatim", True)
    smoke_c = transcribe_one(model, processor, warm_audio, warm_dur, "en", "clean", False)
    smoke_a = transcribe_one(model, processor, warm_audio, warm_dur, None, "verbatim", False)
    long_warm_audio, long_warm_dur = load_wav_16k(long_dir / long_cases[1]["audio"])
    smoke_long = transcribe_one(model, processor, long_warm_audio, long_warm_dur, "en", "verbatim", True)
    smoke_fa = forced_align_one(model, processor, warm_audio, warm_dur, qwen_ami_texts[ami_cases[0]["id"]], "en")
    print(
        f"SMOKE OK ({tag}):\n"
        f"  ami[0] verbatim={smoke_v['hypothesis']!r} ts={smoke_v['timestamps']['aligned_words']}w\n"
        f"  ami[0] clean={smoke_c['hypothesis']!r}\n"
        f"  ami[0] auto={smoke_a['hypothesis']!r}\n"
        f"  long[1] ({long_warm_dur:.1f}s, {smoke_long['n_chunks']} chunks, max_tok={smoke_long['max_chunk_tokens']}) "
        f"ts={smoke_long['timestamps']['aligned_words']}w mono_v={smoke_long['timestamps']['mono_violations']} oob={smoke_long['timestamps']['oob_words']}\n"
        f"  fa[0] aligned={smoke_fa['timestamps']['aligned_words']}w unaligned={smoke_fa['timestamps']['unaligned_words']} enc={smoke_fa['enc_ms']}ms",
        flush=True,
    )

    t_holdout = time.perf_counter()
    holdout_path = model_out / "holdout_rows.jsonl"
    holdout_audio_s = 0.0
    holdout_gen_s = 0.0
    with holdout_path.open("w", encoding="utf-8") as fp:
        for idx, c in enumerate(holdout_cases):
            audio, dur = load_wav_16k(bundle_dir / c["wav"])
            modes: list[tuple[str, str | None]] = [("auto", None)]
            if c["pillar"] == "guard_lang" and c["lang"] in SUPPORTED_LANGS:
                modes.append((f"pinned_{c['lang']}", c["lang"]))
            elif c["pillar"] in ("ami_ihm", "ami_sdm"):
                modes.append(("pinned_en", "en"))
            elif c["pillar"] in ("dictation_vocab_bias", "dictation_distractor") and c["lang"] == "en":
                modes.append(("pinned_en", "en"))
            elif c["pillar"] == "dictation_silence":
                modes.append(("pinned_en", "en"))

            for mode_name, lang in modes:
                res = transcribe_one(model, processor, audio, dur, lang, "verbatim", False)
                holdout_audio_s += dur
                holdout_gen_s += res["gen_ms"] / 1000.0
                write_jsonl_row(fp, {
                    "id": c["id"],
                    "pillar": c["pillar"],
                    "lang": c["lang"],
                    "mode": mode_name,
                    "transcript_mode": "verbatim",
                    "duration": round(dur, 4),
                    "reference": c["reference"],
                    "context": c.get("context"),
                    "target_terms": c.get("target_terms"),
                    "forbidden_terms": c.get("forbidden_terms"),
                    **res,
                })
            if (idx + 1) % 100 == 0 or (idx + 1) == len(holdout_cases):
                print(
                    f"  [{tag}] holdout {idx+1}/{len(holdout_cases)} "
                    f"({time.perf_counter()-t_holdout:.1f}s, rtfx={holdout_audio_s/max(holdout_gen_s,1e-6):.1f}x)",
                    flush=True,
                )

    t_ami = time.perf_counter()
    ami_path = model_out / "ami_large_rows.jsonl"
    ami_audio_s = 0.0
    ami_gen_s = 0.0
    with ami_path.open("w", encoding="utf-8") as fp:
        for idx, c in enumerate(ami_cases):
            audio, dur = load_wav_16k(bundle_dir / c["wav"])
            for mode_name, lang, tmode, do_ts in (
                ("pinned_en_verbatim", "en", "verbatim", True),
                ("auto_verbatim", None, "verbatim", False),
                ("pinned_en_clean", "en", "clean", False),
            ):
                res = transcribe_one(model, processor, audio, dur, lang, tmode, do_ts)
                if mode_name == "pinned_en_verbatim":
                    ami_audio_s += dur
                    ami_gen_s += res["gen_ms"] / 1000.0
                write_jsonl_row(fp, {
                    "id": c["id"],
                    "pillar": c["pillar"],
                    "lang": c["lang"],
                    "mode": mode_name,
                    "transcript_mode": tmode,
                    "duration": round(dur, 4),
                    "reference": c["reference"],
                    **res,
                })
            if (idx + 1) % 100 == 0 or (idx + 1) == len(ami_cases):
                print(
                    f"  [{tag}] ami_large {idx+1}/{len(ami_cases)} "
                    f"({time.perf_counter()-t_ami:.1f}s, en_verb_rtfx={ami_audio_s/max(ami_gen_s,1e-6):.1f}x)",
                    flush=True,
                )

    t_fa = time.perf_counter()
    fa_path = model_out / "ami_forced_align_qwen_v3.jsonl"
    fa_audio_s = 0.0
    fa_total_s = 0.0
    with fa_path.open("w", encoding="utf-8") as fp:
        for idx, c in enumerate(ami_cases):
            audio, dur = load_wav_16k(bundle_dir / c["wav"])
            qtext = qwen_ami_texts.get(c["id"], "")
            res = forced_align_one(model, processor, audio, dur, qtext, "en")
            fa_audio_s += dur
            fa_total_s += res["total_ms"] / 1000.0
            write_jsonl_row(fp, {
                "id": c["id"],
                "pillar": c["pillar"],
                "duration": round(dur, 4),
                "source_text": qtext,
                **res,
            })
    print(
        f"  [{tag}] forced_align 400/400 ({time.perf_counter()-t_fa:.1f}s, rtfx={fa_audio_s/max(fa_total_s,1e-6):.1f}x)",
        flush=True,
    )

    t_long = time.perf_counter()
    long_path = model_out / "long_dictation_rows.jsonl"
    long_audio_s = 0.0
    long_gen_s = 0.0
    with long_path.open("w", encoding="utf-8") as fp:
        for idx, c in enumerate(long_cases):
            audio, dur = load_wav_16k(long_dir / c["audio"])
            for mode_name, lang, tmode, do_ts in (
                ("pinned_en_verbatim", "en", "verbatim", True),
                ("auto_verbatim", None, "verbatim", False),
                ("pinned_en_clean", "en", "clean", False),
            ):
                res = transcribe_one(model, processor, audio, dur, lang, tmode, do_ts)
                if mode_name == "pinned_en_verbatim":
                    long_audio_s += dur
                    long_gen_s += res["gen_ms"] / 1000.0
                write_jsonl_row(fp, {
                    "id": c["id"],
                    "subset": c["subset"],
                    "targetSeconds": c["targetSeconds"],
                    "mode": mode_name,
                    "transcript_mode": tmode,
                    "duration": round(dur, 4),
                    "reference": c["reference"],
                    **res,
                })
            if (idx + 1) % 8 == 0 or (idx + 1) == len(long_cases):
                print(
                    f"  [{tag}] long_dictation {idx+1}/{len(long_cases)} "
                    f"({time.perf_counter()-t_long:.1f}s, en_verb_rtfx={long_audio_s/max(long_gen_s,1e-6):.1f}x)",
                    flush=True,
                )

    peak_vram_mb = (
        round(torch.cuda.max_memory_allocated() / (1024 * 1024), 1)
        if torch.cuda.is_available()
        else 0.0
    )
    meta = {
        "model_id": model_id,
        "tag": tag,
        "revision": revision,
        "params": param_count,
        "dtype": dtype_label,
        "load_seconds": round(load_s, 2),
        "peak_vram_mb": peak_vram_mb,
        "holdout_rtfx": round(holdout_audio_s / max(holdout_gen_s, 1e-6), 2),
        "ami_en_verbatim_rtfx": round(ami_audio_s / max(ami_gen_s, 1e-6), 2),
        "forced_align_rtfx": round(fa_audio_s / max(fa_total_s, 1e-6), 2),
        "long_dictation_en_verbatim_rtfx": round(long_audio_s / max(long_gen_s, 1e-6), 2),
    }
    (model_out / "meta.json").write_text(json.dumps(meta, indent=2) + "\n")
    print(f"DONE {tag}: {json.dumps(meta)}", flush=True)

    del model
    del processor
    gc.collect()
    if torch.cuda.is_available():
        torch.cuda.empty_cache()
    return meta


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--bundle-dir", type=Path, required=True)
    parser.add_argument("--work-dir", type=Path, required=True)
    parser.add_argument("--out-dir", type=Path, required=True)
    args = parser.parse_args()

    args.work_dir.mkdir(parents=True, exist_ok=True)
    args.out_dir.mkdir(parents=True, exist_ok=True)

    long_dir = prepare_long_dictation(args.bundle_dir, args.work_dir)
    qwen_ami_texts = {}
    with (args.bundle_dir / "rows.jsonl").open("r", encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if not line:
                continue
            r = json.loads(line)
            qwen_ami_texts[r["id"]] = r["hypothesis"]

    env_info = {
        "python": platform.python_version(),
        "torch": torch.__version__,
        "transformers": transformers.__version__,
        "cuda_available": torch.cuda.is_available(),
        "gpu_name": torch.cuda.get_device_name(0) if torch.cuda.is_available() else "cpu",
        "gpu_vram_gb": round(torch.cuda.get_device_properties(0).total_memory / (1024**3), 2)
        if torch.cuda.is_available()
        else 0.0,
    }
    print("ENV:", json.dumps(env_info), flush=True)

    metas = []
    for model_id, tag in (
        ("CohereLabs/cohere-transcribe-2.0-nano", "cohere-2.0-nano"),
        ("CohereLabs/cohere-transcribe-2.0", "cohere-2.0"),
    ):
        metas.append(eval_model(model_id, tag, args.bundle_dir, long_dir, args.out_dir, qwen_ami_texts))

    (args.out_dir / "run_meta.json").write_text(
        json.dumps({"env": env_info, "models": metas}, indent=2) + "\n"
    )
    print("ALL_EVALS_COMPLETE", flush=True)


if __name__ == "__main__":
    main()
