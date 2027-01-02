#!/usr/bin/env bash
# Builds NativeScript.Tizen.dll and DotNetBridge.dll into a folder. Both are compiled ahead of time,
# which saves most of a second at every start on the TV.
# Usage: tizen/scripts/build-dotnet.sh <folder>
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p "$1"
out="$(cd "$1" && pwd)"
scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT
version=6.0.36
case "$(uname -s)-$(uname -m)" in
  Darwin-arm64) rid=osx-arm64 ;;
  Darwin-*) rid=osx-x64 ;;
  Linux-aarch64) rid=linux-arm64 ;;
  *) rid=linux-x64 ;;
esac

cat >"$scratch/tools.csproj" <<XML
<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup><TargetFramework>net6.0</TargetFramework><CheckEolTargetFramework>false</CheckEolTargetFramework></PropertyGroup>
  <ItemGroup>
    <PackageDownload Include="microsoft.netcore.app.crossgen2.$rid" Version="[$version]" />
    <PackageDownload Include="microsoft.netcore.app.runtime.linux-arm" Version="[$version]" />
    <PackageDownload Include="tizen.net.api12" Version="[12.0.0.18510]" />
  </ItemGroup>
</Project>
XML
dotnet restore "$scratch/tools.csproj" >"$scratch/log" || { cat "$scratch/log" >&2; exit 1; }
packages="$(dotnet nuget locals global-packages --list | sed 's/^[^:]*: //')"
packages="${packages%/}"

# the bridge is in the same repository as dotnet-interop, so use the commit host/Cargo.toml pins
interop="$(cargo metadata --manifest-path host/Cargo.toml --format-version 1 |
  node -e 'const { packages } = JSON.parse(require("fs").readFileSync(0)); console.log(packages.find((p) => p.name === "dotnet-interop").manifest_path)')"
# without debug information, which has the paths of the computer that builds
build() { dotnet build -c Release -p:DebugType=none -v quiet --nologo "$@" >"$scratch/log" || { cat "$scratch/log" >&2; exit 1; }; }
cp -R "$(dirname "$interop")/../dotnet-bridge" "$scratch/bridge"
build "$scratch/bridge" -p:BridgeFramework=net6.0 -o "$scratch/il"
build app -o "$scratch/il"

crossgen="$(find "$packages/microsoft.netcore.app.crossgen2.$rid/$version/tools" -maxdepth 1 -name crossgen2 -o -maxdepth 1 -name crossgen2.dll | sort | head -1)"
run=()
[ "${crossgen##*.}" != dll ] || run=(dotnet --roll-forward Major)
[ "${crossgen##*.}" = dll ] || chmod +x "$crossgen"
for name in NativeScript.Tizen DotNetBridge; do
  ${run[@]+"${run[@]}"} "$crossgen" "$scratch/il/$name.dll" -o "$out/$name.dll" --targetos Linux --targetarch armel -O \
    -r "$packages/microsoft.netcore.app.runtime.linux-arm/$version/runtimes/linux-arm/lib/net6.0/*.dll" \
    -r "$packages/microsoft.netcore.app.runtime.linux-arm/$version/runtimes/linux-arm/native/*.dll" \
    -r "$packages/tizen.net.api12/12.0.0.18510/ref/net6.0/*.dll" >/dev/null
done
cp "$scratch/il/NativeScript.Tizen.runtimeconfig.json" "$out/"
ls -l "$out"
