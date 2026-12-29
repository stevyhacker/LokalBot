#!/usr/bin/env bash
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$HERE/../../../.." && pwd)"

WORK=""
OUT=""
QMSUM=""
COGNOSCENTI_REPO=""
LLAMA_SERVER=""
MODEL=""
EMBED_PORT=18944

while [[ $# -gt 0 ]]; do
  case "$1" in
    --work) WORK="$2"; shift 2 ;;
    --out) OUT="$2"; shift 2 ;;
    --qmsum) QMSUM="$2"; shift 2 ;;
    --cognoscenti-repo) COGNOSCENTI_REPO="$2"; shift 2 ;;
    --llama-server) LLAMA_SERVER="$2"; shift 2 ;;
    --model) MODEL="$2"; shift 2 ;;
    --embed-port) EMBED_PORT="$2"; shift 2 ;;
    *) echo "Unknown arg: $1" >&2; exit 2 ;;
  esac
done

if [[ -z "$WORK" || -z "$OUT" ]]; then
  echo "Usage: run.sh --work DIR --out DIR [--qmsum DIR] [--cognoscenti-repo DIR] [--llama-server BIN --model GGUF]" >&2
  exit 2
fi

if [[ -n "$LLAMA_SERVER" || -n "$MODEL" ]]; then
  if [[ ! -x "$LLAMA_SERVER" || ! -f "$MODEL" ]] || ! command -v lsof >/dev/null; then
    echo "Embedding runs require an executable llama-server, a model file and lsof." >&2
    exit 2
  fi
  python3 - "$EMBED_PORT" <<'PYTHON'
import socket
import sys
port = int(sys.argv[1])
if not 1 <= port <= 65535:
    sys.exit("Invalid embedding port")
with socket.socket() as sock:
    try:
        sock.bind(("127.0.0.1", port))
    except OSError as error:
        sys.exit(f"Embedding port {port} unavailable ({error})")
PYTHON
fi

mkdir -p "$WORK/raw" "$OUT"

GEN_ARGS=(--out "$WORK")
[[ -n "$QMSUM" ]] && GEN_ARGS+=(--qmsum "$QMSUM")
[[ -n "$COGNOSCENTI_REPO" ]] && GEN_ARGS+=(--cognoscenti-repo "$COGNOSCENTI_REPO")
python3 "$HERE/generate_fixtures.py" "${GEN_ARGS[@]}"

TARGET_DIR="${CARGO_TARGET_DIR:-$HERE/repeatmem-harness/target}"
[[ "$TARGET_DIR" = /* ]] || TARGET_DIR="$PWD/$TARGET_DIR"
(
  cd "$HERE/repeatmem-harness"
  cargo build --locked --release --target-dir "$TARGET_DIR"
)
BIN="$TARGET_DIR/release/lokalbot-repeatmem-bench"

SERVER_PID=""
cleanup() {
  if [[ -n "$SERVER_PID" ]]; then
    kill "$SERVER_PID" 2>/dev/null || true
    wait "$SERVER_PID" 2>/dev/null || true
  fi
}
trap cleanup EXIT

EMBED_ARGS=()
EMBED_MODEL_NAME="none"
EMBED_MODEL_SHA="none"
LLAMA_VER="none"

if [[ -n "$LLAMA_SERVER" && -n "$MODEL" ]]; then
  EMBED_MODEL_NAME="$(basename "$MODEL")"
  EMBED_MODEL_SHA="$(sha256sum "$MODEL" 2>/dev/null | awk '{print $1}' || shasum -a 256 "$MODEL" | awk '{print $1}')"
  LLAMA_VER="$("$LLAMA_SERVER" --version 2>&1 | head -n 1 || echo unknown)"
  "$LLAMA_SERVER" \
    -m "$MODEL" --alias "$EMBED_MODEL_NAME" \
    --embeddings \
    --host 127.0.0.1 \
    --port "$EMBED_PORT" \
    -c 2048 -b 2048 -ub 2048 --parallel 1 \
    >"$WORK/llama-server.log" 2>&1 &
  SERVER_PID=$!

  READY=0
  for _ in $(seq 1 90); do
    kill -0 "$SERVER_PID" 2>/dev/null || break
    if lsof -nP -a -p "$SERVER_PID" -iTCP:"$EMBED_PORT" -sTCP:LISTEN -t >/dev/null &&
      curl --noproxy '*' --max-time 3 -fsS "http://127.0.0.1:$EMBED_PORT/health" >/dev/null 2>&1 &&
      curl --noproxy '*' --max-time 3 -fsS "http://127.0.0.1:$EMBED_PORT/v1/models" |
        python3 -c 'import sys, json; sys.exit(not any(m["id"] == sys.argv[1] for m in json.load(sys.stdin)["data"]))' "$EMBED_MODEL_NAME" &&
      kill -0 "$SERVER_PID" 2>/dev/null; then
      READY=1
      break
    fi
    sleep 1
  done
  if [[ "$READY" -ne 1 ]]; then
    echo "llama-server failed to become healthy:" >&2
    cat "$WORK/llama-server.log" >&2
    exit 1
  fi
  EMBED_ARGS=(--embed-url "http://127.0.0.1:${EMBED_PORT}/v1" --embed-model "$EMBED_MODEL_NAME")
fi

"$BIN" commitments "$WORK/repeatmem_commitments.json" "$WORK/raw/commitments.json" "${EMBED_ARGS[@]}"
"$BIN" gbrain-pairs "$WORK/gbrain/pairs_corpus.jsonl" "$WORK/gbrain/pairs_queries.jsonl" "$WORK/raw/gbrain_pairs.json" "${EMBED_ARGS[@]}"
"$BIN" gbrain-facts "$WORK/gbrain/facts.json" "$WORK/raw/gbrain_facts.json"
"$BIN" cognoscenti-stream "$WORK/cognoscenti/lokalbot_trust_v1.jsonl" "$WORK/raw/lokalbot_trust_v1.json" "${EMBED_ARGS[@]}" --top-k 3 --replicates 2

if [[ -f "$WORK/cognoscenti/team_seed_0/stream.jsonl" ]]; then
  "$BIN" cognoscenti-stream "$WORK/cognoscenti/team_seed_0/stream.jsonl" "$WORK/raw/upstream_team_seed_0.json" "${EMBED_ARGS[@]}" --top-k 3 --replicates 2
else
  rm -f "$WORK/raw/upstream_team_seed_0.json"
fi

"$BIN" access-and-toctou "$WORK/raw/access_and_toctou.json"

COMMIT="$(git -C "$REPO_ROOT" rev-parse HEAD 2>/dev/null || echo unknown)"
HOST_INFO="$(uname -srm)"
RUSTC_VER="$(cd "$HERE/repeatmem-harness" && rustc --version)"
CMD_STR="bash Benchmarks/memory/RepeatMem/2026-12-28/run.sh --work $WORK --out $OUT"
[[ -n "$QMSUM" ]] && CMD_STR+=" --qmsum $QMSUM"
[[ -n "$COGNOSCENTI_REPO" ]] && CMD_STR+=" --cognoscenti-repo $COGNOSCENTI_REPO"
[[ -n "$LLAMA_SERVER" ]] && CMD_STR+=" --llama-server $LLAMA_SERVER --model $MODEL --embed-port $EMBED_PORT"

python3 "$HERE/score.py" \
  --work "$WORK" \
  --out "$OUT" \
  --commit "$COMMIT" \
  --host "$HOST_INFO" \
  --rustc "$RUSTC_VER" \
  --embed-model "$EMBED_MODEL_NAME" \
  --embed-model-sha256 "$EMBED_MODEL_SHA" \
  --llama-server-version "$LLAMA_VER" \
  --command "$CMD_STR"
