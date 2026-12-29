# Building on Windows

For 64-bit (x86-64) Windows 11. Nothing needs to be installed beforehand except what is listed here.
All commands are for PowerShell: press Start, type `powershell` and open **Windows PowerShell**.

## 1. Prerequisites

Install these three yourself; the scripts check for them and never install them.
`winget` is part of Windows 11 (if the command is missing, get
[App Installer](https://learn.microsoft.com/windows/package-manager/winget/)).

| Program | Why | Install | Or download |
|---|---|---|---|
| Git for Windows | gets this repository and whisper.cpp | `winget install --id Git.Git -e` | [git-scm.com](https://git-scm.com/downloads/win) |
| Python 3.8 or newer | installs CMake, Ninja and Zig inside this folder | `winget install --id Python.Python.3.13 -e` | [python.org](https://www.python.org/downloads/windows/) |
| Visual Studio Build Tools, "Desktop development with C++" (MSVC x64 tools and Windows SDK) | Rust compiles its build scripts with Microsoft's compiler and linker | see below | [Visual Studio downloads](https://visualstudio.microsoft.com/downloads/) ("Build Tools") |

The Build Tools need administrator rights (Windows asks) and are a large download of several GB:

```powershell
winget install --id Microsoft.VisualStudio.BuildTools -e --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```

If Visual Studio is already installed, open **Visual Studio Installer**, press **Modify** and tick
**Desktop development with C++** instead.

**Then close PowerShell and open it again**, so that it finds the new programs. Check them:

```powershell
git --version
py -3 --version
& "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath   # prints a folder
Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\Lib"   # lists an SDK version
```

Typing `python` on a new Windows can open the Microsoft Store: that is a placeholder, not Python.
Install Python as above; the placeholders can be turned off in Settings under "App execution aliases".

## 2. Get the source

Use a short path **without spaces** (the C compiler flags cannot carry one), so not below a user
folder such as `C:\Users\John Smith`. Clone with git; a ZIP download lacks whisper.cpp.

```powershell
mkdir C:\src -Force
cd C:\src
git clone --recurse-submodules <this repository>
cd x-transcriber-rs
```

## 3. Build

A new Windows does not run PowerShell scripts by default. This allows it for one command:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\build.ps1
```

The result is `dist\x-transcriber.exe` with its hash in `dist\SHA256SUMS`. The Linux executable is
[built on Linux](build-linux.md).

The first run downloads the tools into `.tools\` (it runs `scripts\setup.ps1`, which can also be run
on its own) and compiles everything, which takes a while. The tools have fixed versions, and the setup
stops if a download does not match its expected hash. Run it again after pulling changes.

Builds use 2 jobs by default. To go faster on a well-cooled machine, run `$env:JOBS = 8` first.

## 4. Run and install

```powershell
.\dist\x-transcriber.exe      # or double-click it
```

To add "X Transcriber" to your Start menu (no administrator rights):

```powershell
powershell -ExecutionPolicy Bypass -File scripts\install-windows.ps1
powershell -ExecutionPolicy Bypass -File scripts\install-windows.ps1 -Remove   # undo
```

It copies the program to `%LOCALAPPDATA%\Programs\x-transcriber`. `-Remove` keeps models and settings.
Close the program before installing a newer build or removing it.

## Run from source and checks

`env.ps1` puts the tools in `.tools\` on the `PATH` of the current window only. It has to be loaded with
a dot and a space in front, after allowing scripts in that window:

```powershell
Set-ExecutionPolicy -Scope Process -ExecutionPolicy Bypass
. .\scripts\env.ps1
cargo-zigbuild run -p x-transcriber --target x86_64-pc-windows-gnu
```

Run `build.ps1` once before this. The checks, in the same window:

```powershell
cargo fmt --check
cargo-zigbuild clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings
cargo-zigbuild test --workspace --target x86_64-pc-windows-gnu
```

Plain `cargo run`, `cargo clippy` and `cargo test` would build with Microsoft's compiler, which this
project does not support.

[FFmpeg](https://ffmpeg.org) is optional: without it the tests that need it are skipped, and the
program cannot read [some formats](../README.md#formats). The scripts do not install it.
To get it: `winget install --id Gyan.FFmpeg -e`, open a new window, and check with `ffmpeg -version`.

## Disk space and removing everything

Measured on one machine, not counting Git, Python and the Build Tools (several GB; the Visual Studio
Installer shows the size): `.tools\` 1 GB, `target\` 1.2 GB after a build and about 3.8 GB after also
running the checks, plus some 0.4 GB of Zig cache outside the folder. Allow 6 GB free.

Everything the scripts install is inside `.tools\`. To undo:

- Delete `.tools\` (tools), `target\` (build files) and `dist\`, or the whole folder.
- Builds also leave caches in `%LOCALAPPDATA%\zig` and `%LOCALAPPDATA%\cargo-zigbuild`; they can be deleted.
- Run `install-windows.ps1 -Remove` first if you installed the program.
- Git, Python and the Build Tools are removed in Settings under "Installed apps".

## Troubleshooting

| Message | What to do |
|---|---|
| `running scripts is disabled on this system` | Use the `powershell -ExecutionPolicy Bypass -File ...` form, or `Set-ExecutionPolicy -Scope Process -ExecutionPolicy Bypass` in that window. |
| `Missing prerequisites` | Run the commands it lists, then open a new PowerShell window. |
| `Python was not found; run without arguments to install from the Microsoft Store` | That is the Store placeholder; install Python (section 1). |
| `The repository path contains a space` | Move the folder, for example to `C:\src`. |
| `Hash mismatch, file deleted` or pip's `DO NOT MATCH THE HASHES` | The download was damaged or replaced; nothing from it was run. Try again; if it repeats, do not bypass it (check proxy or antivirus, then report it). |
| `component download failed`, `decryption ... failed`, `failed (exit code N)` | Read the lines above it. For network errors, run the same command again (finished steps are not repeated). |
| `git ... submodule` fails or `not a git repository` | Clone with git (section 2). |
| `Access to the path ... is denied` while installing | Close X Transcriber first. |
| `warning: ... contains local paths` | The program works, but holds your user folder name; do not share that file. |
| SmartScreen blocks the program | The executable is not signed: "More info", then "Run anyway". |
