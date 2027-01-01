#!/bin/bash
# Manual-release counterpart of npm_release.yml's `build` job: builds every npm package for the
# host's architecture and archives them as dist/npm-<x64|arm64>.tar.gz. Run once on an x86_64 and
# once on an aarch64 Linux host (Ubuntu 24.04, like CI), then merge with scripts/release-merge.sh.
#
# Usage: scripts/release-build-arch.sh <version>     e.g. 0.1.0-alpha.1
#   SKIP_DEPS=1   don't apt-get install the build dependencies
#   ENGINES=...   default: quickjs v8 jsc hermes napi icu (see pack-npm.sh)
set -euo pipefail
cd "$(dirname "$0")/.."
VERSION="${1:?usage: $0 <version>}"
case "$(uname -m)" in
    x86_64) ARCH=x64 ;;
    aarch64) ARCH=arm64 ;;
    *) echo "unsupported architecture $(uname -m)" >&2; exit 1 ;;
esac
export ENGINES="${ENGINES-quickjs v8 jsc hermes napi icu}"

if [ -z "${SKIP_DEPS:-}" ]; then
    pkgs=(build-essential clang cmake ninja-build lld pkg-config python3 curl git
          libglib2.0-dev libgtk-4-dev libgtk-3-dev libgles-dev libegl-dev libxml2-dev libicu-dev uuid-dev libwebkitgtk-6.0-dev
          zlib1g-dev libfontconfig-dev libpango1.0-dev)
    [[ " $ENGINES " == *" jsc "* ]] && pkgs+=(libjavascriptcoregtk-6.0-dev)
    sudo apt-get update -q
    sudo apt-get install -y -q --no-install-recommends "${pkgs[@]}"
fi
command -v cargo >/dev/null || { echo "install Rust (stable) via rustup first" >&2; exit 1; }
command -v node >/dev/null || { echo "install Node.js 22 first" >&2; exit 1; }

# metadata generator (+ LLVM on first run) and the SDK metadata, as in .github/actions/setup
./build_metadata_generator.sh
MDG="metadata-generator/dist/$(uname -m)/bin/metadata-generator"
metadata-generator/tests/test-mdg-executable.sh "$MDG"
NS_SDK_CONFIG="$PWD/metadata-generator/linux/sdk-gtk3.json" \
    metadata-generator/tests/test-mdg-executable.sh "$MDG" "$PWD/metadata-generator/tests/TestOutput-gtk3"

if [[ " $ENGINES " == *" hermes "* ]] && [ ! -f "engines/hermes/vendor/$(uname -m)/libhermes.a" ]; then
    engines/hermes/build-hermes.sh
fi

STRICT=1 scripts/pack-npm.sh "$VERSION"

dirs=(linux)
for e in $ENGINES; do dirs+=("linux-$e"); done
tar -czf "dist/npm-$ARCH.tar.gz" -C dist/npm "${dirs[@]}"
echo "built dist/npm-$ARCH.tar.gz (${dirs[*]})"
