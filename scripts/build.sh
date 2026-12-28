#!/usr/bin/env bash
# Builds release executables into dist/. Usage: scripts/build.sh [linux|windows|all]
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/env.sh"
cd "$ROOT"
what="${1:-all}"
case "$what" in linux|windows|all) ;; *) echo "Usage: $0 [linux|windows|all]" >&2; exit 2 ;; esac

[[ -x "$CARGO_HOME/bin/cargo" && -x .tools/zig ]] || ./scripts/setup.sh
[[ -f vendor/whisper.cpp/CMakeLists.txt ]] || git submodule update --init --depth 1
mkdir -p dist

# Keep local paths (and the user name in them) out of the executables.
export RUSTFLAGS="--remap-path-prefix=$CARGO_HOME=cargo --remap-path-prefix=$ROOT=."
export CFLAGS="-ffile-prefix-map=$CARGO_HOME=cargo -ffile-prefix-map=$ROOT=."
export CXXFLAGS="$CFLAGS"

if [[ "$what" != windows ]]; then
  cargo build --release --locked -p x-transcriber
  install -m 755 target/release/x-transcriber dist/x-transcriber
fi
if [[ "$what" != linux ]]; then
  cargo zigbuild --release --locked -p x-transcriber --target x86_64-pc-windows-gnu
  install -m 644 target/x86_64-pc-windows-gnu/release/x-transcriber.exe dist/x-transcriber.exe
fi
for f in dist/x-transcriber dist/x-transcriber.exe; do
  if [[ -f $f ]] && grep -qaF "$HOME" "$f"; then echo "warning: $f contains local paths" >&2; fi
done
cd dist
files=(); for f in x-transcriber x-transcriber.exe; do [[ -f $f ]] && files+=("$f"); done
sha256sum "${files[@]}" > SHA256SUMS
ls -lh "${files[@]}"
