# X Transcriber (Rust)

Private, offline desktop transcription for Ubuntu 24.04+/Pop!_OS and Windows 11. One small executable per OS.

- `crates/engine`: whisper.cpp FFI. `crates/media`: file to 16 kHz mono PCM. `crates/app`: Slint UI, settings, models, output files.
- Before cargo, always `source scripts/env.sh` (Windows PowerShell: `. .\scripts\env.ps1`). Tools live in `.tools/`; never install system packages.
- Audio and transcripts never leave the computer. The only allowed network use is a model download the user starts.
- Binaries are built locally with `scripts/build.sh` (Windows: `scripts\build.ps1`, see `docs/build-windows.md`). Do not add CI jobs that build binaries.
- Keep the default 2 build jobs; heavier parallel builds overheat the development laptop.
- Checks on Linux: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
- Checks on Windows (the GNU target, through cargo-zigbuild): `cargo fmt --check`, `cargo-zigbuild clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings`, `cargo-zigbuild test --workspace --target x86_64-pc-windows-gnu`.
- Use Conventional Commits.

# Behavioral guidelines

Read [docs/agent-guidelines.md](docs/agent-guidelines.md) before you start, and follow it.
The project rules above win if they conflict.

Source: https://github.com/multica-ai/andrej-karpathy-skills/blob/main/CLAUDE.md
