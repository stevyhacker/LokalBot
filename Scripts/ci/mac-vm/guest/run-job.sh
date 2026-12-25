#!/bin/bash
set -euo pipefail

IFS= read -r ACTIONS_RUNNER_INPUT_JITCONFIG
export ACTIONS_RUNNER_INPUT_JITCONFIG
exec /usr/local/lokalbot-ci/run-as-runner.sh /Users/runner/actions-runner/run.sh
