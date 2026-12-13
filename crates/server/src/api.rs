//! A small JSON API over the live worlds, for agents, tools and operators:
//!
//! - `GET /api/status`: this node (its number and region in the fleet, once registered) and
//!   every partition it hosts (tick, hash, connected sessions, the game's summary, recording and
//!   store directories, last save, whether it was hosted on demand or founded by a player, its
//!   lease's epoch).
//! - `GET /api/fleet`: the whole fleet as the control plane sees it (every node, its load, every
//!   partition and where it is hosted under which epoch, how many are in it, the region its
//!   people play from when that is not its own, and where it is moving).
//! - `POST /api/fleet/move` with `{"partition", "region"}`: move a place to that region (the
//!   control plane's `Move`: its holder saves it and lets it go, then a node there loads it;
//!   anyone in it is signed out to sign in again). `{"ok": true}`, or `{"ok": false, "error"}`
//!   with 400.
//! - `GET /api/world?partition=<name>&components=game.Player,game.Body&entities=12,13`: the
//!   kernel's JSON view of one partition's world (the first hosted, if none is named).
//!
//! - `GET /api/tools`: the operator tools (`{"tools": [...]}`: the server's own, then the game's
//!   dev toolkit), each with its parameters as JSON Schema and an example.
//! - `POST /api/op` with `{"tool", "args"?, "as"?: <account>, "actor"?, "partition"?}`: use one,
//!   for the player `as` signs in as (wherever they play), or an `actor` of `partition` (the first
//!   hosted if none), or nobody. Answered once the tick it went into has run:
//!   `{"ok": true, "partition", "tick", "result"}`, or `{"ok": false, "error"}` with 400 (not a
//!   use the catalog allows), 404 (no such partition or player) or 422 (the game refused it).
//!
//! These show (and change) the whole world, hidden information included, so they are for operators only: with
//! `--admin-token` (or `INTEGRA_ADMIN_TOKEN`) set, a request must carry
//! `Authorization: Bearer <token>`; without one, only clients on this machine (loopback) are
//! answered, the client being the one a trusted proxy names (`proxies`), never the proxy itself.
//!
//! `POST /api/flight` is a player's: the body is their client's flight log (JSONL, the browser
//! client's F8), with `Authorization: Bearer <their session token>`. It is kept next to the
//! session's recording, `flights/<account>-<unix ms>.flight.jsonl` (the newest
//! [`FLIGHTS_KEPT`] per account), for `integra trace`; the answer says where:
//! `{"ok": true, "path"}`. A log whose last line is `{"stopped": why}` (a client's panic hook)
//! is also printed: that client has stopped, and why.
//!
//! `POST /api/journal?page=<page>&offset=<bytes>` is a page's too: the body is the next lines of
//! the client's journal (JSONL: everything the page gave the client, for `integra
//! replay-client`), with the same `Authorization`. They are appended to
//! `journals/<page>.journal.jsonl` next to the session's recording when the file holds exactly
//! `offset` bytes (`{"ok": true, "path", "bytes"}`), else refused with 409 and the bytes it holds
//! (`{"ok": false, "error", "bytes"}`: an upload whose answer was lost is not appended twice). The
//! first upload must start with the journal's header; the newest [`JOURNALS_KEPT`] journals are
//! kept, each up to [`MAX_JOURNAL_BYTES`].
//!
//! `POST /api/events` is anyone's: a browser's analytics (`www/analytics.js`,
//! `games/shinobi-society/docs/tooling/analytics.md`), lines of `{"t", "kind", "device", "page",
//! "props"}` (at most [`MAX_EVENTS_BYTES`], [`MAX_EVENTS_LINES`] of them), with the page's session
//! token when it has one, which says whose they are. Each line goes to analytics as it is offered
//! there (never waited for); one that is not an event is skipped. The answer is always 202 and
//! empty, whatever became of them: nothing a page does waits on analytics. An address sending
//! faster than [`EVENTS_PER_SECOND`] batches a second (past a burst of [`EVENTS_BURST`]) has the
//! rest dropped.
//!
//! `POST /api/op` with the server's `reset_game` starts the whole fleet over: the control plane
//! does it (as the `--seed-admin` account, else `operator`).
//!
//! `GET /partitions` is public: what anyone may know before signing in (`Hosting::listing` of
//! every place of the fleet), for a place picker, as the control plane lists it:
//! `{ "places": [{ "name", "open", "vacancies" (null: unlimited), "listing" }], "founding": {
//! "open", "founded", "max" } }`; `founding.open` says whether a `Hello` may found a place now.
//!
//! The control-plane side of these (`/partitions`, `/api/fleet`, and `/session`) is served by a
//! control server too ([`ControlApi`]).

use std::net::IpAddr;
use std::sync::Arc;

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::Json;
use axum::body::Bytes;
use axum::extract::{FromRef, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use integra_kernel::{Command, EntityId, Filter};
use serde::Deserialize;
use serde_json::Value;
use serde_json::json;

use integra_cluster::{ControlReply, ControlRequest};

use crate::fleet::ControlLink;
use crate::game::{OpRequest, Target};
use crate::proxies::ClientAddr;
use crate::{AppState, ControlState};

/// What the control plane's side of the API needs: the way to it, and who may see it.
#[derive(Clone)]
pub(crate) struct ControlApi {
    pub control: ControlLink,
    pub admin_token: Option<Arc<str>>,
}

impl<C> FromRef<AppState<C>> for ControlApi {
    fn from_ref(state: &AppState<C>) -> Self {
        ControlApi { control: state.fleet.control.clone(), admin_token: state.admin_token.clone() }
    }
}

impl FromRef<ControlState> for ControlApi {
    fn from_ref(state: &ControlState) -> Self {
        ControlApi { control: state.control.clone(), admin_token: state.admin_token.clone() }
    }
}

#[derive(Deserialize)]
pub struct WorldQuery {
    partition: Option<String>,
    components: Option<String>,
    entities: Option<String>,
}

/// Whether this request may see the API.
fn authorize<C>(state: &AppState<C>, client: IpAddr, headers: &HeaderMap) -> Result<(), StatusCode> {
    operator(&state.admin_token, client, headers)
}

/// Whether this request is an operator's: it carries `admin_token`, or (with none) comes from this
/// machine: its client, not a trusted proxy on this machine that carries someone else's request.
fn operator(admin_token: &Option<Arc<str>>, client: IpAddr, headers: &HeaderMap) -> Result<(), StatusCode> {
    match admin_token {
        Some(token) => {
            let given = headers
                .get(header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.strip_prefix("Bearer "))
                .unwrap_or("");
            if constant_time_eq(given.as_bytes(), token.as_bytes()) { Ok(()) } else { Err(StatusCode::UNAUTHORIZED) }
        }
        None if client.is_loopback() => Ok(()),
        None => Err(StatusCode::FORBIDDEN),
    }
}

/// Compare without leaking, through timing, how much of a guess was right.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub async fn status<C: Command>(
    State(state): State<AppState<C>>,
    ClientAddr(client): ClientAddr,
    headers: HeaderMap,
) -> Result<Json<Value>, StatusCode> {
    authorize(&state, client, &headers)?;
    let mut status = state.game.status().await.ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    status["analytics"] = state.analytics.stats().json();
    Ok(Json(status))
}

pub async fn world<C: Command>(
    State(state): State<AppState<C>>,
    ClientAddr(client): ClientAddr,
    headers: HeaderMap,
    Query(query): Query<WorldQuery>,
) -> Result<Json<Value>, StatusCode> {
    authorize(&state, client, &headers)?;
    let list = |s: &Option<String>| -> Vec<String> {
        s.as_deref().unwrap_or("").split(',').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect()
    };
    let entities = list(&query.entities)
        .iter()
        .map(|s| s.parse().map(EntityId))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| StatusCode::BAD_REQUEST)?;
    let filter = Filter { components: list(&query.components), entities };
    match state.game.inspect(query.partition, filter).await {
        Some(Ok(world)) => Ok(Json(world)),
        Some(Err(_)) => Err(StatusCode::NOT_FOUND),
        None => Err(StatusCode::SERVICE_UNAVAILABLE),
    }
}

pub async fn tools<C: Command>(
    State(state): State<AppState<C>>,
    ClientAddr(client): ClientAddr,
    headers: HeaderMap,
) -> Result<Json<Value>, StatusCode> {
    authorize(&state, client, &headers)?;
    Ok(Json((*state.game.catalog).clone()))
}

#[derive(Deserialize)]
pub struct OpBody {
    tool: String,
    #[serde(default)]
    args: Value,
    /// An account: the player it plays.
    #[serde(default, rename = "as")]
    account: Option<String>,
    #[serde(default)]
    actor: Option<u32>,
    #[serde(default)]
    partition: Option<String>,
}

pub async fn op<C: Command>(
    State(state): State<AppState<C>>,
    ClientAddr(client): ClientAddr,
    headers: HeaderMap,
    Json(body): Json<OpBody>,
) -> Response {
    if let Err(status) = authorize(&state, client, &headers) {
        return status.into_response();
    }
    if body.tool == crate::reset::TOOL {
        let operator = state.seed_admin.clone().unwrap_or_else(|| "operator".into());
        let reset = ControlRequest::Reset { operator, args: body.args.to_string() };
        return match state.fleet.control.call(&reset).await {
            Ok(ControlReply::Json(result)) => {
                let result: Value = serde_json::from_str(&result).unwrap_or(Value::String(result));
                Json(json!({ "ok": true, "result": result })).into_response()
            }
            Ok(ControlReply::Error(error)) => failed(400, error),
            Ok(other) => failed(502, format!("the control plane answered {other:?}")),
            Err(error) => failed(503, error),
        };
    }
    let target = match (body.account, body.actor) {
        (Some(_), Some(_)) => return failed(400, "say `as` (an account) or `actor`, not both".into()),
        (Some(account), None) => Target::Account(account),
        (None, Some(actor)) => Target::Actor(integra_kernel::ActorId(actor)),
        (None, None) => Target::Nobody,
    };
    let request = OpRequest { tool: body.tool, args: body.args, partition: body.partition, target };
    match tokio::time::timeout(std::time::Duration::from_secs(10), state.game.op(request)).await {
        Ok(Some(Ok(done))) => Json(done).into_response(),
        Ok(Some(Err((status, error)))) => failed(status, error),
        _ => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

/// The largest flight log taken (a minute of frames is a few megabytes).
pub const MAX_FLIGHT_BYTES: usize = 32 << 20;
/// Flight logs kept per account (the oldest go first).
pub const FLIGHTS_KEPT: usize = 20;

/// The signed-in player's account (by the request's session token), its name made safe for a
/// file name.
async fn player<C>(state: &AppState<C>, client: IpAddr, headers: &HeaderMap) -> Option<String> {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("")
        .to_string();
    let authenticate = ControlRequest::Authenticate { auth: integra_protocol::Auth::Token(token), address: client };
    let ControlReply::SignedIn(signed_in) = state.fleet.control.call(&authenticate).await.ok()? else { return None };
    Some(signed_in.name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect())
}

pub async fn flight<C: Command>(
    State(state): State<AppState<C>>,
    ClientAddr(client): ClientAddr,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(account) = player(&state, client, &headers).await else {
        return failed(401, "sign in first: the flight log is kept for a signed-in player".into());
    };
    let Some(dir) = state.flights.clone() else {
        return failed(503, "this server keeps no recordings (--no-record), so no flight logs".into());
    };
    let header = body.split(|&b| b == b'\n').next().unwrap_or_default();
    if serde_json::from_slice::<Value>(header).ok().and_then(|h| h.get("flight").cloned()).is_none() {
        return failed(400, "not a flight log: its first line is not a header with \"flight\"".into());
    }
    // A client's last words (its panic hook's log ends with why it stopped): said where the
    // server is watched, since the player's page can only show them to the player.
    let stopped = body
        .split(|&b| b == b'\n')
        .rfind(|line| !line.is_empty())
        .and_then(|line| serde_json::from_slice::<Value>(line).ok())
        .and_then(|line| line.get("stopped").and_then(Value::as_str).map(str::to_owned));
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let path = dir.join(format!("{account}-{now}.flight.jsonl"));
    if let Some(why) = stopped {
        eprintln!("integra-server: the client of `{account}` stopped (flight log: {}): {why}", path.display());
    }
    let written = tokio::task::spawn_blocking(move || {
        std::fs::create_dir_all(&dir)?;
        std::fs::write(&path, &body)?;
        prune(&dir, &format!("{account}-"), FLIGHTS_KEPT)?;
        Ok::<_, std::io::Error>(path)
    })
    .await;
    // A flight log is sent for a moment worth looking at: what the screen showed then is kept.
    if let Some(screen) = &state.screen {
        screen.pin();
    }
    match written {
        Ok(Ok(path)) => Json(json!({ "ok": true, "path": path.display().to_string() })).into_response(),
        Ok(Err(error)) => failed(500, format!("cannot keep the flight log: {error}")),
        Err(_) => failed(500, "cannot keep the flight log".into()),
    }
}

/// The largest upload of pictures taken.
pub const MAX_SHOTS_BYTES: usize = 32 << 20;
/// Sets of pictures kept per account (the oldest go first).
pub const SHOTS_KEPT: usize = 20;

#[derive(Deserialize)]
pub struct ShotsQuery {
    why: String,
}

/// Pictures of a player's last moments (`flight::shots` of the client), sent with a flight log:
/// kept as `<recording>/shots/<account>-<ms>/`, each `<n>.jpg`, and `index.jsonl` saying each
/// one's file, frame and page time (`t_ms`) and why they came.
pub async fn shots<C: Command>(
    State(state): State<AppState<C>>,
    ClientAddr(client): ClientAddr,
    headers: HeaderMap,
    Query(query): Query<ShotsQuery>,
    body: Bytes,
) -> Response {
    let Some(account) = player(&state, client, &headers).await else {
        return failed(401, "sign in first: pictures are kept for a signed-in player".into());
    };
    let Some(dir) = state.shots.clone() else {
        return failed(503, "this server keeps no recordings (--no-record), so no pictures".into());
    };
    let pictures: Vec<(Value, Vec<u8>)> = match split_shots(&body) {
        Ok(pictures) => pictures.into_iter().map(|(head, jpeg)| (head, jpeg.to_vec())).collect(),
        Err(error) => return failed(400, error),
    };
    let why: String = query.why.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(32).collect();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let set = dir.join(format!("{account}-{now}"));
    let count = pictures.len();
    let written = tokio::task::spawn_blocking(move || {
        std::fs::create_dir_all(&set)?;
        let mut index = String::new();
        for (n, (head, jpeg)) in pictures.iter().enumerate() {
            let file = format!("{n:03}.jpg");
            std::fs::write(set.join(&file), jpeg)?;
            let line = json!({ "file": file, "frame": head["frame"], "t_ms": head["t_ms"], "why": why });
            index.push_str(&line.to_string());
            index.push('\n');
        }
        std::fs::write(set.join("index.jsonl"), index)?;
        prune(&dir, &format!("{account}-"), SHOTS_KEPT)?;
        Ok::<_, std::io::Error>(set)
    })
    .await;
    match written {
        Ok(Ok(set)) => {
            Json(json!({ "ok": true, "path": set.display().to_string(), "pictures": count })).into_response()
        }
        Ok(Err(error)) => failed(500, format!("cannot keep the pictures: {error}")),
        Err(_) => failed(500, "cannot keep the pictures".into()),
    }
}

/// The pictures of an upload of [`shots`]: each a JSON line with `bytes`, then that many bytes.
fn split_shots(mut body: &[u8]) -> Result<Vec<(Value, &[u8])>, String> {
    let mut pictures = Vec::new();
    while !body.is_empty() {
        let end = body.iter().position(|&b| b == b'\n').ok_or("a picture's line has no end")?;
        let head: Value = serde_json::from_slice(&body[..end]).map_err(|e| format!("a picture's line: {e}"))?;
        let bytes = head["bytes"].as_u64().ok_or("a picture's line says no `bytes`")? as usize;
        let rest = &body[end + 1..];
        if rest.len() < bytes {
            return Err("a picture is cut short".into());
        }
        pictures.push((head, &rest[..bytes]));
        body = &rest[bytes..];
    }
    if pictures.is_empty() {
        return Err("no pictures".into());
    }
    Ok(pictures)
}

/// The largest upload of a journal taken at once.
pub const MAX_JOURNAL_UPLOAD_BYTES: usize = 16 << 20;
/// The longest a journal grows.
pub const MAX_JOURNAL_BYTES: u64 = 4 << 30;
/// Journals kept (the oldest go first).
pub const JOURNALS_KEPT: usize = 20;

#[derive(Deserialize)]
pub struct JournalQuery {
    page: String,
    offset: u64,
}

pub async fn journal<C: Command>(
    State(state): State<AppState<C>>,
    ClientAddr(client): ClientAddr,
    headers: HeaderMap,
    Query(query): Query<JournalQuery>,
    body: Bytes,
) -> Response {
    if player(&state, client, &headers).await.is_none() {
        return failed(401, "sign in first: a journal is kept for a signed-in player's page".into());
    }
    let Some(dir) = state.journals.clone() else {
        return failed(503, "this server keeps no recordings (--no-record), so no journals".into());
    };
    let page = query.page;
    if page.is_empty() || page.len() > 64 || !page.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return failed(400, "a page is named with letters, digits and dashes".into());
    }
    if query.offset == 0 {
        let header = body.split(|&b| b == b'\n').next().unwrap_or_default();
        if serde_json::from_slice::<Value>(header).ok().and_then(|h| h.get("journal").cloned()).is_none() {
            return failed(400, "not a journal: its first line is not a header with \"journal\"".into());
        }
    }
    let offset = query.offset;
    let written = tokio::task::spawn_blocking(move || {
        use std::io::Write;
        std::fs::create_dir_all(&dir)?;
        let path = dir.join(format!("{page}.journal.jsonl"));
        let has = std::fs::metadata(&path).map_or(0, |m| m.len());
        if has != offset {
            return Ok(Err((409, format!("the journal holds {has} bytes, not {offset}"), has)));
        }
        if has + body.len() as u64 > MAX_JOURNAL_BYTES {
            return Ok(Err((413, format!("a journal is kept up to {MAX_JOURNAL_BYTES} bytes"), has)));
        }
        std::fs::OpenOptions::new().create(true).append(true).open(&path)?.write_all(&body)?;
        if offset == 0 {
            prune(&dir, "", JOURNALS_KEPT)?;
        }
        Ok::<_, std::io::Error>(Ok((path, has + body.len() as u64)))
    })
    .await;
    match written {
        Ok(Ok(Ok((path, bytes)))) => {
            Json(json!({ "ok": true, "path": path.display().to_string(), "bytes": bytes })).into_response()
        }
        Ok(Ok(Err((status, error, bytes)))) => {
            let status = StatusCode::from_u16(status).unwrap_or(StatusCode::CONFLICT);
            (status, Json(json!({ "ok": false, "error": error, "bytes": bytes }))).into_response()
        }
        Ok(Err(error)) => failed(500, format!("cannot keep the journal: {error}")),
        Err(_) => failed(500, "cannot keep the journal".into()),
    }
}

/// Keep the newest `kept` files of `dir` whose names start with `prefix`.
fn prune(dir: &std::path::Path, prefix: &str, kept: usize) -> std::io::Result<()> {
    let mut logs: Vec<std::path::PathBuf> = std::fs::read_dir(dir)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(prefix)))
        .collect();
    // Named by the time they came: by name is oldest first.
    logs.sort();
    let excess = logs.len().saturating_sub(kept);
    for old in &logs[..excess] {
        if old.is_dir() { std::fs::remove_dir_all(old)? } else { std::fs::remove_file(old)? }
    }
    Ok(())
}

fn failed(status: u16, error: String) -> Response {
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_REQUEST);
    (status, Json(json!({ "ok": false, "error": error }))).into_response()
}

/// What the control plane answers `request` with, as JSON.
async fn control_json(api: &ControlApi, request: ControlRequest) -> Result<Json<Value>, StatusCode> {
    match api.control.call(&request).await {
        Ok(ControlReply::Json(text)) => serde_json::from_str(&text).map(Json).map_err(|_| StatusCode::BAD_GATEWAY),
        Ok(_) => Err(StatusCode::BAD_GATEWAY),
        Err(_) => Err(StatusCode::SERVICE_UNAVAILABLE),
    }
}

pub async fn partitions(State(api): State<ControlApi>) -> Result<Json<Value>, StatusCode> {
    control_json(&api, ControlRequest::Listing).await
}

pub async fn fleet(
    State(api): State<ControlApi>,
    ClientAddr(client): ClientAddr,
    headers: HeaderMap,
) -> Result<Json<Value>, StatusCode> {
    operator(&api.admin_token, client, &headers)?;
    control_json(&api, ControlRequest::Fleet).await
}

#[derive(Deserialize)]
pub struct MoveRequest {
    partition: String,
    region: String,
}

pub async fn fleet_move(
    State(api): State<ControlApi>,
    ClientAddr(client): ClientAddr,
    headers: HeaderMap,
    Json(request): Json<MoveRequest>,
) -> Response {
    if let Err(status) = operator(&api.admin_token, client, &headers) {
        return status.into_response();
    }
    let request = ControlRequest::Move { partition: request.partition, region: request.region };
    match api.control.call(&request).await {
        Ok(ControlReply::Ok) => Json(json!({ "ok": true })).into_response(),
        Ok(ControlReply::Error(error)) => failed(400, error),
        Ok(_) => StatusCode::BAD_GATEWAY.into_response(),
        Err(why) => failed(503, why),
    }
}

#[cfg(test)]
mod shot_tests {
    use super::split_shots;

    #[test]
    fn an_upload_of_pictures_splits_into_each_one() {
        let mut body = b"{\"frame\":3,\"t_ms\":10.5,\"bytes\":2}\nab".to_vec();
        body.extend_from_slice(b"{\"frame\":4,\"t_ms\":260.5,\"bytes\":3}\n\ncd");
        let pictures = split_shots(&body).unwrap();
        assert_eq!(pictures.len(), 2);
        assert_eq!((pictures[0].0["frame"].as_u64(), pictures[0].1), (Some(3), &b"ab"[..]));
        assert_eq!(pictures[1].1, &b"\ncd"[..]);
        assert!(split_shots(b"{\"bytes\":5}\nab").is_err());
        assert!(split_shots(b"").is_err());
    }
}

/// The largest batch of a browser's events taken.
pub const MAX_EVENTS_BYTES: usize = 64 << 10;
/// The most events one batch holds.
pub const MAX_EVENTS_LINES: usize = 300;
/// Batches an address may send a second, after a burst of [`EVENTS_BURST`].
pub const EVENTS_PER_SECOND: f64 = 0.5;
pub const EVENTS_BURST: f64 = 10.0;
/// How long the account a session token names is remembered for its events.
const EVENT_ACCOUNT_KEPT: Duration = Duration::from_secs(3600);
/// Addresses and tokens remembered at most: past it they are all forgotten.
const EVENTS_REMEMBERED: usize = 20_000;
/// The longest a kind, a device's or a page's id may be, and an event's props once written.
const EVENT_NAME_LENGTH: usize = 48;
const EVENT_ID_LENGTH: usize = 64;
const EVENT_PROPS_BYTES: usize = 4096;

/// What `POST /api/events` remembers: how fast each address sends, and the account each recent
/// session token (by its hash) signs in as.
#[derive(Default)]
pub struct Events {
    sending: Mutex<HashMap<IpAddr, (f64, Instant)>>,
    accounts: Mutex<HashMap<u64, (Option<u64>, Instant)>>,
}

impl Events {
    /// Whether `client` may send a batch now (a token bucket).
    fn admit(&self, client: IpAddr) -> bool {
        let mut sending = self.sending.lock().unwrap();
        if sending.len() > EVENTS_REMEMBERED {
            sending.clear();
        }
        let now = Instant::now();
        let (tokens, at) = sending.entry(client).or_insert((EVENTS_BURST, now));
        *tokens = (*tokens + now.duration_since(*at).as_secs_f64() * EVENTS_PER_SECOND).min(EVENTS_BURST);
        *at = now;
        if *tokens < 1.0 {
            return false;
        }
        *tokens -= 1.0;
        true
    }
}

pub async fn events<C: Command>(
    State(state): State<AppState<C>>,
    ClientAddr(client): ClientAddr,
    headers: HeaderMap,
    body: Bytes,
) -> StatusCode {
    if !state.analytics.on() || !state.events.admit(client) {
        return StatusCode::ACCEPTED;
    }
    let account = event_account(&state, client, &headers).await;
    let country = crate::net::country(&headers);
    for line in body.split(|&b| b == b'\n').filter(|l| !l.is_empty()).take(MAX_EVENTS_LINES) {
        if let Some(event) = client_event(line, account, country.as_deref()) {
            state.analytics.offer(event);
        }
    }
    StatusCode::ACCEPTED
}

/// The account a request's session token signs in as, if it carries one that does: remembered
/// for [`EVENT_ACCOUNT_KEPT`], so a page's batches ask the control plane once an hour.
async fn event_account<C>(state: &AppState<C>, client: IpAddr, headers: &HeaderMap) -> Option<u64> {
    use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
    let token = headers.get(header::AUTHORIZATION)?.to_str().ok()?.strip_prefix("Bearer ")?;
    if token.is_empty() || token.len() > 256 {
        return None;
    }
    let key = BuildHasherDefault::<DefaultHasher>::default().hash_one(token);
    if let Some((account, at)) = state.events.accounts.lock().unwrap().get(&key)
        && at.elapsed() < EVENT_ACCOUNT_KEPT
    {
        return *account;
    }
    let authenticate =
        ControlRequest::Authenticate { auth: integra_protocol::Auth::Token(token.to_string()), address: client };
    let asked = tokio::time::timeout(Duration::from_secs(2), state.fleet.control.call(&authenticate)).await;
    let account = match asked {
        Ok(Ok(ControlReply::SignedIn(signed_in))) => Some(signed_in.id),
        _ => None,
    };
    let mut accounts = state.events.accounts.lock().unwrap();
    if accounts.len() > EVENTS_REMEMBERED {
        accounts.clear();
    }
    accounts.insert(key, (account, Instant::now()));
    account
}

/// One line of a browser's batch as the event it is, or none if it is not one.
fn client_event(line: &[u8], account: Option<u64>, country: Option<&str>) -> Option<integra_analytics::Event> {
    use integra_analytics::{Event, Props, Source};
    let Value::Object(mut line) = serde_json::from_slice::<Value>(line).ok()? else { return None };
    let kind = line.get("kind")?.as_str()?.to_owned();
    let named = |s: &str, most: usize| s.len() <= most && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if kind.is_empty() || !named(&kind, EVENT_NAME_LENGTH) {
        return None;
    }
    let id = |field: &str| line.get(field).and_then(Value::as_str).filter(|s| named(s, EVENT_ID_LENGTH)).map(String::from);
    let mut event = Event::new(Source::Client, kind.clone());
    event.account = account;
    event.device = id("device");
    event.page = id("page");
    let mut props = match line.remove("props") {
        Some(Value::Object(props)) => props,
        _ => serde_json::Map::new(),
    };
    if let Some(t) = line.get("t").and_then(Value::as_f64) {
        props.insert("client_t".into(), t.into());
    }
    if kind == "page_open"
        && let Some(country) = country
    {
        props.insert("country".into(), country.into());
    }
    if serde_json::to_vec(&props).map_or(true, |bytes| bytes.len() > EVENT_PROPS_BYTES) {
        return None;
    }
    event.props = Props::Json(props);
    Some(event)
}

#[cfg(test)]
mod event_tests {
    use super::*;

    #[test]
    fn a_browsers_line_is_an_event_or_nothing() {
        let line = br#"{"t": 12.5, "kind": "load_stage", "device": "d-1", "page": "p_2", "props": {"stage": "wasm", "ms": 900}}"#;
        let event = client_event(line, Some(7), Some("PL")).expect("an event");
        assert_eq!(event.kind, "load_stage");
        assert_eq!((event.account, event.device.as_deref(), event.page.as_deref()), (Some(7), Some("d-1"), Some("p_2")));
        let integra_analytics::Props::Json(props) = &event.props else { panic!("json props") };
        assert_eq!((props["stage"].as_str(), props["client_t"].as_f64()), (Some("wasm"), Some(12.5)));
        assert!(props.get("country").is_none(), "only a page_open says where from");

        let open = client_event(br#"{"kind": "page_open"}"#, None, Some("PL")).unwrap();
        let integra_analytics::Props::Json(props) = &open.props else { panic!("json props") };
        assert_eq!(props["country"], "PL");

        // Not events: no kind, a kind that is no name, too much, not JSON. An id that is no id is left out.
        assert!(client_event(br#"{"props": {}}"#, None, None).is_none());
        assert!(client_event(br#"{"kind": "drop table"}"#, None, None).is_none());
        let big = format!(r#"{{"kind": "x", "props": {{"s": "{}"}}}}"#, "a".repeat(EVENT_PROPS_BYTES));
        assert!(client_event(big.as_bytes(), None, None).is_none());
        assert!(client_event(b"not json", None, None).is_none());
        let odd = client_event(br#"{"kind": "x", "device": "<script>"}"#, None, None).unwrap();
        assert_eq!(odd.device, None);
    }

    #[test]
    fn an_address_sending_too_fast_is_dropped() {
        let events = Events::default();
        let client: IpAddr = [10, 0, 0, 1].into();
        let admitted = (0..100).filter(|_| events.admit(client)).count();
        assert_eq!(admitted, EVENTS_BURST as usize);
        assert!(events.admit([10, 0, 0, 2].into()), "another address has its own");
    }
}
