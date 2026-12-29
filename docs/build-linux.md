# Building on Linux

For x86-64 Ubuntu 24.04+ and Pop!_OS 24.04+. For Windows see [build-windows.md](build-windows.md).

## 1. Prerequisites

These are the only system packages needed; this is the one step that uses `sudo`:

```bash
sudo apt update
sudo apt install git curl g++ python3-venv
```

| Package | Why |
|---|---|
| `git` | gets this repository and whisper.cpp |
| `curl` | downloads the Rust installer |
| `g++` (brings `gcc`) | compiles whisper.cpp and links the program |
| `python3-venv` (brings `python3`) | installs CMake, Ninja, Zig and cargo-zigbuild inside this folder |

Do not install Rust, CMake, Ninja or Zig yourself: the scripts put fixed versions into `.tools/` inside
this folder, without sudo, and stop if a download does not match its expected hash.

The first build needs internet access to `github.com`, `pypi.org`, `static.rust-lang.org` and `crates.io`.

## 2. Get the source

Use a path **without spaces** (the compiler flags cannot carry one). Clone with git; a ZIP download lacks
whisper.cpp. If GitHub asks you to log in, your account needs access to the repository.

```bash
git clone --recurse-submodules <this repository>
cd x-transcriber-rs
```

## 3. Build

```bash
./scripts/build.sh linux      # dist/x-transcriber
```

The first run also installs the tools (it runs `scripts/setup.sh`, which can be run on its own) and
fetches whisper.cpp if it is missing. The hash is written to `dist/SHA256SUMS`.

Builds use 2 jobs by default; set `JOBS=8` to go faster on a well-cooled machine.

`./scripts/build.sh windows` cross-compiles `dist/x-transcriber.exe`, and `./scripts/build.sh` alone builds
both. No extra packages are needed, but the `.exe` must be tested on a Windows machine.

After pulling changes, update the tools and whisper.cpp before building again:

```bash
./scripts/setup.sh
git submodule update --init --depth 1
```

## 4. Run and install

```bash
./dist/x-transcriber                  # needs a graphical session
./scripts/install-linux.sh            # optional: add it to the launcher, without sudo
./scripts/install-linux.sh --remove   # undo; keeps models and settings
```

## Run from source and checks

`env.sh` puts the tools in `.tools/` on the `PATH` of the current terminal only. Build once first, or run
`./scripts/setup.sh` and `git submodule update --init --depth 1`.

```bash
source scripts/env.sh
cargo run -p x-transcriber
```

The checks, in the same terminal:

```bash
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

The tests need [FFmpeg](https://ffmpeg.org) (`sudo apt install ffmpeg`): without it two of them fail and others
are skipped. Building does not need it, but without it the program cannot read
[some formats](../README.md#formats). Tests that need a model are skipped unless its file is in `models/` in
this folder.

## Disk space and removing everything

Measured on one machine: `.tools/` 2.1 GB; `target/` 1.4 GB after building only the Linux program,
7.5 GB after also building the `.exe` and running the checks. Allow 5 GB free for the Linux build
alone, 11 GB for everything.

To undo, run `install-linux.sh --remove` if you installed the program, then delete the whole folder.
Builds also leave caches in `~/.cache/pip`, `~/.cache/zig` and `~/.cache/cargo-zigbuild`; other programs may
share the first two.

## Troubleshooting

| Message | What to do |
|---|---|
| `ensurepip is not available` | Install `python3-venv` (section 1). |
| `--remap-path-prefix must contain '=' between FROM and TO` | The path contains a space; move the folder. |
| `cannot execute: required file not found` after moving the folder | Delete `.tools/` and build again: the tools remember the old path. |
| `truncated_file_keeps_the_beginning` and `wav_with_a_placeholder_length_is_not_damaged` fail | Install FFmpeg (see the checks above). |
| pip's `DO NOT MATCH THE HASHES` or `sha256sum: WARNING` | The download was damaged or replaced. Try again; if it repeats, do not bypass it. |
