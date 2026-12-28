# X Transcriber (Rust)

Private, offline desktop transcription for Ubuntu 24.04+/Pop!_OS and Windows 11. One small executable per OS.

- `crates/engine`: whisper.cpp FFI. `crates/media`: file to 16 kHz mono PCM. `crates/app`: Slint UI, settings, models, output files.
- Always `source scripts/env.sh` before cargo. Tools live in `.tools/`; never install system packages.
- Audio and transcripts never leave the computer. The only allowed network use is a model download the user starts.
- Binaries are built locally with `scripts/build.sh`. Do not add CI jobs that build binaries.
- Keep the default 4 build jobs; heavier parallel builds overheat the development laptop.
- Checks: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
- Use Conventional Commits.
