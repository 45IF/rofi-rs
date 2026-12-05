use rofi_rs::{
    file_search::{self, FileMatch, Worker},
    profile,
};
use std::{
    fs::File,
    io::{self, Read, Write},
    os::fd::{AsRawFd, FromRawFd, RawFd},
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Default)]
pub struct Files {
    pub rows: Vec<FileMatch>,
    worker: Option<(Worker, Arc<File>)>,
    generation: u64,
    deadline: Option<Instant>,
    entered: Option<Instant>,
    pub status: Option<String>,
}

impl Files {
    pub fn update(&mut self, query: &str, now: Instant) {
        self.generation = self.generation.wrapping_add(1);
        if let Some((worker, _)) = &self.worker {
            worker.invalidate(self.generation);
        }
        self.rows.clear();
        let searching = !query.trim().is_empty();
        self.deadline =
            searching.then(|| now + Duration::from_millis(u64::from(file_search::DEBOUNCE_MS)));
        self.entered = searching.then_some(now);
        self.status = searching.then(|| "Ricerca…".into());
        profile::event("native-files-edited");
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    pub fn wake(&self) -> Option<RawFd> {
        self.worker.as_ref().map(|(_, socket)| socket.as_raw_fd())
    }

    fn send_query(&mut self, query: &str, now: Instant) -> io::Result<()> {
        if self.worker.is_none() {
            // SAFETY: eventfd returns a new file descriptor on success.
            let descriptor = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
            if descriptor < 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: take unique ownership of the freshly created descriptor.
            let wake = Arc::new(unsafe { File::from_raw_fd(descriptor) });
            let writer = Arc::clone(&wake);
            let worker = Worker::start_notifying(move || {
                // Saturation means the descriptor is already readable.
                while let Err(error) = (&*writer).write(&1_u64.to_ne_bytes()) {
                    if error.kind() != io::ErrorKind::Interrupted {
                        break;
                    }
                }
            })?;
            self.worker = Some((worker, wake));
        }
        let (worker, _) = self.worker.as_ref().expect("started worker");
        profile::event("native-files-submitted");
        worker.submit(file_search::Query {
            generation: self.generation,
            text: query.trim().to_owned(),
            entered: self.entered.unwrap_or(now),
            submitted: now,
        })
    }

    pub fn tick(&mut self, query: &str, now: Instant, timings: bool) -> bool {
        let mut changed = false;
        if self.deadline.is_some_and(|deadline| deadline <= now) {
            self.deadline = None;
            if let Err(error) = self.send_query(query, now) {
                self.status = Some(format!("Ricerca non disponibile · {error}"));
                changed = true;
            }
        }
        if let Some((worker, wake)) = &self.worker {
            // Read the event counter before the channel. A concurrent reply is
            // received below or leaves the descriptor ready for the next poll.
            while let Err(error) = (&**wake).read(&mut [0; 8]) {
                if error.kind() != io::ErrorKind::Interrupted {
                    break;
                }
            }
            while let Ok(reply) = worker.replies.try_recv() {
                if reply.query.generation != self.generation {
                    continue;
                }
                if timings {
                    eprintln!(
                        "rofi_rs_native files search {:.3} ms, edit to reply {:.3} ms",
                        reply.search.as_secs_f64() * 1000.0,
                        reply.query.entered.elapsed().as_secs_f64() * 1000.0
                    );
                }
                match reply.result {
                    Ok(rows) => {
                        self.status = rows.is_empty().then(|| "Nessun file trovato".into());
                        self.rows = rows;
                    }
                    Err(error) => self.status = Some(format!("Ricerca non disponibile · {error}")),
                }
                profile::event("native-files-reply");
                changed = true;
            }
        }
        changed
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        if let Some((worker, _)) = self.worker.take() {
            worker.shutdown();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_restarts_debounce_and_clearing_does_not_spawn_a_worker() {
        let mut files = Files::default();
        let now = Instant::now();
        files.update("t", now);
        files.update("te", now + Duration::from_millis(40));
        assert_eq!(files.deadline(), Some(now + Duration::from_millis(120)));
        assert!(!files.tick("te", now + Duration::from_millis(80), false));
        files.update("  ", now + Duration::from_millis(90));
        assert!(files.deadline().is_none());
        assert!(files.wake().is_none());
        assert!(files.rows.is_empty());
    }
}
