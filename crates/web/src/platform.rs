//! What the client asks of its page in a browser: its query string (`location.search`), what its
//! scripts said of it (`data-*` on its root), whether it is hidden, its console, what it remembers between visits
//! (`localStorage`), how much memory it holds, and what the client sends the server of itself as
//! the signed-in account: its flight log (`POST /api/flight`, [`send_flight`], [`send_stopped`])
//! and its journal (`POST /api/journal`, [`start_journal`], [`send_journal`]). A headless client
//! answers the same questions from a page of its own (a twin of this module with the same
//! interface), where its driver reads the console back.

/// The page's query string (`?hud=demo&grass=0.5`), empty when there is none.
pub fn query() -> String {
    web_sys::window().and_then(|w| w.location().search().ok()).unwrap_or_default()
}

/// What the page's scripts said of it before the client ran, as `data-<key>` on its root (say
/// `build`, the commit the client was built from, or `gpu`, every name the browser gives the GPU,
/// where the renderer's own adapter name is empty under WebGPU).
pub fn page_data(key: &str) -> Option<String> {
    web_sys::window()?.document()?.document_element()?.get_attribute(&format!("data-{key}"))
}

/// Whether the page is hidden (another tab, a minimised window): what frames it runs then (a
/// worker's beat while something is made ready) are not shown.
pub fn hidden() -> bool {
    web_sys::window().and_then(|w| w.document()).is_some_and(|d| d.hidden())
}

/// The screen's own pixels to a CSS pixel (`devicePixelRatio`: a phone's sharp screen, a zoomed
/// page): how many times the size it looks a canvas is drawn at ([`crate::page::physical_size`]).
pub fn pixel_ratio() -> f32 {
    web_sys::window().map_or(1.0, |w| w.device_pixel_ratio() as f32)
}

pub fn info(text: &str) {
    web_sys::console::info_1(&text.into());
}

pub fn warn(text: &str) {
    web_sys::console::warn_1(&text.into());
}

/// What this browser remembers under `key` (`localStorage`), if anything.
pub fn remembered(key: &str) -> Option<String> {
    web_sys::window()?.local_storage().ok()??.get_item(key).ok()?
}

/// Remember `value` under `key` on this browser (`localStorage`), for the next visit.
pub fn remember(key: &str, value: &str) {
    if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
        let _ = storage.set_item(key, value);
    }
}

/// The bytes at `url` (GET), or why not (an HTTP error, or no server reached).
pub async fn fetch_bytes(url: &str) -> Result<Vec<u8>, String> {
    use wasm_bindgen::JsCast;
    let window = web_sys::window().ok_or("no window")?;
    let response = wasm_bindgen_futures::JsFuture::from(window.fetch_with_str(url)).await.map_err(|e| format!("{url}: {e:?}"))?;
    let response: web_sys::Response = response.dyn_into().map_err(|_| format!("{url}: not a response"))?;
    if !response.ok() {
        return Err(format!("{url}: HTTP {}", response.status()));
    }
    let buffer = response.array_buffer().map_err(|e| format!("{url}: {e:?}"))?;
    let buffer = wasm_bindgen_futures::JsFuture::from(buffer).await.map_err(|e| format!("{url}: {e:?}"))?;
    Ok(js_sys::Uint8Array::new(&buffer).to_vec())
}

/// POST `body` to `url` as the signed-in account (`token`): the answer's status and text, or
/// why there is none.
pub async fn post(
    url: &str,
    body: wasm_bindgen::JsValue,
    token: &str,
    kind: &str,
) -> Result<(u16, String), &'static str> {
    use wasm_bindgen::JsCast;
    let window = web_sys::window().ok_or("no window")?;
    let init = web_sys::RequestInit::new();
    init.set_method("POST");
    init.set_body(&body);
    let headers = js_sys::Object::new();
    let auth = format!("Bearer {token}");
    js_sys::Reflect::set(&headers, &"authorization".into(), &auth.into()).map_err(|_| "headers")?;
    js_sys::Reflect::set(&headers, &"content-type".into(), &kind.into()).map_err(|_| "headers")?;
    js_sys::Reflect::set(&init, &"headers".into(), &headers).map_err(|_| "headers")?;
    let response = wasm_bindgen_futures::JsFuture::from(window.fetch_with_str_and_init(url, &init))
        .await
        .map_err(|_| "the server is out of reach")?;
    let response: web_sys::Response = response.dyn_into().map_err(|_| "not a response")?;
    let text = wasm_bindgen_futures::JsFuture::from(response.text().map_err(|_| "no body")?)
        .await
        .ok()
        .and_then(|t| t.as_string())
        .unwrap_or_default();
    Ok((response.status(), text))
}

/// Send the flight log to the server (`POST /api/flight`, as the signed-in account); the
/// console says where it was kept.
pub fn send_flight(log: String, token: String) {
    // As its bytes: a string of megabytes made JavaScript's and encoded again for the request
    // would cost the page's thread far more than one copy.
    let body = js_sys::Uint8Array::from(log.as_bytes());
    wasm_bindgen_futures::spawn_local(async move {
        match post("/api/flight", body.into(), &token, "application/x-ndjson").await {
            Ok((200, answer)) => info(&format!("integra: flight log sent: {answer}")),
            Ok((_, answer)) if !answer.is_empty() => warn(&format!("integra: flight log not sent: {answer}")),
            Ok((status, _)) => warn(&format!("integra: flight log not sent: refused ({status})")),
            Err(why) => warn(&format!("integra: flight log not sent: {why}")),
        }
    });
}

/// Send the flight log of a client that has stopped ([`crate::flight::dump_stopped`]) to the
/// server, from its panic hook: the request is started at once and not awaited, since nothing of
/// the client runs after the hook, and `keepalive` lets it finish while the page reloads, where the
/// browser would take a log so long ([`crate::flight::outlives_page`]); a longer one finishes while
/// the page stands, saying that its client stopped.
pub fn send_stopped(log: String, token: &str) {
    let Some(window) = web_sys::window() else { return };
    let keepalive = crate::flight::outlives_page(&log);
    let init = web_sys::RequestInit::new();
    init.set_method("POST");
    init.set_body(&log.into());
    let headers = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&headers, &"authorization".into(), &format!("Bearer {token}").into());
    let _ = js_sys::Reflect::set(&headers, &"content-type".into(), &"application/x-ndjson".into());
    let _ = js_sys::Reflect::set(&init, &"headers".into(), &headers);
    let _ = js_sys::Reflect::set(&init, &"keepalive".into(), &keepalive.into());
    let _ = window.fetch_with_str_and_init("/api/flight", &init);
}

/// How much memory the page holds (MB): the client's own (its WebAssembly memory) and, where the
/// browser says (Chrome), the page's JavaScript heap.
pub fn memory() -> serde_json::Value {
    let get = |target: &wasm_bindgen::JsValue, key: &str| js_sys::Reflect::get(target, &key.into()).ok();
    let mb = |bytes: f64| (bytes / 1e5).round() / 10.0;
    let wasm = get(&wasm_bindgen::memory(), "buffer").and_then(|b| get(&b, "byteLength")).and_then(|v| v.as_f64());
    let heap = web_sys::window()
        .and_then(|w| w.performance())
        .and_then(|p| get(&p, "memory"))
        .filter(|m| m.is_object())
        .and_then(|m| get(&m, "usedJSHeapSize"))
        .and_then(|v| v.as_f64());
    serde_json::json!({ "wasm_mb": wasm.map(mb), "js_heap_mb": heap.map(mb) })
}

/// Start this page's journal ([`crate::journal`]) if it is kept here: on a page served from this
/// machine (`localhost`, `127.*`, `[::1]`) or with `?journal=1`, never with `?journal=0`. The
/// page's name (the journal's on the server), if it is.
pub fn start_journal(mut header: serde_json::Value) -> Option<String> {
    let query = query();
    let asked = query
        .trim_start_matches('?')
        .split('&')
        .find_map(|pair| if pair == "journal" { Some("1") } else { pair.strip_prefix("journal=") });
    let host = web_sys::window().and_then(|w| w.location().hostname().ok()).unwrap_or_default();
    let local = host == "localhost" || host.starts_with("127.") || host == "[::1]" || host == "::1";
    if asked.map_or(!local, |a| a == "0") {
        return None;
    }
    let now = js_sys::Date::now();
    let page = format!("{}-{:06}", now as u64, (js_sys::Math::random() * 1e6) as u32);
    header["page"] = page.clone().into();
    header["started_unix_ms"] = now.into();
    // When the page's clock (every `t` and clock reading in the journal) read zero, on the wall's.
    if let Some(origin) = web_sys::window().and_then(|w| w.performance()).map(|p| p.time_origin()) {
        header["time_origin_unix_ms"] = origin.into();
    }
    crate::journal::record(header, None);
    info(&format!("integra: keeping this page's journal ({page}); `integra replay-client` plays it again"));
    Some(page)
}

/// Send the journal's next lines (`offset`: where they go in the server's file) to the server
/// (`POST /api/journal`, as the signed-in account), and say how it went (`journal::uploaded`).
pub fn send_journal(page: String, offset: u64, text: String, token: String) {
    use crate::journal::{self, Uploaded};
    wasm_bindgen_futures::spawn_local(async move {
        let end = offset + text.len() as u64;
        let url = format!("/api/journal?page={page}&offset={offset}");
        let outcome = match post(&url, text.into(), &token, "application/x-ndjson").await {
            Ok((200, _)) => Uploaded::Taken,
            // It has more than we think: this upload's answer was lost after it was taken.
            Ok((409, answer)) => {
                let has = serde_json::from_str::<serde_json::Value>(&answer).ok().and_then(|a| a["bytes"].as_u64());
                if has == Some(end) { Uploaded::Taken } else { Uploaded::Refused(answer) }
            }
            // Not signed in yet (a token from before, not taken again yet): later.
            Ok((401, _)) | Err(_) => Uploaded::Retry,
            Ok((status, answer)) if answer.is_empty() => Uploaded::Refused(format!("refused ({status})")),
            Ok((_, answer)) => Uploaded::Refused(answer),
        };
        if let Uploaded::Refused(why) = &outcome {
            warn(&format!("integra: the journal stopped: the server did not take it: {why}"));
        }
        journal::uploaded(outcome);
    });
}
