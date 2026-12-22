//! # integra-web
//!
//! An integra client's page in a browser (WebAssembly), and the records the client keeps of
//! itself on any page. The client above it (what it predicts, draws and plays) is the game's; this
//! is what it stands on:
//!
//! - [`net`]: the connection to the server, generic over the game's command: WebTransport where
//!   the browser has it and the server offers it, else (or when it fails to open) the WebSocket;
//!   framing, acknowledged states and redundant commands as `integra_protocol` says them. What a
//!   connection keeps for the frame loop ([`net::Shared`]) is the same on every page.
//! - [`loading`]: loading in stages by how soon something is needed, at a pace set by what the
//!   page shows, behind the page's veil; each feature's share a step put in order by the kernel's
//!   resolver and run under the frame's budget ([`loading::Steps`]).
//! - [`assets`]: the presentation closure, the client's mirror of the rules' closure: which of
//!   the game's assets the world it draws names (definitions name assets, declared once), ranked
//!   by how soon each is needed, asked and let go one diff at a time.
//! - [`loads`]: what each load cost, from the veil going up to its lifting: when what it waited
//!   for came, the page's thread by owner, the builds by kind and where they came from, stalls.
//! - `page` (browser only): the page's frame loop (`page::Host`): a client's frames on every
//!   animation frame, its canvas kept at its displayed size, and on a worker's beat while a hidden
//!   page still makes something ready.
//! - `platform` (browser only): what the client asks of the page (its query string, console,
//!   storage, memory and whether it is hidden) and what it sends the server of itself (its flight
//!   log and journal).
//! - [`flight`]: the flight log, what the client saw, a line per frame, and what any client writes in
//!   it: its frame's laps and costs, the netcode, corrections and cues, what looks wrong
//!   ([`flight::anomalies`]), when the log and the journal go to the server ([`flight::Reports`],
//!   with pictures of the last moments) and the frames' pace.
//! - [`layers`]: what each of a client's features draws over the world every frame, in one order,
//!   each timed into the frame's costs, the cosmetic ones only while wanted.
//! - [`journal`]: what the client was given by its page, in order, so a headless client can live
//!   a session again; every answer the page gives goes through it ([`journal::tap`]).
//! - [`heap`]: the client's heap, counted by an allocator the program installs.
//! - [`pool`]: work off the page's thread: a pool of workers running the page's own client, sized
//!   for the device, doing the kinds of work the client registers, by priority, with cancellation,
//!   back-pressure, warm and idle workers and crashes survived.
//! - [`cache`]: builds by what they answer (a content key of the build and the question), had from
//!   the nearest of memory, the page's store, the server's builder and the workers, the same
//!   question built once for everyone waiting.
//! - [`stream`]: cells streamed round a focus (squares of the ground, a town's chunks): the nearest
//!   first, moved as the focus moves, kept past a hysteresis, installed a few a frame.
//! - [`store`]: answers the client made kept between visits (IndexedDB in a browser), under keys
//!   naming the build that made them and what they answer, within a cap, least recently used out.
//! - [`input`]: the player's keys, mouse and wheel as the game's actions: which key is which
//!   ([`input::Bindings`], over each action's defaults, with key caps and clashes), held and pressed
//!   by frame ([`input::Keys`]), what the page heard since the last frame ([`input::Heard`], the same
//!   calls from a browser's listeners and a headless driver) and the browser's listeners
//!   ([`input::Input`]).
//! - [`ui`]: the page's interface: one router for what is open over the game (who hears a key,
//!   who Back goes to, whether the game pauses and the mouse is free: `integra_ui::layers`), and
//!   how a panel draws into the page and listens to it ([`ui::View`], [`ui::morph`],
//!   [`ui::Listener`]).
//! - [`urls`]: bytes the page shows at an address of their own (a `blob:` URL made once per
//!   name), so a sheet showing a picture many times carries a short address, not its bytes.
//! - `speaker` (browser only): where a game's sound comes out: `integra_audio`'s mixer on the
//!   browser's audio thread (an `AudioWorklet` of the engine's own script), opened by the first
//!   press, suspended while the tab is hidden or the sound muted.
//! - [`resolution`]: dynamic resolution: the scene drawn at fewer pixels where the GPU cannot
//!   keep up and back at the preset's own where it can, by GPU timestamps where the adapter has
//!   them and by the frames' gaps where not; pure, told each frame (the page applies its changes).
//! - [`analytics`]: what the client says of how it is played, to the page's analytics script
//!   (`window.integraAnalytics`), never waited on; headless, nothing.
//!
//! The browser's parts (the connection, the veil, the page) are wasm32 only. The rest builds
//! everywhere: a headless client keeps the same records, and its own twins of the browser's parts
//! (a socket of its own, a page as plain data) share their rules ([`net::Shared`],
//! [`loading::State`]).

pub mod analytics;
pub mod assets;
pub mod cache;
pub mod flight;
pub mod heap;
pub mod input;
pub mod journal;
pub mod layers;
pub mod loading;
pub mod loads;
pub mod net;
#[cfg(target_arch = "wasm32")]
pub mod page;
#[cfg(target_arch = "wasm32")]
pub mod platform;
pub mod pool;
pub mod resolution;
#[cfg(target_arch = "wasm32")]
pub mod speaker;
pub mod store;
pub mod stream;
pub mod ui;
pub mod urls;
