//! The browser client's files (`--www`), with how long a browser may keep each.
//!
//! A file whose name carries its content's hash (`<name>.<16 hex digits>.<ext>`, from `integra
//! model pack` or `prepare-web.py`) never changes under that name, so a browser keeps it for good
//! and never asks again: what a page fetched ahead of need (a look it may show next) is still there
//! when it is needed. Everything else (the page, its scripts, the client entry point, the asset
//! manifest) keeps its name across builds, so a browser asks every time whether it changed (a
//! cheap `304 Not Modified` when not): a rebuilt client is never run from a stale cache.
//! Either is sent brotli- or gzip-encoded where a sidecar was made for it and the browser takes it.

use axum::Router;
use axum::extract::Request;
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::Response;
use tower_http::services::ServeDir;

/// Kept for a year without asking: the name changes when the content does.
const IMMUTABLE: &str = "public, max-age=31536000, immutable";
/// Kept, but checked with the server before every use.
const REVALIDATE: &str = "no-cache";

/// Serve the files under `dir`, each with its cache policy: a file's brotli or gzip sidecar
/// (`<file>.br`, `<file>.gz`: `integra web precompress`) instead of it, the brotli one first, to a
/// browser that accepts that encoding.
pub fn router(dir: &std::path::Path) -> Router {
    let files = ServeDir::new(dir).precompressed_br().precompressed_gzip();
    Router::new().fallback_service(files).layer(middleware::from_fn(cache_policy))
}

/// What a builder made for the browser client (`--built`: a game's builder, which runs the
/// client's own build jobs natively for the worlds this server hosts), under `/built/`: each
/// answer at `/built/<build>/<key>`, its key naming exactly what it answers for which build, so it
/// never changes and a browser keeps it for good; each world's list of them (`<name>.keys`),
/// checked with the server before every use, as it appears once a world is built. What is not
/// there (not built yet, or never) is not kept, so a page asks again on its next visit. Sent
/// brotli- or gzip-encoded where the builder wrote a sidecar.
pub fn built<S: Clone + Send + Sync + 'static>(dir: &std::path::Path) -> Router<S> {
    let files = ServeDir::new(dir).precompressed_br().precompressed_gzip();
    Router::new().nest_service("/built", files).layer(middleware::from_fn(built_policy))
}

async fn built_policy(request: Request, next: Next) -> Response {
    let listing = request.uri().path().ends_with(".keys");
    let mut response = next.run(request).await;
    let found = response.status().is_success() || response.status() == StatusCode::NOT_MODIFIED;
    let policy = match (found, listing) {
        (false, _) => NOT_KEPT,
        (true, true) => REVALIDATE,
        (true, false) => IMMUTABLE,
    };
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static(policy));
    if found {
        response.headers_mut().entry(header::VARY).or_insert(HeaderValue::from_static("accept-encoding"));
    }
    response
}

/// Not kept at all: what is not built yet may be by the next visit.
const NOT_KEPT: &str = "no-store";

async fn cache_policy(request: Request, next: Next) -> Response {
    let policy = cache_control(request.uri().path());
    let mut response = next.run(request).await;
    if response.status().is_success() || response.status() == StatusCode::NOT_MODIFIED {
        response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static(policy));
        // Both compressed and identity responses (including 304s) must distinguish encodings.
        response.headers_mut().entry(header::VARY).or_insert(HeaderValue::from_static("accept-encoding"));
    }
    response
}

/// The `Cache-Control` a file at `path` is served with.
fn cache_control(path: &str) -> &'static str {
    if content_hashed(path) { IMMUTABLE } else { REVALIDATE }
}

/// Whether the file name has a content hash before its extension: `<stem>.<16 hex>.<ext>`.
fn content_hashed(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let mut parts = name.rsplit('.');
    let (Some(_extension), Some(hash), Some(stem)) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    !stem.is_empty() && hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::{Request, header};
    use tower::ServiceExt;

    /// A browser taking brotli is sent the `.br` sidecar, one taking only gzip the `.gz`, and
    /// one taking neither the file itself, each saying so and varying by what was accepted.
    #[tokio::test]
    async fn the_best_sidecar_the_browser_accepts_is_sent() {
        let dir = std::env::temp_dir().join(format!("integra-files-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("client.0123456789abcdef.wasm"), b"plain").unwrap();
        std::fs::write(dir.join("client.0123456789abcdef.wasm.gz"), b"gzipped").unwrap();
        std::fs::write(dir.join("client.0123456789abcdef.wasm.br"), b"brotli").unwrap();
        let get = |accept: &'static str| {
            let router = super::router(&dir);
            async move {
                let request = Request::get("/client.0123456789abcdef.wasm")
                    .header(header::ACCEPT_ENCODING, accept)
                    .body(Body::empty())
                    .unwrap();
                let response = router.oneshot(request).await.unwrap();
                let encoding = response.headers().get(header::CONTENT_ENCODING).map(|v| v.to_str().unwrap().to_owned());
                let vary = response.headers().get(header::VARY).map(|v| v.to_str().unwrap().to_owned());
                let body = axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap();
                (encoding, vary, body.to_vec())
            }
        };
        let (encoding, vary, body) = get("gzip, deflate, br").await;
        assert_eq!((encoding.as_deref(), body.as_slice()), (Some("br"), &b"brotli"[..]));
        assert!(vary.unwrap().to_ascii_lowercase().contains("accept-encoding"));
        let (encoding, _, body) = get("gzip").await;
        assert_eq!((encoding.as_deref(), body.as_slice()), (Some("gzip"), &b"gzipped"[..]));
        let (encoding, _, body) = get("identity").await;
        assert_eq!((encoding, body.as_slice()), (None, &b"plain"[..]));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// What a builder made is served under `/built/`: an answer kept for good (its brotli
    /// sidecar to a browser taking it), a world's list checked every time, and what is not there
    /// not kept at all.
    #[tokio::test]
    async fn what_a_builder_made_is_served_under_built() {
        let dir = std::env::temp_dir().join(format!("integra-built-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("0123456789abcdef")).unwrap();
        std::fs::write(dir.join("0123456789abcdef/answer"), b"plain").unwrap();
        std::fs::write(dir.join("0123456789abcdef/answer.br"), b"brotli").unwrap();
        std::fs::write(dir.join("0123456789abcdef/world.keys"), b"answer\n").unwrap();
        let get = |path: &'static str| {
            let router: axum::Router = super::built(&dir);
            async move {
                let request = Request::get(path).header(header::ACCEPT_ENCODING, "br").body(Body::empty()).unwrap();
                let response = router.oneshot(request).await.unwrap();
                let status = response.status().as_u16();
                let header =
                    |name| response.headers().get(name).map(|v: &header::HeaderValue| v.to_str().unwrap().to_owned());
                let (policy, encoding) = (header(header::CACHE_CONTROL), header(header::CONTENT_ENCODING));
                let body = axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap();
                (status, policy, encoding, body.to_vec())
            }
        };
        let (status, policy, encoding, body) = get("/built/0123456789abcdef/answer").await;
        assert_eq!((status, policy.as_deref(), encoding.as_deref()), (200, Some(super::IMMUTABLE), Some("br")));
        assert_eq!(body, b"brotli");
        let (status, policy, _, body) = get("/built/0123456789abcdef/world.keys").await;
        assert_eq!((status, policy.as_deref(), body.as_slice()), (200, Some(super::REVALIDATE), &b"answer\n"[..]));
        let (status, policy, _, _) = get("/built/0123456789abcdef/other.keys").await;
        assert_eq!((status, policy.as_deref()), (404, Some(super::NOT_KEPT)));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
