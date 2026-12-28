//! `--cli`: the same pipeline without a window. Never touches the network.

use std::{
    io::{IsTerminal, Write},
    process::ExitCode,
    sync::atomic::AtomicBool,
};

use crate::{
    args::CliOptions,
    local, models, output,
    pipeline::{Error, Job, Real, Runner, Stage, DAMAGED},
    settings::Settings,
};

pub fn run(options: &CliOptions) -> ExitCode {
    let settings = match Settings::load() {
        Ok(settings) => settings,
        Err(message) => {
            eprintln!("x-transcriber: {message}");
            return ExitCode::FAILURE;
        }
    };
    let model = options.model.unwrap_or(settings.model);
    let language = options.language.unwrap_or(settings.language);
    if options.language.is_some() && !model.chooses_language() {
        eprintln!(
            "Note: the '{}' model detects the language by itself.",
            model.id
        );
    }
    let Some(model_path) = models::find(model) else {
        eprintln!(
            "x-transcriber: the '{}' model is not on this computer. Download it from the window, \
             or put {} in one of these folders:",
            model.id, model.file_name
        );
        for folder in models::search_dirs() {
            eprintln!("  {}", folder.display());
        }
        return ExitCode::FAILURE;
    };
    let folder = settings.output_folder();
    // Before the work, not after it.
    if let (Some(folder), false) = (&folder, options.stdout) {
        if let Err(message) = local::check(folder) {
            eprintln!("x-transcriber: output_dir: {message}");
            return ExitCode::FAILURE;
        }
    }

    let mut runner = Runner::new(Real);
    let cancel = AtomicBool::new(false);
    let interactive = std::io::stderr().is_terminal();
    let mut status = ExitCode::SUCCESS;
    for source in &options.files {
        eprintln!("{}", source.display());
        let job = Job {
            source,
            model,
            model_path: &model_path,
            language,
        };
        let mut shown = 0;
        let result = runner.run(&job, &cancel, &mut |stage| {
            if let Stage::Transcribing(fraction) = stage {
                let percent = (fraction * 100.0) as u32;
                if interactive && percent != shown {
                    shown = percent;
                    eprint!("\rTranscribing {percent}%");
                }
            }
        });
        if interactive && shown > 0 {
            eprintln!();
        }
        let saved = result
            .map_err(|e| match e {
                Error::Cancelled => "Cancelled".to_string(),
                Error::Failed(m) => m,
            })
            .and_then(|transcript| {
                if transcript.damaged {
                    eprintln!("Warning: {DAMAGED}");
                }
                let segments = transcript.segments;
                if options.stdout {
                    writeln!(std::io::stdout(), "{}", output::plain_text(&segments))
                        .map_err(|e| format!("could not write: {e}"))
                } else {
                    let files = output::save(source, folder.as_deref(), &segments)?;
                    for file in files {
                        eprintln!("Saved {}", file.display());
                    }
                    Ok(())
                }
            });
        if let Err(message) = saved {
            eprintln!("x-transcriber: {message}");
            status = ExitCode::FAILURE;
        }
    }
    status
}
