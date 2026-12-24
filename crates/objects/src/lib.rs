//! # integra-objects
//!
//! Stored worlds in **object storage**: [`integra_host::Backend`] on the `object_store` crate,
//! for AWS S3, Cloudflare R2 and MinIO (anything speaking S3), a directory, or memory for
//! tests. Opened from a URL ([`ObjectBackend::open`]):
//!
//! ```text
//! s3://bucket/prefix    S3 and the like; credentials and endpoint from the standard `AWS_*`
//!                       variables: `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`,
//!                       `AWS_DEFAULT_REGION` (`auto` for R2), `AWS_ENDPOINT_URL` for R2
//!                       (`https://<account>.r2.cloudflarestorage.com`) and MinIO,
//!                       `AWS_ALLOW_HTTP=true` for a MinIO without TLS
//! file:///path          a directory, through object_store
//! memory:///prefix      a store that lives as long as the backend (tests)
//! ```
//!
//! [`open`] takes either such a URL or a plain path, which is the host's own
//! [`LocalBackend`]: what a server's `--worlds` becomes.
//!
//! The host is synchronous, so the backend blocks: every call runs its request on a runtime
//! of its own (one worker thread, [`THREAD`]) and waits for it, from whatever thread calls,
//! inside another runtime or not. A save's content nodes go up side by side
//! ([`PUTS_AT_ONCE`] at a time); any request failing is that call's error, which the writer
//! reporting it decides about.

use std::future::Future;
use std::io;
use std::sync::Arc;
use std::sync::mpsc;

use futures_util::{StreamExt, TryStreamExt};
use integra_host::{Backend, LocalBackend};
use object_store::path::Path;
use object_store::{ObjectStore, ObjectStoreExt, PutPayload};
use tokio::runtime::Runtime;
use url::Url;

/// The name of the runtime's thread.
pub const THREAD: &str = "objects";
/// How many puts of one save go at once.
pub const PUTS_AT_ONCE: usize = 16;

/// Keys in an object store, under the prefix the URL names.
pub struct ObjectBackend {
    url: String,
    store: Arc<dyn ObjectStore>,
    prefix: Path,
    runtime: Runtime,
}

impl std::fmt::Debug for ObjectBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ObjectBackend({})", self.url)
    }
}

impl ObjectBackend {
    /// The store `url` names (see the crate docs), with its runtime.
    pub fn open(url: &str) -> io::Result<ObjectBackend> {
        let parsed = Url::parse(url).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, format!("{url}: {e}")))?;
        let aws = std::env::vars_os().filter_map(|(name, value)| {
            let (name, value) = (name.into_string().ok()?, value.into_string().ok()?);
            // (Set to nothing is not set.)
            (name.starts_with("AWS_") && !value.is_empty()).then_some((name, value))
        });
        let (store, prefix) =
            object_store::parse_url_opts(&parsed, aws).map_err(|e| io::Error::other(format!("{url}: {e}")))?;
        let runtime =
            tokio::runtime::Builder::new_multi_thread().worker_threads(1).thread_name(THREAD).enable_all().build()?;
        Ok(ObjectBackend { url: url.to_string(), store: Arc::from(store), prefix, runtime })
    }

    /// Run `future` on the runtime and wait for it.
    fn block<T: Send + 'static>(&self, future: impl Future<Output = T> + Send + 'static) -> T {
        let (tx, rx) = mpsc::channel();
        self.runtime.spawn(async move {
            let _ = tx.send(future.await);
        });
        rx.recv().expect("the runtime runs the request to its end")
    }

    fn path(&self, key: &str) -> Path {
        if self.prefix.as_ref().is_empty() { Path::from(key) } else { Path::from(format!("{}/{key}", self.prefix)) }
    }

    /// The key a listed path is for.
    fn key(&self, path: &Path) -> String {
        let path = path.as_ref();
        match self.prefix.as_ref() {
            "" => path.to_string(),
            prefix => path.strip_prefix(prefix).and_then(|p| p.strip_prefix('/')).unwrap_or(path).to_string(),
        }
    }
}

fn failed(what: &str, e: object_store::Error) -> io::Error {
    match e {
        object_store::Error::NotFound { .. } => io::Error::new(io::ErrorKind::NotFound, format!("{what}: {e}")),
        e => io::Error::other(format!("{what}: {e}")),
    }
}

impl Backend for ObjectBackend {
    fn location(&self) -> String {
        self.url.clone()
    }

    fn get(&self, key: &str) -> io::Result<Option<Vec<u8>>> {
        let (store, path) = (self.store.clone(), self.path(key));
        let got = self.block(async move {
            match store.get(&path).await {
                Ok(result) => result.bytes().await.map(|b| Some(b.to_vec())),
                Err(object_store::Error::NotFound { .. }) => Ok(None),
                Err(e) => Err(e),
            }
        });
        got.map_err(|e| failed(key, e))
    }

    fn put(&self, key: &str, bytes: &[u8]) -> io::Result<()> {
        let (store, path, payload) = (self.store.clone(), self.path(key), PutPayload::from(bytes.to_vec()));
        self.block(async move { store.put(&path, payload).await }).map(|_| ()).map_err(|e| failed(key, e))
    }

    fn put_all(&self, items: &[(String, Vec<u8>)]) -> io::Result<()> {
        let puts: Vec<(Path, PutPayload)> =
            items.iter().map(|(key, bytes)| (self.path(key), PutPayload::from(bytes.clone()))).collect();
        let store = self.store.clone();
        self.block(async move {
            futures_util::stream::iter(puts.into_iter().map(|(path, payload)| {
                let store = store.clone();
                async move { store.put(&path, payload).await.map(|_| ()).map_err(|e| failed(path.as_ref(), e)) }
            }))
            .buffer_unordered(PUTS_AT_ONCE)
            .try_collect::<Vec<()>>()
            .await
        })
        .map(|_| ())
    }

    fn list(&self, prefix: &str) -> io::Result<Vec<String>> {
        // Object stores list by whole path segments: list the deepest segment the prefix names
        // whole, then keep what matches it as a string.
        let dir = match prefix.rfind('/') {
            Some(at) => Some(self.path(&prefix[..at])),
            None if self.prefix.as_ref().is_empty() => None,
            None => Some(self.prefix.clone()),
        };
        let store = self.store.clone();
        let listed = self
            .block(
                async move { store.list(dir.as_ref()).map_ok(|meta| meta.location).try_collect::<Vec<Path>>().await },
            )
            .map_err(|e| failed(prefix, e))?;
        Ok(listed.iter().map(|path| self.key(path)).filter(|key| key.starts_with(prefix)).collect())
    }

    fn delete(&self, key: &str) -> io::Result<()> {
        let (store, path) = (self.store.clone(), self.path(key));
        match self.block(async move { store.delete(&path).await }) {
            Ok(()) | Err(object_store::Error::NotFound { .. }) => Ok(()),
            Err(e) => Err(failed(key, e)),
        }
    }
}

/// The backend `spec` names: a URL ([`ObjectBackend::open`]) if it has a scheme, else a
/// directory ([`LocalBackend`]).
pub fn open(spec: &str) -> io::Result<Arc<dyn Backend>> {
    if spec.contains("://") { Ok(Arc::new(ObjectBackend::open(spec)?)) } else { Ok(Arc::new(LocalBackend::new(spec))) }
}

/// `spec` split into a backend and a partition name: its last path segment is the name, the
/// rest the backend (`worlds/realm`, `s3://bucket/prefix/realm`, `memory:///realm`). What
/// `integra inspect` and `integra sim --from` take.
pub fn open_partition(spec: &str) -> io::Result<(Arc<dyn Backend>, String)> {
    let invalid = |why: &str| io::Error::new(io::ErrorKind::InvalidInput, format!("{spec}: {why}"));
    if spec.contains("://") {
        let mut url = Url::parse(spec).map_err(|e| invalid(&e.to_string()))?;
        let path = url.path().trim_end_matches('/').to_string();
        let (parent, name) = path.rsplit_once('/').ok_or_else(|| invalid("names no partition"))?;
        if name.is_empty() {
            return Err(invalid("names no partition"));
        }
        let name = name.to_string();
        url.set_path(parent);
        return Ok((Arc::new(ObjectBackend::open(url.as_str())?), name));
    }
    let trimmed = spec.trim_end_matches('/');
    let (backend, name) = trimmed.rsplit_once('/').unwrap_or((".", trimmed));
    if name.is_empty() {
        return Err(invalid("names no partition"));
    }
    Ok((Arc::new(LocalBackend::new(backend)), name.to_string()))
}
