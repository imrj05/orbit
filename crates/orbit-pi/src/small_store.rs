//! Small JSON files in `~/.orbit-pi` that a press in the UI changes.
//!
//! A slow home directory must not hold up a frame, so the work runs on one
//! thread, in the order it was asked for: a read asked for after a write sees
//! it. Other Orbit processes write the same files, so a change locks its file
//! from the read to the write; otherwise the later write would bring back what
//! the other process had just removed.

use std::path::Path;
use std::sync::mpsc::{self, Receiver};

use serde::{de::DeserializeOwned, Serialize};

/// Run `job` after every job asked for before it.
#[cfg(not(test))]
pub(crate) fn run(job: impl FnOnce() + Send + 'static) {
    type Job = Box<dyn FnOnce() + Send>;
    static WORKER: std::sync::OnceLock<Option<mpsc::Sender<Job>>> = std::sync::OnceLock::new();
    let worker = WORKER.get_or_init(|| {
        let (jobs, work) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("orbit-small-store".into())
            .spawn(move || work.into_iter().for_each(|job| job()))
            .map_err(|error| eprintln!("orbit: cannot start the settings writer: {error}"))
            .ok()
            .map(|_| jobs)
    });
    // With no thread to run it, late is better than never.
    match worker {
        Some(jobs) => {
            if let Err(mpsc::SendError(job)) = jobs.send(Box::new(job)) {
                job();
            }
        }
        None => job(),
    }
}

/// Tests see the result at once.
#[cfg(test)]
pub(crate) fn run(job: impl FnOnce() + Send + 'static) {
    job();
}

/// [`run`] with an answer, for the heartbeat to pick up.
pub(crate) fn ask<T: Send + 'static>(job: impl FnOnce() -> T + Send + 'static) -> Receiver<T> {
    let (answer, waiting) = mpsc::channel();
    run(move || {
        let _ = answer.send(job());
    });
    waiting
}

/// Wait for what was asked so far, when the app quits.
pub(crate) fn flush() {
    let _ = ask(|| ()).recv_timeout(std::time::Duration::from_secs(1));
}

/// The file's contents; empty when it is missing or unreadable.
pub(crate) fn read<T: DeserializeOwned + Default>(path: &Path) -> T {
    std::fs::read(path)
        .ok()
        .and_then(|raw| serde_json::from_slice(&raw).ok())
        .unwrap_or_default()
}

/// Change the file while no other Orbit process can, and return what it then
/// holds. `edit` says whether it changed anything; nothing is written if not.
pub(crate) fn update<T>(path: &Path, edit: impl FnOnce(&mut T) -> bool) -> Result<T, String>
where
    T: Serialize + DeserializeOwned + Default,
{
    let _lock = lock(path)?;
    let mut contents = read(path);
    if edit(&mut contents) {
        let body = serde_json::to_vec(&contents).map_err(|error| error.to_string())?;
        crate::subagent_file::write_atomic(path, &body)?;
    }
    Ok(contents)
}

/// [`update`] for a file people edit by hand: one that is there but does not
/// parse is an error, never something to write over.
pub(crate) fn update_strict<T>(
    path: &Path,
    edit: impl FnOnce(&mut T) -> bool,
) -> Result<T, String>
where
    T: Serialize + DeserializeOwned + Default,
{
    let _lock = lock(path)?;
    let mut contents = match std::fs::read(path) {
        Ok(raw) => serde_json::from_slice(&raw).map_err(|error| error.to_string())?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => T::default(),
        Err(error) => return Err(error.to_string()),
    };
    if edit(&mut contents) {
        let body = serde_json::to_vec_pretty(&contents).map_err(|error| error.to_string())?;
        crate::subagent_file::write_atomic(path, &body)?;
    }
    Ok(contents)
}

/// Held until dropped. A file of its own: the store itself is replaced by each
/// write, and a lock on the old one would hold nobody back.
fn lock(path: &Path) -> Result<std::fs::File, String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path.with_extension("lock"))
        .map_err(|error| error.to_string())?;
    match file.lock() {
        // A home on a file system with no locks still keeps its settings.
        Err(error) if error.kind() != std::io::ErrorKind::Unsupported => Err(error.to_string()),
        _ => Ok(file),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    type Entries = BTreeMap<String, bool>;

    #[test]
    fn a_change_made_elsewhere_is_never_undone() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("store.json");
        // Each writer opens the lock for itself, as another process would.
        std::thread::scope(|scope| {
            for writer in 0..4 {
                let path = &path;
                scope.spawn(move || {
                    for entry in 0..25 {
                        let key = format!("{writer}-{entry}");
                        update::<Entries>(path, |all| all.insert(key.clone(), true).is_none())
                            .expect("adds");
                        if entry % 2 == 0 {
                            update::<Entries>(path, |all| all.remove(&key).is_some())
                                .expect("removes");
                        }
                    }
                });
            }
        });
        let left = read::<Entries>(&path);
        assert_eq!(left.len(), 4 * 12);
        assert!(left
            .keys()
            .all(|key| key.split('-').next_back().unwrap().parse::<u32>().unwrap() % 2 == 1));
    }

    #[test]
    fn an_edit_that_changes_nothing_writes_nothing() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("store.json");
        assert_eq!(update::<Entries>(&path, |_| false), Ok(Entries::new()));
        assert!(!path.exists());
    }
}
