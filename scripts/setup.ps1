# Installs every build tool into .tools\ (no admin, nothing outside this folder).
# Needs: git, Python 3, Visual Studio C++ tools and Windows SDK (docs/build-windows.md).
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'  # the progress bar slows downloads in 5.1
. "$PSScriptRoot\prereqs.ps1"

$RUSTUP = '1.29.4'
$RUSTUP_SHA256 = '0dc87b5146cae6cc2f7dd73ba0c44d5937cdbb50b3937d6a5bb3b9a8f303876b'
$ZIGBUILD = '0.25.1'
$ZIGBUILD_SHA256 = '41f3d0b3c155c14d601e2c7a599b588de9e5b7a7ba57021a789d6b5164ba255a'

# Native programs report failure in $LASTEXITCODE; their progress on stderr is not an error.
function Invoke-Tool {
    $ErrorActionPreference = 'Continue'
    $exe = $args[0]; $rest = @($args | Select-Object -Skip 1)
    & $exe @rest
    if ($LASTEXITCODE) { throw "$exe failed (exit code $LASTEXITCODE)" }
}

function Get-Verified($url, $file, $sha256) {
    Invoke-WebRequest -UseBasicParsing $url -OutFile $file
    if ((Get-FileHash $file -Algorithm SHA256).Hash -ne $sha256) {
        Remove-Item $file
        throw "Hash mismatch, file deleted: $url"
    }
}

# Put back what env.ps1 changes, so it does not stay in the caller's window.
$saved = @{}
foreach ($name in 'PATH', 'RUSTUP_HOME', 'CARGO_HOME', 'CMAKE_GENERATOR', 'CARGO_ZIGBUILD_ZIG_PATH',
    'CARGO_BUILD_JOBS', 'CMAKE_BUILD_PARALLEL_LEVEL') { $saved[$name] = [Environment]::GetEnvironmentVariable($name) }
try {
    . "$PSScriptRoot\env.ps1"
    Push-Location -LiteralPath $ROOT
    New-Item -ItemType Directory -Force .tools\download, .tools\zigbuild | Out-Null

    if (-not (Test-Path .tools\py\Scripts\pip.exe)) { Invoke-Tool $python -m venv .tools\py }
    Invoke-Tool .tools\py\Scripts\python.exe -m pip install -q --disable-pip-version-check --no-cache-dir `
        --require-hashes --only-binary ':all:' -r scripts\requirements-windows.txt

    $have = if (Test-Path .tools\cargo\bin\rustup.exe) { Invoke-Tool .tools\cargo\bin\rustup.exe --version 2>$null }
    if ("$have" -notlike "rustup $RUSTUP *") {
        Get-Verified "https://static.rust-lang.org/rustup/archive/$RUSTUP/x86_64-pc-windows-msvc/rustup-init.exe" `
            .tools\download\rustup-init.exe $RUSTUP_SHA256
        Invoke-Tool .tools\download\rustup-init.exe -y --no-modify-path --default-toolchain none
    }

    $have = if (Test-Path .tools\zigbuild\cargo-zigbuild.exe) { Invoke-Tool .tools\zigbuild\cargo-zigbuild.exe --version }
    if ("$have" -ne "cargo-zigbuild $ZIGBUILD") {
        Get-Verified "https://github.com/rust-cross/cargo-zigbuild/releases/download/v$ZIGBUILD/cargo-zigbuild-x86_64-pc-windows-msvc.zip" `
            .tools\download\cargo-zigbuild.zip $ZIGBUILD_SHA256
        Expand-Archive -Force .tools\download\cargo-zigbuild.zip .tools\zigbuild
    }
    Remove-Item -Recurse -Force .tools\download

    # Installs what rust-toolchain.toml says, also when an older setup left another version.
    # rustup checks what it downloads against the hashes in Rust's release manifest.
    Invoke-Tool .tools\cargo\bin\rustup.exe toolchain install --no-self-update
    Invoke-Tool cargo --version
    Invoke-Tool cmake --version | Select-Object -First 1
    Invoke-Tool $env:CARGO_ZIGBUILD_ZIG_PATH version
    Write-Host 'Toolchain ready.'
}
finally {
    Pop-Location
    foreach ($name in $saved.Keys) { Set-Item "env:$name" $saved[$name] }
}
