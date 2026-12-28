//! Refuses paths that name another computer, before anything touches them.

use std::path::Path;

/// Mapped drives, mounted shares, links and synced folders look like local paths and
/// are not detected.
pub fn check(path: &Path) -> Result<(), String> {
    // Elsewhere network folders are mounted, and `//server/share` is a local path.
    if !cfg!(windows) {
        return Ok(());
    }
    // The absolute form catches relative paths while the current folder is remote.
    // Neither form opens the path.
    let absolute = std::path::absolute(path);
    if is_remote(&path.to_string_lossy()) || absolute.is_ok_and(|p| is_remote(&p.to_string_lossy()))
    {
        return Err(format!(
            "{} is on the network. Use a folder on this computer",
            path.display()
        ));
    }
    Ok(())
}

/// Windows rules: `\\server\share` in any spelling. Device paths are only accepted if
/// they name a drive or a volume, because others can lead to the network too.
fn is_remote(path: &str) -> bool {
    let path = path.replace('/', "\\").to_ascii_lowercase();
    for prefix in [r"\\?\", r"\\.\", r"\??\"] {
        if let Some(rest) = path.strip_prefix(prefix) {
            return rest.as_bytes().get(1) != Some(&b':') && !rest.starts_with("volume{");
        }
    }
    path.starts_with(r"\\")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_windows_paths_are_recognised() {
        for path in [
            r"\\server\share\a.wav",
            "//server/share/a.wav",
            r"\/server\share",
            r"\\server",
            r"\\server@SSL\DavWWWRoot\a.wav",
            r"\\?\UNC\server\share\a.wav",
            r"\\?\unc\server\share\a.wav",
            r"\\.\UNC\server\share\a.wav",
            "//?/UNC/server/share/a.wav",
            r"\??\UNC\server\share\a.wav",
            r"\\?\GLOBALROOT\Device\Mup\server\share\a.wav",
        ] {
            assert!(is_remote(path), "{path}");
        }
        for path in [
            r"C:\Users\me\a.wav",
            "C:/Users/me/a.wav",
            r"\Users\me\a.wav",
            r"folder\a.wav",
            "a.wav",
            "",
            r"\\?\C:\Users\me\a.wav",
            r"\\.\C:\a.wav",
            r"\\?\Volume{b75e2c83-0000-0000-0000-602f00000000}\a.wav",
        ] {
            assert!(!is_remote(path), "{path}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn remote_input_and_output_are_refused() {
        use crate::{output, pipeline};
        let remote = Path::new(r"\\server.invalid\share\a.wav");
        match pipeline::check_source(remote) {
            Err(pipeline::Error::Failed(m)) => assert!(m.contains("on the network"), "{m}"),
            other => panic!("unexpected {other:?}"),
        }
        for (source, folder) in [(remote, None), (Path::new(r"C:\a.wav"), remote.parent())] {
            let message = output::save(source, folder, &[]).unwrap_err();
            assert!(message.contains("on the network"), "{message}");
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn a_double_slash_is_local_elsewhere() {
        assert_eq!(check(Path::new("//server/share/a.wav")), Ok(()));
    }
}
