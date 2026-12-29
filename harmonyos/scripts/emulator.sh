#!/usr/bin/env bash
# Starts the Oniro emulator (OpenHarmony, arm64), downloading it on first use. Needs QEMU.
# Then: hdc tconn 127.0.0.1:15555. Arguments go to its run.sh, see --help there, plus --display none:
# macOS slows down the emulator while its window is hidden, until it hangs.
set -euo pipefail
VERSION=v7.0.7
SHA256=8f7b373fc3068bb37ab3cc09fa1b2661bee9434503c5e53afba47fcabecafcb3
dir="${ONIRO_DIR:-$HOME/.cache/oniro-emulator/$VERSION}"
command -v qemu-system-aarch64 >/dev/null || { echo "QEMU is missing: brew install qemu" >&2; exit 1; }
if [ ! -f "$dir/arm64/images/run.sh" ]; then
  mkdir -p "$dir"
  zip="$dir/oniro_emulator_arm64.zip"
  curl -fL -C - -o "$zip" "https://github.com/eclipse-oniro4openharmony/device_board_oniro/releases/download/$VERSION/oniro_emulator_arm64.zip"
  echo "$SHA256  $zip" | shasum -a 256 -c -
  unzip -q -o "$zip" -d "$dir/arm64"
  rm "$zip"
fi
# macOS's bash 3.2 fails on empty arrays
sed -e 's|^    cocoa)  |    none\|cocoa)|' -e 's|^  "${serial_args\[@\]}"|  ${serial_args[@]+"${serial_args[@]}"}|' "$dir/arm64/images/run.sh" >"$dir/run.sh"
# --headless would open a root console to the network; 55555, the default port, is an ephemeral one
exec bash "$dir/run.sh" -c 127.0.0.1:15555 --audio none -r 540x1080 "$@" "$dir/arm64/images"
