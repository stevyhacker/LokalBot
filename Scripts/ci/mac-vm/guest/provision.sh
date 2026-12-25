#!/bin/bash
set -euo pipefail

HERE=/usr/local/lokalbot-ci
RUNNER_HOME=/Users/runner
: "${XCODE_VERSION:?}" "${RUNNER_VERSION:?}" "${RUNNER_SHA256:?}" "${RUSTUP_VERSION:?}" "${RUSTUP_SHA256:?}"

[ "$(id -u)" = 0 ] || { echo "Run provision.sh as root inside the VM." >&2; exit 1; }
[ "$(sysctl -n kern.hv_vmm_present)" = 1 ] || { echo "This is not a virtual machine." >&2; exit 1; }
cd /

as_admin() { sudo -u admin -H env PATH=/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin HOMEBREW_NO_AUTO_UPDATE=1 "$@"; }
as_runner() { sudo -u runner -H env PATH="$RUNNER_HOME/.cargo/bin:/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin" "$@"; }

echo "== Xcode $XCODE_VERSION"
xcode-select -s "/Applications/Xcode_$XCODE_VERSION.app"
xcodebuild -version
grep -qx "Xcode $XCODE_VERSION" <<<"$(xcodebuild -version)"
DevToolsSecurity -enable

echo "== tools GitHub's image has"
as_admin brew install cmake gh git-lfs gnu-tar jq python@3.14 xcodegen zstd
as_admin python3 -c 'import sys; assert sys.version_info >= (3, 11), sys.version'

echo "== space for builds"
rm -rf /Users/admin/flutter /Users/admin/android-sdk /Users/admin/actions-runner /Users/admin/Library/Caches/Homebrew
xcrun simctl runtime list -j | jq -r '.[] | select(.platformIdentifier != "com.apple.platform.iphonesimulator") | .identifier' |
  while read -r runtime; do xcrun simctl runtime delete "$runtime"; done
df -h /System/Volumes/Data

echo "== runner account"
[ ! -L "$RUNNER_HOME" ] || rm "$RUNNER_HOME"
runner_password=$(openssl rand -hex 32)
sysadminctl -addUser runner -fullName runner -password "$runner_password" -home "$RUNNER_HOME" -shell /bin/bash
createhomedir -c -u runner
if dseditgroup -o checkmember -m runner admin; then
  echo "The runner account must not be an administrator." >&2
  exit 1
fi
sysadminctl -autologin set -userName runner -password "$runner_password"
unset runner_password
chmod 700 "$RUNNER_HOME" /Users/admin
for seen in DidSeeAccessibility DidSeeAppearanceSetup DidSeeApplePaySetup DidSeeCloudSetup DidSeeiCloudLoginForStorageServices \
  DidSeePrivacy DidSeeScreenTime DidSeeSiriSetup DidSeeSyncSetup DidSeeSyncSetup2 DidSeeTermsOfAddress DidSeeTouchIDSetup DidSeeTrueTone; do
  as_runner defaults write com.apple.SetupAssistant "$seen" -bool true
done
as_runner defaults write com.apple.SetupAssistant LastSeenCloudProductVersion "$(sw_vers -productVersion)"
as_runner defaults write com.apple.SetupAssistant LastSeenBuddyBuildVersion "$(sw_vers -buildVersion)"
as_runner defaults -currentHost write com.apple.screensaver idleTime -int 0
pmset -a sleep 0 displaysleep 0 disksleep 0
softwareupdate --schedule off

echo "== Rust"
download=$(as_runner mktemp -d)
as_runner curl --proto '=https' --tlsv1.2 -fsSL -o "$download/rustup-init" \
  "https://static.rust-lang.org/rustup/archive/$RUSTUP_VERSION/aarch64-apple-darwin/rustup-init"
echo "$RUSTUP_SHA256  $download/rustup-init" | shasum -a 256 --check
as_runner chmod +x "$download/rustup-init"
as_runner "$download/rustup-init" -y --no-modify-path --default-toolchain none
channel=$(sed -n 's/^channel = "\(.*\)"$/\1/p' "$HERE/rust-toolchain.toml")
as_runner rustup toolchain install "$channel" --profile minimal -c rustfmt -c clippy \
  -t aarch64-apple-darwin -t aarch64-apple-ios -t aarch64-apple-ios-sim

echo "== Actions runner $RUNNER_VERSION"
as_runner curl --proto '=https' --tlsv1.2 -fsSL -o "$download/runner.tar.gz" \
  "https://github.com/actions/runner/releases/download/v$RUNNER_VERSION/actions-runner-osx-arm64-$RUNNER_VERSION.tar.gz"
echo "$RUNNER_SHA256  $download/runner.tar.gz" | shasum -a 256 --check
as_runner mkdir "$RUNNER_HOME/actions-runner" "$RUNNER_HOME/work"
as_runner tar xzf "$download/runner.tar.gz" -C "$RUNNER_HOME/actions-runner"
as_runner rm -rf "$download"
as_runner tee "$RUNNER_HOME/actions-runner/.path" >/dev/null \
  <<<"$RUNNER_HOME/.cargo/bin:/opt/homebrew/bin:/opt/homebrew/sbin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin"
as_runner tee "$RUNNER_HOME/actions-runner/.env" >/dev/null <<<"LANG=en_US.UTF-8"

echo "== network"
service=$(networksetup -listallnetworkservices | sed -n 2p)
networksetup -setdnsservers "$service" 1.1.1.1 8.8.8.8
install -o root -g wheel -m 644 "$HERE/com.lokalbot.ci.firewall.plist" /Library/LaunchDaemons/
for service in com.openssh.sshd com.apple.screensharing com.apple.smbd com.apple.AppleFileServer; do
  launchctl disable "system/$service"
done

echo "== host commands"
rm -f /Library/LaunchAgents/org.cirruslabs.tart-guest-agent.plist
install -o root -g wheel -m 644 "$HERE/org.cirruslabs.tart-guest-daemon.plist" /Library/LaunchDaemons/
chown -R root:wheel "$HERE"
chmod -R go-w "$HERE"
dscl . -passwd /Users/admin "$(openssl rand -hex 32)"
sync
echo "Provisioned."
