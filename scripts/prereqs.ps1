# Dot-sourced by setup.ps1 and build.ps1: reports every missing prerequisite at once
# (it installs none of them) and sets $python.
function Find-Python {
    $ErrorActionPreference = 'Continue'  # the Microsoft Store alias writes to stderr
    foreach ($name in 'py', 'python', 'python3') {
        if (-not (Get-Command $name -CommandType Application -ErrorAction SilentlyContinue)) { continue }
        $exe = & $name -c 'import sys, venv, ensurepip; print(sys.executable if sys.version_info >= (3, 8) else str())' 2>$null
        if ($LASTEXITCODE -eq 0 -and $exe) { return $exe }
    }
}

$missing = @()
if (-not (Get-Command git -CommandType Application -ErrorAction SilentlyContinue)) {
    $missing += "Git:`n      winget install --id Git.Git -e"
}
$python = Find-Python
if (-not $python) {
    $missing += "Python 3.8 or newer (the Microsoft Store alias 'python' does not count):`n      winget install --id Python.Python.3.13 -e"
}
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$msvc = (Test-Path -LiteralPath $vswhere) -and
    (& $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath)
$kits = (Get-ItemProperty 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows Kits\Installed Roots' -ErrorAction SilentlyContinue).KitsRoot10
$sdk = $kits -and (Test-Path "$kits\Lib\*\um\x64\kernel32.lib")
if (-not ($msvc -and $sdk)) {
    $what = @(if (-not $msvc) { 'MSVC x64 C++ tools' }; if (-not $sdk) { 'Windows SDK' }) -join ' and '
    $missing += "$what (needs admin rights; if Visual Studio is already installed,`n    add 'Desktop development with C++' in the Visual Studio Installer instead):`n      winget install --id Microsoft.VisualStudio.BuildTools -e --override `"--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended`""
}
if ($missing) {
    Write-Host "Missing prerequisites:`n"
    $missing | ForEach-Object { Write-Host "  - $_`n" }
    throw 'Install what is listed above, open a new PowerShell window and run this again. See docs/build-windows.md.'
}
