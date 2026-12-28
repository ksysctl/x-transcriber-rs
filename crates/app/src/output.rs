//! Transcript files. Existing files are never overwritten.

use std::{
    ffi::OsStr,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use engine::Segment;

use crate::local;

fn lines(segments: &[Segment]) -> impl Iterator<Item = (&Segment, &str)> {
    segments
        .iter()
        .map(|s| (s, s.text.trim()))
        .filter(|(_, text)| !text.is_empty())
}

pub fn plain_text(segments: &[Segment]) -> String {
    lines(segments)
        .map(|(_, t)| t)
        .collect::<Vec<_>>()
        .join("\n")
}

fn clock(ms: u64) -> String {
    let s = ms / 1000;
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

pub fn timestamped_text(segments: &[Segment]) -> String {
    lines(segments)
        .map(|(s, t)| format!("[{}] {t}", clock(s.start_ms)))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn srt(segments: &[Segment]) -> String {
    let time = |ms: u64| format!("{},{:03}", clock(ms), ms % 1000);
    lines(segments)
        .enumerate()
        .map(|(i, (s, t))| {
            // A blank line would end the subtitle early.
            let t = t
                .lines()
                .filter(|l| !l.trim().is_empty())
                .collect::<Vec<_>>();
            format!(
                "{}\n{} --> {}\n{}\n",
                i + 1,
                time(s.start_ms),
                time(s.end_ms.max(s.start_ms)),
                t.join("\n")
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Writes NAME.txt, NAME-timestamps.txt and NAME.srt, next to the source
/// unless `output_dir` is given. Returns the files written.
pub fn save(
    source: &Path,
    output_dir: Option<&Path>,
    segments: &[Segment],
) -> Result<Vec<PathBuf>, String> {
    let folder = output_dir
        .map(Path::to_path_buf)
        .unwrap_or_else(|| match source.parent() {
            Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
            _ => PathBuf::from("."),
        });
    local::check(&folder)?;
    let stem = source.file_stem().unwrap_or(OsStr::new("transcript"));
    let mut written: Vec<PathBuf> = Vec::new();
    let outputs = [
        ("", "txt", plain_text(segments)),
        ("-timestamps", "txt", timestamped_text(segments)),
        ("", "srt", srt(segments)),
    ];
    let result = fs::create_dir_all(&folder).and_then(|()| {
        for (suffix, extension, text) in outputs {
            let mut base = stem.to_owned();
            base.push(suffix);
            let contents = format!("{}\n", text.trim_end());
            written.push(write_new(&folder, &base, extension, &contents)?);
        }
        Ok(())
    });
    match result {
        Ok(()) => Ok(written),
        Err(e) => {
            let reason = match e.kind() {
                io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
                    "the folder is not writable".to_string()
                }
                io::ErrorKind::StorageFull => "the disk is full".to_string(),
                _ => e.to_string(),
            };
            let mut message = format!(
                "Could not save in {}: {reason}. To choose another folder, set output_dir in the settings file",
                folder.display()
            );
            if let Some(path) = crate::settings::path() {
                message.push_str(&format!(" ({})", path.display()));
            }
            message.push('.');
            if !written.is_empty() {
                let names: Vec<_> = written.iter().map(|p| p.display().to_string()).collect();
                message.push_str(&format!(" Already saved: {}.", names.join(", ")));
            }
            Err(message)
        }
    }
}

/// Creates a file that other users of the computer cannot read, whatever its folder says.
#[cfg(unix)]
fn create_private(path: &Path) -> io::Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true).mode(0o600).open(path)
}
#[cfg(windows)]
use crate::win::create_private;

/// `base.ext`, else `base-1.ext` and so on. `create_new` makes the check race free.
fn write_new(folder: &Path, base: &OsStr, extension: &str, contents: &str) -> io::Result<PathBuf> {
    for counter in 0..10_000 {
        let mut name = base.to_owned();
        if counter > 0 {
            name.push(format!("-{counter}"));
        }
        name.push(format!(".{extension}"));
        let path = folder.join(name);
        match create_private(&path) {
            Ok(mut file) => {
                if let Err(e) = file.write_all(contents.as_bytes()) {
                    drop(file);
                    let _ = fs::remove_file(&path);
                    return Err(e);
                }
                return Ok(path);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("too many files with this name"))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("x-transcriber-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn segment(start_ms: u64, end_ms: u64, text: &str) -> Segment {
        Segment {
            start_ms,
            end_ms,
            text: text.into(),
        }
    }

    fn sample() -> Vec<Segment> {
        vec![
            segment(1900, 3000, " Hola mundo."),
            segment(3000, 3100, "  "),
            segment(3_661_200, 3_662_005, " Buenas noches."),
        ]
    }

    #[test]
    fn formatting() {
        assert_eq!(plain_text(&sample()), "Hola mundo.\nBuenas noches.");
        assert_eq!(
            timestamped_text(&sample()),
            "[00:00:01] Hola mundo.\n[01:01:01] Buenas noches."
        );
        assert_eq!(
            srt(&sample()),
            "1\n00:00:01,900 --> 00:00:03,000\nHola mundo.\n\n\
             2\n01:01:01,200 --> 01:01:02,005\nBuenas noches.\n"
        );
    }

    #[test]
    fn names_never_overwrite() {
        let folder = temp_dir("output");
        let source = folder.join("meeting.v2.wav");
        let names = |files: Vec<PathBuf>| -> Vec<String> {
            files
                .iter()
                .map(|f| f.file_name().unwrap().to_string_lossy().into_owned())
                .collect()
        };
        assert_eq!(
            names(save(&source, None, &sample()).unwrap()),
            [
                "meeting.v2.txt",
                "meeting.v2-timestamps.txt",
                "meeting.v2.srt"
            ]
        );
        assert_eq!(
            names(save(&source, None, &[]).unwrap()),
            [
                "meeting.v2-1.txt",
                "meeting.v2-timestamps-1.txt",
                "meeting.v2-1.srt"
            ]
        );
        assert_eq!(
            fs::read_to_string(folder.join("meeting.v2.txt")).unwrap(),
            "Hola mundo.\nBuenas noches.\n"
        );
        assert_eq!(
            fs::read_to_string(folder.join("meeting.v2-1.txt")).unwrap(),
            "\n"
        );
        let other = folder.join("new").join("dir");
        let files = save(&source, Some(&other), &sample()).unwrap();
        assert!(files.iter().all(|f| f.parent() == Some(&other)));
        fs::remove_dir_all(folder).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn transcripts_are_private_under_a_permissive_umask() {
        use std::os::unix::fs::PermissionsExt;
        let folder = temp_dir("private");
        // SAFETY: only changes the default permissions of files created meanwhile.
        let old = unsafe { libc::umask(0) };
        let files = save(&folder.join("a.wav"), None, &sample());
        // SAFETY: as above.
        unsafe { libc::umask(old) };
        let files = files.unwrap();
        assert_eq!(files.len(), 3);
        for file in files {
            let mode = fs::metadata(&file).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "{}", file.display());
        }
        fs::remove_dir_all(folder).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn transcripts_are_private_in_a_shared_folder() {
        let folder = temp_dir("private");
        let everyone = std::process::Command::new("icacls")
            .arg(&folder)
            .args(["/grant", "*S-1-1-0:(OI)(CI)F"])
            .output()
            .unwrap();
        assert!(everyone.status.success(), "{everyone:?}");
        // What any other program would create there.
        let shared = fs::File::create(folder.join("shared.txt")).unwrap();
        let (found, _) = crate::win::tests::who_has_access(&shared);
        assert!(found.iter().any(|name| name == "WD"), "{found:?}");
        drop(shared);

        let files = save(&folder.join("a.wav"), None, &sample()).unwrap();
        assert_eq!(files.len(), 3);
        for path in files {
            let file = fs::File::open(&path).unwrap();
            let (found, wanted) = crate::win::tests::who_has_access(&file);
            assert!(found.contains(&wanted[0]), "{found:?}");
            assert!(found.iter().all(|name| wanted.contains(name)), "{found:?}");
            assert!(crate::win::is_ours(&file).unwrap());
        }
        fs::remove_dir_all(folder).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn long_paths_can_be_saved() {
        let folder = temp_dir("long");
        let deep = folder.join("d".repeat(120)).join("e".repeat(120));
        let files = save(Path::new("a.wav"), Some(&deep), &sample()).unwrap();
        assert!(files.iter().all(|f| f.is_file()));
        fs::remove_dir_all(folder).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn read_only_folder_is_a_clear_error() {
        use std::os::unix::fs::PermissionsExt;
        let folder = temp_dir("readonly");
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o500)).unwrap();
        let result = save(&folder.join("a.wav"), None, &sample());
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
        // Root ignores permissions.
        if let Err(message) = result {
            assert!(message.contains("not writable"), "{message}");
        }
        fs::remove_dir_all(folder).unwrap();
    }
}
