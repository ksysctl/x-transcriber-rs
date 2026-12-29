// A windowed program: no console pops up on Windows.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod args;
mod cli;
mod download;
mod local;
mod models;
mod output;
mod pipeline;
mod settings;
mod ui;
#[cfg(windows)]
mod win;

use std::process::ExitCode;

/// Matches `x-transcriber.desktop`, so Linux desktops pick up the name and icon.
pub const APP_ID: &str = "x-transcriber";

fn main() -> ExitCode {
    match args::parse(std::env::args_os().skip(1)) {
        Ok(args::Command::Gui { file }) => match ui::run(file) {
            Ok(()) => ExitCode::SUCCESS,
            Err(message) => {
                attach_console();
                eprintln!("x-transcriber: could not open the window: {message}");
                ExitCode::FAILURE
            }
        },
        Ok(args::Command::Cli(options)) => {
            attach_console();
            cli::run(&options)
        }
        Ok(args::Command::Help) => {
            attach_console();
            print!("{}", args::help());
            ExitCode::SUCCESS
        }
        Ok(args::Command::Version) => {
            attach_console();
            println!("x-transcriber {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Err(message) => {
            attach_console();
            eprintln!("x-transcriber: {message}\nTry 'x-transcriber --help'.");
            ExitCode::from(2)
        }
    }
}

/// A windowed program has no console on Windows: borrow the one that started it.
/// Redirected and piped output keeps working either way.
fn attach_console() {
    #[cfg(windows)]
    {
        extern "system" {
            fn AttachConsole(process_id: u32) -> i32;
        }
        const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
        // SAFETY: a plain kernel32 call with no pointers; failure only means "no console".
        unsafe {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}
