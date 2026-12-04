#!/usr/bin/env python3
from __future__ import annotations

import argparse
import json
from pathlib import Path
import secrets
import shutil
import signal
import subprocess
import sys
import tarfile
import threading
import time
import urllib.parse
import urllib.request

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import run_colab
import run_notes

VAST_BIN = str(Path.home() / ".local/bin/vastai")
DEFAULT_SSH_KEY = str(Path.home() / ".ssh/id_rsa")
EXCLUDED_GPUS = {"Tesla V100", "Q RTX 8000", "RTX 8000", "CMP 170HX"}
EXCLUDED_COUNTRIES = ("China", ", CN", "Russia", ", RU")


def ssh_base(host: str, port: int, key_path: str) -> list[str]:
    return [
        "ssh",
        "-i", key_path,
        "-o", "IdentitiesOnly=yes",
        "-o", "StrictHostKeyChecking=no",
        "-o", "UserKnownHostsFile=/dev/null",
        "-o", "LogLevel=ERROR",
        "-o", "ServerAliveInterval=15",
        "-o", "ConnectTimeout=25",
        "-p", str(port),
        f"root@{host}",
    ]


def scp_base(port: int, key_path: str) -> list[str]:
    return [
        "scp",
        "-i", key_path,
        "-o", "IdentitiesOnly=yes",
        "-o", "StrictHostKeyChecking=no",
        "-o", "UserKnownHostsFile=/dev/null",
        "-o", "LogLevel=ERROR",
        "-o", "ConnectTimeout=25",
        "-P", str(port),
    ]


def search_offers(min_vram_gb: int, disk_gb: int, max_dph: float) -> list[dict]:
    query = (
        f"gpu_ram>={min_vram_gb} num_gpus=1 disk_space>={disk_gb} "
        f"inet_down>=600 cuda_vers>=12.8 reliability>=0.985 rentable=true dph<={max_dph}"
    )
    res = subprocess.run([VAST_BIN, "search", "offers", query, "-o", "dph", "--raw"], capture_output=True, text=True, timeout=60, check=True)
    rows = json.loads(res.stdout)
    filtered = []
    for r in rows:
        if r.get("cpu_arch") != "amd64":
            continue
        if r.get("gpu_name") in EXCLUDED_GPUS:
            continue
        loc = str(r.get("geolocation") or "")
        if any(c in loc for c in EXCLUDED_COUNTRIES):
            continue
        filtered.append(r)
    return filtered


def parse_ssh_url(instance_id: int) -> tuple[str, int] | None:
    res = subprocess.run([VAST_BIN, "ssh-url", str(instance_id)], capture_output=True, text=True, timeout=30)
    if res.returncode != 0:
        return None
    txt = res.stdout.strip()
    if not txt.startswith("ssh://"):
        return None
    u = urllib.parse.urlparse(txt)
    if not u.hostname or not u.port:
        return None
    return u.hostname, int(u.port)


def wait_instance_ssh(instance_id: int, key_path: str, timeout_s: int = 300) -> tuple[str, int]:
    t0 = time.monotonic()
    last_status = ""
    while time.monotonic() - t0 < timeout_s:
        res = subprocess.run([VAST_BIN, "show", "instance", str(instance_id), "--raw"], capture_output=True, text=True, timeout=30)
        if res.returncode == 0 and res.stdout.strip():
            try:
                info = json.loads(res.stdout)
                if isinstance(info, list) and info:
                    info = info[0]
                st = str(info.get("actual_status") or info.get("cur_state") or "")
                if st != last_status:
                    print(f"    [instance {instance_id}] status={st}", flush=True)
                    last_status = st
                if st == "running":
                    ep = parse_ssh_url(instance_id)
                    if ep:
                        host, port = ep
                        pr = subprocess.run(
                            ssh_base(host, port, key_path) + ["nvidia-smi --query-gpu=name,memory.total --format=csv,noheader && df -h /"],
                            capture_output=True,
                            text=True,
                            timeout=30,
                        )
                        if pr.returncode == 0:
                            print(f">>> Connected vast.ai {instance_id} ({host}:{port}):\n{pr.stdout.strip()}", flush=True)
                            return host, port
            except Exception:
                pass
        time.sleep(6)
    raise RuntimeError(f"Timed out waiting for SSH on vast.ai instance {instance_id}")


def create_and_connect(offers: list[dict], disk_gb: int, image: str, key_path: str, label: str) -> tuple[int, str, int]:
    for off in offers[:5]:
        oid = int(off["id"])
        print(
            f">>> Creating vast.ai instance from offer {oid}: {off['gpu_name']} "
            f"{off['gpu_ram']/1024:.0f}G ${off['dph_total']:.3f}/hr {off['inet_down']:.0f}Mbps ({off.get('geolocation')})",
            flush=True,
        )
        res = subprocess.run(
            [
                VAST_BIN, "create", "instance", str(oid),
                "--image", image,
                "--disk", str(disk_gb),
                "--ssh", "--direct", "--cancel-unavail",
                "--label", label,
                "--raw",
            ],
            capture_output=True,
            text=True,
            timeout=60,
        )
        if res.returncode != 0:
            print(f"    create failed: {(res.stderr or res.stdout).strip()[-240:]}", flush=True)
            continue
        try:
            payload = json.loads(res.stdout)
            inst_id = int(payload["new_contract"])
        except Exception as exc:
            print(f"    unexpected create output: {res.stdout[:240]} ({exc})", flush=True)
            continue
        try:
            host, port = wait_instance_ssh(inst_id, key_path, timeout_s=240)
            return inst_id, host, port
        except Exception as exc:
            print(f"    boot/SSH failed for instance {inst_id}: {exc}; destroying ...", flush=True)
            subprocess.run([VAST_BIN, "destroy", "instance", "-y", str(inst_id)], capture_output=True, text=True, timeout=60)
    raise RuntimeError("Could not provision a reachable vast.ai GPU instance")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--spec", type=Path, required=True)
    ap.add_argument("--public-out", type=Path, required=True)
    ap.add_argument("--private-out", type=Path, required=True)
    ap.add_argument("--min-vram-gb", type=int, default=30)
    ap.add_argument("--disk-gb", type=int, default=65)
    ap.add_argument("--max-dph", type=float, default=0.50)
    ap.add_argument("--offer-id", type=int, default=0)
    ap.add_argument("--instance-id", type=int, default=0)
    ap.add_argument("--keep-instance", action="store_true")
    ap.add_argument("--resume", action="store_true")
    ap.add_argument("--image", default="nvidia/cuda:12.8.1-runtime-ubuntu24.04")
    ap.add_argument("--ssh-key", default=DEFAULT_SSH_KEY)
    ap.add_argument("--label", default="lokalbot-modeleval")
    ap.add_argument("--port", type=int, default=18090)
    ap.add_argument("--workers", type=int, default=4)
    ap.add_argument("--notes-replay", type=Path, default=run_notes.DEFAULT_NOTES_REPLAY)
    ap.add_argument("--audit-dir", type=Path, default=run_notes.DEFAULT_FT_AUDIT)
    args = ap.parse_args()

    spec = json.loads(args.spec.read_text(encoding="utf-8"))
    llama_tag = spec.get("llama_tag") or run_colab.default_llama_build()
    models = spec["models"]
    assert models, "Spec must contain at least one model"
    assert args.notes_replay.exists(), f"Missing notes_replay binary: {args.notes_replay}"

    args.public_out.mkdir(parents=True, exist_ok=True)
    args.private_out.mkdir(parents=True, exist_ok=True)

    needed_private = sorted({
        s for m in models for s in m.get("notes_suites", []) if s != "golden6"
    })
    for s in needed_private:
        run_notes.verify_and_load_manifest(args.audit_dir, s)

    bundle_path = args.private_out / "modeleval_public_bundle.tar.gz"
    run_colab.build_public_bundle(bundle_path)
    print(f">>> Built bundle ({bundle_path.stat().st_size // 1024} KiB); pinned llama.cpp={llama_tag}", flush=True)

    llama_bin_url = f"https://github.com/ggml-org/llama.cpp/releases/download/{llama_tag}/llama-{llama_tag}-bin-ubuntu-cuda-12.8-x64.tar.gz"
    llama_cudart_url = f"https://github.com/ggml-org/llama.cpp/releases/download/{llama_tag}/cudart-llama-{llama_tag}-bin-ubuntu-cuda-12.8-x64.tar.gz"

    t0 = time.monotonic()
    inst_id: int | None = args.instance_id or None
    owned_instance = not bool(args.instance_id)
    tunnel_proc = None

    def handle_sig(signum, _frame):
        raise SystemExit(128 + signum)

    signal.signal(signal.SIGTERM, handle_sig)
    signal.signal(signal.SIGINT, handle_sig)

    try:
        if inst_id:
            host, port = wait_instance_ssh(inst_id, args.ssh_key, timeout_s=120)
        else:
            if args.offer_id:
                offers = [{"id": args.offer_id, "gpu_name": "selected", "gpu_ram": args.min_vram_gb * 1024, "dph_total": 0.0, "inet_down": 0.0, "geolocation": "manual"}]
            else:
                offers = search_offers(args.min_vram_gb, args.disk_gb, args.max_dph)
                if not offers:
                    raise RuntimeError("No matching vast.ai GPU offers found")
            inst_id, host, port = create_and_connect(offers, args.disk_gb, args.image, args.ssh_key, args.label)

        def remote_cmd(cmd: str) -> list[str]:
            return ssh_base(host, port, args.ssh_key) + [cmd]

        bootstrap_sh = (
            "set -e; "
            "if ! command -v python3 >/dev/null || ! command -v curl >/dev/null || ! command -v pkill >/dev/null || ! ldconfig -p | grep -q libgomp.so.1; then "
            "export DEBIAN_FRONTEND=noninteractive; apt-get update -qq && apt-get install -y -qq python3 curl ca-certificates procps libgomp1 >/dev/null; "
            "fi; mkdir -p /root/eval/bench /root/eval/llama /root/eval/models; echo BOOTSTRAP_OK"
        )
        print(">>> Bootstrapping remote environment ...", flush=True)
        run_colab.run_retry(remote_cmd(bootstrap_sh), timeout=240)

        run_colab.run_retry(
            scp_base(port, args.ssh_key) + [str(bundle_path), f"root@{host}:/root/eval/bundle.tar.gz"],
            timeout=180,
        )

        init_py = f"""
import os, subprocess, tarfile
from pathlib import Path
with tarfile.open("/root/eval/bundle.tar.gz", "r:gz") as tf:
    tf.extractall("/root/eval/bench")
if not (Path("/root/eval/llama_env.sh").exists() and list(Path("/root/eval/llama").rglob("llama-server"))):
    subprocess.run("curl -fL --retry 5 --retry-delay 2 -o /root/eval/llama.tar.gz '{llama_bin_url}'", shell=True, check=True)
    subprocess.run("curl -fL --retry 5 --retry-delay 2 -o /root/eval/cudart.tar.gz '{llama_cudart_url}'", shell=True, check=True)
    subprocess.run("tar -xzf /root/eval/llama.tar.gz -C /root/eval/llama && tar -xzf /root/eval/cudart.tar.gz -C /root/eval/llama && rm -f /root/eval/llama.tar.gz /root/eval/cudart.tar.gz", shell=True, check=True)
    llama_dir = next(Path("/root/eval/llama").rglob("llama-server")).parent
    so_dirs = sorted({{str(p.parent) for p in Path("/root/eval/llama").rglob("*.so*")}})
    ld_path = ":".join(so_dirs + ([os.environ["LD_LIBRARY_PATH"]] if os.environ.get("LD_LIBRARY_PATH") else []))
    Path("/root/eval/llama_env.sh").write_text(f'export LLAMA_DIR="{{llama_dir}}"\\nexport LD_LIBRARY_PATH="{{ld_path}}"\\n', encoding="utf-8")
    subprocess.run(f'chmod +x "{{llama_dir}}"/llama-*', shell=True, check=True)
print("INIT_OK", Path("/root/eval/llama_env.sh").read_text(encoding="utf-8").splitlines()[0], flush=True)
"""
        print(f">>> Installing llama.cpp {llama_tag} CUDA binaries on vast.ai ...", flush=True)
        init_res = run_colab.run_retry(remote_cmd("python3 -u -"), input_text=init_py, timeout=360)
        print(f"    {init_res.stdout.strip()}", flush=True)

        for idx, mcfg in enumerate(models, 1):
            label = mcfg["label"]
            model_id = mcfg.get("model_id", label)
            gguf_files = mcfg.get("gguf_files") or [{
                "filename": mcfg["gguf_filename"],
                "url": mcfg["gguf_url"],
                "sha256": mcfg.get("gguf_sha256", ""),
            }]
            gguf_file = gguf_files[0]["filename"]
            gguf_sha = gguf_files[0].get("sha256", "")
            extra_shards_remote = [
                {"path": f"/root/eval/models/{f['filename']}", "sha256": f.get("sha256", "")}
                for f in gguf_files[1:]
            ]
            srv_extra = mcfg.get("server_extra_args", "")
            extra_body = mcfg.get("extra_body", {})
            pub_suites = mcfg.get("public_suites", ["compat", "sparkx26", "memory120", "daydigest", "ask_agent"])
            notes_suites = mcfg.get("notes_suites", ["golden6", "private28"])
            default_levels = mcfg.get("reasoning_levels", ["low", "medium", "high"])
            pub_reasoning_levels = mcfg.get("public_reasoning_levels", default_levels)
            reasoning_levels = mcfg.get("notes_reasoning_levels", default_levels)
            notes_overrides = mcfg.get("notes_overrides", {})
            dd_runs = int(mcfg.get("daydigest_runs", 5))
            model_workers = int(mcfg.get("parallel", args.workers))
            ctx_per_slot = int(mcfg.get("ctx_per_slot", 32768))
            ctx_total = ctx_per_slot * model_workers

            print(f"\n================ [{idx}/{len(models)}] MODEL: {label} ================", flush=True)
            pub_dir = args.public_out / label
            priv_dir = args.private_out / label
            pub_dir.mkdir(parents=True, exist_ok=True)
            priv_dir.mkdir(parents=True, exist_ok=True)

            skip_public = args.resume and (pub_dir / "public_overview.json").exists()
            if skip_public:
                print(f">>> Resuming {label}: public suites already complete in {pub_dir}", flush=True)
                ensure_py = f"""
import subprocess
from pathlib import Path
for _f in {gguf_files!r}:
    mp = Path("/root/eval/models") / _f["filename"]
    if not mp.exists():
        subprocess.run("curl -fL --retry 5 --retry-delay 3 -C - -o '" + str(mp) + "' '" + _f["url"] + "'", shell=True, check=True)
    print("MODEL_READY", mp.name, mp.stat().st_size, flush=True)
"""
                run_colab.run_retry(remote_cmd("python3 -u -"), input_text=ensure_py, timeout=900)
            else:
                stage_py = f"""
import json, os, subprocess, sys, tarfile
from pathlib import Path

log = open("/root/eval/run_{label}.log", "w", encoding="utf-8")
try:
    env_lines = Path("/root/eval/llama_env.sh").read_text(encoding="utf-8").splitlines()
    env = os.environ.copy()
    llama_dir = ""
    for ln in env_lines:
        if ln.startswith("export LLAMA_DIR="):
            llama_dir = ln.split("=", 1)[1].strip('"')
        elif ln.startswith("export LD_LIBRARY_PATH="):
            env["LD_LIBRARY_PATH"] = ln.split("=", 1)[1].strip('"')
    for _f in {gguf_files!r}:
        mp = Path("/root/eval/models") / _f["filename"]
        if not mp.exists():
            log.write(f">>> Downloading {{_f['filename']}} ...\\n")
            log.flush()
            p = subprocess.run(f"curl -fL --retry 5 --retry-delay 3 -C - -o '{{mp}}' '{{_f['url']}}'", shell=True, stdout=log, stderr=subprocess.STDOUT)
            if p.returncode != 0:
                raise RuntimeError(f"download failed for {{_f['filename']}} ({{p.returncode}})")
    model_path = Path("/root/eval/models/{gguf_file}")
    out_dir = Path("/root/eval/out_{label}")
    out_dir.mkdir(parents=True, exist_ok=True)
    pub_suites = {pub_suites!r}
    if pub_suites:
        cmd = [
            "python3", "-u", "/root/eval/bench/run_public.py",
            "--llama-dir", llama_dir,
            "--model", str(model_path),
            "--model-name", {label!r},
            "--expected-sha256", {gguf_sha!r},
            "--extra-shards-json", {json.dumps(extra_shards_remote)!r},
            "--bench-root", "/root/eval/bench",
            "--out", str(out_dir),
            "--port", "{args.port}",
            "--ctx", "{ctx_total}",
            "--parallel", "{model_workers}",
            "--server-extra-args", {srv_extra!r},
            "--extra-body-json", {json.dumps(extra_body)!r},
            "--daydigest-runs", "{dd_runs}",
            "--reasoning-levels", *{pub_reasoning_levels!r},
            "--suites", *pub_suites,
        ]
        p = subprocess.run(cmd, env=env, stdout=log, stderr=subprocess.STDOUT)
        if p.returncode != 0:
            raise RuntimeError(f"run_public failed ({{p.returncode}})")
    with tarfile.open("/root/eval/out_{label}.tar.gz", "w:gz") as tf:
        tf.add(out_dir, arcname="{label}")
    Path("/root/eval/DONE_{label}").write_text("ok\\n", encoding="utf-8")
except Exception as e:
    log.write(f"\\nFATAL: {{e}}\\n")
    log.flush()
    Path("/root/eval/FAIL_{label}").write_text(str(e) + "\\n", encoding="utf-8")
    sys.exit(1)
finally:
    log.close()
"""
                launcher = f"""
import subprocess
from pathlib import Path
for _m in ("/root/eval/DONE_{label}", "/root/eval/FAIL_{label}"):
    Path(_m).unlink(missing_ok=True)
Path("/root/eval/stage_{label}.py").write_text({stage_py!r}, encoding="utf-8")
subprocess.Popen(["python3", "-u", "/root/eval/stage_{label}.py"], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, close_fds=True, start_new_session=True)
print("LAUNCHED", flush=True)
"""
                run_colab.run_retry(remote_cmd("python3 -u -"), input_text=launcher, timeout=90)
                while True:
                    time.sleep(20)
                    chk = run_colab.run_retry(
                        remote_cmd(
                            f"if [ -f /root/eval/DONE_{label} ]; then echo DONE; "
                            f"elif [ -f /root/eval/FAIL_{label} ]; then echo FAIL; cat /root/eval/FAIL_{label}; tail -n 30 /root/eval/run_{label}.log; "
                            f"else echo RUNNING; tail -n 5 /root/eval/run_{label}.log 2>/dev/null || true; fi"
                        ),
                        timeout=60,
                    )
                    lines = chk.stdout.strip().splitlines()
                    first = lines[0] if lines else ""
                    print(f"  [{label} public | {(time.monotonic()-t0)/60:.1f}m] {first}", flush=True)
                    for ln in lines[1:]:
                        if ln.strip():
                            print(f"    {ln[:160]}", flush=True)
                    if first == "DONE":
                        break
                    if first == "FAIL":
                        raise RuntimeError(f"Public stage failed for {label}:\n{chk.stdout}")

                tar_local = priv_dir / f"public_{label}.tar.gz"
                run_colab.run_retry(
                    scp_base(port, args.ssh_key) + [f"root@{host}:/root/eval/out_{label}.tar.gz", str(tar_local)],
                    timeout=180,
                )
                with tarfile.open(tar_local, "r:gz") as tf:
                    tf.extractall(args.public_out, filter="data")

            if notes_suites:
                token = secrets.token_hex(16)
                srv_extra_list = srv_extra.split() if srv_extra.strip() else []
                start_srv_py = f"""
import json, os, subprocess, time, urllib.request
from pathlib import Path
env_lines = Path("/root/eval/llama_env.sh").read_text(encoding="utf-8").splitlines()
env = os.environ.copy()
llama_dir = ""
for ln in env_lines:
    if ln.startswith("export LLAMA_DIR="):
        llama_dir = ln.split("=", 1)[1].strip('"')
    elif ln.startswith("export LD_LIBRARY_PATH="):
        env["LD_LIBRARY_PATH"] = ln.split("=", 1)[1].strip('"')
subprocess.run(["pkill", "-f", "llama-server.*--port {args.port}"], check=False)
time.sleep(1.0)
lf = open("/tmp/llama_notes_{label}.log", "wb")
cmd = [
    f"{{llama_dir}}/llama-server",
    "-m", "/root/eval/models/{gguf_file}",
    "-a", {label!r},
    "--host", "127.0.0.1", "--port", "{args.port}",
    "-c", "{ctx_total}", "-ngl", "99", "-fa", "on",
    "--jinja", "--no-webui", "--parallel", "{model_workers}",
    "--reasoning", "auto", "--api-key", {token!r},
] + {srv_extra_list!r}
subprocess.Popen(cmd, env=env, stdin=subprocess.DEVNULL, stdout=lf, stderr=subprocess.STDOUT, close_fds=True, start_new_session=True)
lf.close()
headers = {{"Authorization": "Bearer " + {token!r}}}
ready = False
for _ in range(180):
    try:
        req = urllib.request.Request("http://127.0.0.1:{args.port}/health", headers=headers)
        with urllib.request.urlopen(req, timeout=2) as r:
            if json.load(r).get("status") == "ok":
                ready = True
                break
    except Exception:
        time.sleep(1)
if not ready:
    raise RuntimeError(open("/tmp/llama_notes_{label}.log", errors="replace").read()[-2000:])
print("SERVER_OK", flush=True)
"""
                run_colab.run_retry(remote_cmd("python3 -u -"), input_text=start_srv_py, timeout=240)

                tunnel_cmd = [
                    "ssh", "-N",
                    "-i", args.ssh_key,
                    "-o", "IdentitiesOnly=yes",
                    "-o", "StrictHostKeyChecking=no",
                    "-o", "UserKnownHostsFile=/dev/null",
                    "-o", "LogLevel=ERROR",
                    "-o", "ServerAliveInterval=15",
                    "-o", "ExitOnForwardFailure=yes",
                    "-L", f"127.0.0.1:{args.port}:127.0.0.1:{args.port}",
                    "-p", str(port),
                    f"root@{host}",
                ]
                tunnel_lock = threading.Lock()
                auth_headers = {"Authorization": f"Bearer {token}"}
                endpoint = f"http://127.0.0.1:{args.port}"

                def ensure_tunnel():
                    nonlocal tunnel_proc
                    with tunnel_lock:
                        if tunnel_proc is not None and tunnel_proc.poll() is None:
                            try:
                                req = urllib.request.Request(f"{endpoint}/health", headers=auth_headers)
                                with urllib.request.urlopen(req, timeout=3) as r:
                                    if json.load(r).get("status") == "ok":
                                        return
                            except Exception:
                                pass
                            tunnel_proc.terminate()
                            try:
                                tunnel_proc.wait(timeout=3)
                            except Exception:
                                tunnel_proc.kill()
                        for att in range(1, 6):
                            tunnel_proc = subprocess.Popen(tunnel_cmd, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
                            if run_colab.wait_health(endpoint, auth_headers, timeout=30):
                                return
                            tunnel_proc.kill()
                            time.sleep(att * 3)
                        raise RuntimeError(f"Tunnel health timeout for {label}")

                ensure_tunnel()
                print(f">>> Direct SSH tunnel live at {endpoint} (workers={model_workers})", flush=True)

                golden_rubric = json.loads((HERE / "suites/golden6_rubric.json").read_text(encoding="utf-8"))
                manifests = {s: run_notes.verify_and_load_manifest(args.audit_dir, s) for s in notes_suites if s != "golden6"}
                notes_overview = {}
                for level in reasoning_levels:
                    lkey = f"reasoning_{level}"
                    notes_overview[lkey] = {}
                    for suite in notes_suites:
                        if suite == "golden6":
                            gdir = pub_dir / f"golden6_{level}"
                            rows, psum = run_notes.run_suite(
                                notes_replay_bin=args.notes_replay,
                                suite_name="golden6",
                                items=list(run_notes.GOLDEN_FIXTURES.items()),
                                upstream_endpoint=endpoint,
                                token=token,
                                out_dir=gdir,
                                model_id=model_id,
                                reasoning_level=level,
                                workers=min(model_workers, 3),
                                overrides=notes_overrides,
                                ensure_endpoint=ensure_tunnel,
                            )
                            rsc = run_notes.scoring.score_golden6_rubric(gdir, golden_rubric)
                            rsc["proxy"] = psum
                            rsc["total_raw_actions"] = sum(r["metrics"]["raw_actions"] for r in rows)
                            rsc["total_actions"] = sum(r["actions_count"] for r in rows)
                            rsc["total_rejections"] = sum(r["metrics"]["total_rejections"] for r in rows)
                            run_colab.save_json(gdir / "rubric_scored.json", rsc)
                            for cdir in gdir.glob("*/checkpoints-*"):
                                shutil.rmtree(cdir, ignore_errors=True)
                            notes_overview[lkey]["golden6"] = rsc
                        else:
                            manifest = manifests[suite]
                            pdir = priv_dir / f"{suite}_{level}"
                            items = [(m["eval_id"], Path(m["folder"]) / "transcript.json") for m in manifest]
                            _, psum = run_notes.run_suite(
                                notes_replay_bin=args.notes_replay,
                                suite_name=suite,
                                items=items,
                                upstream_endpoint=endpoint,
                                token=token,
                                out_dir=pdir,
                                model_id=model_id,
                                reasoning_level=level,
                                workers=model_workers,
                                overrides=notes_overrides,
                                ensure_endpoint=ensure_tunnel,
                            )
                            scored, bmp = run_notes.scoring.score_notes_suite_with_metrics(pdir, manifest)
                            scored["proxy"] = psum
                            run_colab.save_json(pdir / f"{suite}_scored.json", scored)
                            run_colab.save_json(pdir / f"{suite}_ref_hits.json", bmp)
                            run_colab.save_json(pub_dir / f"{suite}_{level}_aggregate_scored.json", scored)
                            notes_overview[lkey][suite] = scored
                run_colab.save_json(pub_dir / "notes_overview.json", notes_overview)

                if tunnel_proc is not None:
                    tunnel_proc.terminate()
                    try:
                        tunnel_proc.wait(timeout=5)
                    except Exception:
                        tunnel_proc.kill()
                    tunnel_proc = None
                shard_names = [f["filename"] for f in gguf_files]
                cleanup_py = (
                    "import subprocess\nfrom pathlib import Path\n"
                    f"subprocess.run(['pkill', '-f', 'llama-server.*--port {args.port}'], check=False)\n"
                    f"for _fn in {shard_names!r}:\n"
                    "    (Path('/root/eval/models') / _fn).unlink(missing_ok=True)\n"
                    "print('CLEANED')\n"
                )
                run_colab.run_retry(remote_cmd("python3 -u -"), input_text=cleanup_py, timeout=60)
    finally:
        if tunnel_proc is not None:
            tunnel_proc.terminate()
            try:
                tunnel_proc.wait(timeout=5)
            except Exception:
                tunnel_proc.kill()
        if inst_id and owned_instance and not args.keep_instance:
            print(f">>> Destroying vast.ai instance {inst_id} ...", flush=True)
            subprocess.run([VAST_BIN, "destroy", "instance", "-y", str(inst_id)], check=False)
            time.sleep(3)
        print(">>> Verifying vast.ai instances (expect 0) ...", flush=True)
        subprocess.run([VAST_BIN, "show", "instances"], check=False)

    print(f"=== MODELEVAL VAST RUN DONE in {(time.monotonic()-t0)/60:.1f} min ===", flush=True)


if __name__ == "__main__":
    main()
