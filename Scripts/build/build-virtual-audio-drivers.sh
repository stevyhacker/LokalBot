#!/bin/bash
set -euo pipefail

script_dir="$(cd "$(dirname "$0")" && pwd)"
revision=6008d295ff00c8b57412a23564619963f4ecbeac
source_sha256=eb9dd54a56257fd86d1c2f7b18786f123f00a80143b614f70509f03a2a98efbb
default_out="$script_dir/../../Local/VirtualAudioDrivers"
if [[ -f "$script_dir/BlackHole-$revision.tar.gz" ]]; then
    default_out="$script_dir"
fi
out="${1:-$default_out}"
mkdir -p "$out"
out="$(cd "$out" && pwd)"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
archive="$work/BlackHole-$revision.tar.gz"
if [[ -f "$out/BlackHole-$revision.tar.gz" ]]; then
    cp "$out/BlackHole-$revision.tar.gz" "$archive"
else
    curl -fsSL "https://codeload.github.com/ExistentialAudio/BlackHole/tar.gz/$revision" -o "$archive"
fi
printf '%s  %s\n' "$source_sha256" "$archive" | shasum -a 256 -c -
tar -xzf "$archive" -C "$work"
source_root="$work/BlackHole-$revision"

build_driver() {
    local role="$1" factory="$2" lower name executable identifier payload driver
    lower="$(printf '%s' "$role" | tr '[:upper:]' '[:lower:]')"
    name="LokalBot $role"
    executable="LokalBot$role"
    identifier="me.dotenv.LokalBot.$lower.prototype"
    payload="$work/$lower"
    driver="$payload/$executable.driver"
    mkdir -p "$driver/Contents/MacOS" "$driver/Contents/Resources"
    xcrun clang -arch "$(uname -m)" -mmacosx-version-min=15.0 -std=gnu11 -O2 -bundle \
        "-DkDriver_Name=\"$name\"" "-DkDevice_Name=\"$name\"" "-DkPlugIn_BundleID=\"$identifier\"" \
        -DkHas_Driver_Name_Format=false -DkCanBeDefaultDevice=false \
        -DkCanBeDefaultSystemDevice=false -DkSampleRates=48000 \
        -framework CoreAudio -framework CoreFoundation -framework Accelerate \
        "$source_root/BlackHole/BlackHole.c" -o "$driver/Contents/MacOS/$executable"

    cp "$source_root/BlackHole/BlackHole.icns" "$driver/Contents/Resources/"
    cp "$source_root/LICENSE" "$driver/Contents/Resources/BlackHole-LICENSE.txt"
    python3 - "$source_root/BlackHole/BlackHole.plist" "$driver/Contents/Info.plist" \
        "$executable" "$name" "$identifier" "$factory" <<'PY'
import plistlib
import sys
from pathlib import Path

source, destination, executable, name, identifier, factory = sys.argv[1:]
manifest = plistlib.loads(Path(source).read_bytes())
factories = manifest["CFPlugInFactories"]
old_factory, factory_entry = next(iter(factories.items()))
manifest["CFPlugInFactories"] = {factory: factory_entry}
manifest["CFPlugInTypes"] = {
    key: [factory if entry == old_factory else entry for entry in entries]
    for key, entries in manifest["CFPlugInTypes"].items()
}
manifest.update(
    CFBundleExecutable=executable, CFBundleName=name, CFBundleIdentifier=identifier,
    CFBundleShortVersionString="0.1.0", CFBundleVersion="1",
)
Path(destination).write_bytes(plistlib.dumps(manifest))
PY
    codesign --force --sign - "$driver"
    codesign --verify --strict "$driver"
    COPYFILE_DISABLE=1 pkgbuild --root "$payload" --identifier "$identifier" --version 0.1.0 \
        --install-location /Library/Audio/Plug-Ins/HAL --ownership recommended "$out/LokalBot-$role.pkg"
}

build_driver Speaker 3eecd206-2cdf-4ece-9349-291bead90582
build_driver Microphone 63ae3f61-7ce8-446f-a839-316a12518e01
cp "$archive" "$out/"
export_script="$out/Build-virtual-audio-drivers.sh"
if ! cmp -s "$0" "$export_script"; then
    cp "$0" "$export_script"
fi
