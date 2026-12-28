use std::{ffi::OsString, path::PathBuf};

use crate::{models, settings::Language};

#[derive(Debug, PartialEq)]
pub enum Command {
    Gui { file: Option<PathBuf> },
    Cli(CliOptions),
    Help,
    Version,
}

#[derive(Debug, Default, PartialEq)]
pub struct CliOptions {
    /// `None` means "use the saved setting".
    pub model: Option<&'static models::Model>,
    pub language: Option<Language>,
    pub stdout: bool,
    pub files: Vec<PathBuf>,
}

pub fn help() -> String {
    let mut text = String::from(
        "X Transcriber: private, offline transcription.

Usage:
  x-transcriber [FILE]                    open the window
  x-transcriber --cli [OPTIONS] FILE...   transcribe without a window

Options (with --cli):
  --model ID          model to use (default: the one saved in the window)
  --language CODE     es, en or auto (default: the saved one)
  --stdout            print the text instead of writing files
  --help              show this help
  --version           show the version

Without --stdout, NAME.txt, NAME-timestamps.txt and NAME.srt are written next
to each file (or in output_dir from the settings file). Nothing is overwritten.
The command line never downloads anything.

Models:
",
    );
    for model in models::CATALOGUE {
        text.push_str(&format!("  {:<8}{}\n", model.id, model.name));
    }
    if cfg!(windows) {
        text.push_str(
            "\nOn Windows the prompt does not wait for this program. In scripts use\n\
             'start /wait' or pipe the output.\n",
        );
    }
    text
}

pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Command, String> {
    let mut args = args.into_iter();
    let mut cli = false;
    let mut cli_only = None;
    let mut options = CliOptions::default();
    let mut only_files = false;
    while let Some(arg) = args.next() {
        let text = arg.to_str().unwrap_or("");
        if only_files || !text.starts_with('-') || text == "-" {
            options.files.push(arg.into());
            continue;
        }
        let (flag, inline) = match text.split_once('=') {
            Some((flag, value)) => (flag, Some(value.to_string())),
            None => (text, None),
        };
        let mut value = || {
            inline
                .clone()
                .or_else(|| args.next().and_then(|v| v.into_string().ok()))
                .ok_or_else(|| format!("{flag} needs a value"))
        };
        match flag {
            "--" => only_files = true,
            "--help" | "-h" => return Ok(Command::Help),
            "--version" | "-V" => return Ok(Command::Version),
            "--cli" => cli = true,
            "--stdout" => {
                options.stdout = true;
                cli_only = Some("--stdout");
            }
            "--model" => {
                let id = value()?;
                options.model =
                    Some(models::by_id(&id).ok_or_else(|| format!("unknown model '{id}'"))?);
                cli_only = Some("--model");
            }
            "--language" => {
                let code = value()?;
                options.language =
                    Some(Language::from_code(&code).ok_or_else(|| {
                        format!("unknown language '{code}' (use es, en or auto)")
                    })?);
                cli_only = Some("--language");
            }
            _ => return Err(format!("unknown option '{text}'")),
        }
    }
    if cli {
        if options.files.is_empty() {
            return Err("--cli needs at least one file".into());
        }
        return Ok(Command::Cli(options));
    }
    if let Some(flag) = cli_only {
        return Err(format!("{flag} only works with --cli"));
    }
    if options.files.len() > 1 {
        return Err("the window opens one file at a time".into());
    }
    Ok(Command::Gui {
        file: options.files.pop(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(args: &[&str]) -> Result<Command, String> {
        parse(args.iter().map(OsString::from))
    }

    #[test]
    fn window_mode() {
        assert_eq!(run(&[]), Ok(Command::Gui { file: None }));
        assert_eq!(
            run(&["a.mp3"]),
            Ok(Command::Gui {
                file: Some("a.mp3".into())
            })
        );
        assert!(run(&["a.mp3", "b.mp3"]).is_err());
        assert!(run(&["--stdout"]).is_err());
    }

    #[test]
    fn command_line_mode() {
        let Ok(Command::Cli(options)) = run(&[
            "--cli",
            "--model",
            "base",
            "--language=en",
            "--stdout",
            "a.mp3",
            "--",
            "-b.wav",
        ]) else {
            panic!("expected cli");
        };
        assert_eq!(options.model.map(|m| m.id), Some("base"));
        assert_eq!(options.language, Some(Language::English));
        assert!(options.stdout);
        assert_eq!(
            options.files,
            [PathBuf::from("a.mp3"), PathBuf::from("-b.wav")]
        );
    }

    #[test]
    fn errors_and_info() {
        assert!(run(&["--cli"]).is_err());
        assert!(run(&["--cli", "--model", "nope", "a.mp3"]).is_err());
        assert!(run(&["--cli", "--language", "fr", "a.mp3"]).is_err());
        assert!(run(&["--cli", "a.mp3", "--model"]).is_err());
        assert!(run(&["--bogus"]).is_err());
        assert_eq!(run(&["--help"]), Ok(Command::Help));
        assert_eq!(run(&["--cli", "--version"]), Ok(Command::Version));
        for model in models::CATALOGUE {
            assert!(help().contains(model.id));
        }
    }
}
