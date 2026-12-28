# X Transcriber

Private, offline transcription of audio and video files for Ubuntu 24.04+, Pop!_OS 24.04+ and Windows 11.
One executable per system: no Python, no installer, no account.

## Privacy

Audio and transcripts never leave the computer. The app uses the network only when you press **Download** to fetch a model, and the button says how large it is and where it comes from. There is no telemetry and no update check.

Windows itself uses the network to open files on other computers, so paths such as `\\server\share` and mapped network drives are refused for both recordings and transcripts. The app cannot recognise every case: shares mounted on Linux, links to network folders, and folders that OneDrive, Dropbox and similar programs sync look like local ones. If a recording is confidential, keep it and `output_dir` out of those.

For fully offline use, put the model files in a folder named `models` beside the executable.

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

## Run

```bash
./dist/x-transcriber              # open the window
./dist/x-transcriber FILE         # open it with a file already selected
```

On Windows, open `x-transcriber.exe`. The first time, press **Download** to get a model.

To run from source while developing (after `./scripts/setup.sh` and `git submodule update --init --depth 1`):

```bash
source scripts/env.sh
cargo run -p x-transcriber
```

## Models

| Name | File | Size | Notes |
|---|---|---|---|
| Fast (recommended) | `ggml-parakeet-tdt-0.6b-v3-q8_0.bin` | 669 MB | 25 European languages, detected automatically |
| Whisper large-v3-turbo | `ggml-large-v3-turbo-q5_0.bin` | 574 MB | More languages, much slower |
| Small | `ggml-base-q5_1.bin` | 60 MB | For little memory; much less accurate |

Every model is checked against a pinned SHA-256 after downloading and each time it is loaded, also if you copied it by hand. They are stored in `~/.local/share/x-transcriber/models` or `%LOCALAPPDATA%\x-transcriber\models`.
Models from the older Python app (Faster-Whisper) use another format and cannot be reused.

## Output

Next to the source file: `NAME.txt`, `NAME-timestamps.txt` and `NAME.srt`. Existing files are never overwritten.
Other users of the computer cannot read them, even in a shared folder. Administrators can, and drives without permissions, such as most USB sticks (FAT, exFAT), do not protect them.
To use another folder, set `output_dir` in `~/.config/x-transcriber/settings.json` (`%APPDATA%\x-transcriber\settings.json` on Windows).
On Windows write it with forward slashes, such as `"C:/Users/me/Transcripts"`.

## Formats

aac, flac, m4a, mp3, oga, ogg, opus, wav, wma, mp4, mkv, mov, webm.
WMA, AC-3, surround (more than two channels) AAC/Opus and some HE-AAC files need [FFmpeg](https://ffmpeg.org) installed.
A recording can last up to 6 hours, which limits the memory used; split longer ones.

## Command line

```bash
x-transcriber --cli [--model fast|turbo|base] [--language es|en|auto] [--stdout] FILE...
```

On Windows the prompt does not wait for the program; use `start /wait`.

## Requirements

A 64-bit processor with AVX2 (most from 2015 on) and 4 GB of memory.
The Windows executable is not signed, so SmartScreen may ask for confirmation the first time.

## Credits

[whisper.cpp](https://github.com/ggml-org/whisper.cpp) (MIT), [Slint](https://slint.dev) (GPLv3 or royalty-free licence), [Symphonia](https://github.com/pdeljanov/Symphonia) (MPL-2.0), NVIDIA Parakeet TDT 0.6B v3 (CC-BY-4.0), OpenAI Whisper (MIT).
