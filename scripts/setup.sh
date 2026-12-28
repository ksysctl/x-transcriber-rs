#!/usr/bin/env bash
# Installs every build tool into .tools/ (no sudo, nothing outside this folder).
# Needs: python3 with venv, gcc/g++, curl, git.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/env.sh"
cd "$ROOT"
RUST=1.101.0
RUSTUP=1.29.4
RUSTUP_SHA256=dd881cd289f588cae10e098b675fe77e2dc66cba7246a2ef2381f33a0f363c13
mkdir -p .tools
[[ -x .tools/py/bin/pip ]] || python3 -m venv .tools/py
.tools/py/bin/pip install -q --require-hashes -r scripts/requirements.txt
printf '#!/bin/sh\nexec "%s/.tools/py/bin/python" -m ziglang "$@"\n' "$ROOT" > .tools/zig
chmod +x .tools/zig
if [[ ! -x "$CARGO_HOME/bin/cargo" ]]; then
  curl -sSf "https://static.rust-lang.org/rustup/archive/$RUSTUP/x86_64-unknown-linux-gnu/rustup-init" -o .tools/rustup-init
  echo "$RUSTUP_SHA256  .tools/rustup-init" | sha256sum --check --quiet
  chmod +x .tools/rustup-init
  # rustup checks what it downloads against the hashes in Rust's release manifest.
  .tools/rustup-init -y --no-modify-path --default-toolchain "$RUST" --profile minimal -c clippy,rustfmt -t x86_64-pc-windows-gnu
fi
cargo --version && cmake --version | head -1 && .tools/zig version
echo "Toolchain ready."
