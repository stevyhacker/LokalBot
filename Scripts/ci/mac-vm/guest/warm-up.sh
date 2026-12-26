#!/bin/bash
set -euo pipefail

xcodebuild -version
python3 --version
xcodegen --version
rustc --version || rustup toolchain list
device=$(xcrun simctl list devices available -j | jq -r '
  [.devices | to_entries[]
    | (.key | capture("SimRuntime\\.iOS-(?<major>\\d+)-(?<minor>\\d+)$")) as $version
    | {version: [($version.major | tonumber), ($version.minor | tonumber)],
       iphone: ([.value[] | select(.name | startswith("iPhone"))] | first)}
    | select(.iphone)]
  | max_by(.version).iphone.udid')
xcrun simctl bootstatus "$device" -b
xcrun simctl shutdown "$device"
echo "Warm: Simulator $device"
