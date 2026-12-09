#!/bin/bash
# Manual-release counterpart of npm_release.yml's `pack` job: merges the per-arch archives from
# scripts/release-build-arch.sh into one npm tarball per package, carrying both x64 and arm64.
# Any host works (needs node/npm, tar, rsync).
#
# Usage: scripts/release-merge.sh <npm-x64.tar.gz> <npm-arm64.tar.gz> [out dir, default dist/release]
# Then publish each one: npm publish <out>/<tarball> --tag <alpha|latest|...> --access public
set -euo pipefail
X64=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
ARM64=$(cd "$(dirname "$2")" && pwd)/$(basename "$2")
OUT="${3:-dist/release}"
mkdir -p "$OUT"
OUT=$(cd "$OUT" && pwd)

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
mkdir -p "$WORK"/{x64,arm64,out}
tar -xzf "$X64" -C "$WORK/x64"
tar -xzf "$ARM64" -C "$WORK/arm64"

for dir in $(ls "$WORK/x64"); do
    [ -d "$WORK/arm64/$dir" ] || { echo "$dir has no arm64 build" >&2; exit 1; }
    # arch specific files live at arch specific paths; everything else is identical
    cp -a "$WORK/x64/$dir" "$WORK/out/"
    rsync -a --ignore-existing "$WORK/arm64/$dir/" "$WORK/out/$dir/"
    for arch in x64 arm64; do
        if [ "$dir" = linux-napi ]; then
            test -f "$WORK/out/$dir/linux.$arch.node"
        elif [ "$dir" = linux-icu ]; then
            test -f "$WORK/out/$dir/platforms/linux/lib/$arch/libnativescript_icu.so"
        else
            test -x "$WORK/out/$dir/framework/runtime/$arch/ns-linux"
        fi || { echo "$dir has no $arch build" >&2; exit 1; }
    done
    v_x64=$(node -p "require('$WORK/x64/$dir/package.json').version")
    v_arm=$(node -p "require('$WORK/arm64/$dir/package.json').version")
    [ "$v_x64" = "$v_arm" ] || { echo "$dir: x64 is $v_x64 but arm64 is $v_arm" >&2; exit 1; }
    (cd "$WORK/out/$dir" && npm pack --silent --pack-destination "$OUT")
done
ls -la "$OUT"/*.tgz
