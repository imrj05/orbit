//! Orbit-owned history preferences for sessions that live on a remote host:
//! pin, archive and a display name. Keyed by ssh account and the session
//! file's path on that host, persisted to
//! `~/.orbit-pi/remote-session-meta.json`. pi's session files, the host's
//! store and this Mac's local sessions are never written.
//!
//! Pins participate in the sidebar's existing pinned-path ordering through a
//! synthetic key (`remote://<account><path>`), which no local absolute path can
//! equal.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

use serde::{Deserialize, Serialize};

/// Preferences for one remote session file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteSessionMeta {
    pub account: String,
    pub path: PathBuf,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub archived: bool,
    /// A name the user chose in Orbit. `None` keeps pi's title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Store {
    #[serde(default)]
    sessions: Vec<RemoteSessionMeta>,
}

impl Store {
    fn position(&self, account: &str, path: &Path) -> Option<usize> {
        self.sessions
            .iter()
            .position(|entry| entry.account == account && entry.path == path)
    }

    fn entry(&self, account: &str, path: &Path) -> Option<&RemoteSessionMeta> {
        self.position(account, path).map(|ix| &self.sessions[ix])
    }

    fn entry_mut(&mut self, account: &str, path: &Path) -> &mut RemoteSessionMeta {
        match self.position(account, path) {
            Some(ix) => &mut self.sessions[ix],
            None => {
                self.sessions.push(RemoteSessionMeta {
                    account: account.to_owned(),
                    path: path.to_path_buf(),
                    ..Default::default()
                });
                self.sessions.last_mut().expect("just pushed")
            }
        }
    }

    fn toggle_pin(&mut self, account: &str, path: &Path) -> bool {
        let pinned = {
            let entry = self.entry_mut(account, path);
            entry.pinned = !entry.pinned;
            entry.pinned
        };
        self.prune_empty(account, path);
        pinned
    }

    fn toggle_archive(&mut self, account: &str, path: &Path) -> bool {
        let archived = {
            let entry = self.entry_mut(account, path);
            entry.archived = !entry.archived;
            entry.archived
        };
        self.prune_empty(account, path);
        archived
    }

    fn set_name(&mut self, account: &str, path: &Path, name: Option<String>) {
        let entry = self.entry_mut(account, path);
        entry.name = name;
        self.prune_empty(account, path);
    }

    fn remove(&mut self, account: &str, path: &Path) {
        self.sessions
            .retain(|entry| entry.account != account || entry.path != path);
    }

    fn prune_empty(&mut self, account: &str, path: &Path) {
        if let Some(entry) = self.entry(account, path) {
            if !entry.pinned && !entry.archived && entry.name.is_none() {
                self.remove(account, path);
            }
        }
    }
}

/// The sidebar orders a remote pin beside local pins without sharing their
/// path namespace.
pub fn key(account: &str, path: impl AsRef<Path>) -> PathBuf {
    PathBuf::from(format!("remote://{account}{}", path.as_ref().display()))
}

fn persist_path() -> PathBuf {
    crate::platform::home_dir()
        .join(".orbit-pi")
        .join("remote-session-meta.json")
}

fn load() -> Store {
    let Ok(raw) = std::fs::read_to_string(persist_path()) else {
        return Store::default();
    };
    let mut store = serde_json::from_str::<Store>(&raw).unwrap_or_default();
    // Host paths are never resolved here, but a corrupt file must not make the
    // sidebar act on a relative path or a local one.
    store.sessions.retain(|entry| {
        entry.path.is_absolute()
            && entry.path.extension().is_some_and(|ext| ext == "jsonl")
            && !entry.account.is_empty()
            && !entry
                .name
                .as_deref()
                .is_some_and(|name| name.trim().is_empty())
    });
    store
}

/// Hand the store to the writer thread. Callers run on the UI thread (row
/// menus, renames), so the file write never happens here: the snapshot is
/// serialized in memory and written in order off-thread, the newest pending
/// snapshot replacing any older one still queued.
fn persist(store: &Store) {
    if cfg!(test) {
        return;
    }
    if let Ok(json) = serde_json::to_string(store) {
        let _ = writer().send(json);
    }
}

fn writer() -> &'static std::sync::mpsc::Sender<String> {
    static WRITER: std::sync::OnceLock<std::sync::mpsc::Sender<String>> =
        std::sync::OnceLock::new();
    WRITER.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        let spawned = std::thread::Builder::new()
            .name("orbit-remote-meta".into())
            .spawn(move || {
                while let Ok(mut json) = rx.recv() {
                    // Only the newest snapshot matters.
                    while let Ok(newer) = rx.try_recv() {
                        json = newer;
                    }
                    let path = persist_path();
                    if let Some(parent) = path.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let _ = crate::mcp::config::write_atomic_secure(&path, &json);
                }
            });
        if let Err(error) = spawned {
            eprintln!("orbit: cannot start the remote session metadata writer: {error}");
        }
        tx
    })
}

static STORE: RwLock<Option<Store>> = RwLock::new(None);

fn with_store<R>(f: impl FnOnce(&mut Store) -> R) -> R {
    let mut guard = STORE.write().unwrap();
    f(guard.get_or_insert_with(|| if cfg!(test) { Store::default() } else { load() }))
}

pub fn lookup(account: &str, path: impl AsRef<Path>) -> Option<RemoteSessionMeta> {
    with_store(|store| store.entry(account, path.as_ref()).cloned())
}

pub fn is_archived(account: &str, path: impl AsRef<Path>) -> bool {
    with_store(|store| {
        store
            .entry(account, path.as_ref())
            .is_some_and(|entry| entry.archived)
    })
}

/// Synthetic keys for every pinned remote session, for the sidebar's pin set.
pub fn pinned_keys() -> HashSet<PathBuf> {
    with_store(|store| {
        store
            .sessions
            .iter()
            .filter(|entry| entry.pinned)
            .map(|entry| key(&entry.account, &entry.path))
            .collect()
    })
}

/// The user's display name for a remote session, when one was set.
pub fn name_for(account: &str, path: impl AsRef<Path>) -> Option<String> {
    lookup(account, path)
        .and_then(|entry| entry.name)
        .filter(|name| !name.trim().is_empty())
}

pub fn toggle_pin(account: &str, path: impl AsRef<Path>) -> bool {
    with_store(|store| {
        let pinned = store.toggle_pin(account, path.as_ref());
        persist(store);
        pinned
    })
}

pub fn toggle_archive(account: &str, path: impl AsRef<Path>) -> bool {
    with_store(|store| {
        let archived = store.toggle_archive(account, path.as_ref());
        persist(store);
        archived
    })
}

/// Store a display name; blank clears it and falls back to pi's title.
pub fn set_name(account: &str, path: impl AsRef<Path>, name: &str) {
    let name = name.trim();
    with_store(|store| {
        store.set_name(
            account,
            path.as_ref(),
            (!name.is_empty()).then(|| name.to_owned()),
        );
        persist(store);
    })
}

pub fn remove(account: &str, path: impl AsRef<Path>) {
    with_store(|store| {
        store.remove(account, path.as_ref());
        persist(store);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Store {
        Store::default()
    }

    #[test]
    fn preferences_are_scoped_by_account_and_host_path() {
        let mut store = store();
        let path = Path::new("/srv/app/.pi/sessions/a.jsonl");
        assert!(store.toggle_pin("deploy@vps", path));
        assert!(store.entry("deploy@vps", path).unwrap().pinned);
        assert!(store.entry("other@vps", path).is_none());
        assert!(!store.toggle_pin("deploy@vps", path));
        // Pin then unpin leaves no empty record behind.
        assert!(store.sessions.is_empty());
    }

    #[test]
    fn name_archive_and_pin_are_independent() {
        let mut store = store();
        let path = Path::new("/srv/app/.pi/sessions/a.jsonl");
        store.set_name("deploy@vps", path, Some("Release work".into()));
        store.toggle_archive("deploy@vps", path);
        store.toggle_pin("deploy@vps", path);
        let entry = store.entry("deploy@vps", path).unwrap();
        assert_eq!(entry.name.as_deref(), Some("Release work"));
        assert!(entry.archived && entry.pinned);
        store.set_name("deploy@vps", path, None);
        assert!(store.entry("deploy@vps", path).is_some());
        store.toggle_archive("deploy@vps", path);
        store.toggle_pin("deploy@vps", path);
        assert!(store.sessions.is_empty());
    }

    #[test]
    fn a_remote_pin_key_never_collides_with_a_local_path() {
        let remote_key = key("deploy@vps", "/srv/a.jsonl");
        assert!(remote_key.starts_with("remote://deploy@vps/"));
        assert!(Path::new("/Users/me/a.jsonl") != remote_key);
        assert_eq!(
            key("deploy@vps", "/srv/a.jsonl"),
            key("deploy@vps", "/srv/a.jsonl")
        );
    }
}
