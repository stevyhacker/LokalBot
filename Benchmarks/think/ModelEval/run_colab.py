#!/usr/bin/env python3
from __future__ import annotations

import argparse
import base64
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import re
import secrets
import shutil
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
import urllib.request

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
sys.path.insert(0, str(HERE))
import run_notes

COLAB_BIN = str(Path.home() / ".local/bin/colab")
RUNTIME_RS = REPO / "LinuxWindows/crates/lokalbot-ai/src/runtime.rs"


def default_llama_build() -> str:
    txt = RUNTIME_RS.read_text(encoding="utf-8")
    m = re.search(r'pub const LLAMA_BUILD: &str = "([^"]+)";', txt)
    if not m:
        raise RuntimeError(f"Could not read LLAMA_BUILD from {RUNTIME_RS}")
    return m.group(1)


def read_swift_triple_string(path: Path, symbol: str) -> str:
    text = path.read_text(encoding="utf-8")
    pattern = rf"static let {re.escape(symbol)} = \"\"\"\n(.*?)\n\s*\"\"\""
    m = re.search(pattern, text, re.S)
    if not m:
        raise RuntimeError(f"Could not extract {symbol} from {path}")
    raw = m.group(1)
    lines = raw.splitlines()
    indent = min((len(l) - len(l.lstrip(" ")) for l in lines if l.strip()), default=0)
    joined = "\n".join(l[indent:] if len(l) >= indent else l for l in lines)
    return re.sub(r"\\\n", "", joined)


def save_json(path: Path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(data, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")


def colab_exec_cmd(session: str, timeout_s: int = 900) -> list[str]:
    return [COLAB_BIN, "exec", "-s", session, "--timeout", str(timeout_s)]


def run_retry(cmd: list[str], *, input_text: str | None = None, timeout: int = 300, attempts: int = 6, sleep_s: float = 4.0) -> subprocess.CompletedProcess:
    last_err = ""
    for att in range(1, attempts + 1):
        try:
            res = subprocess.run(cmd, input=input_text, capture_output=True, text=True, timeout=timeout)
            if res.returncode == 0:
                return res
            last_err = (res.stderr or res.stdout or "").strip()[-600:]
        except subprocess.TimeoutExpired as exc:
            last_err = f"timeout after {timeout}s: {exc}"
        if att < attempts:
            print(f"    [retry {att}/{attempts}] {last_err[:240]}", flush=True)
            time.sleep(sleep_s * att)
    raise RuntimeError(f"Command failed after {attempts} attempts: {' '.join(cmd[:6])}\n{last_err}")


class ColabExecBridge:
    def __init__(self, session: str, remote_port: int):
        self.session = session
        self.remote_port = remote_port
        self._exec_lock = threading.Lock()
        self._pending_lock = threading.Lock()
        self._pending: dict[str, dict] = {}
        self._stop_event = threading.Event()
        self._installed = False
        outer = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *args):
                pass

            def _forward(self, method: str):
                length = int(self.headers.get("Content-Length") or 0)
                raw_body = self.rfile.read(length) if length else b""
                fwd_headers = {
                    k: v
                    for k, v in self.headers.items()
                    if k.lower() in ("authorization", "content-type", "accept")
                }
                req_obj = {
                    "method": method,
                    "path": self.path,
                    "headers": fwd_headers,
                    "body_b64": base64.b64encode(raw_body).decode("ascii"),
                }
                payload_b64 = base64.b64encode(json.dumps(req_obj).encode("utf-8")).decode("ascii")
                is_chat = self.path.endswith("/chat/completions")
                req_timeout = 900 if is_chat else 30
                jid = secrets.token_hex(8)
                submit_code = (
                    f"_lb_submit({jid!r}, {payload_b64!r}, {outer.remote_port}, {req_timeout})\n"
                    "print('<<BRIDGE_SUBMIT_OK>>', flush=True)\n"
                )
                status = 502
                ctype = "application/json"
                data = b'{"error": {"message": "ColabExecBridge submit failed"}}'
                if not outer._installed:
                    outer._install_remote()
                sub_out = outer._run_exec(submit_code, timeout=45)
                if sub_out and "<<BRIDGE_SUBMIT_OK>>" in sub_out:
                    ev = threading.Event()
                    entry: dict = {"event": ev, "result": None}
                    with outer._pending_lock:
                        outer._pending[jid] = entry
                    if ev.wait(timeout=req_timeout + 90):
                        parsed = entry["result"] or {}
                        status = int(parsed.get("status", 502))
                        ctype = parsed.get("content_type") or "application/json"
                        b64 = parsed.get("body_b64")
                        data = base64.b64decode(b64) if b64 is not None else b'{"error": {"message": "Empty bridge response"}}'
                    else:
                        with outer._pending_lock:
                            outer._pending.pop(jid, None)
                        status = 504
                        data = json.dumps({"error": {"message": f"ColabExecBridge timeout after {req_timeout + 90}s"}}).encode("utf-8")
                try:
                    self.send_response(status)
                    self.send_header("Content-Type", ctype)
                    self.send_header("Content-Length", str(len(data)))
                    self.end_headers()
                    self.wfile.write(data)
                except (BrokenPipeError, ConnectionResetError):
                    pass

            def do_GET(self):
                self._forward("GET")

            def do_POST(self):
                self._forward("POST")

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.port = self.server.server_address[1]
        self._thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self._poller = threading.Thread(target=self._poll_loop, daemon=True)

    def _run_exec(self, code: str, timeout: int = 45) -> str | None:
        with self._exec_lock:
            for att in range(1, 5):
                try:
                    res = subprocess.run(
                        colab_exec_cmd(self.session, timeout),
                        input=code,
                        capture_output=True,
                        text=True,
                        timeout=timeout + 15,
                    )
                    if res.returncode == 0:
                        return res.stdout
                except Exception:
                    pass
                if att < 4:
                    time.sleep(1.5 * att)
        return None

    def _install_remote(self):
        init_code = (
            "import base64, json, threading, urllib.error, urllib.request\n"
            "_LB_JOBS = {}\n"
            "_LB_LOCK = threading.Lock()\n"
            "def _lb_worker(jid, r, port, req_timeout):\n"
            "    req = urllib.request.Request(\n"
            "        f'http://127.0.0.1:{port}' + r['path'],\n"
            "        data=(base64.b64decode(r['body_b64']) if r['body_b64'] else None),\n"
            "        method=r['method'],\n"
            "        headers=r['headers'],\n"
            "    )\n"
            "    try:\n"
            "        with urllib.request.urlopen(req, timeout=req_timeout) as resp:\n"
            "            out = {\n"
            "                'status': resp.status,\n"
            "                'content_type': resp.headers.get('Content-Type', 'application/json'),\n"
            "                'body_b64': base64.b64encode(resp.read()).decode('ascii'),\n"
            "            }\n"
            "    except urllib.error.HTTPError as err:\n"
            "        out = {\n"
            "            'status': err.code,\n"
            "            'content_type': err.headers.get('Content-Type', 'application/json'),\n"
            "            'body_b64': base64.b64encode(err.read()).decode('ascii'),\n"
            "        }\n"
            "    except Exception as exc:\n"
            "        out = {\n"
            "            'status': 502,\n"
            "            'content_type': 'application/json',\n"
            "            'body_b64': base64.b64encode(json.dumps({'error': {'message': str(exc)}}).encode('utf-8')).decode('ascii'),\n"
            "        }\n"
            "    with _LB_LOCK:\n"
            "        _LB_JOBS[jid] = out\n"
            "def _lb_submit(jid, payload_b64, port, req_timeout):\n"
            "    r = json.loads(base64.b64decode(payload_b64).decode('utf-8'))\n"
            "    with _LB_LOCK:\n"
            "        _LB_JOBS[jid] = None\n"
            "    threading.Thread(target=_lb_worker, args=(jid, r, port, req_timeout), daemon=True).start()\n"
            "def _lb_poll(jids):\n"
            "    done = {}\n"
            "    missing = []\n"
            "    with _LB_LOCK:\n"
            "        for jid in jids:\n"
            "            if jid not in _LB_JOBS:\n"
            "                missing.append(jid)\n"
            "            elif _LB_JOBS[jid] is not None:\n"
            "                done[jid] = _LB_JOBS.pop(jid)\n"
            "    return {'done': done, 'missing': missing}\n"
            "print('<<BRIDGE_INIT_OK>>', flush=True)\n"
        )
        out = self._run_exec(init_code, timeout=45)
        if out and "<<BRIDGE_INIT_OK>>" in out:
            self._installed = True

    def _poll_loop(self):
        while not self._stop_event.wait(1.5):
            with self._pending_lock:
                jids = list(self._pending.keys())
            if not jids:
                continue
            poll_code = (
                "import base64, json\n"
                f"_jids = {jids!r}\n"
                "_res = _lb_poll(_jids) if '_lb_poll' in globals() else {'done': {}, 'missing': _jids}\n"
                "print('<<BRIDGE_POLL>>' + base64.b64encode(json.dumps(_res).encode('utf-8')).decode('ascii') + '<</BRIDGE_POLL>>', flush=True)\n"
            )
            out = self._run_exec(poll_code, timeout=45)
            if not out:
                continue
            m = re.search(r"<<BRIDGE_POLL>>([A-Za-z0-9+/=]+)<</BRIDGE_POLL>>", out)
            if not m:
                continue
            try:
                parsed = json.loads(base64.b64decode(m.group(1)).decode("utf-8"))
            except Exception:
                continue
            done = parsed.get("done") or {}
            missing = parsed.get("missing") or []
            if done or missing:
                with self._pending_lock:
                    for jid, res in done.items():
                        entry = self._pending.pop(jid, None)
                        if entry is not None:
                            entry["result"] = res
                            entry["event"].set()
                    for jid in missing:
                        entry = self._pending.pop(jid, None)
                        if entry is not None:
                            entry["result"] = {
                                "status": 502,
                                "content_type": "application/json",
                                "body_b64": base64.b64encode(b'{"error": {"message": "ColabExecBridge job missing"}}').decode("ascii"),
                            }
                            entry["event"].set()

    @property
    def endpoint(self) -> str:
        return f"http://127.0.0.1:{self.port}"

    def start(self):
        self._install_remote()
        self._poller.start()
        self._thread.start()
        return self

    def stop(self):
        self._stop_event.set()
        self.server.shutdown()
        self.server.server_close()


def build_public_bundle(bundle_path: Path):
    prompts_swift = REPO / "LokalBot/Services/Notes/PromptTemplates.swift"
    dd_prompts = {
        "dayDigestFocusSystem": read_swift_triple_string(prompts_swift, "dayDigestFocusSystem"),
        "dayDigestSystem": read_swift_triple_string(prompts_swift, "dayDigestSystem"),
        "dayDigestFallbackSystem": read_swift_triple_string(prompts_swift, "dayDigestFallbackSystem"),
    }
    with tempfile.TemporaryDirectory(prefix="modeleval-bundle-") as tmp:
        root = Path(tmp)
        (root / "spark/fixtures").mkdir(parents=True)
        (root / "memory").mkdir(parents=True)
        (root / "daydigest").mkdir(parents=True)
        (root / "suites").mkdir(parents=True)

        sp = REPO / "Benchmarks/think/SparkX26/2026-10-20"
        shutil.copy2(sp / "cases.json", root / "spark/cases.json")
        shutil.copy2(sp / "fixtures/tools.json", root / "spark/fixtures/tools.json")

        mem = REPO / "Benchmarks/think/MemoryRetention/2026-10-23"
        for fn in ("prompts.json", "cases.json", "schema.json", "score.py"):
            shutil.copy2(mem / fn, root / "memory" / fn)

        dd = REPO / "Benchmarks/think/DayDigest"
        shutil.copy2(dd / "cases.json", root / "daydigest/cases.json")
        shutil.copy2(dd / "score.py", root / "daydigest/score.py")
        save_json(root / "daydigest/prompts.json", dd_prompts)

        for fn in ("ask_agent.json", "daydigest_rubric.json", "golden6_rubric.json"):
            shutil.copy2(HERE / "suites" / fn, root / "suites" / fn)

        shutil.copy2(HERE / "scoring.py", root / "scoring.py")
        shutil.copy2(HERE / "run_public.py", root / "run_public.py")

        with tarfile.open(bundle_path, "w:gz") as tf:
            for item in root.iterdir():
                tf.add(item, arcname=item.name)


def wait_health(endpoint: str, headers: dict, timeout: int = 45) -> bool:
    t0 = time.monotonic()
    while time.monotonic() - t0 < timeout:
        try:
            req = urllib.request.Request(f"{endpoint.rstrip('/')}/health", headers=headers)
            with urllib.request.urlopen(req, timeout=15) as r:
                if json.load(r).get("status") == "ok":
                    return True
        except Exception:
            time.sleep(1)
    return False


def gguf_file_identity(entry: dict) -> tuple[str, str, str]:
    return (
        entry["filename"],
        entry.get("url", ""),
        entry.get("sha256", "").lower(),
    )


def files_to_remove_after_model(current_files: list[dict], remaining_models: list[dict]) -> list[str]:
    future_identities = {
        gguf_file_identity(f)
        for later in remaining_models
        for f in (
            later.get("gguf_files")
            or [{
                "filename": later["gguf_filename"],
                "url": later.get("gguf_url", ""),
                "sha256": later.get("gguf_sha256", ""),
            }]
        )
    }
    return [f["filename"] for f in current_files if gguf_file_identity(f) not in future_identities]


def remote_ensure_ggufs_snippet(gguf_files: list[dict], log_expr: str = "sys.stdout") -> str:
    return f"""
def _sha256_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as _rf:
        for _chunk in iter(lambda: _rf.read(8 * 1024 * 1024), b""):
            h.update(_chunk)
    return h.hexdigest().lower()

for _f in {gguf_files!r}:
    mp = Path("/content/models") / _f["filename"]
    expected_sha = (_f.get("sha256") or "").strip().lower()
    if mp.exists() and expected_sha:
        actual_sha = _sha256_file(mp)
        if actual_sha != expected_sha:
            {log_expr}.write(f">>> Digest mismatch on cached {{mp.name}} ({{actual_sha[:12]}} != {{expected_sha[:12]}}), re-downloading...\\n")
            {log_expr}.flush()
            mp.unlink(missing_ok=True)
    if not mp.exists():
        part = Path(str(mp) + ".part")
        {log_expr}.write(f">>> Downloading {{_f['filename']}} ...\\n")
        {log_expr}.flush()
        last_rc = 1
        for _att in range(1, 7):
            p = subprocess.run(f"curl -fL --http1.1 --retry 5 --retry-all-errors --retry-delay 3 -C - -o '{{part}}' '{{_f['url']}}'", shell=True, stdout={log_expr}, stderr=subprocess.STDOUT)
            last_rc = p.returncode
            if last_rc == 0:
                part.rename(mp)
                break
            {log_expr}.write(f"    [download retry {{_att}}/6] rc={{last_rc}}\\n")
            {log_expr}.flush()
            time.sleep(5 * _att)
        if not mp.exists():
            raise RuntimeError(f"download failed for {{_f['filename']}} ({{last_rc}})")
    if expected_sha:
        actual_sha = _sha256_file(mp)
        if actual_sha != expected_sha:
            mp.unlink(missing_ok=True)
            raise RuntimeError(f"SHA-256 mismatch for {{mp.name}}: got {{actual_sha}}, expected {{expected_sha}}")
"""


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--spec", type=Path, required=True)
    ap.add_argument("--public-out", type=Path, required=True)
    ap.add_argument("--private-out", type=Path, required=True)
    ap.add_argument("--session", default="lokalbot-modeleval")
    ap.add_argument("--reuse-session", action="store_true")
    ap.add_argument("--keep-session", action="store_true")
    ap.add_argument("--resume", action="store_true")
    ap.add_argument("--gpu", default="T4")
    ap.add_argument("--gpu-list", nargs="+", default=None)
    ap.add_argument("--port", type=int, default=18090)
    ap.add_argument("--workers", type=int, default=2)
    ap.add_argument("--notes-replay", type=Path, default=run_notes.DEFAULT_NOTES_REPLAY)
    ap.add_argument("--audit-dir", type=Path, default=run_notes.DEFAULT_FT_AUDIT)
    args = ap.parse_args()

    spec = json.loads(args.spec.read_text(encoding="utf-8"))
    llama_tag = spec.get("llama_tag") or default_llama_build()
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
    build_public_bundle(bundle_path)
    print(f">>> Built bundle ({bundle_path.stat().st_size // 1024} KiB); pinned llama.cpp={llama_tag}", flush=True)

    llama_bin_url = f"https://github.com/ggml-org/llama.cpp/releases/download/{llama_tag}/llama-{llama_tag}-bin-ubuntu-cuda-12.8-x64.tar.gz"
    llama_cudart_url = f"https://github.com/ggml-org/llama.cpp/releases/download/{llama_tag}/cudart-llama-{llama_tag}-bin-ubuntu-cuda-12.8-x64.tar.gz"

    probe_code = (
        "import subprocess\n"
        "print(subprocess.check_output(['nvidia-smi', '--query-gpu=name,memory.total', '--format=csv,noheader'], text=True).strip())\n"
        "print(subprocess.check_output(['df', '-h', '/content'], text=True).strip())\n"
    )

    t0 = time.monotonic()
    started_session = False
    run_failed = False
    tunnel_proc = None
    exec_bridge = None
    gpu_vram_mib = 0

    try:
        if args.reuse_session:
            started_session = True
            pr = run_retry(colab_exec_cmd(args.session), input_text=probe_code, timeout=60, attempts=4, sleep_s=4.0)
            m_vram = re.search(r"(\d+)\s*MiB", pr.stdout)
            gpu_vram_mib = int(m_vram.group(1)) if m_vram else 0
            print(f">>> Reusing Colab session '{args.session}':\n{pr.stdout.strip()}", flush=True)
        else:
            gpu_specs = [[g] for g in args.gpu_list] if args.gpu_list else [[args.gpu], ["L4"], [args.gpu], ["A100"], ["G4"], ["H100"]]
            assign_env = os.environ.copy()
            assign_env["COLAB_CLI_ASSIGN_RETRIES"] = "2"
            assign_env["COLAB_CLI_RETRY_BACKOFF"] = "5"
            for gspec in gpu_specs:
                subprocess.run([COLAB_BIN, "stop", "-s", args.session], capture_output=True, text=True, timeout=30)
                cmd = [COLAB_BIN, "new", "--gpu", *gspec, "-s", args.session]
                print(f">>> Trying: {' '.join(cmd)}", flush=True)
                try:
                    res = subprocess.run(cmd, env=assign_env, capture_output=True, text=True, timeout=150)
                except subprocess.TimeoutExpired:
                    subprocess.run([COLAB_BIN, "stop", "-s", args.session], capture_output=True, text=True, timeout=30)
                    time.sleep(5)
                    continue
                if res.returncode != 0:
                    print(f"    failed: {(res.stderr or res.stdout).strip()[-280:]}", flush=True)
                    time.sleep(5)
                    continue
                started_session = True
                probe_ok = False
                for _ in range(3):
                    time.sleep(3)
                    pr = subprocess.run(colab_exec_cmd(args.session), input=probe_code, capture_output=True, text=True, timeout=60)
                    if pr.returncode == 0:
                        m_vram = re.search(r"(\d+)\s*MiB", pr.stdout)
                        gpu_vram_mib = int(m_vram.group(1)) if m_vram else 0
                        print(f">>> Connected Colab {' '.join(gspec)}:\n{pr.stdout.strip()}", flush=True)
                        probe_ok = True
                        break
                    print(f"    exec probe failed: {(pr.stderr or pr.stdout).strip()[-220:]}", flush=True)
                    time.sleep(5)
                if probe_ok:
                    break
                subprocess.run([COLAB_BIN, "stop", "-s", args.session], capture_output=True, text=True, timeout=30)
                started_session = False
            if not started_session:
                raise RuntimeError("Could not acquire a reachable Colab GPU session")

        time.sleep(2)
        run_retry([COLAB_BIN, "upload", "-s", args.session, str(bundle_path), "/content/bundle.tar.gz"], timeout=180)
        time.sleep(2)

        init_py = f"""
import os, subprocess, tarfile
from pathlib import Path
os.makedirs("/content/bench", exist_ok=True)
os.makedirs("/content/llama", exist_ok=True)
os.makedirs("/content/models", exist_ok=True)
with tarfile.open("/content/bundle.tar.gz", "r:gz") as tf:
    tf.extractall("/content/bench")
if not (Path("/content/llama_env.sh").exists() and list(Path("/content/llama").rglob("llama-server"))):
    subprocess.run("curl -fL --http1.1 --retry 8 --retry-all-errors --retry-delay 3 -o /content/llama.tar.gz '{llama_bin_url}'", shell=True, check=True)
    subprocess.run("curl -fL --http1.1 --retry 8 --retry-all-errors --retry-delay 3 -o /content/cudart.tar.gz '{llama_cudart_url}'", shell=True, check=True)
    subprocess.run("tar -xzf /content/llama.tar.gz -C /content/llama && tar -xzf /content/cudart.tar.gz -C /content/llama && rm -f /content/llama.tar.gz /content/cudart.tar.gz", shell=True, check=True)
    llama_dir = next(Path("/content/llama").rglob("llama-server")).parent
    so_dirs = sorted({{str(p.parent) for p in Path("/content/llama").rglob("*.so*")}})
    ld_path = ":".join(so_dirs + ([os.environ["LD_LIBRARY_PATH"]] if os.environ.get("LD_LIBRARY_PATH") else []))
    Path("/content/llama_env.sh").write_text(f'export LLAMA_DIR="{{llama_dir}}"\\nexport LD_LIBRARY_PATH="{{ld_path}}"\\n', encoding="utf-8")
    subprocess.run(f'chmod +x "{{llama_dir}}"/llama-*', shell=True, check=True)
print("INIT_OK", Path("/content/llama_env.sh").read_text(encoding="utf-8").splitlines()[0], flush=True)
"""
        print(f">>> Installing llama.cpp {llama_tag} CUDA binaries on Colab ...", flush=True)
        init_res = run_retry(colab_exec_cmd(args.session), input_text=init_py, timeout=360)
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
                {"path": f"/content/models/{f['filename']}", "sha256": f.get("sha256", "")}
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
            if gpu_vram_mib and gpu_vram_mib < 30000 and ctx_per_slot >= 32768:
                model_workers = min(model_workers, 2)
            ctx_total = ctx_per_slot * model_workers

            print(f"\n================ [{idx}/{len(models)}] MODEL: {label} ================", flush=True)
            pub_dir = args.public_out / label
            priv_dir = args.private_out / label
            pub_dir.mkdir(parents=True, exist_ok=True)
            priv_dir.mkdir(parents=True, exist_ok=True)

            skip_public = args.resume and (pub_dir / "PUBLIC_DONE").exists()
            if skip_public:
                print(f">>> Resuming {label}: public suites already complete in {pub_dir}", flush=True)
                ensure_model_py = (
                    "import hashlib, subprocess, sys, time\nfrom pathlib import Path\n"
                    + remote_ensure_ggufs_snippet(gguf_files, log_expr="sys.stdout")
                    + f"\nfor _f in {gguf_files!r}:\n"
                    + "    mp = Path('/content/models') / _f['filename']\n"
                    + "    print('MODEL_READY', mp.name, mp.stat().st_size, flush=True)\n"
                )
                run_retry(colab_exec_cmd(args.session), input_text=ensure_model_py, timeout=900)
            else:
                ensure_block = "\n".join(
                    ("    " + ln if ln else "")
                    for ln in remote_ensure_ggufs_snippet(gguf_files, log_expr="log").splitlines()
                )
                stage_py = f"""
import hashlib, json, os, subprocess, sys, tarfile, time
from pathlib import Path

log = open("/content/run_{label}.log", "w", encoding="utf-8")
try:
    env_lines = Path("/content/llama_env.sh").read_text(encoding="utf-8").splitlines()
    env = os.environ.copy()
    llama_dir = ""
    for ln in env_lines:
        if ln.startswith("export LLAMA_DIR="):
            llama_dir = ln.split("=", 1)[1].strip('"')
        elif ln.startswith("export LD_LIBRARY_PATH="):
            env["LD_LIBRARY_PATH"] = ln.split("=", 1)[1].strip('"')
{ensure_block}
    model_path = Path("/content/models/{gguf_file}")
    out_dir = Path("/content/out_{label}")
    out_dir.mkdir(parents=True, exist_ok=True)
    pub_suites = {pub_suites!r}
    if pub_suites:
        cmd = [
            "python3", "-u", "/content/bench/run_public.py",
            "--llama-dir", llama_dir,
            "--model", str(model_path),
            "--model-name", {label!r},
            "--expected-sha256", {gguf_sha!r},
            "--extra-shards-json", {json.dumps(extra_shards_remote)!r},
            "--bench-root", "/content/bench",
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
    with tarfile.open("/content/out_{label}.tar.gz", "w:gz") as tf:
        tf.add(out_dir, arcname="{label}")
    Path("/content/DONE_{label}").write_text("ok\\n", encoding="utf-8")
except Exception as e:
    log.write(f"\\nFATAL: {{e}}\\n")
    log.flush()
    Path("/content/FAIL_{label}").write_text(str(e) + "\\n", encoding="utf-8")
    sys.exit(1)
finally:
    log.close()
"""
                launcher = f"""
import subprocess
from pathlib import Path
for _m in ("/content/DONE_{label}", "/content/FAIL_{label}"):
    Path(_m).unlink(missing_ok=True)
Path("/content/stage_{label}.py").write_text({stage_py!r}, encoding="utf-8")
subprocess.Popen(["python3", "-u", "/content/stage_{label}.py"], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, close_fds=True, start_new_session=True)
print("LAUNCHED", flush=True)
"""
                run_retry(colab_exec_cmd(args.session), input_text=launcher, timeout=90)
                poll_code = f"""
from pathlib import Path
d = Path("/content/DONE_{label}")
f = Path("/content/FAIL_{label}")
lg = Path("/content/run_{label}.log")
if d.exists():
    print("DONE")
elif f.exists():
    print("FAIL")
    print(f.read_text(errors="replace"))
    if lg.exists():
        print("\\n".join(lg.read_text(errors="replace").splitlines()[-30:]))
else:
    print("RUNNING")
    if lg.exists():
        print("\\n".join(lg.read_text(errors="replace").splitlines()[-5:]))
"""
                while True:
                    time.sleep(30)
                    chk = run_retry(colab_exec_cmd(args.session), input_text=poll_code, timeout=60)
                    lines = [ln for ln in chk.stdout.splitlines() if ln.strip() and not ln.strip().startswith("[colab]")]
                    first = lines[0].strip() if lines else ""
                    print(f"  [{label} public | {(time.monotonic()-t0)/60:.1f}m] {first}", flush=True)
                    for ln in lines[1:]:
                        if ln.strip():
                            print(f"    {ln[:160]}", flush=True)
                    if first == "DONE":
                        break
                    if first == "FAIL":
                        raise RuntimeError(f"Public stage failed for {label}:\n{chk.stdout}")

                time.sleep(2)
                tar_local = priv_dir / f"public_{label}.tar.gz"
                run_retry([COLAB_BIN, "download", "-s", args.session, f"/content/out_{label}.tar.gz", str(tar_local)], timeout=180)
                with tarfile.open(tar_local, "r:gz") as tf:
                    tf.extractall(args.public_out, filter="data")

            if notes_suites:
                time.sleep(2)
                token = secrets.token_hex(16)
                srv_extra_list = srv_extra.split() if srv_extra.strip() else []
                start_srv_py = f"""
import json, os, subprocess, time, urllib.request
from pathlib import Path
env_lines = Path("/content/llama_env.sh").read_text(encoding="utf-8").splitlines()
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
    "-m", "/content/models/{gguf_file}",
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
for _ in range(120):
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
                run_retry(colab_exec_cmd(args.session), input_text=start_srv_py, timeout=180)
                time.sleep(2)

                tunnel_cmd = [
                    "ssh", "-N",
                    "-o", f"ProxyCommand={COLAB_BIN} ssh --proxy-mode -s {args.session}",
                    "-o", "StrictHostKeyChecking=no",
                    "-o", "UserKnownHostsFile=/dev/null",
                    "-o", "LogLevel=ERROR",
                    "-o", "ServerAliveInterval=15",
                    "-o", "ExitOnForwardFailure=yes",
                    "-L", f"127.0.0.1:{args.port}:127.0.0.1:{args.port}",
                    "root@colab-runtime",
                ]
                tunnel_lock = threading.Lock()
                auth_headers = {"Authorization": f"Bearer {token}"}
                use_ssh_tunnel = False

                tunnel_proc = subprocess.Popen(tunnel_cmd, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
                if wait_health(f"http://127.0.0.1:{args.port}", auth_headers, timeout=15):
                    use_ssh_tunnel = True
                    endpoint = f"http://127.0.0.1:{args.port}"
                    notes_workers = model_workers
                    print(f">>> SSH tunnel live at {endpoint} (workers={notes_workers})", flush=True)
                else:
                    tunnel_proc.kill()
                    tunnel_proc = None
                    exec_bridge = ColabExecBridge(args.session, args.port).start()
                    if not wait_health(exec_bridge.endpoint, auth_headers, timeout=30):
                        raise RuntimeError(f"ColabExecBridge health timeout for {label}")
                    endpoint = exec_bridge.endpoint
                    notes_workers = model_workers
                    print(f">>> SSH unavailable; async ColabExecBridge live at {endpoint} (workers={notes_workers})", flush=True)

                def ensure_endpoint():
                    nonlocal tunnel_proc
                    if not use_ssh_tunnel:
                        return
                    with tunnel_lock:
                        if tunnel_proc is not None and tunnel_proc.poll() is None:
                            try:
                                req = urllib.request.Request(f"http://127.0.0.1:{args.port}/health", headers=auth_headers)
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
                            if wait_health(f"http://127.0.0.1:{args.port}", auth_headers, timeout=45):
                                return
                            tunnel_proc.kill()
                            time.sleep(att * 4)
                        raise RuntimeError(f"Tunnel health timeout for {label}")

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
                                workers=min(notes_workers, 3),
                                overrides=notes_overrides,
                                ensure_endpoint=ensure_endpoint,
                            )
                            rsc = run_notes.scoring.score_golden6_rubric(gdir, golden_rubric)
                            rsc["proxy"] = psum
                            rsc["total_raw_actions"] = sum(r["metrics"]["raw_actions"] for r in rows)
                            rsc["total_actions"] = sum(r["actions_count"] for r in rows)
                            rsc["total_rejections"] = sum(r["metrics"]["total_rejections"] for r in rows)
                            save_json(gdir / "rubric_scored.json", rsc)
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
                                workers=notes_workers,
                                overrides=notes_overrides,
                                ensure_endpoint=ensure_endpoint,
                            )
                            scored, bmp = run_notes.scoring.score_notes_suite_with_metrics(pdir, manifest)
                            scored["proxy"] = psum
                            save_json(pdir / f"{suite}_scored.json", scored)
                            save_json(pdir / f"{suite}_ref_hits.json", bmp)
                            save_json(pub_dir / f"{suite}_{level}_aggregate_scored.json", scored)
                            notes_overview[lkey][suite] = scored
                save_json(pub_dir / "notes_overview.json", notes_overview)

                if tunnel_proc is not None:
                    tunnel_proc.terminate()
                    try:
                        tunnel_proc.wait(timeout=5)
                    except Exception:
                        tunnel_proc.kill()
                    tunnel_proc = None
                if exec_bridge is not None:
                    exec_bridge.stop()
                    exec_bridge = None
                time.sleep(2)
                shard_names = files_to_remove_after_model(gguf_files, models[idx:])
                cleanup_py = (
                    "import subprocess\nfrom pathlib import Path\n"
                    f"subprocess.run(['pkill', '-f', 'llama-server.*--port {args.port}'], check=False)\n"
                    f"for _fn in {shard_names!r}:\n"
                    "    (Path('/content/models') / _fn).unlink(missing_ok=True)\n"
                    "print('CLEANED')\n"
                )
                run_retry(colab_exec_cmd(args.session), input_text=cleanup_py, timeout=60)
    except Exception:
        run_failed = True
        raise
    finally:
        if tunnel_proc is not None:
            tunnel_proc.terminate()
            try:
                tunnel_proc.wait(timeout=5)
            except Exception:
                tunnel_proc.kill()
        if exec_bridge is not None:
            exec_bridge.stop()
        if started_session and (run_failed or not args.keep_session):
            print(f">>> Stopping Colab session '{args.session}' ...", flush=True)
            subprocess.run([COLAB_BIN, "stop", "-s", args.session], check=False)
            time.sleep(3)
        print(">>> Verifying Colab usage ...", flush=True)
        subprocess.run([COLAB_BIN, "usage"], check=False)

    print(f"=== MODELEVAL COLAB RUN DONE in {(time.monotonic()-t0)/60:.1f} min ===", flush=True)


if __name__ == "__main__":
    main()
