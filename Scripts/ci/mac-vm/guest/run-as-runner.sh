#!/bin/bash
set -euo pipefail

uid=$(id -u runner)
for _ in $(seq 60); do
  launchctl print "gui/$uid" >/dev/null 2>&1 && break
  sleep 2
done
launchctl print "gui/$uid" >/dev/null
cd /Users/runner
exec launchctl asuser "$uid" sudo -u runner -H --preserve-env=ACTIONS_RUNNER_INPUT_JITCONFIG \
  env PATH=/Users/runner/.cargo/bin:/opt/homebrew/bin:/opt/homebrew/sbin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin \
  LANG=en_US.UTF-8 "$@"
