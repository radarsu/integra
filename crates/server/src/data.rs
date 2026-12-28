//! The game's data (`--data`): its index read once at start (`integra_data::load`), before any
//! world exists, so the rules play by it (each file read from disk when the rules first read it,
//! never all of them); and served to browsers, so a page plays by the very files its server does:
//! every part but the lazy one at `/data/<part>.idata` (`integra_data::Pack::encode`), and each file
//! of the lazy part on its own, when a page asks for it, at the name `integra_data::Pack::url`
//! gives it (`/data/files/<path with its content's hash>`).
//!
//! Each part is encoded and compressed (brotli and gzip) once, at start, and sent from memory in
//! the best encoding the browser accepts. Only the compressed forms are kept, each in exactly its
//! bytes: every browser takes one of them, and the rare client that takes neither (no
//! `Accept-Encoding`: a tool) is sent the part inflated from its gzip form as it reads it
//! ([`Inflated`]: a piece at a time, at a few hundred megabytes a second, so it waits for nothing
//! and the server never holds the part whole). A part's ETag is its fingerprint and a browser
//! checks it before every use (`no-cache`): a page loaded after the data changed (a server
//! restarted on new files) fetches the new part, otherwise a `304 Not Modified`.
//!
//! A lazy file is read from disk the first time a page asks for it, compressed, and kept the same
//! way in a cache of at most [`CACHE_BYTES`] (the one sent longest ago leaves first). Its name carries its
//! content's hash, so a browser keeps it for good (`immutable`, as `files` serves content-hashed
//! files); a name whose hash is not the data's (a page installed from other data) is not found.

use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::Path as UrlPath;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use integra_data::Pack;

/// Brotli's setting and window (log2 bytes) for the parts: compressed at every start, so quick
/// rather than densest. Most of their bytes are meshes already packed: 9 took twenty times as long
/// over Shinobi Society's 125 MB (95 s of a core against 5) to send 2% less.
const BROTLI_QUALITY: i32 = 6;
const BROTLI_WINDOW: i32 = 24;

/// Brotli's setting and window for a lazy file: compressed while a page waits for it.
const FILE_BROTLI_QUALITY: i32 = 5;
const FILE_BROTLI_WINDOW: i32 = 22;

/// The most bytes of lazy files kept ready to send (each counted as its compressed forms: what is
/// kept of it).
pub const CACHE_BYTES: usize = 64 << 20;

/// The bytes of a part inflated at a time for a client that takes it as it is ([`Inflated`]).
const PIECE: usize = 64 << 10;

/// A content-hashed name never changes its content: kept for a year without asking.
const IMMUTABLE: &str = "public, max-age=31536000, immutable";

/// The game's data in data directory `dir`, set for the whole process.
pub fn load(dir: &Path) -> Result<&'static Pack, String> {
    integra_data::load(dir).map_err(|e| {
        format!("the game's data (--data {}): {e}; pass --data <the game's data directory>", dir.display())
    })
}

/// One part, or one lazy file, ready to send: its compressed forms, and how long it is itself.
struct Ready {
    identity: usize,
    brotli: Bytes,
    gzip: Bytes,
}

impl Ready {
    /// The bytes kept of it.
    fn bytes(&self) -> usize {
        self.brotli.len() + self.gzip.len()
    }

    /// The body to send a browser asking with `request`'s headers, set in `headers` with its
    /// encoding: the best compressed form it takes, else the bytes themselves ([`Inflated`]).
    fn body(&self, request: &HeaderMap, headers: &mut HeaderMap) -> Body {
        let (encoding, body) = if accepts(request, "br") {
            ("br", &self.brotli)
        } else if accepts(request, "gzip") {
            ("gzip", &self.gzip)
        } else {
            // A stream says nothing of its length: said here, so the client is still sent one
            // body of a known size.
            headers.insert(header::CONTENT_LENGTH, HeaderValue::from(self.identity));
            return Body::from_stream(futures_util::stream::iter(Inflated::new(self.gzip.clone())));
        };
        headers.insert(header::CONTENT_ENCODING, HeaderValue::from_static(encoding));
        Body::from(body.clone())
    }
}

/// A gzip form inflated as its reader takes it, [`PIECE`] bytes at a time.
struct Inflated {
    gzip: flate2::read::GzDecoder<Cursor<Bytes>>,
    ended: bool,
}

impl Inflated {
    fn new(gzip: Bytes) -> Inflated {
        Inflated { gzip: flate2::read::GzDecoder::new(Cursor::new(gzip)), ended: false }
    }
}

impl Iterator for Inflated {
    type Item = std::io::Result<Bytes>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.ended {
            return None;
        }
        let mut piece = Vec::with_capacity(PIECE);
        let read = self.gzip.by_ref().take(PIECE as u64).read_to_end(&mut piece);
        self.ended = !matches!(read, Ok(PIECE));
        match read {
            Ok(0) => None,
            Ok(_) => Some(Ok(Bytes::from(piece))),
            Err(e) => Some(Err(e)),
        }
    }
}

/// The lazy files sent lately, by path, each with when it was last sent (a count of sends).
#[derive(Default)]
struct Cache {
    files: HashMap<&'static str, (u64, Arc<Ready>)>,
    bytes: usize,
    sends: u64,
}

/// Every part of `pack` but the lazy one, encoded and compressed (each on a thread of its own),
/// and the lazy files sent lately.
pub struct Served {
    parts: BTreeMap<String, (HeaderValue, Ready)>,
    pack: &'static Pack,
    cache: Mutex<Cache>,
}

impl Served {
    pub fn new(pack: &'static Pack) -> Result<Served, String> {
        let names: Vec<(&str, u64)> = pack.parts().collect();
        let parts = std::thread::scope(|scope| {
            let working: Vec<_> = names
                .iter()
                .map(|&(name, fingerprint)| {
                    scope.spawn(move || {
                        let ready = compressed(pack.encode(name)?, BROTLI_QUALITY, BROTLI_WINDOW)?;
                        let etag = HeaderValue::from_str(&format!("\"{fingerprint:016x}\"")).expect("hex is a header");
                        Ok::<_, String>((name.to_string(), (etag, ready)))
                    })
                })
                .collect();
            working.into_iter().map(|w| w.join().expect("compressing a data part")).collect::<Result<_, _>>()
        })?;
        Ok(Served { parts, pack, cache: Mutex::new(Cache::default()) })
    }

    /// How many bytes each part is sent as: (part, identity, brotli).
    pub fn sizes(&self) -> impl Iterator<Item = (&str, usize, usize)> {
        self.parts.iter().map(|(name, (_, part))| (name.as_str(), part.identity, part.brotli.len()))
    }

    /// How many lazy files are kept ready to send, and the bytes kept of them.
    #[cfg(test)]
    fn cached(&self) -> (usize, usize) {
        let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        (cache.files.len(), cache.bytes)
    }

    /// The answer to a `GET` of `file` (`<part>.idata`) with these request headers.
    fn part(&self, file: &str, request: &HeaderMap) -> Response {
        let Some((etag, part)) = file.strip_suffix(".idata").and_then(|name| self.parts.get(name)) else {
            return StatusCode::NOT_FOUND.into_response();
        };
        let mut headers = HeaderMap::new();
        headers.insert(header::ETAG, etag.clone());
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
        headers.insert(header::VARY, HeaderValue::from_static("accept-encoding"));
        if matches(request, etag) {
            return (StatusCode::NOT_MODIFIED, headers).into_response();
        }
        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/octet-stream"));
        let body = part.body(request, &mut headers);
        (headers, body).into_response()
    }

    /// The answer to a `GET` of lazy file `served` (its name after `/data/files/`).
    async fn file(self: Arc<Self>, served: String, request: HeaderMap) -> Response {
        let Some(path) = self.pack.served(&served) else { return StatusCode::NOT_FOUND.into_response() };
        let ready = match self.kept(path) {
            Some(ready) => ready,
            None => {
                let pack = self.pack;
                let read = tokio::task::spawn_blocking(move || {
                    compressed(pack.load(path)?, FILE_BROTLI_QUALITY, FILE_BROTLI_WINDOW)
                })
                .await
                .expect("reading a data file");
                match read {
                    Ok(ready) => self.keep(path, ready),
                    Err(why) => {
                        eprintln!("integra-server: data file {path} not sent: {why}");
                        return StatusCode::NOT_FOUND.into_response();
                    }
                }
            }
        };
        let mut headers = HeaderMap::new();
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(IMMUTABLE));
        headers.insert(header::VARY, HeaderValue::from_static("accept-encoding"));
        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type(path)));
        let body = ready.body(&request, &mut headers);
        (headers, body).into_response()
    }

    /// Lazy file `path` as it was last sent, if it is still kept.
    fn kept(&self, path: &'static str) -> Option<Arc<Ready>> {
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        cache.sends += 1;
        let sends = cache.sends;
        let (last, ready) = cache.files.get_mut(path)?;
        *last = sends;
        Some(ready.clone())
    }

    /// Keep lazy file `path` ready to send, letting go of those sent longest ago past
    /// [`CACHE_BYTES`] (one larger than that alone is sent and not kept).
    fn keep(&self, path: &'static str, ready: Ready) -> Arc<Ready> {
        let ready = Arc::new(ready);
        if ready.bytes() > CACHE_BYTES {
            return ready;
        }
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let sends = cache.sends;
        if let Some((_, was)) = cache.files.insert(path, (sends, ready.clone())) {
            cache.bytes -= was.bytes();
        }
        cache.bytes += ready.bytes();
        while cache.bytes > CACHE_BYTES {
            let oldest = cache.files.iter().min_by_key(|(_, (last, _))| *last).map(|(&path, _)| path).expect("over: some");
            let (_, gone) = cache.files.remove(oldest).expect("found");
            cache.bytes -= gone.bytes();
        }
        ready
    }
}

/// `GET /data/<part>.idata` for every part of `served` but the lazy one, and `GET
/// /data/files/<name>` for each file of the lazy part (`integra_data::Pack::url`).
pub fn router<S: Clone + Send + Sync + 'static>(served: Arc<Served>) -> Router<S> {
    let files = served.clone();
    Router::new()
        .route(
            "/data/{file}",
            get(move |UrlPath(file): UrlPath<String>, request: HeaderMap| {
                let served = served.clone();
                async move { served.part(&file, &request) }
            }),
        )
        .route(
            "/data/files/{*name}",
            get(move |UrlPath(name): UrlPath<String>, request: HeaderMap| files.clone().file(name, request)),
        )
}

/// What a lazy file is sent as, by its extension.
fn content_type(path: &str) -> &'static str {
    match path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).as_deref() {
        Some("json") => "application/json",
        Some("svg") => "image/svg+xml",
        Some("glb") => "model/gltf-binary",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        _ => "application/octet-stream",
    }
}

/// `identity`'s brotli (at `quality`, window `window`) and gzip forms, made at once, each kept in
/// exactly its bytes (a compressor's buffer grows by doubling: up to half of it is never written).
fn compressed(identity: Vec<u8>, quality: i32, window: i32) -> Result<Ready, String> {
    let (brotli, gzip) = std::thread::scope(|inner| {
        let gzip = inner.spawn(|| gzip(&identity));
        (brotli(&identity, quality, window), gzip.join().expect("gzip"))
    });
    let exact = |bytes: Vec<u8>| Bytes::from(bytes.into_boxed_slice());
    Ok(Ready { identity: identity.len(), brotli: exact(brotli?), gzip: exact(gzip?) })
}

/// Whether the browser holds this version already (`If-None-Match`).
fn matches(request: &HeaderMap, etag: &HeaderValue) -> bool {
    let Some(held) = request.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()) else { return false };
    let etag = etag.to_str().unwrap_or_default();
    held.split(',').map(str::trim).any(|tag| tag == "*" || tag.trim_start_matches("W/") == etag)
}

/// Whether the browser takes content encoded as `encoding` (`Accept-Encoding`, not at `q=0`).
fn accepts(request: &HeaderMap, encoding: &str) -> bool {
    let Some(accepted) = request.get(header::ACCEPT_ENCODING).and_then(|v| v.to_str().ok()) else { return false };
    accepted.split(',').any(|item| {
        let mut fields = item.split(';').map(str::trim);
        let name = fields.next().unwrap_or_default();
        let refused = fields.any(|f| f.strip_prefix("q=").and_then(|q| q.parse::<f32>().ok()) == Some(0.0));
        name.eq_ignore_ascii_case(encoding) && !refused
    })
}

fn brotli(data: &[u8], quality: i32, window: i32) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let params =
        brotli::enc::BrotliEncoderParams { quality, lgwin: window, size_hint: data.len(), ..Default::default() };
    brotli::BrotliCompress(&mut &data[..], &mut out, &params).map_err(|e| e.to_string())?;
    Ok(out)
}

fn gzip(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(data).and_then(|()| encoder.finish()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::sync::Arc;

    use axum::body::Body;
    use axum::http::{Request, StatusCode, header};
    use tower::ServiceExt;

    use super::Served;

    /// A data directory holding a spec and a file of each part, read (for the whole test run).
    fn pack(name: &str) -> (&'static integra_data::Pack, std::path::PathBuf) {
        let root = std::env::temp_dir().join(format!("integra-server-data-{name}-{}", std::process::id()));
        std::fs::create_dir_all(root.join("skills")).unwrap();
        std::fs::create_dir_all(root.join("characters")).unwrap();
        std::fs::create_dir_all(root.join("levels")).unwrap();
        std::fs::write(
            root.join("pack.json"),
            r#"{"parts": {"lazy": [{"dir": "levels", "extensions": ["json"]}],
                          "main": [{"dir": "", "extensions": ["json"]}],
                          "meshes": [{"dir": "characters", "extensions": ["glb"]}]}}"#,
        )
        .unwrap();
        std::fs::write(root.join("skills/kunai.json"), "{\"range\": 1}".repeat(100)).unwrap();
        // Longer than a piece of a part sent as it is (`PIECE`), and not all alike.
        let mesh: Vec<u8> = (0..200_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
        std::fs::write(root.join("characters/body.glb"), mesh).unwrap();
        std::fs::write(root.join("levels/gorge.json"), "{\"map\": 1}".repeat(100)).unwrap();
        (Box::leak(Box::new(integra_data::Pack::read(&root).unwrap())), root)
    }

    type Answer = (StatusCode, Option<String>, Option<String>, Option<String>, Option<String>, Vec<u8>);

    async fn get(router: &axum::Router, path: &str, headers: &[(header::HeaderName, &str)]) -> Answer {
        let mut request = Request::get(path);
        for (name, value) in headers {
            request = request.header(name, *value);
        }
        let response = router.clone().oneshot(request.body(Body::empty()).unwrap()).await.unwrap();
        let status = response.status();
        let header = |name| response.headers().get(name).map(|v: &header::HeaderValue| v.to_str().unwrap().to_owned());
        let (encoding, etag, cache, kind) = (
            header(header::CONTENT_ENCODING),
            header(header::ETAG),
            header(header::CACHE_CONTROL),
            header(header::CONTENT_TYPE),
        );
        let body = axum::body::to_bytes(response.into_body(), 1 << 24).await.unwrap().to_vec();
        (status, encoding, etag, cache, kind, body)
    }

    /// Each part is sent in the best encoding the browser takes, decoding to the part itself, with
    /// its fingerprint for an ETag; a browser holding it is told so; a part there is not (the lazy
    /// one among them) is not found.
    #[tokio::test]
    async fn each_part_is_served_compressed_and_revalidated_by_its_fingerprint() {
        let (pack, _) = pack("parts");
        let router = super::router::<()>(Arc::new(Served::new(pack).unwrap()));
        let main = pack.encode("main").unwrap();
        let etag = format!("\"{:016x}\"", pack.fingerprint("main").unwrap());

        let (status, encoding, tag, cache, _, body) =
            get(&router, "/data/main.idata", &[(header::ACCEPT_ENCODING, "gzip, br")]).await;
        assert_eq!(
            (status, encoding.as_deref(), tag.as_deref(), cache.as_deref()),
            (StatusCode::OK, Some("br"), Some(etag.as_str()), Some("no-cache"))
        );
        let mut plain = Vec::new();
        brotli::BrotliDecompress(&mut &body[..], &mut plain).unwrap();
        assert_eq!(plain, main);
        assert!(body.len() < main.len(), "compressed");

        let (_, encoding, _, _, _, body) =
            get(&router, "/data/main.idata", &[(header::ACCEPT_ENCODING, "gzip, br;q=0")]).await;
        assert_eq!(encoding.as_deref(), Some("gzip"));
        let mut plain = Vec::new();
        flate2::read::GzDecoder::new(&body[..]).read_to_end(&mut plain).unwrap();
        assert_eq!(plain, main);

        // A client that takes no encoding is sent the part itself, of its known length, inflated
        // from what is kept.
        let meshes = pack.encode("meshes").unwrap();
        assert!(meshes.len() > 3 * super::PIECE, "sent in several pieces");
        let request = Request::get("/data/meshes.idata").body(Body::empty()).unwrap();
        let response = router.clone().oneshot(request).await.unwrap();
        let length = response.headers().get(header::CONTENT_LENGTH).map(|v| v.to_str().unwrap().to_owned());
        assert_eq!(length, Some(meshes.len().to_string()));
        let (_, encoding, _, _, _, body) = get(&router, "/data/meshes.idata", &[]).await;
        assert!((encoding, &body) == (None, &meshes), "the part as it is");
        let (_, encoding, _, _, _, body) =
            get(&router, "/data/meshes.idata", &[(header::ACCEPT_ENCODING, "identity")]).await;
        assert!((encoding, &body) == (None, &meshes));

        let (status, _, tag, _, _, body) =
            get(&router, "/data/main.idata", &[(header::IF_NONE_MATCH, etag.as_str())]).await;
        assert_eq!((status, tag.as_deref(), body.len()), (StatusCode::NOT_MODIFIED, Some(etag.as_str()), 0));
        let (status, ..) = get(&router, "/data/main.idata", &[(header::IF_NONE_MATCH, "\"0000000000000000\"")]).await;
        assert_eq!(status, StatusCode::OK, "another version is sent again");

        assert_eq!(get(&router, "/data/sounds.idata", &[]).await.0, StatusCode::NOT_FOUND);
        assert_eq!(get(&router, "/data/lazy.idata", &[]).await.0, StatusCode::NOT_FOUND);
        assert_eq!(get(&router, "/data/main.json", &[]).await.0, StatusCode::NOT_FOUND);
    }

    /// A lazy file is sent on its own under its content-hashed name, kept for good, compressed as
    /// the browser takes it; another version's name, or a file that changed on disk since the data
    /// was read, is not found.
    #[tokio::test]
    async fn a_lazy_file_is_served_by_its_hash_read_when_asked_for() {
        let (pack, root) = pack("lazy");
        let served = Arc::new(Served::new(pack).unwrap());
        let router = super::router::<()>(served.clone());
        let url = format!("/{}", pack.url("levels/gorge.json").unwrap());
        assert_eq!(served.cached(), (0, 0), "nothing read before it is asked for");

        let (status, encoding, _, cache, kind, body) = get(&router, &url, &[(header::ACCEPT_ENCODING, "gzip")]).await;
        assert_eq!(
            (status, encoding.as_deref(), cache.as_deref(), kind.as_deref()),
            (StatusCode::OK, Some("gzip"), Some(super::IMMUTABLE), Some("application/json"))
        );
        let mut plain = Vec::new();
        flate2::read::GzDecoder::new(&body[..]).read_to_end(&mut plain).unwrap();
        assert_eq!(plain, "{\"map\": 1}".repeat(100).into_bytes());
        assert_eq!(served.cached().0, 1);

        let other = url.replace(&format!("{:016x}", pack.stamp("levels/gorge.json").unwrap().1.hash), "0123456789abcdef");
        assert_eq!(get(&router, &other, &[]).await.0, StatusCode::NOT_FOUND, "another version");
        let packed = format!("/{}/skills/kunai.0123456789abcdef.json", integra_data::URL_DIR);
        assert_eq!(get(&router, &packed, &[]).await.0, StatusCode::NOT_FOUND, "a packed file is sent with its part");

        // Still sent from what is kept; once let go, the changed file is refused.
        std::fs::write(root.join("levels/gorge.json"), "{\"map\": 2}").unwrap();
        assert_eq!(get(&router, &url, &[]).await.0, StatusCode::OK);
        let fresh = super::router::<()>(Arc::new(Served::new(pack).unwrap()));
        assert_eq!(get(&fresh, &url, &[]).await.0, StatusCode::NOT_FOUND);
    }
}
