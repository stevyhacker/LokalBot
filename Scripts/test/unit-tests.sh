#!/bin/bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd -P)"
PROJECT="$ROOT/LokalBot.xcodeproj"
CHECKOUT_ID="$(printf '%s' "$ROOT" | shasum | cut -c1-10)"
DERIVED="${LOKALBOT_DERIVED_DATA:-$HOME/Library/Developer/Xcode/DerivedData/LokalBot-unit-tests-$CHECKOUT_ID}"

if [ "$#" -eq 1 ] && [ "$1" = "--derived-data-path" ]; then
  echo "$DERIVED"
  exit 0
fi

ARGS=(
  -quiet
  -project "$PROJECT"
  -scheme LokalBot
  -destination 'platform=macOS'
  -derivedDataPath "$DERIVED"
  -skip-testing:LokalBotUITests
)

TARGET=""
for FILTER in "$@"; do
  case "$FILTER" in
    LokalBotBenchmarks/*)
      BUNDLE=LokalBotBenchmarks
      FILTER="${FILTER#LokalBotBenchmarks/}"
      ;;
    *)
      BUNDLE=LokalBotTests
      FILTER="${FILTER#LokalBotTests/}"
      CLASS="${FILTER%%/*}"
      if find "$ROOT/LokalBotBenchmarks" -name "$CLASS.swift" -print -quit 2>/dev/null | grep -q .; then
        BUNDLE=LokalBotBenchmarks
      fi
      ;;
  esac
  if [[ -z "$FILTER" || "$FILTER" == -* || "$FILTER" == LokalBotUITests/* ]]; then
    echo "Expected a unit test or benchmark class or Class/method." >&2
    exit 2
  fi
  if [ -n "$TARGET" ] && [ "$BUNDLE" != "$TARGET" ]; then
    echo "Run unit tests and benchmarks separately." >&2
    exit 2
  fi
  TARGET="$BUNDLE"
  ARGS+=(-only-testing:"$TARGET/$FILTER")
done
if [ -z "$TARGET" ]; then
  TARGET=LokalBotTests
  ARGS+=(-skip-testing:LokalBotBenchmarks)
fi

"$ROOT/Scripts/build/build-sync-xcframework.sh"
"$ROOT/Scripts/build/build-infer-xcframework.sh"
"$ROOT/Scripts/build/build-tinyasr-xcframework.sh"

RESULTS="$(mktemp -d "${TMPDIR:-/tmp}/lokalbot-unit-results.XXXXXX")"
trap 'rm -rf "$RESULTS"' EXIT
STATUS=0
xcodebuild "${ARGS[@]}" -resultBundlePath "$RESULTS/unit.xcresult" test || STATUS=$?
if [ "$TARGET" = "LokalBotTests" ] && [ -d "$RESULTS/unit.xcresult" ]; then
  python3 "$ROOT/Scripts/ci/unit-skips.py" check "$RESULTS/unit.xcresult" || [ "$STATUS" -ne 0 ] || STATUS=1
fi
exit "$STATUS"
