//! Where stored worlds are kept: a flat space of keys, each holding some bytes, that the
//! [`Store`](crate::Store) lays a partition's files out in. A key is a `/`-separated path
//! (`realm/00000000000000000003/meta.json`); nothing here reads one's meaning.
//!
//! The one property every backend must give is that [`Backend::put`] is **atomic per key**: a
//! reader sees the previous bytes or the new ones whole, never a mix, and a crash during a put
//! leaves one or the other. The store's commit markers rest on it. Nothing else is assumed: no
//! ordering between keys, no transactions, no rename.
//!
//! [`LocalBackend`] keeps keys as files under a directory (a put writes a temporary beside the
//! file and renames it into place); `integra-objects` keeps them in object storage (S3, R2,
//! MinIO, memory for tests), where a PUT is atomic by itself.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// A key space the store writes into, shared between threads (the simulation thread opens
/// stores, the writer thread writes them).
pub trait Backend: Send + Sync {
    /// Where this is, for messages (`worlds`, `s3://bucket/prefix`).
    fn location(&self) -> String;

    /// The bytes under `key`, `None` if there is nothing there.
    fn get(&self, key: &str) -> io::Result<Option<Vec<u8>>>;

    /// Put `bytes` under `key`, replacing what was there: whole or not at all, never half.
    fn put(&self, key: &str, bytes: &[u8]) -> io::Result<()>;

    /// Put each of `items`, in no particular order (a backend may run them side by side). Any
    /// failing is an error, after which some may be in place: each one that is, is whole.
    fn put_all(&self, items: &[(String, Vec<u8>)]) -> io::Result<()> {
        items.iter().try_for_each(|(key, bytes)| self.put(key, bytes))
    }

    /// Every key starting with `prefix` (a string prefix: `realm/` for everything of `realm`),
    /// in any order.
    fn list(&self, prefix: &str) -> io::Result<Vec<String>>;

    /// Remove `key`; nothing there is no error.
    fn delete(&self, key: &str) -> io::Result<()>;
}

/// Keys as files under a directory: `<root>/<key>`.
#[derive(Debug, Clone)]
pub struct LocalBackend {
    root: PathBuf,
}

/// What a put writes before renaming into place; a crash leaves it, and nothing lists it.
const TEMPORARY: &str = ".tmp";

/// Write `bytes` to `path` whole: under a temporary name beside it ([`TEMPORARY`] appended) first,
/// then renamed into place, so neither a reader nor a crash ever finds half of it there.
pub(crate) fn write_whole(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(TEMPORARY);
    fs::write(&temporary, bytes)?;
    fs::rename(&temporary, path)
}

impl LocalBackend {
    pub fn new(root: impl Into<PathBuf>) -> LocalBackend {
        LocalBackend { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn path(&self, key: &str) -> PathBuf {
        self.root.join(key)
    }

    /// Every file under `dir` (recursively) as a key, except temporaries.
    fn walk(&self, dir: &Path, keys: &mut Vec<String>) -> io::Result<()> {
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            if entry.file_type()?.is_dir() {
                self.walk(&path, keys)?;
                continue;
            }
            let relative = path.strip_prefix(&self.root).expect("under the root");
            let key = relative.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/");
            if !key.ends_with(TEMPORARY) {
                keys.push(key);
            }
        }
        Ok(())
    }
}

impl Backend for LocalBackend {
    fn location(&self) -> String {
        self.root.display().to_string()
    }

    fn get(&self, key: &str) -> io::Result<Option<Vec<u8>>> {
        match fs::read(self.path(key)) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn put(&self, key: &str, bytes: &[u8]) -> io::Result<()> {
        let path = self.path(key);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        write_whole(&path, bytes)
    }

    fn list(&self, prefix: &str) -> io::Result<Vec<String>> {
        // Walk from the deepest directory the prefix names whole, then keep what matches.
        let dir = match prefix.rfind('/') {
            Some(at) => self.root.join(&prefix[..at]),
            None => self.root.clone(),
        };
        let mut keys = Vec::new();
        self.walk(&dir, &mut keys)?;
        keys.retain(|key| key.starts_with(prefix));
        Ok(keys)
    }

    fn delete(&self, key: &str) -> io::Result<()> {
        let path = self.path(key);
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        }
        // A directory left empty goes too, up to the root, so an erased world leaves nothing.
        let mut dir = path.parent();
        while let Some(d) = dir
            && d != self.root
            && fs::remove_dir(d).is_ok()
        {
            dir = d.parent();
        }
        Ok(())
    }
}
