# Source this file: puts the project-local toolchain on PATH.
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export RUSTUP_HOME="$ROOT/.tools/rustup" CARGO_HOME="$ROOT/.tools/cargo"
export PATH="$CARGO_HOME/bin:$ROOT/.tools/py/bin:$PATH"
export CMAKE_GENERATOR=Ninja CARGO_ZIGBUILD_ZIG_PATH="$ROOT/.tools/zig"
# Kept low on purpose: full-load builds overheat some laptops. Override with JOBS=N.
export CARGO_BUILD_JOBS="${JOBS:-2}" CMAKE_BUILD_PARALLEL_LEVEL="${JOBS:-2}"
