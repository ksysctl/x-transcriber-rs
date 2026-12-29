# Builds dist\x-transcriber.exe. The Linux executable is built on Linux (build.sh).
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\prereqs.ps1"

function Invoke-Tool {
    $ErrorActionPreference = 'Continue'
    $exe = $args[0]; $rest = @($args | Select-Object -Skip 1)
    & $exe @rest
    if ($LASTEXITCODE) { throw "$exe failed (exit code $LASTEXITCODE)" }
}

# Put back what is changed here, so it does not stay in the caller's window.
$saved = @{}
foreach ($name in 'PATH', 'RUSTUP_HOME', 'CARGO_HOME', 'CMAKE_GENERATOR', 'CARGO_ZIGBUILD_ZIG_PATH',
    'CARGO_BUILD_JOBS', 'CMAKE_BUILD_PARALLEL_LEVEL', 'CARGO_ENCODED_RUSTFLAGS', 'CFLAGS', 'CXXFLAGS') {
    $saved[$name] = [Environment]::GetEnvironmentVariable($name)
}
try {
    . "$PSScriptRoot\env.ps1"
    Push-Location -LiteralPath $ROOT
    # The C compiler flags below are split at spaces, so they cannot carry such a path.
    if ($ROOT -match '\s') { throw "The repository path contains a space: move it, for example to C:\src. ($ROOT)" }

    $tools = "$env:CARGO_HOME\bin\cargo.exe", '.tools\zigbuild\cargo-zigbuild.exe', '.tools\py\Scripts\cmake.exe',
        '.tools\py\Scripts\ninja.exe', $env:CARGO_ZIGBUILD_ZIG_PATH
    if ($tools | Where-Object { -not (Test-Path -LiteralPath $_) }) { & "$PSScriptRoot\setup.ps1" }
    if (-not (Test-Path vendor\whisper.cpp\CMakeLists.txt)) { Invoke-Tool git submodule update --init --depth 1 }
    New-Item -ItemType Directory -Force dist | Out-Null

    # Keep local paths (and the user name in them) out of the executable.
    $env:CARGO_ENCODED_RUSTFLAGS = @("--remap-path-prefix=$env:CARGO_HOME=cargo", "--remap-path-prefix=$ROOT=.") -join [char]0x1f
    $env:CFLAGS = "-ffile-prefix-map=$env:CARGO_HOME=cargo -ffile-prefix-map=$ROOT=."
    $env:CXXFLAGS = $env:CFLAGS

    Invoke-Tool cargo zigbuild --release --locked -p x-transcriber --target x86_64-pc-windows-gnu
    Copy-Item target\x86_64-pc-windows-gnu\release\x-transcriber.exe dist\x-transcriber.exe

    $exe = "$ROOT\dist\x-transcriber.exe"
    $latin1 = [Text.Encoding]::GetEncoding(28591)  # one character per byte
    $bytes = $latin1.GetString([IO.File]::ReadAllBytes($exe))
    foreach ($form in $env:USERPROFILE, $env:USERPROFILE.Replace('\', '/')) {
        $needle = $latin1.GetString([Text.Encoding]::UTF8.GetBytes($form))
        if ($bytes.IndexOf($needle, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
            Write-Warning "$exe contains local paths"
            break
        }
    }
    $hash = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash.ToLower()
    [IO.File]::WriteAllText("$ROOT\dist\SHA256SUMS", "$hash  x-transcriber.exe`n")  # LF, no BOM
    Get-Item -LiteralPath $exe | ForEach-Object { '{0:N1} MB  {1}' -f ($_.Length / 1MB), $_.FullName }
}
finally {
    Pop-Location
    foreach ($name in $saved.Keys) { Set-Item "env:$name" $saved[$name] }
}
