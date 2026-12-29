# Dot-source this file (. .\scripts\env.ps1): puts the project-local toolchain on PATH.
$ROOT = Split-Path -Parent $PSScriptRoot
$env:RUSTUP_HOME = "$ROOT\.tools\rustup"; $env:CARGO_HOME = "$ROOT\.tools\cargo"
$env:PATH = (@("$env:CARGO_HOME\bin", "$ROOT\.tools\zigbuild", "$ROOT\.tools\py\Scripts") +
    ($env:PATH -split ';' | Where-Object { $_ -and -not $_.StartsWith("$ROOT\.tools\") })) -join ';'
$env:CMAKE_GENERATOR = 'Ninja'
$env:CARGO_ZIGBUILD_ZIG_PATH = "$ROOT\.tools\py\Lib\site-packages\ziglang\zig.exe"
# Kept low on purpose: full-load builds overheat some laptops. Override with $env:JOBS.
$env:CARGO_BUILD_JOBS = if ($env:JOBS) { $env:JOBS } else { '2' }
$env:CMAKE_BUILD_PARALLEL_LEVEL = $env:CARGO_BUILD_JOBS
