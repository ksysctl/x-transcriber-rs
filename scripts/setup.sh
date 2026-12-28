#!/usr/bin/env bash
# Installs every build tool into .tools/ (no sudo, nothing outside this folder).
# Needs: python3 with venv, gcc/g++, curl, git.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/env.sh"
cd "$ROOT"
mkdir -p .tools
[[ -x .tools/py/bin/pip ]] || python3 -m venv .tools/py
.tools/py/bin/pip install -q "cmake==4.*" ninja "ziglang==0.17.1" cargo-zigbuild
printf '#!/bin/sh\nexec "%s/.tools/py/bin/python" -m ziglang "$@"\n' "$ROOT" > .tools/zig
chmod +x .tools/zig
if [[ ! -x "$CARGO_HOME/bin/cargo" ]]; then
  curl -sSf https://sh.rustup.rs -o .tools/rustup-init.sh
  sh .tools/rustup-init.sh -y --no-modify-path --profile minimal -c clippy,rustfmt -t x86_64-pc-windows-gnu
fi
cargo --version && cmake --version | head -1 && .tools/zig version
echo "Toolchain ready."
