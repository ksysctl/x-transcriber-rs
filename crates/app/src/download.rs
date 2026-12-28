//! Resumable, verified model download. The only code in the app that uses the network.

use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use crate::models;

const STALL_LIMIT: Duration = Duration::from_secs(60);

pub struct Request<'a> {
    pub url: &'a str,
    pub destination: &'a Path,
    pub size: u64,
    pub sha256: &'a str,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Progress {
    Bytes(u64),
    Verifying,
}

#[derive(Debug, PartialEq)]
pub enum Error {
    Cancelled,
    Failed(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Cancelled => write!(f, "Cancelled"),
            Error::Failed(m) => write!(f, "Download failed: {m}"),
        }
    }
}

fn failed(message: impl std::fmt::Display) -> Error {
    Error::Failed(message.to_string())
}

/// Downloads over https only. A partial file is kept so the next try resumes it.
pub fn download(
    request: &Request,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(Progress),
) -> Result<(), Error> {
    download_with(request, true, cancel, progress)
}

fn part_path(destination: &Path) -> PathBuf {
    let mut name = destination.as_os_str().to_owned();
    name.push(".part");
    name.into()
}

/// Creates the partial file, or reopens the one left by an earlier try. Its name is
/// predictable, so a link put there by someone else must not redirect the writes.
fn open_part(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true);
    // Open a link itself (Windows) or fail (Unix), instead of following it.
    #[cfg(windows)]
    {
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        std::os::windows::fs::OpenOptionsExt::custom_flags(
            &mut options,
            FILE_FLAG_OPEN_REPARSE_POINT,
        );
    }
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NOFOLLOW);

    match options.clone().create_new(true).open(path) {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        result => return result,
    }
    let untrusted = || {
        io::Error::other(format!(
            "{} is a link or belongs to someone else. Delete it and try again",
            path.display()
        ))
    };
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(untrusted());
    }
    let file = options.open(path)?;
    // Checked on the open file, which can no longer be swapped.
    if is_trusted(&file)? {
        Ok(file)
    } else {
        Err(untrusted())
    }
}

#[cfg(unix)]
fn is_trusted(file: &File) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: only returns a number.
    let user = unsafe { libc::geteuid() };
    let file = file.metadata()?;
    Ok(file.is_file() && file.nlink() == 1 && file.uid() == user)
}

#[cfg(windows)]
fn is_trusted(file: &File) -> io::Result<bool> {
    use crate::win;
    Ok(file.metadata()?.is_file() && win::has_one_name(file)? && win::is_ours(file)?)
}

fn download_with(
    request: &Request,
    https_only: bool,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(Progress),
) -> Result<(), Error> {
    let folder = request
        .destination
        .parent()
        .ok_or_else(|| failed("there is no folder to save into"))?;
    let disk = |e: io::Error| disk_error(e, folder, request.size);
    fs::create_dir_all(folder).map_err(disk)?;
    let part = part_path(request.destination);
    let mut file = open_part(&part).map_err(disk)?;
    match file.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            return Err(failed("another window is already downloading this model"))
        }
        // Some file systems have no locks; the checksum still protects the result.
        Err(TryLockError::Error(_)) => {}
    }

    let mut have = file.metadata().map_err(disk)?.len();
    if have > request.size {
        file.set_len(0).map_err(disk)?;
        have = 0;
    }
    if have < request.size {
        fetch(request, https_only, &mut file, have, cancel, progress)?;
    }

    progress(Progress::Verifying);
    let digest = models::sha256(&mut file, cancel)
        .map_err(disk)?
        .ok_or(Error::Cancelled)?;
    if digest != request.sha256 {
        drop(file);
        let _ = fs::remove_file(&part);
        return Err(failed(
            "the file is damaged (checksum mismatch). It was deleted; please try again",
        ));
    }
    file.sync_all().map_err(disk)?;
    drop(file);
    fs::rename(&part, request.destination).map_err(disk)
}

/// Appends the missing bytes to `file`, or starts over if the server cannot resume.
fn fetch(
    request: &Request,
    https_only: bool,
    file: &mut File,
    mut have: u64,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(Progress),
) -> Result<(), Error> {
    let folder = request.destination.parent().unwrap_or(Path::new("."));
    let disk = |e: io::Error| disk_error(e, folder, request.size);
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(https_only)
        .user_agent("x-transcriber")
        .timeout_resolve(Some(Duration::from_secs(30)))
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_recv_response(Some(STALL_LIMIT))
        .build()
        .into();
    let get = |from: u64| {
        let mut call = agent.get(request.url);
        if from > 0 {
            call = call.header("Range", format!("bytes={from}-"));
        }
        // Connecting can take a minute, so it runs on a second thread to notice Cancel.
        let (sender, answer) = mpsc::channel();
        thread::spawn(move || sender.send(call.call()));
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(Error::Cancelled);
            }
            match answer.recv_timeout(Duration::from_millis(100)) {
                Ok(result) => return Ok(result),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(e) => return Err(failed(e)),
            }
        }
    };

    progress(Progress::Bytes(have));
    let response = match get(have)? {
        Err(ureq::Error::StatusCode(416)) if have > 0 => {
            have = 0;
            get(0)?
        }
        other => other,
    }
    .map_err(failed)?;

    match response.status().as_u16() {
        206 => {
            let expected = format!("bytes {have}-");
            let range = response.headers().get("content-range");
            if !range
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.starts_with(&expected))
            {
                return Err(failed("the server resumed from the wrong place"));
            }
        }
        // The server sent the whole file: start again.
        200 => have = 0,
        status => return Err(failed(format!("unexpected server answer {status}"))),
    }
    file.set_len(have).map_err(disk)?;
    file.seek(SeekFrom::Start(have)).map_err(disk)?;

    // Read on a second thread so that Cancel and a stalled connection are noticed.
    let (sender, chunks) = mpsc::sync_channel::<io::Result<Vec<u8>>>(4);
    let mut body = response.into_body().into_reader();
    thread::spawn(move || loop {
        let mut chunk = vec![0; 256 * 1024];
        let result = body.read(&mut chunk).map(|n| {
            chunk.truncate(n);
            chunk
        });
        let last = !matches!(&result, Ok(c) if !c.is_empty());
        if sender.send(result).is_err() || last {
            break;
        }
    });
    let mut last_data = Instant::now();
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let chunk = match chunks.recv_timeout(Duration::from_millis(100)) {
            Ok(Ok(chunk)) => chunk,
            Ok(Err(e)) => return Err(failed(format!("the connection broke: {e}"))),
            Err(mpsc::RecvTimeoutError::Timeout) if last_data.elapsed() < STALL_LIMIT => continue,
            Err(_) => return Err(failed("the server stopped sending data")),
        };
        if chunk.is_empty() {
            break;
        }
        last_data = Instant::now();
        have += chunk.len() as u64;
        if have > request.size {
            file.set_len(0).map_err(disk)?;
            return Err(failed("the server sent more data than expected"));
        }
        file.write_all(&chunk).map_err(disk)?;
        progress(Progress::Bytes(have));
    }
    if have < request.size {
        return Err(failed(
            "the connection closed early. Press Download again to resume",
        ));
    }
    Ok(())
}

fn disk_error(error: io::Error, folder: &Path, size: u64) -> Error {
    if matches!(
        error.kind(),
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded
    ) {
        failed(format!(
            "the disk is full. The model needs {} MB free in {}",
            size.div_ceil(1_000_000),
            folder.display()
        ))
    } else {
        failed(format!("could not write in {}: {error}", folder.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
        sync::Arc,
    };

    const BODY: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";

    fn hash(data: &[u8]) -> String {
        Sha256::digest(data)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    #[derive(Clone, Copy)]
    enum Server {
        Ranged,
        IgnoresRange,
        /// Sends a few bytes and then waits.
        Stalls,
        /// Accepts the request and never answers.
        Silent,
    }

    /// Serves one request and reports the Range header it received.
    fn serve(mode: Server) -> (String, mpsc::Receiver<Option<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/model", listener.local_addr().unwrap());
        let (seen, ranges) = mpsc::channel();
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut range = None;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line.trim().is_empty() {
                    break;
                }
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("range:") {
                    range = Some(v.trim().to_string());
                }
            }
            let from = match (mode, &range) {
                (Server::Ranged, Some(r)) => r
                    .trim_start_matches("bytes=")
                    .trim_end_matches('-')
                    .parse::<usize>()
                    .unwrap(),
                _ => 0,
            };
            seen.send(range).unwrap();
            if matches!(mode, Server::Silent) {
                thread::sleep(Duration::from_secs(5));
                return;
            }
            let status = if from > 0 {
                format!(
                    "206 Partial Content\r\nContent-Range: bytes {from}-{}/{}",
                    BODY.len() - 1,
                    BODY.len()
                )
            } else {
                "200 OK".into()
            };
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                BODY.len() - from
            );
            stream.write_all(head.as_bytes()).unwrap();
            if matches!(mode, Server::Stalls) {
                stream.write_all(&BODY[..5]).unwrap();
                thread::sleep(Duration::from_secs(5));
                return;
            }
            stream.write_all(&BODY[from..]).unwrap();
        });
        (url, ranges)
    }

    struct Case {
        folder: PathBuf,
        destination: PathBuf,
    }

    impl Case {
        fn new(name: &str) -> Self {
            let folder = crate::output::tests::temp_dir(name);
            let destination = folder.join("models").join("m.bin");
            Case {
                folder,
                destination,
            }
        }

        fn partial(&self, data: &[u8]) {
            fs::create_dir_all(self.destination.parent().unwrap()).unwrap();
            fs::write(part_path(&self.destination), data).unwrap();
        }

        fn run(&self, url: &str, sha256: &str, cancel: &AtomicBool) -> Result<(), Error> {
            let request = Request {
                url,
                destination: &self.destination,
                size: BODY.len() as u64,
                sha256,
            };
            download_with(&request, false, cancel, &mut |_| {})
        }
    }

    impl Drop for Case {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.folder);
        }
    }

    #[test]
    fn downloads_and_renames() {
        let case = Case::new("dl-fresh");
        let (url, ranges) = serve(Server::Ranged);
        case.run(&url, &hash(BODY), &AtomicBool::new(false))
            .unwrap();
        assert_eq!(ranges.recv().unwrap(), None);
        assert_eq!(fs::read(&case.destination).unwrap(), BODY);
        assert!(!part_path(&case.destination).exists());
    }

    #[test]
    fn resumes_with_range() {
        let case = Case::new("dl-resume");
        case.partial(&BODY[..10]);
        let (url, ranges) = serve(Server::Ranged);
        case.run(&url, &hash(BODY), &AtomicBool::new(false))
            .unwrap();
        assert_eq!(ranges.recv().unwrap().as_deref(), Some("bytes=10-"));
        assert_eq!(fs::read(&case.destination).unwrap(), BODY);
    }

    /// Tries to download over a link made by `link(target, part)`.
    fn refuses_link(name: &str, link: impl Fn(&Path, &Path) -> io::Result<()>) {
        let case = Case::new(name);
        let part = part_path(&case.destination);
        fs::create_dir_all(part.parent().unwrap()).unwrap();
        let target = case.folder.join("target");
        fs::write(&target, "precious").unwrap();
        match link(&target, &part) {
            // Windows only lets administrators and developers create symbolic links.
            Err(e) if cfg!(windows) && e.raw_os_error() == Some(1314) => {
                eprintln!("not tested: {e}");
                return;
            }
            result => result.unwrap(),
        }
        // Nothing listens there: the file is refused before connecting.
        let result = case.run("http://127.0.0.1:1/x", "", &AtomicBool::new(false));
        assert!(
            matches!(&result, Err(Error::Failed(m)) if m.contains("is a link")),
            "{result:?}"
        );
        assert_eq!(fs::read(&target).unwrap(), b"precious");
        assert!(!case.folder.join("missing").exists());
    }

    #[test]
    fn hard_links_are_never_written_through() {
        refuses_link("dl-hard-link", |target, part| fs::hard_link(target, part));
    }

    #[test]
    fn symbolic_links_are_never_written_through() {
        #[cfg(unix)]
        use std::os::unix::fs::symlink;
        #[cfg(windows)]
        use std::os::windows::fs::symlink_file as symlink;
        refuses_link("dl-link", |target, part| symlink(target, part));
        refuses_link("dl-dangling-link", |target, part| {
            symlink(target.with_file_name("missing"), part)
        });
    }

    #[test]
    fn starts_over_when_range_is_ignored() {
        let case = Case::new("dl-ignored");
        case.partial(b"junkjunk");
        let (url, _ranges) = serve(Server::IgnoresRange);
        case.run(&url, &hash(BODY), &AtomicBool::new(false))
            .unwrap();
        assert_eq!(fs::read(&case.destination).unwrap(), BODY);
    }

    #[test]
    fn complete_partial_file_needs_no_network() {
        let case = Case::new("dl-offline");
        case.partial(BODY);
        case.run("http://127.0.0.1:1/x", &hash(BODY), &AtomicBool::new(false))
            .unwrap();
        assert!(case.destination.exists());
    }

    #[test]
    fn rejects_a_bad_hash() {
        let case = Case::new("dl-hash");
        let (url, _ranges) = serve(Server::Ranged);
        let result = case.run(&url, &hash(b"other"), &AtomicBool::new(false));
        assert!(matches!(result, Err(Error::Failed(m)) if m.contains("checksum")));
        assert!(!case.destination.exists());
        assert!(!part_path(&case.destination).exists());
    }

    #[test]
    fn cancel_stops_a_stalled_download_and_keeps_the_partial_file() {
        let case = Case::new("dl-cancel");
        let (url, _ranges) = serve(Server::Stalls);
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(500));
            flag.store(true, Ordering::Relaxed);
        });
        let started = Instant::now();
        assert_eq!(case.run(&url, &hash(BODY), &cancel), Err(Error::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(4));
        assert!(!case.destination.exists());
        assert!(part_path(&case.destination).exists());
    }

    #[test]
    fn cancel_works_while_waiting_for_an_answer() {
        let case = Case::new("dl-silent");
        let (url, _ranges) = serve(Server::Silent);
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(500));
            flag.store(true, Ordering::Relaxed);
        });
        let started = Instant::now();
        assert_eq!(case.run(&url, &hash(BODY), &cancel), Err(Error::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(4));
    }

    #[test]
    fn plain_http_is_refused() {
        let case = Case::new("dl-http");
        let request = Request {
            url: "http://127.0.0.1:1/x",
            destination: &case.destination,
            size: 1,
            sha256: "",
        };
        let result = download(&request, &AtomicBool::new(false), &mut |_| {});
        assert!(matches!(result, Err(Error::Failed(m)) if m.contains("https")));
    }

    /// Uses the real network: `cargo test -p x-transcriber -- --ignored real_download`.
    #[test]
    #[ignore]
    fn real_download() {
        let case = Case::new("dl-real");
        let model = crate::models::by_id("base").unwrap();
        let request = Request {
            url: model.url,
            destination: &case.destination,
            size: model.size,
            sha256: model.sha256,
        };
        download(&request, &AtomicBool::new(false), &mut |_| {}).unwrap();
    }
}
