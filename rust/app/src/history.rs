use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

const MAX_ROWS: usize = 25;
const MAX_HISTORY_BYTES: u64 = 1024 * 1024;

pub struct History {
    directory: PathBuf,
    rofi: PathBuf,
}

impl History {
    pub fn new(cache: &Path) -> Self {
        Self {
            directory: cache.join("rofi-rs"),
            rofi: cache.join("rofi3.druncache"),
        }
    }

    fn entries(&self) -> io::Result<Vec<(u64, String)>> {
        let contents = match read_history(&self.directory.join("history")) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => read_history(&self.rofi),
            result => result,
        };
        let contents = match contents {
            Ok(contents) => contents,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        Ok(contents
            .lines()
            .filter_map(|line| {
                let (count, id) = line.split_once(' ')?;
                Some((count.parse().ok()?, id.to_owned()))
            })
            .collect())
    }

    pub fn order(&self) -> HashMap<String, usize> {
        self.entries()
            .unwrap_or_default()
            .into_iter()
            .enumerate()
            .map(|(index, (_, id))| (id, index))
            .collect()
    }

    pub fn record(&self, id: &str) -> io::Result<()> {
        if id.contains(['\n', '\r']) {
            return Ok(());
        }
        fs::create_dir_all(&self.directory)?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(self.directory.join("history.lock"))?;
        if !lock.metadata()?.is_file() {
            return Err(io::Error::other(
                "launch history lock is not a regular file",
            ));
        }
        lock.lock()?;
        let mut entries = self.entries()?;
        if let Some((count, _)) = entries.iter_mut().find(|(_, row)| row == id) {
            *count = count.saturating_add(1);
        } else {
            entries.push((1, id.to_owned()));
        }
        entries.sort_by_key(|(count, _)| std::cmp::Reverse(*count));
        let floor = entries.last().map_or(0, |(count, _)| *count);
        let temporary = self
            .directory
            .join(format!("history.{}.tmp", std::process::id()));
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&temporary)?;
        let result = (|| {
            for (count, id) in entries.into_iter().take(MAX_ROWS) {
                writeln!(file, "{} {id}", count - floor)?;
            }
            file.sync_all()?;
            fs::rename(&temporary, self.directory.join("history"))
        })();
        if result.is_err() {
            let _ = fs::remove_file(temporary);
        }
        result
    }
}

fn read_history(path: &Path) -> io::Result<String> {
    let file: File = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("launch history is not a regular file"));
    }
    let mut contents = String::new();
    file.take(MAX_HISTORY_BYTES + 1)
        .read_to_string(&mut contents)?;
    if contents.len() as u64 > MAX_HISTORY_BYTES {
        return Err(io::Error::other("launch history exceeds 1 MiB"));
    }
    Ok(contents)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn history_never_overwrites_a_symlinked_temporary_file() {
        let root = tempfile::tempdir().unwrap();
        let history = History::new(root.path());
        fs::create_dir(&history.directory).unwrap();
        let unrelated = root.path().join("unrelated");
        fs::write(&unrelated, "keep this").unwrap();
        let temporary = history
            .directory
            .join(format!("history.{}.tmp", std::process::id()));
        symlink(&unrelated, &temporary).unwrap();

        assert_eq!(
            history.record("viewer.desktop").unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read_to_string(&unrelated).unwrap(), "keep this");
        fs::remove_file(temporary).unwrap();
        history.record("viewer.desktop").unwrap();
        assert_eq!(history.order().get("viewer.desktop"), Some(&0));
    }

    #[test]
    fn history_rejects_non_regular_cache_files() {
        let root = tempfile::tempdir().unwrap();
        let history = History::new(root.path());
        let target = root.path().join("unrelated");
        fs::write(&target, "10 unexpected.desktop\n").unwrap();
        symlink(target, &history.rofi).unwrap();

        assert!(history.order().is_empty());
        assert!(history.record("viewer.desktop").is_err());
    }
}
