use std::{
    collections::HashSet,
    ffi::{CStr, OsStr, OsString},
    io::{self, Read},
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

pub const DEBOUNCE_MS: u32 = 80;
const LIMIT: usize = 100;

#[derive(Debug)]
pub struct FileMatch {
    pub path: PathBuf,
    pub icon: &'static str,
}

pub struct Query {
    pub generation: u64,
    pub text: String,
    pub entered: Instant,
    pub submitted: Instant,
}

pub struct Reply {
    pub query: Query,
    pub search: Duration,
    pub result: io::Result<Vec<FileMatch>>,
}

pub struct Worker {
    generation: Arc<AtomicU64>,
    requests: Sender<Query>,
    pub replies: Receiver<Reply>,
    thread: JoinHandle<()>,
}

impl Worker {
    pub fn start() -> io::Result<Self> {
        Self::start_notifying(|| {})
    }

    pub fn start_notifying(notify: impl Fn() + Send + 'static) -> io::Result<Self> {
        Self::with_command_and_notify(|| Command::new("plocate"), notify)
    }

    #[cfg(test)]
    fn with_command(command: impl Fn() -> Command + Send + 'static) -> io::Result<Self> {
        Self::with_command_and_notify(command, || {})
    }

    fn with_command_and_notify(
        command: impl Fn() -> Command + Send + 'static,
        notify: impl Fn() + Send + 'static,
    ) -> io::Result<Self> {
        let (requests, search) = mpsc::channel::<Query>();
        let (publish, replies) = mpsc::channel();
        let generation = Arc::new(AtomicU64::new(0));
        let current = Arc::clone(&generation);
        let thread = thread::Builder::new()
            .name("rofi-rs-files".into())
            .spawn(move || {
                while let Ok(query) = search.recv() {
                    let cancelled = || current.load(Ordering::Relaxed) != query.generation;
                    if cancelled() {
                        continue;
                    }
                    let started = Instant::now();
                    let result = search_files(&query.text, &command, cancelled);
                    if cancelled() {
                        continue;
                    }
                    if publish
                        .send(Reply {
                            query,
                            search: started.elapsed(),
                            result,
                        })
                        .is_err()
                    {
                        break;
                    }
                    notify();
                }
            })?;
        Ok(Self {
            generation,
            requests,
            replies,
            thread,
        })
    }

    pub fn invalidate(&self, generation: u64) {
        self.generation.store(generation, Ordering::Relaxed);
    }

    pub fn submit(&self, query: Query) -> io::Result<()> {
        self.invalidate(query.generation);
        self.requests
            .send(query)
            .map_err(|_| io::Error::other("il processo di ricerca non risponde"))
    }

    // Join after hiding the frontend so child cleanup cannot delay dismissal.
    pub fn shutdown(self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
        drop(self.requests);
        let _ = self.thread.join();
    }
}

fn literal_pattern(query: &str) -> String {
    if !query.contains(['*', '?', '[', ']', '\\']) {
        return query.to_owned();
    }
    let mut pattern = String::from("*");
    for ch in query.chars() {
        if matches!(ch, '*' | '?' | '[' | ']' | '\\') {
            pattern.push('\\');
        }
        pattern.push(ch);
    }
    pattern.push('*');
    pattern
}

fn search_files(
    query: &str,
    command: impl Fn() -> Command,
    cancelled: impl Fn() -> bool,
) -> io::Result<Vec<FileMatch>> {
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let pattern = literal_pattern(query);
    let mut seen = HashSet::new();
    let mut paths = Vec::new();
    for scope in ["--basename", "--wholename"] {
        let output = run_query(
            command()
                .args([scope, "--ignore-case", "--null", "--limit"])
                .arg(LIMIT.to_string())
                .args(["--", &pattern]),
            &cancelled,
        )?;
        let error = String::from_utf8_lossy(&output.stderr);
        let error = error.trim();
        // plocate uses exit 1 both for no matches and for reported errors.
        if !(output.status.success()
            || output.status.code() == Some(1) && output.stdout.is_empty() && error.is_empty())
        {
            return Err(io::Error::other(if error.is_empty() {
                format!("plocate: {}", output.status)
            } else {
                format!("plocate: {error}")
            }));
        }
        for bytes in output.stdout.split(|byte| *byte == 0) {
            let path = PathBuf::from(OsString::from_vec(bytes.to_vec()));
            if path.is_absolute() && seen.insert(path.clone()) {
                paths.push(path);
                if paths.len() == LIMIT {
                    break;
                }
            }
        }
        if paths.len() == LIMIT {
            break;
        }
    }

    paths
        .into_iter()
        .map(|path| {
            check_cancelled(&cancelled)?;
            let icon = file_icon(&path);
            Ok(FileMatch { path, icon })
        })
        .collect()
}

fn run_query(command: &mut Command, cancelled: &impl Fn() -> bool) -> io::Result<Output> {
    check_cancelled(cancelled)?;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| io::Error::new(error.kind(), format!("plocate: {error}")))?;
    // Drain both pipes while polling the child so even large results cannot block it.
    thread::scope(|scope| {
        let stdout = child
            .stdout
            .take()
            .map(|pipe| scope.spawn(move || read_pipe(pipe)));
        let stderr = child
            .stderr
            .take()
            .map(|pipe| scope.spawn(move || read_pipe(pipe)));
        let status = loop {
            let result = check_cancelled(cancelled).and_then(|()| child.try_wait());
            match result {
                Ok(Some(status)) => break status,
                Ok(None) => thread::sleep(Duration::from_millis(4)),
                Err(error) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(error);
                }
            }
        };
        let collect = |reader: Option<thread::ScopedJoinHandle<'_, io::Result<Vec<u8>>>>| {
            reader
                .ok_or_else(|| io::Error::other("pipe di plocate non disponibile"))?
                .join()
                .map_err(|_| io::Error::other("lettura di plocate interrotta"))?
        };
        Ok(Output {
            status,
            stdout: collect(stdout)?,
            stderr: collect(stderr)?,
        })
    })
}

fn read_pipe(mut pipe: impl Read) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    pipe.read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn check_cancelled(cancelled: &impl Fn() -> bool) -> io::Result<()> {
    if cancelled() {
        return Err(io::Error::from(io::ErrorKind::Interrupted));
    }
    Ok(())
}

fn file_icon(path: &Path) -> &'static str {
    if path.is_dir() {
        return "folder";
    }
    match path
        .extension()
        .and_then(OsStr::to_str)
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "tiff" | "bmp" | "avif" | "heic" => {
            "image-x-generic"
        }
        "mp3" | "flac" | "ogg" | "wav" | "m4a" | "opus" | "aac" => "audio-x-generic",
        "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" => "video-x-generic",
        "zip" | "tar" | "gz" | "xz" | "zst" | "rar" | "7z" | "bz2" => "package-x-generic",
        "pdf" => "application-pdf",
        "ods" | "xls" | "xlsx" | "csv" => "x-office-spreadsheet",
        "odp" | "ppt" | "pptx" => "x-office-presentation",
        "odt" | "doc" | "docx" | "rtf" => "x-office-document",
        "txt" | "md" | "log" => "text-x-generic",
        "rs" | "py" | "js" | "ts" | "sh" | "c" | "h" | "cpp" | "json" | "toml" | "yaml" | "yml" => {
            "text-x-script"
        }
        _ => "unknown",
    }
}

pub fn open(path: &Path, omit: &[&CStr]) -> io::Result<()> {
    let mut command = Command::new("xdg-open");
    command.arg(path).stdin(Stdio::null());
    for name in omit {
        command.env_remove(OsStr::from_bytes(name.to_bytes()));
    }
    let mut child = command.spawn()?;
    // xdg-open can stay alive for as long as the chosen application.
    let _ = thread::Builder::new().spawn(move || match child.wait() {
        Ok(status) if status.success() => {}
        Ok(status) => eprintln!("xdg-open: {status}"),
        Err(error) => eprintln!("xdg-open: {error}"),
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn empty_query_never_starts_plocate() {
        let rows = search_files("", || panic!("empty query spawned plocate"), || false).unwrap();
        assert!(rows.is_empty());
    }

    #[test]
    fn plocate_ranks_filenames_first_and_caps_unique_results() {
        let directory = tempdir().unwrap();
        let db = directory.path().join("files.db");
        let input = directory.path().join("paths");
        let named_dir = directory.path().join("Report archive");
        fs::create_dir(&named_dir).unwrap();
        let filename = directory.path().join("Report [draft]?.pdf");
        let mut paths: Vec<_> = (0..120)
            .map(|i| named_dir.join(format!("file-{i}")))
            .collect();
        paths.extend([filename.clone(), named_dir.clone()]);
        fs::write(
            &input,
            paths
                .iter()
                .map(|p| format!("{}\n", p.display()))
                .collect::<String>(),
        )
        .unwrap();
        let result = Command::new("plocate-build")
            .args(["--plaintext", "--require-visibility", "no"])
            .args([&input, &db])
            .status();
        if result
            .as_ref()
            .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
        {
            return;
        }
        assert!(result.unwrap().success());
        let search = |query: &str| {
            search_files(
                query,
                || {
                    let mut command = Command::new("plocate");
                    command.env_remove("LOCATE_PATH").arg("--database").arg(&db);
                    command
                },
                || false,
            )
        };
        let results = search("report").unwrap();
        assert_eq!(results.len(), LIMIT);
        assert!(
            results[..2]
                .iter()
                .any(|entry| entry.path == filename && entry.icon == "application-pdf")
        );
        assert!(
            results[..2]
                .iter()
                .any(|entry| entry.path == named_dir && entry.icon == "folder")
        );
        assert_eq!(
            results
                .iter()
                .map(|entry| &entry.path)
                .collect::<HashSet<_>>()
                .len(),
            LIMIT
        );
        assert_eq!(search("[draft]?").unwrap()[0].path, filename);
        assert!(search("--no-such-option-or-path").unwrap().is_empty());
        fs::remove_file(&db).unwrap();
        assert!(
            search("report")
                .unwrap_err()
                .to_string()
                .contains("plocate")
        );
    }

    #[test]
    fn invalidation_reaps_the_old_child_and_only_delivers_the_new_query() {
        let directory = tempdir().unwrap();
        let marker = directory.path().join("child-pid");
        let script_marker = marker.clone();
        let worker = Worker::with_command(move || {
            let mut command = Command::new("python3");
            command
                .args([
                    "-c",
                    r#"
import os, sys, time
from pathlib import Path
if sys.argv[-1] == "old":
    Path(sys.argv[1]).write_text(str(os.getpid()))
    time.sleep(30)
else:
    sys.stdout.buffer.write(b"/tmp/new file\nwith newline\0")
"#,
                ])
                .arg(&script_marker);
            command
        })
        .unwrap();
        let query = |generation, text: &str| Query {
            generation,
            text: text.into(),
            entered: Instant::now(),
            submitted: Instant::now(),
        };
        worker.submit(query(1, "old")).unwrap();
        let start = Instant::now();
        let pid = loop {
            if let Ok(pid) = fs::read_to_string(&marker)
                && let Ok(pid) = pid.parse::<u32>()
            {
                break pid;
            }
            assert!(start.elapsed() < Duration::from_secs(3));
            thread::sleep(Duration::from_millis(5));
        };

        // Typing invalidates an in-flight child before the replacement query is submitted.
        worker.invalidate(2);
        let start = Instant::now();
        while Path::new(&format!("/proc/{pid}")).exists() {
            assert!(start.elapsed() < Duration::from_secs(3));
            thread::sleep(Duration::from_millis(5));
        }
        assert!(worker.replies.try_recv().is_err());
        worker.submit(query(2, "new")).unwrap();
        let reply = worker.replies.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(reply.query.generation, 2);
        let result = reply.result.unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].path, Path::new("/tmp/new file\nwith newline"));
        worker.shutdown();
    }
}
