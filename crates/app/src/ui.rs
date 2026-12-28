//! The window. Slow work happens on other threads, which report back through a channel.

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
        Arc,
    },
    thread,
};

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::{
    download, local, models, output,
    pipeline::{self, Job, Real, Runner, Stage},
    settings::{self, Language, Settings},
};

slint::include_modules!();

/// Messages from background threads.
enum Event {
    Stage(Stage),
    Transcribed {
        text: String,
        damaged: bool,
        saved: Result<Vec<PathBuf>, String>,
    },
    Downloading(download::Progress),
    Downloaded,
    Cancelled,
    Failed(String),
}

#[derive(Clone)]
struct Events {
    sender: Sender<Event>,
    window: slint::Weak<MainWindow>,
}

impl Events {
    fn send(&self, event: Event) {
        if self.sender.send(event).is_ok() {
            // Fails only when the window is already gone.
            let _ = self
                .window
                .upgrade_in_event_loop(|w| w.invoke_poll_events());
        }
    }
}

struct Work {
    source: PathBuf,
    model: &'static models::Model,
    model_path: PathBuf,
    language: Language,
    output_dir: Option<PathBuf>,
    cancel: Arc<AtomicBool>,
}

struct State {
    settings: Settings,
    source: Option<PathBuf>,
    saved_folder: Option<PathBuf>,
    /// Set while something is running.
    cancel: Option<Arc<AtomicBool>>,
    choosing: bool,
}

fn save_settings(window: &MainWindow, settings: &Settings) {
    if let Some(path) = settings::path() {
        if let Err(message) = settings.save_choices_to(&path) {
            set_status(window, message, true);
        }
    }
}

fn set_status(window: &MainWindow, text: impl Into<SharedString>, failed: bool) {
    window.set_status(text.into());
    window.set_failed(failed);
}

/// Brings everything that depends on the chosen model, file and activity up to date.
fn refresh(window: &MainWindow, state: &State) {
    let model = state.settings.model;
    let present = models::find(model).is_some();
    window.set_hint(model.description.into());
    window.set_model_missing(!present);
    window.set_download_note(
        format!(
            "This model is not on this computer yet. Download {} MB from {} (one time). \
             Your files are never uploaded.",
            model.size_mb(),
            models::DOWNLOAD_HOST
        )
        .into(),
    );
    window.set_language_enabled(model.chooses_language());
    let language = if model.chooses_language() {
        state.settings.language
    } else {
        Language::Auto
    };
    let index = Language::ALL.iter().position(|l| *l == language);
    window.set_language_index(index.unwrap_or(0) as i32);
    window.set_busy(state.cancel.is_some());
    window.set_can_transcribe(present && state.source.is_some());
    window.set_can_open_folder(state.source.is_some());
}

fn select_source(window: &MainWindow, state: &mut State, path: PathBuf) {
    let name = path.file_name().unwrap_or(path.as_os_str());
    window.set_file_name(name.to_string_lossy().as_ref().into());
    window.set_transcript(SharedString::new());
    window.set_progress(0.0);
    match pipeline::check_source(&path) {
        Ok(()) => {
            state.source = Some(path);
            set_status(window, "File selected.", false);
        }
        Err(pipeline::Error::Failed(message)) => {
            state.source = None;
            set_status(window, message, true);
        }
        Err(pipeline::Error::Cancelled) => {}
    }
    state.saved_folder = None;
    refresh(window, state);
}

fn open_folder(folder: &Path) -> std::io::Result<()> {
    let program = if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    let mut child = std::process::Command::new(program).arg(folder).spawn()?;
    thread::spawn(move || child.wait());
    Ok(())
}

/// One thread owns the engine for the life of the window, so it can stay loaded.
fn worker(jobs: Receiver<Work>, events: Events) {
    let mut runner = Runner::new(Real);
    for work in jobs {
        let job = Job {
            source: &work.source,
            model: work.model,
            model_path: &work.model_path,
            language: work.language,
        };
        let mut last = None;
        let result = runner.run(&job, &work.cancel, &mut |stage| {
            // Only forward visible changes.
            let key = match stage {
                Stage::Transcribing(f) => Stage::Transcribing((f * 100.0).floor() / 100.0),
                other => other,
            };
            if last != Some(key) {
                last = Some(key);
                events.send(Event::Stage(key));
            }
        });
        events.send(match result {
            Ok(pipeline::Transcript { segments, damaged }) => Event::Transcribed {
                text: output::plain_text(&segments),
                damaged,
                saved: output::save(&work.source, work.output_dir.as_deref(), &segments),
            },
            Err(pipeline::Error::Cancelled) => Event::Cancelled,
            Err(pipeline::Error::Failed(message)) => Event::Failed(message),
        });
    }
}

fn start_download(model: &'static models::Model, cancel: Arc<AtomicBool>, events: Events) {
    thread::spawn(move || {
        let Some(folder) = models::user_dir() else {
            events.send(Event::Failed(
                "Could not find your data folder to save the model.".into(),
            ));
            return;
        };
        let destination = folder.join(model.file_name);
        let request = download::Request {
            url: model.url,
            destination: &destination,
            size: model.size,
            sha256: model.sha256,
        };
        let mut last = u64::MAX;
        let result = download::download(&request, &cancel, &mut |progress| {
            if let download::Progress::Bytes(bytes) = progress {
                let permille = bytes * 1000 / model.size;
                if permille == last {
                    return;
                }
                last = permille;
            }
            events.send(Event::Downloading(progress));
        });
        events.send(match result {
            Ok(()) => Event::Downloaded,
            Err(download::Error::Cancelled) => Event::Cancelled,
            Err(e) => Event::Failed(e.to_string()),
        });
    });
}

fn handle(window: &MainWindow, state: &mut State, event: Event) {
    let finished = !matches!(event, Event::Stage(_) | Event::Downloading(_));
    // After Cancel, late progress must not overwrite "Cancelling…".
    let cancelling = state
        .cancel
        .as_ref()
        .is_some_and(|c| c.load(Ordering::Relaxed));
    match event {
        Event::Stage(_) | Event::Downloading(_) if cancelling => return,
        Event::Stage(stage) => {
            let (text, fraction) = match stage {
                Stage::Decoding => ("Reading the file…".to_string(), None),
                Stage::Loading => ("Loading the model…".to_string(), None),
                Stage::Transcribing(f) => {
                    (format!("Transcribing… {}%", (f * 100.0).round()), Some(f))
                }
            };
            window.set_indeterminate(fraction.is_none());
            window.set_progress(fraction.unwrap_or(0.0));
            set_status(window, text, false);
        }
        Event::Downloading(download::Progress::Bytes(bytes)) => {
            let size = state.settings.model.size;
            window.set_indeterminate(false);
            window.set_progress(bytes as f32 / size as f32);
            set_status(
                window,
                format!(
                    "Downloading… {} of {} MB",
                    bytes / 1_000_000,
                    state.settings.model.size_mb()
                ),
                false,
            );
        }
        Event::Downloading(download::Progress::Verifying) => {
            window.set_indeterminate(true);
            set_status(window, "Checking the download…", false);
        }
        Event::Downloaded => {
            window.set_progress(1.0);
            set_status(window, "Model downloaded. It now works offline.", false);
        }
        Event::Transcribed {
            text,
            damaged,
            saved,
        } => {
            window.set_progress(1.0);
            let empty = text.is_empty();
            window.set_transcript(text.into());
            match saved {
                Ok(files) => {
                    let folder = files.first().and_then(|f| f.parent());
                    state.saved_folder = folder.map(Path::to_path_buf);
                    let names: Vec<_> = files
                        .iter()
                        .filter_map(|f| f.file_name())
                        .map(|n| n.to_string_lossy())
                        .collect();
                    let note = if empty { "No speech was found. " } else { "" };
                    let mut status = format!("{note}Saved {}", names.join(", "));
                    if damaged {
                        status = format!("{status}. {}", pipeline::DAMAGED);
                    }
                    set_status(window, status, damaged);
                }
                Err(message) => set_status(window, message, true),
            }
        }
        Event::Cancelled => {
            window.set_progress(0.0);
            set_status(window, "Cancelled.", false);
        }
        Event::Failed(message) => {
            window.set_progress(0.0);
            set_status(window, message, true);
        }
    }
    if finished {
        state.cancel = None;
        window.set_indeterminate(false);
        refresh(window, state);
    }
}

/// The same drawing as `packaging/x-transcriber.svg`, made in code to avoid an image decoder.
fn app_icon() -> slint::Image {
    const SIZE: u32 = 128;
    let mut buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(SIZE, SIZE);
    let inside = |x: f32, y: f32, left: f32, top: f32, w: f32, h: f32, r: f32| {
        let dx = (left + r - x).max(x - (left + w - r)).max(0.0);
        let dy = (top + r - y).max(y - (top + h - r)).max(0.0);
        dx * dx + dy * dy <= r * r
    };
    let blue = slint::Rgba8Pixel::new(0x34, 0x51, 0xb2, 0xff);
    let white = slint::Rgba8Pixel::new(0xff, 0xff, 0xff, 0xff);
    for (i, pixel) in buffer.make_mut_slice().iter_mut().enumerate() {
        let x = (i as u32 % SIZE) as f32 + 0.5;
        let y = (i as u32 / SIZE) as f32 + 0.5;
        *pixel = if inside(x, y, 56.0, 56.0, 16.0, 16.0, 8.0) {
            white
        } else if inside(x, y, 42.0, 48.0, 44.0, 32.0, 16.0) {
            blue
        } else if inside(x, y, 24.0, 32.0, 80.0, 64.0, 32.0) {
            white
        } else if inside(x, y, 0.0, 0.0, 128.0, 128.0, 24.0) {
            blue
        } else {
            slint::Rgba8Pixel::new(0, 0, 0, 0)
        };
    }
    slint::Image::from_rgba8(buffer)
}

fn strings(items: impl Iterator<Item = &'static str>) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        items.map(SharedString::from).collect::<Vec<_>>(),
    ))
}

pub fn run(file: Option<PathBuf>) -> Result<(), String> {
    let window = MainWindow::new().map_err(|e| e.to_string())?;
    // Only meaningful on Linux; an error just means a generic icon.
    let _ = slint::set_xdg_app_id(crate::APP_ID);

    let (settings, problem) = match Settings::load() {
        Ok(settings) => (settings, None),
        Err(message) => (Settings::default(), Some(message)),
    };
    let state = Rc::new(RefCell::new(State {
        settings,
        source: None,
        saved_folder: None,
        cancel: None,
        choosing: false,
    }));
    let (sender, receiver) = mpsc::channel();
    let events = Events {
        sender,
        window: window.as_weak(),
    };
    let (jobs, job_queue) = mpsc::channel::<Work>();
    let worker_events = events.clone();
    let worker_thread = thread::spawn(move || worker(job_queue, worker_events));

    window.set_app_icon(app_icon());
    window.set_model_names(strings(models::CATALOGUE.iter().map(|m| m.name)));
    window.set_language_names(strings(Language::ALL.iter().map(|l| l.name())));
    {
        let state = state.borrow();
        let index = models::CATALOGUE
            .iter()
            .position(|m| m.id == state.settings.model.id);
        window.set_model_index(index.unwrap_or(0) as i32);
        set_status(&window, "Choose an audio or video file.", false);
        refresh(&window, &state);
    }
    if let Some(file) = file {
        select_source(&window, &mut state.borrow_mut(), file);
    }
    if let Some(message) = problem {
        set_status(&window, message, true);
    }

    // Each handler gets its own handles; `weak` avoids a reference cycle.
    macro_rules! on {
        ($setter:ident, |$window:ident, $state:ident| $body:block) => {{
            let weak = window.as_weak();
            let shared = state.clone();
            window.$setter(move || {
                let Some($window) = weak.upgrade() else {
                    return;
                };
                let $state = &shared;
                $body
            });
        }};
    }

    on!(on_poll_events, |window, state| {
        while let Ok(event) = receiver.try_recv() {
            handle(&window, &mut state.borrow_mut(), event);
        }
    });

    on!(on_model_selected, |window, state| {
        let mut state = state.borrow_mut();
        if let Some(model) = models::CATALOGUE.get(window.get_model_index() as usize) {
            state.settings.model = model;
            save_settings(&window, &state.settings);
            refresh(&window, &state);
        }
    });

    on!(on_language_selected, |window, state| {
        let mut state = state.borrow_mut();
        if let Some(language) = Language::ALL.get(window.get_language_index() as usize) {
            state.settings.language = *language;
            save_settings(&window, &state.settings);
        }
    });

    on!(on_choose_file, |window, state| {
        if std::mem::replace(&mut state.borrow_mut().choosing, true) {
            return;
        }
        let dialog = rfd::AsyncFileDialog::new()
            .set_title("Choose an audio or video file")
            .add_filter("Audio and video", &extensions())
            .add_filter("All files", &["*"])
            .set_parent(&window.window().window_handle());
        let weak = window.as_weak();
        let state = state.clone();
        let spawned = slint::spawn_local(async move {
            let picked = dialog.pick_file().await;
            let mut state = state.borrow_mut();
            state.choosing = false;
            if let (Some(file), Some(window), None) = (picked, weak.upgrade(), &state.cancel) {
                select_source(&window, &mut state, file.path().to_path_buf());
            }
        });
        if let Err(e) = spawned {
            eprintln!("x-transcriber: could not open the file chooser: {e}");
        }
    });

    let jobs = Rc::new(RefCell::new(Some(jobs)));
    let job_sender = jobs.clone();
    on!(on_transcribe, |window, state| {
        let mut state = state.borrow_mut();
        let (Some(source), None) = (state.source.clone(), &state.cancel) else {
            return;
        };
        // Read again: the file may have been edited while the window was open.
        match Settings::load() {
            Ok(stored) => state.settings.output_dir = stored.output_dir,
            Err(message) => return set_status(&window, message, true),
        }
        let output_dir = state.settings.output_folder();
        if let Some(Err(message)) = output_dir.as_deref().map(local::check) {
            return set_status(&window, format!("output_dir: {message}"), true);
        }
        let model = state.settings.model;
        let Some(model_path) = models::find(model) else {
            refresh(&window, &state);
            return;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let work = Work {
            source,
            model,
            model_path,
            language: state.settings.language,
            output_dir,
            cancel: cancel.clone(),
        };
        if !job_sender
            .borrow()
            .as_ref()
            .is_some_and(|s| s.send(work).is_ok())
        {
            set_status(&window, "Internal error. Please restart the app.", true);
            return;
        }
        state.cancel = Some(cancel);
        window.set_transcript(SharedString::new());
        window.set_progress(0.0);
        window.set_indeterminate(true);
        set_status(&window, "Starting…", false);
        refresh(&window, &state);
    });

    let download_events = events.clone();
    on!(on_download, |window, state| {
        let mut state = state.borrow_mut();
        if state.cancel.is_some() {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        state.cancel = Some(cancel.clone());
        window.set_indeterminate(true);
        set_status(&window, "Connecting…", false);
        refresh(&window, &state);
        start_download(state.settings.model, cancel, download_events.clone());
    });

    on!(on_cancel, |window, state| {
        if let Some(cancel) = &state.borrow().cancel {
            cancel.store(true, Ordering::Relaxed);
            set_status(&window, "Cancelling…", false);
        }
    });

    let weak = window.as_weak();
    window.on_copied(move || {
        if let Some(window) = weak.upgrade() {
            set_status(&window, "Text copied.", false);
        }
    });

    on!(on_open_folder, |window, state| {
        let state = state.borrow();
        let folder = state.saved_folder.clone().or_else(|| {
            let parent = state.source.as_deref()?.parent()?;
            Some(if parent.as_os_str().is_empty() {
                PathBuf::from(".")
            } else {
                parent.to_path_buf()
            })
        });
        if let Some(folder) = folder {
            if let Err(e) = open_folder(&folder) {
                set_status(&window, format!("Could not open the folder: {e}"), true);
            }
        }
    });

    let closing = state.clone();
    window.window().on_close_requested(move || {
        if let Some(cancel) = &closing.borrow().cancel {
            cancel.store(true, Ordering::Relaxed);
        }
        slint::CloseRequestResponse::HideWindow
    });

    let result = window.run().map_err(|e| e.to_string());

    // Closing the last sender ends the worker, once any cancelled job has stopped.
    if let Some(cancel) = &state.borrow().cancel {
        cancel.store(true, Ordering::Relaxed);
    }
    jobs.borrow_mut().take();
    let _ = worker_thread.join();
    result
}

/// The Linux file chooser matches case-sensitively, so offer both.
fn extensions() -> Vec<String> {
    media::EXTENSIONS
        .iter()
        .flat_map(|e| [e.to_string(), e.to_ascii_uppercase()])
        .collect()
}
