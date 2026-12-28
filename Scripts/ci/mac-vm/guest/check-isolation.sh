#!/bin/bash
set -uo pipefail

HERE=/usr/local/lokalbot-ci
failures=0
fail() {
  echo "FAILED: $1" >&2
  failures=$((failures + 1))
}
expected=Enabled
if [ "${1:-}" = --without-packet-filter ]; then
  shift
  expected=Disabled
  trap 'pfctl -e 2>/dev/null' EXIT
  pfctl -d 2>/dev/null
fi
as_runner() { "$HERE/run-as-runner.sh" "$@"; }
connects() { as_runner nc -z -G 4 -w 4 "$1" "$2" >/dev/null 2>&1; }

for _ in $(seq 30); do
  connects github.com 443 && break
  sleep 2
done
connects github.com 443 || fail "github.com is out of reach"

grep -q "^Status: $expected" <<<"$(pfctl -s info 2>/dev/null)" || fail "the packet filter is not $expected"
gateway=$(route -n get default | awk '/gateway:/ {print $2}')
reached=$(
  for target in 100.100.100.100:53 100.100.100.100:80 "$gateway:53" "$gateway:22" "$gateway:80" "$gateway:5000" "$@"; do
    { connects "${target%:*}" "${target##*:}" && echo "$target"; } &
  done
  wait
)
for target in $reached; do fail "a job can reach $target"; done

if as_runner sudo -n true 2>/dev/null; then fail "a job can use sudo"; fi
if dseditgroup -o checkmember -m runner admin >/dev/null; then fail "a job runs as an administrator"; fi
if dscl . -authonly admin admin >/dev/null 2>&1; then fail "the admin account has the image's password"; fi
for path in "$HERE" "$HERE/pf.conf" /opt/homebrew/bin /Library/LaunchDaemons /Users/admin; do
  if as_runner test -w "$path"; then fail "a job can write to $path"; fi
done

[ "$failures" = 0 ] && echo "Isolated with the VM's own filter $expected: GitHub answers; Tailscale, the home network and the Mac do not."
exit "$failures"
