//! Refuses paths that name another computer, before anything touches them.

use std::path::Path;

/// Shares mounted elsewhere, links and synced folders look like local paths and are not detected.
pub fn check(path: &Path) -> Result<(), String> {
    // Elsewhere network folders are mounted, and `//server/share` is a local path.
    #[cfg(windows)]
    {
        // The absolute form catches relative paths while the current folder is remote.
        // Neither form opens the path.
        let absolute = std::path::absolute(path).unwrap_or_default();
        if [path, &absolute].iter().any(|p| {
            let p = p.to_string_lossy();
            is_remote(&p) || is_mapped(&p, &crate::win::drive_target)
        }) {
            return Err(format!(
                "{} is on the network. Use a folder on this computer",
                path.display()
            ));
        }
    }
    #[cfg(not(windows))]
    let _ = path;
    Ok(())
}

/// Whether the drive of `path` stands for a network folder. `target` says what a drive
/// stands for: `\Device\HarddiskVolume3` for a disk, `\Device\Name\;X:0\server\share`
/// for a network drive of any provider, or `\??\` and a path for one made with `subst`.
#[cfg(any(windows, test))]
fn is_mapped(path: &str, target: &dyn Fn(&str) -> Option<String>) -> bool {
    let mut path = path.replace('/', "\\");
    // A drive can stand for a folder in another one. The limit is for loops.
    for _ in 0..26 {
        let rest = [r"\\?\", r"\\.\", r"\??\"]
            .iter()
            .find_map(|p| path.strip_prefix(p))
            .unwrap_or(&path);
        let Some(drive) = rest.get(..2).filter(|d| d.ends_with(':')) else {
            return false;
        };
        let Some(next) = target(drive) else {
            return false;
        };
        let lower = next.to_ascii_lowercase();
        if is_remote_device(&lower) {
            return true;
        }
        path = next;
    }
    false
}

#[cfg(any(windows, test))]
fn is_remote_device(target: &str) -> bool {
    target.contains(r"\;")
        || target.starts_with(r"\device\mup\")
        || target.starts_with(r"\device\lanmanredirector\")
        || (target.starts_with(r"\??\") && is_remote(target))
}

/// Windows rules: `\\server\share` in any spelling. Device paths are only accepted if
/// they name a drive or a volume, because others can lead to the network too.
#[cfg(any(windows, test))]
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

    #[test]
    fn drives_that_stand_for_network_folders_are_recognised() {
        let target = |drive: &str| {
            let target = match drive.to_ascii_uppercase().as_str() {
                "C:" => r"\Device\HarddiskVolume3",
                "M:" => r"\Device\LanmanRedirector\;M:000000000001a2b3\server\share",
                "N:" => r"\Device\Mup\server\share",
                "O:" => r"\Device\VBoxMiniRdr\;O:\vboxsvr\share",
                "S:" => r"\??\C:\Users\me",
                "T:" => r"\??\UNC\server\share",
                "U:" => r"\??\M:\folder",
                "V:" => r"\??\V:\loop",
                _ => return None,
            };
            Some(target.to_string())
        };
        for path in [
            r"M:\a.wav",
            "m:/a.wav",
            "M:a.wav",
            r"\\?\M:\a.wav",
            r"N:\a.wav",
            r"O:\a.wav",
            r"T:\a.wav",
            r"U:\a.wav",
        ] {
            assert!(is_mapped(path, &target), "{path}");
        }
        for path in [
            r"C:\a.wav",
            r"S:\a.wav",
            r"V:\a.wav",
            r"X:\a.wav",
            "a.wav",
            "",
            "é.wav",
            r"\\?\Volume{b75e2c83-0000-0000-0000-602f00000000}\a.wav",
        ] {
            assert!(!is_mapped(path, &target), "{path}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_real_drive_for_a_network_folder_is_refused() {
        use windows_sys::Win32::Storage::FileSystem::{
            DefineDosDeviceW, DDD_RAW_TARGET_PATH, DDD_REMOVE_DEFINITION,
        };
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
        assert_eq!(check(&std::env::temp_dir()), Ok(()));
        let drive = ('D'..='Z')
            .rev()
            .map(|c| format!("{c}:"))
            .find(|d| crate::win::drive_target(d).is_none())
            .unwrap();
        let (name, target) = (wide(&drive), wide(r"\??\UNC\server.invalid\share"));
        let define = |flags| {
            // SAFETY: both strings end in zero.
            unsafe { DefineDosDeviceW(DDD_RAW_TARGET_PATH | flags, name.as_ptr(), target.as_ptr()) }
        };
        assert_ne!(define(0), 0);
        let result = check(Path::new(&format!(r"{drive}\a.wav")));
        assert_ne!(define(DDD_REMOVE_DEFINITION), 0);
        assert!(result.unwrap_err().contains("on the network"));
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
