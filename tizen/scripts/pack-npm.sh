#!/usr/bin/env bash
# Builds the npm packages for TV apps into dist/npm.
# Usage: tizen/scripts/pack-npm.sh <folder> [version]
#   <folder> contains the files from the README's build steps: v8/libnativescript.so,
#   quickjs/libnativescript.so, libnativescript_icu.so, metadata.bin and tools/<platform>-<arch>
#   PACKAGES="v8 quickjs icu" selects the packages, default all
set -euo pipefail
cd "$(dirname "$0")/../.."
[ -n "${1:-}" ] || { sed -n '2,6s/^# //p' "$0" >&2; exit 1; }
built="$1"
version="${2:-$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)}"
scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT

package_json() {
  cat <<JSON
{
  "name": "@nativescript/$1",
  "version": "$version",
  "description": "$2",
  "license": "$3",
  "repository": "github:triniwiz/linux-runtime",
  "keywords": ["NativeScript", "Tizen", "Samsung TV"],
  "files": [$4],
  "nativescript": $5
}
JSON
}

pack_runtime() {
  local name=$1 engine=$2 on=$3
  local out="dist/npm/$name"
  local project="$out/framework/project"
  rm -rf "$out"
  mkdir -p "$project"/{lib,res}
  [ -d "$scratch/bin" ] || tizen/scripts/build-dotnet.sh "$scratch/bin" >/dev/null
  cp -R "$scratch/bin" tizen/template/shared tizen/template/tizen-manifest.xml "$project/"
  cp "$built/$engine/libnativescript.so" "$project/lib/"
  cp "$built/metadata.bin" "$project/res/"
  # the CLI makes the metadata of plugins' C libraries with it
  (cd "$built" && for tools in tools/*/; do
    mkdir -p "$OLDPWD/$out/framework/$tools" && cp -R "$tools"metadata-generator* "${tools}lib" "$OLDPWD/$out/framework/$tools"
  done)
  sed -e "s|__NAME__|$name|g" -e "s|__ENGINE__|$on|g" tizen/npm/README.md >"$out/README.md"
  package_json "$name" "NativeScript runtime for Samsung TVs ($on)" Apache-2.0 '"framework", "README.md"' \
    "{ \"runtime\": \"tizen\", \"engine\": \"$engine\" }" >"$out/package.json"
  (cd "$out" && npm pack --silent --pack-destination ..)
}

pack_icu() {
  local out=dist/npm/tizen-icu
  rm -rf "$out"
  mkdir -p "$out/platforms/tizen/lib"
  cp "$built/libnativescript_icu.so" "$out/platforms/tizen/lib/"
  cp icu/LICENSE-ICU "$out/"
  cat >"$out/README.md" <<'MD'
# @nativescript/tizen-icu

ICU's data for `@nativescript/tizen`, whose `Intl`, `localeCompare` and `toLocale*String` only know
English without it. Add it to the app's dependencies.
MD
  # `platforms` names the oldest runtime, as the CLI warns about plugins newer than the installed one
  package_json tizen-icu "ICU data for the NativeScript runtime for Samsung TVs" Unicode-3.0 \
    '"platforms", "README.md", "LICENSE-ICU"' '{ "platforms": { "tizen": "0.1.0-alpha.0" } }' >"$out/package.json"
  (cd "$out" && npm pack --silent --pack-destination ..)
}

for package in ${PACKAGES-v8 quickjs icu}; do
  case "$package" in
    v8) pack_runtime tizen v8 V8 ;;
    quickjs) pack_runtime tizen-quickjs quickjs "QuickJS over Node-API" ;;
    icu) pack_icu ;;
    *) echo "Unknown package $package" >&2; exit 1 ;;
  esac
done
ls -l dist/npm/*tizen*.tgz
