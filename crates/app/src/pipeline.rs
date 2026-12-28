//! File in, segments out. Shared by the window and the command line.

use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

use engine::{Options, Segment};

use crate::{
    local,
    models::{self, Model},
    settings::Language,
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Stage {
    Decoding,
    Loading,
    Transcribing(f32),
}

#[derive(Debug, PartialEq)]
pub struct Transcript {
    pub segments: Vec<Segment>,
    /// Part of the file could not be read.
    pub damaged: bool,
}

/// Shown when a transcript comes from a damaged file.
pub const DAMAGED: &str = "Part of the file is damaged, so some speech may be missing.";

#[derive(Debug, PartialEq)]
pub enum Error {
    Cancelled,
    Failed(String),
}

impl From<media::Error> for Error {
    fn from(error: media::Error) -> Self {
        match error {
            media::Error::Cancelled => Error::Cancelled,
            other => Error::Failed(other.to_string()),
        }
    }
}

impl From<engine::Error> for Error {
    fn from(error: engine::Error) -> Self {
        match error {
            engine::Error::Cancelled => Error::Cancelled,
            other => Error::Failed(other.to_string()),
        }
    }
}

/// The slow, external parts, so that the flow can be tested without models.
pub trait Backend {
    type Engine;
    fn decode(&self, path: &Path, cancel: &AtomicBool) -> Result<media::Audio, media::Error>;
    fn load(
        &self,
        model: &Model,
        path: &Path,
        cancel: &AtomicBool,
    ) -> Result<Self::Engine, engine::Error>;
    fn transcribe(
        &self,
        engine: &mut Self::Engine,
        pcm: &[f32],
        options: &Options,
        progress: &mut dyn FnMut(f32),
        cancel: &AtomicBool,
    ) -> Result<Vec<Segment>, engine::Error>;
}

pub struct Real;

impl Backend for Real {
    type Engine = engine::Engine;

    fn decode(&self, path: &Path, cancel: &AtomicBool) -> Result<media::Audio, media::Error> {
        media::decode(path, cancel)
    }

    fn load(
        &self,
        model: &Model,
        path: &Path,
        cancel: &AtomicBool,
    ) -> Result<Self::Engine, engine::Error> {
        engine::Engine::load(models::open_verified(model, path, cancel)?, model.kind)
    }

    fn transcribe(
        &self,
        engine: &mut Self::Engine,
        pcm: &[f32],
        options: &Options,
        progress: &mut dyn FnMut(f32),
        cancel: &AtomicBool,
    ) -> Result<Vec<Segment>, engine::Error> {
        engine.transcribe(pcm, options, progress, cancel)
    }
}

pub struct Job<'a> {
    pub source: &'a Path,
    pub model: &'static Model,
    pub model_path: &'a Path,
    pub language: Language,
}

pub fn threads() -> usize {
    num_cpus::get_physical().clamp(1, 4)
}

pub fn check_source(source: &Path) -> Result<(), Error> {
    local::check(source).map_err(Error::Failed)?;
    if !source.is_file() {
        return Err(Error::Failed(format!("No such file: {}", source.display())));
    }
    if !media::is_supported(source) {
        return Err(Error::Failed(format!(
            "This file type is not supported. Use one of: {}",
            media::EXTENSIONS.join(", ")
        )));
    }
    Ok(())
}

/// Keeps the last engine loaded, so a second run with the same model starts at once.
pub struct Runner<B: Backend = Real> {
    backend: B,
    cache: Option<(PathBuf, B::Engine)>,
}

impl<B: Backend> Runner<B> {
    pub fn new(backend: B) -> Self {
        Runner {
            backend,
            cache: None,
        }
    }

    pub fn run(
        &mut self,
        job: &Job,
        cancel: &AtomicBool,
        stage: &mut dyn FnMut(Stage),
    ) -> Result<Transcript, Error> {
        let check = || {
            if cancel.load(Ordering::Relaxed) {
                Err(Error::Cancelled)
            } else {
                Ok(())
            }
        };
        check_source(job.source)?;
        stage(Stage::Decoding);
        let audio = self.backend.decode(job.source, cancel)?;
        check()?;

        let mut engine = match self.cache.take() {
            Some((path, engine)) if path == job.model_path => engine,
            other => {
                drop(other); // free the old model before loading the next one
                stage(Stage::Loading);
                self.backend.load(job.model, job.model_path, cancel)?
            }
        };
        let options = Options {
            language: (job.model.chooses_language() && job.language != Language::Auto)
                .then(|| job.language.code().to_string()),
            threads: threads(),
        };
        let result = check().and_then(|()| {
            stage(Stage::Transcribing(0.0));
            self.backend
                .transcribe(
                    &mut engine,
                    &audio.samples,
                    &options,
                    &mut |p| stage(Stage::Transcribing(p.clamp(0.0, 1.0))),
                    cancel,
                )
                .map_err(Error::from)
        });
        // After a failure the engine may be in a bad state: load it afresh next time.
        if !matches!(result, Err(Error::Failed(_))) {
            self.cache = Some((job.model_path.to_path_buf(), engine));
        }
        let segments = result?;
        check()?;
        Ok(Transcript {
            segments,
            damaged: audio.damaged,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::tests::temp_dir;
    use std::cell::{Cell, RefCell};

    #[derive(Default)]
    struct Fake {
        loads: Cell<usize>,
        fail: Cell<bool>,
        languages: RefCell<Vec<Option<String>>>,
    }

    impl Backend for &Fake {
        type Engine = ();
        fn decode(&self, _: &Path, _: &AtomicBool) -> Result<media::Audio, media::Error> {
            Ok(media::Audio {
                samples: vec![0.0; 16],
                damaged: true,
            })
        }
        fn load(&self, _: &Model, _: &Path, _: &AtomicBool) -> Result<(), engine::Error> {
            self.loads.set(self.loads.get() + 1);
            Ok(())
        }
        fn transcribe(
            &self,
            _: &mut (),
            _: &[f32],
            options: &Options,
            progress: &mut dyn FnMut(f32),
            _: &AtomicBool,
        ) -> Result<Vec<Segment>, engine::Error> {
            self.languages.borrow_mut().push(options.language.clone());
            progress(1.5);
            if self.fail.get() {
                return Err(engine::Error::Failed("boom".into()));
            }
            Ok(Vec::new())
        }
    }

    #[test]
    fn caches_the_engine_and_passes_the_language() {
        let folder = temp_dir("pipeline");
        let source = folder.join("a.WAV");
        std::fs::write(&source, "x").unwrap();
        let fake = Fake::default();
        let mut runner = Runner::new(&fake);
        let cancel = AtomicBool::new(false);
        let mut stages = Vec::new();
        let job = |id: &str, path: &'static str, language| Job {
            source: &source,
            model: models::by_id(id).unwrap(),
            model_path: Path::new(path),
            language,
        };
        let transcript = runner
            .run(&job("turbo", "t", Language::English), &cancel, &mut |s| {
                stages.push(s)
            })
            .unwrap();
        assert!(transcript.damaged);
        assert_eq!(
            stages,
            [
                Stage::Decoding,
                Stage::Loading,
                Stage::Transcribing(0.0),
                Stage::Transcribing(1.0)
            ]
        );
        runner
            .run(&job("turbo", "t", Language::Auto), &cancel, &mut |_| {})
            .unwrap();
        assert_eq!(fake.loads.get(), 1);
        runner
            .run(&job("fast", "p", Language::English), &cancel, &mut |_| {})
            .unwrap();
        assert_eq!(fake.loads.get(), 2);
        assert_eq!(*fake.languages.borrow(), [Some("en".into()), None, None]);

        fake.fail.set(true);
        let failed = runner.run(&job("fast", "p", Language::Auto), &cancel, &mut |_| {});
        assert!(matches!(failed, Err(Error::Failed(_))));
        fake.fail.set(false);
        runner
            .run(&job("fast", "p", Language::Auto), &cancel, &mut |_| {})
            .unwrap();
        assert_eq!(fake.loads.get(), 3);

        cancel.store(true, Ordering::Relaxed);
        let cancelled = runner.run(&job("fast", "p", Language::Auto), &cancel, &mut |_| {});
        assert_eq!(cancelled, Err(Error::Cancelled));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn refuses_unknown_files() {
        assert!(check_source(Path::new("/nonexistent.wav")).is_err());
        assert!((1..=4).contains(&threads()));
    }
}
