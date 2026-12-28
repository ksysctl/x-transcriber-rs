//! Fallback to an `ffmpeg` executable for what symphonia cannot decode.

use crate::{reserve, Error};
use std::{
    ffi::OsString,
    io::{ErrorKind, Read},
    path::Path,
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::Duration,
};

const POLL: Duration = Duration::from_millis(50);
const STDERR_KEPT: usize = 4096;

/// Kills and reaps the child on every exit path.
struct Reaped(Child);

impl Drop for Reaped {
    fn drop(&mut self) {
        // Both fail harmlessly if the child has already been waited for.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// `None` means that there is no usable `ffmpeg` on PATH.
pub(crate) fn decode(
    program: &str,
    path: &Path,
    limit: usize,
    cancel: &AtomicBool,
) -> Option<Result<Vec<f32>, Error>> {
    // The `file:` prefix stops names such as "-x" or "concat:a|b" from being read as
    // options or protocols, and the whitelist stops playlists from reaching the network.
    let mut input = OsString::from("file:");
    input.push(path);
    let mut command = Command::new(program);
    command
        .args([
            "-nostdin",
            "-v",
            "error",
            "-protocol_whitelist",
            "file",
            "-i",
        ])
        .arg(input)
        .args([
            "-vn",
            "-sn",
            "-dn",
            // Silence in place of a late start or a gap keeps later times right.
            "-af",
            "aresample=async=1:first_pts=0",
            "-ac",
            "1",
            "-ar",
            "16000",
            "-f",
            "f32le",
            "-",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    match command.spawn() {
        Ok(child) => Some(read(Reaped(child), limit, cancel)),
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => Some(Err(Error::Io(format!("could not start FFmpeg: {e}")))),
    }
}

fn read(mut child: Reaped, limit: usize, cancel: &AtomicBool) -> Result<Vec<f32>, Error> {
    let (Some(mut stdout), Some(mut stderr)) = (child.0.stdout.take(), child.0.stderr.take())
    else {
        return Err(Error::Io("FFmpeg has no output pipes".into()));
    };
    let errors = thread::spawn(move || {
        let mut kept = Vec::new();
        let mut chunk = [0; 1024];
        while let Ok(n @ 1..) = stderr.read(&mut chunk) {
            kept.extend_from_slice(&chunk[..n]);
            let excess = kept.len().saturating_sub(STDERR_KEPT);
            kept.drain(..excess);
        }
        String::from_utf8_lossy(&kept).into_owned()
    });
    // A thread reads the pipe, so that cancellation works even while FFmpeg is silent.
    let (sender, receiver) = mpsc::sync_channel::<std::io::Result<Vec<u8>>>(4);
    thread::spawn(move || loop {
        let mut chunk = vec![0; 64 * 1024];
        let message = match stdout.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                chunk.truncate(n);
                Ok(chunk)
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => Err(e),
        };
        let failed = message.is_err();
        if sender.send(message).is_err() || failed {
            break;
        }
    });

    let mut out = Vec::new();
    let mut pending = Vec::new();
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        match receiver.recv_timeout(POLL) {
            Ok(Ok(chunk)) => {
                pending.extend_from_slice(&chunk);
                let whole = pending.len() / 4 * 4;
                reserve(&mut out, whole / 4, limit)?;
                out.extend(pending[..whole].as_chunks::<4>().0.iter().map(|b| {
                    let s = f32::from_le_bytes(*b);
                    if s.is_finite() {
                        s
                    } else {
                        0.0
                    }
                }));
                pending.drain(..whole);
            }
            Ok(Err(e)) => return Err(Error::Io(format!("reading from FFmpeg: {e}"))),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }

    // The output pipe is closed; wait for the exit without blocking cancellation.
    let status = loop {
        if let Some(status) = child.0.try_wait().map_err(|e| Error::Io(e.to_string()))? {
            break status;
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        thread::sleep(POLL);
    };
    let messages = errors.join().unwrap_or_default();
    if messages.contains("does not contain any stream") {
        return Err(Error::NoAudio);
    }
    if !status.success() {
        let reason = messages.lines().rev().find(|l| !l.trim().is_empty());
        return Err(Error::Unsupported(format!(
            "FFmpeg could not decode it: {}",
            reason.unwrap_or("unknown error")
        )));
    }
    if out.is_empty() {
        return Err(Error::NoAudio);
    }
    Ok(out)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// A program that would never stop by itself.
    #[test]
    fn endless_output_is_cut_off() {
        let child = Command::new("cat")
            .arg("/dev/zero")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let result = read(Reaped(child), 100_000, &AtomicBool::new(false));
        assert_eq!(result, Err(Error::TooLong));
    }
}
