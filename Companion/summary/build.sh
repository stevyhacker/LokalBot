#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
if [ "$#" -eq 0 ]; then
  echo "Choose one or more targets: iphonesimulator iphoneos arm64-v8a x86_64 host" >&2
  exit 1
fi
root="$PWD/Vendor/phone-summary"
tag=b13604
digest=8918b6e321dff37cea507e141cbf820de04e9f5faf8d021e11cde59b614da143
mkdir -p "$root"
if [ ! -e "$root/src/include/llama.h" ] || [ "$(cat "$root/version" 2>/dev/null || true)" != "$digest" ]; then
  temp=$(mktemp -d "$root/tmp.XXXXXX")
  trap 'rm -rf "$temp"' EXIT
  curl --fail --location --silent --show-error --retry 2 \
    "https://github.com/ggml-org/llama.cpp/archive/refs/tags/$tag.tar.gz" -o "$temp/source.tar.gz"
  echo "$digest  $temp/source.tar.gz" | shasum -a 256 -c -
  mkdir "$temp/src"
  tar xzf "$temp/source.tar.gz" --strip-components=1 -C "$temp/src"
  rm -rf "$root/src"
  mv "$temp/src" "$root/src"
  echo "$digest" > "$root/version"
fi

for platform in "$@"; do
  build="$root/build/$platform"
  args=()
  case "$platform" in
    iphoneos|iphonesimulator)
      args+=(-DCMAKE_SYSTEM_NAME=iOS -DCMAKE_OSX_SYSROOT="$platform" -DCMAKE_OSX_ARCHITECTURES=arm64 -DCMAKE_OSX_DEPLOYMENT_TARGET=18.0)
      if [ "$platform" = iphonesimulator ]; then
        args+=(-DGGML_CPU_ARM_ARCH=armv8.2-a+dotprod)
      else
        args+=(-DGGML_CPU_ARM_ARCH=)
      fi
      ;;
    arm64-v8a|x86_64)
      args+=(-DCMAKE_TOOLCHAIN_FILE="${ANDROID_NDK_HOME:?}/build/cmake/android.toolchain.cmake"
        -DANDROID_ABI="$platform" -DANDROID_PLATFORM=android-29 -DANDROID_STL=c++_static)
      if [ "$platform" = x86_64 ]; then
        args+=(-DGGML_SSE42=ON -DGGML_AVX="${EMULATOR_AVX:-OFF}" -DGGML_F16C="${EMULATOR_AVX:-OFF}")
      fi
      ;;
    host) args+=(-DGGML_NATIVE=ON) ;;
    *) echo "Expected iphoneos, iphonesimulator, arm64-v8a, x86_64 or host" >&2; exit 1 ;;
  esac
  cmake -S Companion/summary -B "$build" -DLLAMA_SOURCE="$root/src" -DCMAKE_BUILD_TYPE=Release "${args[@]}"
  cmake --build "$build" --target lb_summary --parallel "${JOBS:-4}"
  case "$platform" in
    iphone*)
      out="$root/$platform"
      mkdir -p "$out"
      xcrun libtool -static -o "$out/liblb_summary.a" "$build/liblb_summary.a" \
        "$build/llama/src/libllama.a" "$build/llama/ggml/src/"libggml*.a
      cp Companion/summary/summary.h Companion/summary/module.modulemap "$root/src/LICENSE" "$out/"
      ;;
    arm64-v8a|x86_64)
      out="${SUMMARY_ANDROID_OUT:-$root/android}/$platform"
      mkdir -p "$out"
      "$ANDROID_NDK_HOME"/toolchains/llvm/prebuilt/*/bin/llvm-strip --strip-unneeded \
        -o "$out/liblb_summary.so" "$build/liblb_summary.so"
      ;;
  esac
done
