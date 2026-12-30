#!/usr/bin/env bash
# Builds the npm packages the NativeScript CLI makes HarmonyOS apps with, into dist/npm.
# Usage: harmonyos/scripts/pack-npm.sh [version]
#   PACKAGES="v8 hermes quickjs jsvm icu"  which ones, default all
#   NS_METADATA_GENERATOR=<file>           default metadata-generator/build/bin/metadata-generator
#   ARCHES="arm64 x64"                     devices' architectures, default both
#   NS_HOST_TOOLS=<dir>                    <platform>-<arch> folders like framework/tools', from other computers
set -euo pipefail
cd "$(dirname "$0")/../.."
version="${1:-$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)}"
generator="${NS_METADATA_GENERATOR:-metadata-generator/build/bin/metadata-generator}"
arches="${ARCHES-arm64 x64}"
scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT
host="$(node -p '`${process.platform}-${process.arch}`')"
[ -x "$generator" ] || { echo "No metadata generator at $generator" >&2; exit 1; }

sdk_arch() { case "$1" in arm64) echo aarch64 ;; x64) echo x86_64 ;; *) echo "Unknown architecture $1" >&2; exit 1 ;; esac; }
for arch in $arches; do
  sdk="$(sdk_arch "$arch")"
  [ -f "target/metadata/$sdk/metadata.bin" ] || NS_METADATA_GENERATOR="$generator" harmonyos/scripts/generate-metadata.sh "$sdk"
done
(source harmonyos/scripts/env.sh && unset CARGO_BUILD_TARGET &&
  MACOSX_DEPLOYMENT_TARGET=13.0 RUSTFLAGS="$NS_REMAP" cargo build --release -p nativescript-metadata --bin ns-metadata-filter)

package_json() {
  cat <<JSON
{
  "name": "@nativescript/$1",
  "version": "$version",
  "description": "$2",
  "license": "$3",
  "repository": "github:NativeScript/linux",
  "keywords": ["NativeScript", "HarmonyOS", $4],
  "files": [$5],
  "nativescript": $6
}
JSON
}

pack_runtime() {
  local name=$1 engine=$2 on=$3
  local out="dist/npm/$name"
  local framework="$out/framework"
  rm -rf "$out"
  mkdir -p "$framework"/{typings,"tools/$host/lib"}

  rsync -a --exclude node_modules --exclude build --exclude .hvigor --exclude oh_modules --exclude libs \
    --exclude oh-package-lock.json5 --exclude local.properties --exclude .gitignore --exclude resfile \
    harmonyos/template/ "$framework/project/"
  local resources="$framework/App_Resources/HarmonyOS"
  for file in AppScope/app.json5 AppScope/resources/base/media/icon.png entry/src/main/module.json5 \
    entry/src/main/resources/base/element/color.json entry/src/main/resources/base/media/icon.png; do
    mkdir -p "$resources/$(dirname "$file")"
    cp "harmonyos/template/$file" "$resources/$file"
  done

  local arch sdk library
  for arch in $arches; do
    sdk="$(sdk_arch "$arch")"
    NS_ARCH="$sdk" harmonyos/scripts/build-library.sh "$engine"
    library="target/library/$engine/libnativescript.so"
    [ "$sdk" = aarch64 ] || library="target/library/$engine/$sdk/libnativescript.so"
    mkdir -p "$framework/runtime/$arch"
    cp "$library" "target/metadata/$sdk/metadata.bin" "$framework/runtime/$arch/"
  done
  cp "target/metadata/$(sdk_arch "${arches%% *}")"/typings/*.d.ts harmonyos/npm/typings/harmonyos-runtime.d.ts "$framework/typings/"
  # libc and other platform-neutral headers clash with other platforms' typings
  (cd "$framework/typings" && ls ./*.d.ts | grep -vE '!(libc|zlib|EGL|GLES.|SLES|vulkan|unicode)\.' |
    sed 's|.*|/// <reference path="&" />|' >"$scratch/index.d.ts" && mv "$scratch/index.d.ts" .)

  install -m 755 "$generator" target/release/ns-metadata-filter "$framework/tools/$host/"
  strip "$framework/tools/$host/"{metadata-generator,ns-metadata-filter}
  cp -R "$(dirname "$generator")/lib/clang" "$framework/tools/$host/lib/"
  [ -z "${NS_HOST_TOOLS:-}" ] || rsync -a --exclude "$host" "$NS_HOST_TOOLS/" "$framework/tools/"

  sed -e "s|__NAME__|$name|g" -e "s|__ENGINE__|$on|g" harmonyos/npm/README.md >"$out/README.md"
  package_json "$name" "NativeScript HarmonyOS runtime ($on)" Apache-2.0 '"OpenHarmony", "ArkTS"' \
    '"framework", "README.md"' "{ \"runtime\": \"harmonyos\", \"engine\": \"$engine\" }" >"$out/package.json"
  (cd "$out" && npm pack --silent --pack-destination ..)
}

pack_icu() {
  local out=dist/npm/harmonyos-icu
  rm -rf "$out"
  local arch
  for arch in $arches; do
    [ -f "target/icu/$arch/libnativescript_icu.so" ] || scripts/build-icu.sh target/icu "$arch"
    mkdir -p "$out/platforms/harmonyos/lib/$arch"
    cp "target/icu/$arch/libnativescript_icu.so" "$out/platforms/harmonyos/lib/$arch/"
  done
  cp icu/LICENSE-ICU "$out/"
  sed -e 's/linux-icu/harmonyos-icu/g' -e 's/NativeScript Linux runtime/NativeScript HarmonyOS runtime/' \
    -e "s|The V8 runtimes (.*|The V8 runtime (\`@nativescript/harmonyos\`) only knows English and time zones,|" \
    -e 's|^which keeps them about|which keeps it about|' \
    -e 's|platforms/linux/lib/<x64.arm64>/|platforms/harmonyos/lib/<arm64\|x64>/|' \
    -e "s|^\`lib/\`, and|libraries, and|" \
    -e '/^The default locale follows/,/^$/d' icu/README.md >"$out/README.md"
  # `platforms` names the oldest runtime, as the CLI warns about plugins newer than the installed one
  package_json harmonyos-icu "ICU data for the NativeScript HarmonyOS runtime: Intl, localeCompare, toLocale*String" \
    Unicode-3.0 '"ICU", "Intl"' '"platforms", "README.md", "LICENSE-ICU"' '{ "platforms": { "harmonyos": "0.1.0-alpha.0" } }' \
    >"$out/package.json"
  (cd "$out" && npm pack --silent --pack-destination ..)
}

for package in ${PACKAGES-v8 hermes quickjs jsvm icu}; do
  case "$package" in
    v8) pack_runtime harmonyos v8 "V8" ;;
    hermes) pack_runtime harmonyos-hermes hermes "Hermes over Node-API" ;;
    quickjs) pack_runtime harmonyos-quickjs quickjs "QuickJS over Node-API" ;;
    jsvm) pack_runtime harmonyos-jsvm jsvm "the system's JSVM" ;;
    icu) pack_icu ;;
    *) echo "Unknown package $package" >&2; exit 1 ;;
  esac
done
ls -la dist/npm/*harmonyos*.tgz
