#!/usr/bin/env python3
from __future__ import annotations

import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import threading
import time
import urllib.error
import urllib.request


def apply_request_overrides(sent_json: dict, overrides: dict) -> dict:
    if not overrides:
        return sent_json
    kwargs = sent_json.get("chat_template_kwargs")
    is_raw_off_req = (
        sent_json.get("thinking_budget_tokens") == 0
        or (isinstance(kwargs, dict) and kwargs.get("enable_thinking") is False)
    )
    override_kwargs = overrides.get("chat_template_kwargs")
    override_effort = override_kwargs.get("reasoning_effort") if isinstance(override_kwargs, dict) else None
    is_floored_off_req = (
        not is_raw_off_req
        and sent_json.get("thinking_budget_tokens") == 512
        and isinstance(kwargs, dict)
        and kwargs.get("reasoning_effort") == "low"
        and override_effort not in (None, "low")
    )
    off_overrides = overrides.get("_off_overrides")
    off_max_add = overrides.get("_off_max_tokens_add")
    for k, v in overrides.items():
        if k.startswith("_"):
            continue
        sent_json[k] = v
    if is_raw_off_req or is_floored_off_req:
        if isinstance(off_overrides, dict):
            for k, v in off_overrides.items():
                sent_json[k] = v
        if (
            is_raw_off_req
            and isinstance(off_max_add, int)
            and off_max_add > 0
            and isinstance(sent_json.get("max_tokens"), int)
        ):
            sent_json["max_tokens"] += off_max_add
    return sent_json


class LoggingProxyServer:
    def __init__(self, upstream: str, log_path: Path, overrides: dict | None = None, listen_port: int = 0):
        self.upstream = upstream.rstrip("/")
        self.log_path = log_path
        self.overrides = overrides or {}
        self._lock = threading.Lock()
        self.log_path.parent.mkdir(parents=True, exist_ok=True)
        outer = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *args):
                pass

            def _forward(self, method: str):
                length = int(self.headers.get("Content-Length") or 0)
                raw_body = self.rfile.read(length) if length else None
                send_body = raw_body
                sent_json = None
                if method == "POST" and self.path.endswith("/chat/completions") and raw_body:
                    try:
                        sent_json = json.loads(raw_body)
                        if outer.overrides:
                            apply_request_overrides(sent_json, outer.overrides)
                            send_body = json.dumps(sent_json, ensure_ascii=False).encode("utf-8")
                    except Exception:
                        sent_json = None

                headers = {
                    k: v
                    for k, v in self.headers.items()
                    if k.lower() not in ("host", "content-length")
                }
                req = urllib.request.Request(
                    outer.upstream + self.path,
                    data=send_body,
                    method=method,
                    headers=headers,
                )
                t0 = time.monotonic()
                transport_err = None
                try:
                    with urllib.request.urlopen(req, timeout=1800) as resp:
                        status, data, resp_headers = resp.status, resp.read(), resp.headers
                except urllib.error.HTTPError as err:
                    status, data, resp_headers = err.code, err.read(), err.headers
                except (urllib.error.URLError, TimeoutError, OSError) as err:
                    transport_err = repr(err)
                    status = 502
                    data = json.dumps({"error": {"message": str(err)}}).encode("utf-8")
                    resp_headers = {"Content-Type": "application/json"}
                elapsed = round(time.monotonic() - t0, 3)

                if sent_json is not None:
                    try:
                        got = json.loads(data) if status == 200 else {}
                        choice = (got.get("choices") or [{}])[0]
                        msg = choice.get("message") or {}
                        content = msg.get("content") or ""
                        reasoning = msg.get("reasoning_content") or ""
                        raw_notes = raw_actions = None
                        if "response_format" in sent_json and content:
                            try:
                                parsed = json.loads(content)
                                if isinstance(parsed, dict):
                                    if isinstance(parsed.get("notes"), list):
                                        raw_notes = len(parsed["notes"])
                                    if isinstance(parsed.get("actions"), list):
                                        raw_actions = len(parsed["actions"])
                            except Exception:
                                pass
                        rec = {
                            "at": round(time.time(), 2),
                            "elapsed_seconds": elapsed,
                            "status": status,
                            "max_tokens": sent_json.get("max_tokens"),
                            "temperature": sent_json.get("temperature"),
                            "min_p": sent_json.get("min_p"),
                            "thinking_budget_tokens": sent_json.get("thinking_budget_tokens"),
                            "chat_template_kwargs": sent_json.get("chat_template_kwargs"),
                            "has_schema": "response_format" in sent_json,
                            "finish_reason": choice.get("finish_reason"),
                            "usage": got.get("usage"),
                            "timings": got.get("timings"),
                            "reasoning_chars": len(reasoning),
                            "content_chars": len(content),
                            "raw_notes": raw_notes,
                            "raw_actions": raw_actions,
                            "has_think_tag_in_content": ("<think>" in content or "</think>" in content),
                            "error": transport_err or (None if status == 200 else data[:300].decode("utf-8", "replace")),
                        }
                        with outer._lock, outer.log_path.open("a", encoding="utf-8") as f:
                            f.write(json.dumps(rec, ensure_ascii=False) + "\n")
                    except Exception as exc:
                        with outer._lock, outer.log_path.open("a", encoding="utf-8") as f:
                            f.write(json.dumps({"proxy_error": repr(exc), "elapsed_seconds": elapsed}) + "\n")

                try:
                    self.send_response(status)
                    for k, v in resp_headers.items():
                        if k.lower() not in ("transfer-encoding", "content-length", "connection"):
                            self.send_header(k, v)
                    self.send_header("Content-Length", str(len(data)))
                    self.end_headers()
                    self.wfile.write(data)
                except (BrokenPipeError, ConnectionResetError):
                    pass

            def do_GET(self):
                self._forward("GET")

            def do_POST(self):
                self._forward("POST")

        self.server = ThreadingHTTPServer(("127.0.0.1", listen_port), Handler)
        self.port = self.server.server_address[1]
        self._thread = threading.Thread(target=self.server.serve_forever, daemon=True)

    @property
    def endpoint(self) -> str:
        return f"http://127.0.0.1:{self.port}"

    def start(self):
        self._thread.start()
        return self

    def stop(self):
        self.server.shutdown()
        self.server.server_close()

    def __enter__(self):
        return self.start()

    def __exit__(self, exc_type, exc, tb):
        self.stop()


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--upstream", required=True)
    ap.add_argument("--log", type=Path, required=True)
    ap.add_argument("--port", type=int, default=0)
    ap.add_argument("--overrides-json", default="{}")
    args = ap.parse_args()
    proxy = LoggingProxyServer(args.upstream, args.log, json.loads(args.overrides_json), listen_port=args.port)
    print(json.dumps({"listening": proxy.endpoint, "upstream": args.upstream}), flush=True)
    try:
        proxy.server.serve_forever()
    except KeyboardInterrupt:
        proxy.stop()


if __name__ == "__main__":
    main()
