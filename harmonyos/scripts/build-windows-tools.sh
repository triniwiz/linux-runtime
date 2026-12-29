#!/usr/bin/env bash
# Cross-compiles the metadata tools for Windows in Docker, into target/host-tools/win32-x64.
# Builds LLVM first, once; it needs about 15 GB of disk.
#   JOBS=<n>  default: every core
set -euo pipefail
cd "$(dirname "$0")/../.."

if [ ! -f /.dockerenv ]; then
  docker build -t ns-windows-tools - <<'EOF'
FROM ubuntu:24.04
RUN apt-get update && apt-get install -y --no-install-recommends \
  g++ g++-mingw-w64-x86-64-posix cmake ninja-build git python3 ca-certificates curl
ENV RUSTUP_HOME=/opt/rustup PATH=/opt/cargo/bin:$PATH
RUN curl -sSf https://sh.rustup.rs | CARGO_HOME=/opt/cargo sh -s -- -y --profile minimal \
  --default-toolchain 1.99.1 --target x86_64-pc-windows-gnu
EOF
  exec docker run --rm -u "$(id -u):$(id -g)" -e HOME=/tmp -e JOBS -v "$PWD:/src" ns-windows-tools \
    /src/harmonyos/scripts/build-windows-tools.sh
fi

LLVM_VERSION=17.0.6
WORK="$PWD/target/windows-tools"
OUT="$PWD/target/host-tools/win32-x64"
MINGW=x86_64-w64-mingw32
JOBS="${JOBS:-$(nproc)}"
TOOLCHAIN=(-G Ninja -DCMAKE_BUILD_TYPE=Release -DCMAKE_SYSTEM_NAME=Windows
  -DCMAKE_C_COMPILER=$MINGW-gcc-posix -DCMAKE_CXX_COMPILER=$MINGW-g++-posix)
mkdir -p "$WORK"

if [ ! -d "$WORK/llvm/lib_x86_64" ]; then
  if [ ! -d "$WORK/src" ]; then
    git clone -q --depth 1 --filter=blob:none --sparse --branch "llvmorg-$LLVM_VERSION" \
      https://github.com/llvm/llvm-project.git "$WORK/src"
    git -C "$WORK/src" sparse-checkout set llvm clang cmake third-party
  fi
  cmake -S "$WORK/src/llvm" -B "$WORK/build" "${TOOLCHAIN[@]}" -DCMAKE_RC_COMPILER=$MINGW-windres \
    -DCMAKE_INSTALL_PREFIX="$WORK/llvm" -DCMAKE_FIND_ROOT_PATH=/usr/$MINGW -DCMAKE_FIND_ROOT_PATH_MODE_PROGRAM=NEVER \
    -DCMAKE_FIND_ROOT_PATH_MODE_LIBRARY=ONLY -DCMAKE_FIND_ROOT_PATH_MODE_INCLUDE=ONLY \
    -DLLVM_HOST_TRIPLE=x86_64-w64-windows-gnu -DLLVM_ENABLE_PROJECTS=clang "-DLLVM_TARGETS_TO_BUILD=X86;AArch64" \
    -DLLVM_ENABLE_ZSTD=OFF -DLLVM_ENABLE_ZLIB=OFF -DLLVM_ENABLE_TERMINFO=OFF -DLLVM_ENABLE_LIBXML2=OFF \
    -DLLVM_ENABLE_LIBEDIT=OFF -DLLVM_ENABLE_BINDINGS=OFF -DLLVM_BUILD_TOOLS=OFF -DLLVM_BUILD_UTILS=OFF \
    -DLLVM_INCLUDE_TESTS=OFF -DLLVM_INCLUDE_BENCHMARKS=OFF -DLLVM_INCLUDE_EXAMPLES=OFF -DLLVM_INCLUDE_DOCS=OFF \
    -DCLANG_BUILD_TOOLS=OFF -DCLANG_INCLUDE_TESTS=OFF -DCLANG_INCLUDE_DOCS=OFF -DCLANG_ENABLE_ARCMT=OFF \
    -DLLVM_PARALLEL_LINK_JOBS=2
  cmake --build "$WORK/build" -j "$JOBS"
  cmake --install "$WORK/build"
  mv "$WORK/llvm/lib" "$WORK/llvm/lib_x86_64"
fi

cmake -S metadata-generator -B "$WORK/generator" "${TOOLCHAIN[@]}" \
  -DMETADATA_BINARY_ARCH=x86_64 -DNS_LLVM_ROOT="$WORK/llvm"
cmake --build "$WORK/generator" -j "$JOBS"

CARGO_HOME="$WORK/cargo" CARGO_TARGET_DIR="$WORK/rust" CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=$MINGW-gcc-posix \
  RUSTFLAGS="--remap-path-prefix=$PWD=nativescript --remap-path-prefix=$WORK/cargo=cargo" \
  cargo build --release -p nativescript-metadata --bin ns-metadata-filter --target x86_64-pc-windows-gnu

rm -rf "$OUT"
mkdir -p "$OUT/lib"
cp "$WORK/generator/bin/metadata-generator.exe" "$WORK/rust/x86_64-pc-windows-gnu/release/ns-metadata-filter.exe" "$OUT/"
cp -R "$WORK/generator/bin/lib/clang" "$OUT/lib/"
$MINGW-strip "$OUT"/*.exe
ls -l "$OUT"
