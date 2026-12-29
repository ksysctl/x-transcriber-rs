# Building on Linux

Ubuntu 24.04+ and Pop!_OS 24.04+. For Windows see [build-windows.md](build-windows.md).

## Build

Needs `git`, `curl`, `gcc`/`g++` and `python3-venv` on x86-64 Linux. Everything else is installed into `.tools/` inside this folder, without sudo. Those tools have fixed versions, and the setup stops if a download does not match its expected hash.

```bash
git clone --recurse-submodules <this repository>
cd x-transcriber-rs
./scripts/build.sh            # dist/x-transcriber and dist/x-transcriber.exe
./scripts/build.sh linux      # only one of them
./scripts/install-linux.sh    # optional: add it to the launcher (--remove undoes it)
```

Builds use 2 jobs by default; set `JOBS=8` to go faster on a well-cooled machine.

## Run from source

To run from source while developing (after `./scripts/setup.sh` and `git submodule update --init --depth 1`):

```bash
source scripts/env.sh
cargo run -p x-transcriber
```
