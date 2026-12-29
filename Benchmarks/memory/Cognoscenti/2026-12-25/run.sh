#!/usr/bin/env bash
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../../../.." && pwd)"
WORK="$ROOT/Local/cognoscenti-bench"
OUT="$HERE"
QMSUM=""
COGNOSCENTI_REPO=""
EMBED_URL=""
LLAMA_SERVER=""
EMBED_MODEL=""
PORT=18474
REPLICATES=2
TOP_K=3

while [ "$#" -gt 0 ]; do
  case "$1" in
    --work) WORK="$2"; shift 2 ;;
    --out) OUT="$2"; shift 2 ;;
    --qmsum) QMSUM="$2"; shift 2 ;;
    --cognoscenti-repo) COGNOSCENTI_REPO="$2"; shift 2 ;;
    --embed-url) EMBED_URL="$2"; shift 2 ;;
    --llama-server) LLAMA_SERVER="$2"; shift 2 ;;
    --model) EMBED_MODEL="$2"; shift 2 ;;
    --port) PORT="$2"; shift 2 ;;
    --replicates) REPLICATES="$2"; shift 2 ;;
    --top-k) TOP_K="$2"; shift 2 ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
done

mkdir -p "$WORK" "$OUT"
log() { printf '\n== %s  %s\n' "$(date +%H:%M:%S)" "$*"; }

LLAMA_PID=""
cleanup() {
  if [ -n "$LLAMA_PID" ]; then
    kill "$LLAMA_PID" 2>/dev/null || true
    wait "$LLAMA_PID" 2>/dev/null || true
  fi
}
trap cleanup EXIT

EMBED_LABEL="none (keyword-only)"
if [ -n "$LLAMA_SERVER" ] && [ -n "$EMBED_MODEL" ]; then
  log "verify EmbeddingGemma 2 checksum"
  WANT_SHA=$(awk '$1=="embeddinggemma-2-Q8_0.gguf"{print $2}' "$ROOT/Benchmarks/search/EmbeddingGemma2/2026-10-07/model-checksums.txt")
  if command -v sha256sum >/dev/null 2>&1; then
    HAVE_SHA=$(sha256sum "$EMBED_MODEL" | awk '{print $1}')
  else
    HAVE_SHA=$(shasum -a 256 "$EMBED_MODEL" | awk '{print $1}')
  fi
  if [ "$WANT_SHA" != "$HAVE_SHA" ]; then
    echo "checksum mismatch: expected $WANT_SHA got $HAVE_SHA" >&2
    exit 1
  fi
  log "start llama-server on 127.0.0.1:$PORT"
  "$LLAMA_SERVER" -m "$EMBED_MODEL" --host 127.0.0.1 --port "$PORT" \
    --embeddings -c 2048 -b 2048 -ub 2048 --parallel 1 --no-webui \
    >"$WORK/llama-server.log" 2>&1 &
  LLAMA_PID=$!
  for _ in $(seq 120); do
    if curl -fsS "http://127.0.0.1:$PORT/health" >/dev/null 2>&1; then
      break
    fi
    sleep 1
  done
  curl -fsS "http://127.0.0.1:$PORT/health" >/dev/null
  EMBED_URL="http://127.0.0.1:$PORT/v1"
  EMBED_LABEL="embeddinggemma-2-Q8_0.gguf (sha256:$HAVE_SHA)"
elif [ -n "$EMBED_URL" ]; then
  EMBED_LABEL="external:$EMBED_URL"
fi

log "generate fixtures"
GEN_ARGS=(--out "$WORK")
[ -n "$QMSUM" ] && GEN_ARGS+=(--qmsum "$QMSUM")
[ -n "$COGNOSCENTI_REPO" ] && GEN_ARGS+=(--cognoscenti-repo "$COGNOSCENTI_REPO")
python3 "$HERE/generate_fixtures.py" "${GEN_ARGS[@]}"

log "build Rust harness"
(cd "$HERE/lokalbot-harness" && CARGO_TARGET_DIR="$WORK/target" cargo build --release --locked)
BIN="$WORK/target/release/lokalbot-cognoscenti-bench"

EMB_FLAG=()
[ -n "$EMBED_URL" ] && EMB_FLAG=(--embed-url "$EMBED_URL")

log "run GBrain 20 reversed decisions + paired historical + post-delete"
"$BIN" gbrain-pairs "$WORK/gbrain/pairs_corpus.jsonl" "$WORK/gbrain/pairs_queries.jsonl" \
  "$WORK/gbrain_pairs_raw.json" "${EMB_FLAG[@]}"

log "run GBrain 40 restated facts + learned-claim retraction"
"$BIN" gbrain-facts "$WORK/gbrain/facts.json" "$WORK/gbrain_facts_raw.json"

log "run Cognoscenti stream: lokalbot-trust-v1 (replicates=$REPLICATES, top-k=$TOP_K)"
"$BIN" cognoscenti-stream "$WORK/cognoscenti/lokalbot_trust_v1.jsonl" \
  "$WORK/cognoscenti_lokalbot_trust_v1_raw.json" \
  --top-k "$TOP_K" --replicates "$REPLICATES" "${EMB_FLAG[@]}"

if [ -f "$WORK/cognoscenti/team_seed_0/stream.jsonl" ]; then
  log "run Cognoscenti upstream stream: team-seed-0"
  "$BIN" cognoscenti-stream "$WORK/cognoscenti/team_seed_0/stream.jsonl" \
    "$WORK/cognoscenti_team_seed_0_raw.json" \
    --top-k "$TOP_K" --replicates "$REPLICATES" "${EMB_FLAG[@]}"
fi

log "run LokalBot access boundaries, deletion, and mid-flight TOCTOU probes"
"$BIN" access-and-toctou "$WORK/access_and_toctou_raw.json"

COMMIT="$(git -C "$ROOT" rev-parse HEAD)"
HOST_DESC="$(uname -srm)"

log "score results"
python3 "$HERE/score.py" \
  --work "$WORK" \
  --out "$OUT" \
  --commit "$COMMIT" \
  --host "$HOST_DESC" \
  --embed-model "$EMBED_LABEL"

log "done -> $OUT/results.json and $OUT/failing_cases.json"
