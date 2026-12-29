# Adds the built app to the current user's Start menu (no admin). Undo with -Remove.
param([switch]$Remove)
$ErrorActionPreference = 'Stop'
$ROOT = Split-Path -Parent $PSScriptRoot
$dir = "$env:LOCALAPPDATA\Programs\x-transcriber"
$bin = "$dir\x-transcriber.exe"
$lnk = Join-Path ([Environment]::GetFolderPath('Programs')) 'X Transcriber.lnk'
if ($Remove) {
    foreach ($file in $bin, $lnk) { if (Test-Path -LiteralPath $file) { Remove-Item -LiteralPath $file } }
    if ((Test-Path -LiteralPath $dir) -and -not (Get-ChildItem -LiteralPath $dir -Force)) { Remove-Item -LiteralPath $dir }
    Write-Host 'Removed. Models and settings were kept.'
    return
}
New-Item -ItemType Directory -Force $dir | Out-Null
Copy-Item -LiteralPath "$ROOT\dist\x-transcriber.exe" $bin
$shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut($lnk)
$shortcut.TargetPath = $bin
$shortcut.WorkingDirectory = $dir
$shortcut.Save()
Write-Host 'Installed. Look for "X Transcriber" in the Start menu.'
