//! # integra (CLI)
//!
//! The engine's headless interface, built for AI agents first: every command takes plain
//! arguments and prints JSON, nothing needs a window, and simulations run as fast as the CPU
//! allows. The same operations a live server performs (step, snapshot, restore, fork, inspect)
//! are available on recordings and on in-memory sessions. Model, terrain and prop recipes are
//! baked, generated and rendered here too, so their authors can see what they wrote.
//!
//! Generic over the game: a game's own binary calls [`main`] with its game type (a
//! [`Game`](integra_kernel::Game) that is also [`Hosting`], [`Observed`] and [`Toolkit`]) and its
//! [`Presenter`] (what the commands that draw or lay out a world ask: `integra ui`, `integra model
//! scene`), e.g. `integra_cli::main::<MyGame, MyPresenter>()`. Nothing here knows which game it
//! drives.

mod air;
mod edit;
mod episode;
pub mod image;
mod kit;
mod matter;
mod model;
mod motion;
mod netcheck;
mod predict;
mod prop;
mod shatter;
mod regions;
mod review;
mod rpc;
mod runs;
mod settlement;
mod surface;
mod terrain;
mod trace;
mod ui;
pub mod vfx;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};
use integra_kernel::{Hosting, Observed, Presenter, Toolkit};

#[derive(Parser)]
#[command(name = "integra", version, about = "Headless integra tools. Every command prints JSON.")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run a headless bot match as fast as possible, optionally recording it.
    Sim {
        #[arg(long, default_value_t = 1)]
        seed: u64,
        #[arg(long, default_value_t = 4)]
        bots: u32,
        /// Ticks to run (at the game's tick rate).
        #[arg(long, default_value_t = 3600)]
        ticks: u64,
        /// Directory to record the run into.
        #[arg(long)]
        record: Option<PathBuf>,
        /// Start from one of the game's named levels (see `schema`) instead of its default world.
        #[arg(long, conflicts_with = "from")]
        level: Option<String>,
        /// Start from a stored world (a server's `worlds/<name>` directory, or a store URL
        /// such as `s3://bucket/prefix/<name>`) as it is stored: its newest save with the
        /// journal after it replayed; nothing is written back to it.
        #[arg(long)]
        from: Option<String>,
    },
    /// Re-run a recording from its first snapshot and check every recorded state hash; when one
    /// differs, compare the replay with the next recorded snapshot and say what diverged.
    Replay {
        run: PathBuf,
        #[arg(long)]
        until: Option<u64>,
    },
    /// What each of the game's rules costs: replay a recording with every step metered and
    /// answer, per system (and for the input's ops), µs per tick (mean, p95, p99, max) and its
    /// share of the step, the costliest first; `--table` prints it as text. The same table a
    /// server keeps for every level (`rules` in its `/api/status`). A system's time includes
    /// the shared services it calls (terrain, the spatial index), so removing a rule saves at
    /// most its line.
    Costs {
        run: PathBuf,
        #[arg(long)]
        until: Option<u64>,
        /// A text table for a person instead of JSON.
        #[arg(long)]
        table: bool,
        /// Instead of what the rules cost, what they wrote: per rule, each column it took to
        /// write (its change stamp moved), on how many ticks, and on how many of those the
        /// column's bytes were different afterwards. The rest are writes that changed nothing
        /// (`idle`): each has the state hash, the views and whatever is derived from the column
        /// work it out again. The most idle first.
        #[arg(long)]
        writes: bool,
    },
    /// Print the world at a tick of a recording (default: its last tick), or a stored world
    /// (a server's `worlds/<name>` directory, or a store URL such as
    /// `s3://bucket/prefix/<name>`) as it is stored, its journal replayed.
    Inspect {
        run: String,
        #[arg(long)]
        tick: Option<u64>,
        /// Only these components (repeatable), e.g. --component game.Player
        #[arg(long = "component")]
        components: Vec<String>,
        /// Only these entities (repeatable).
        #[arg(long = "entity")]
        entities: Vec<u64>,
    },
    /// Why an entity did what it did: the recording replayed from the snapshot before `--since`
    /// with the rules' notes heard (`World::note`, `integra_kernel::notes`), and what they said of
    /// it through `--tick`'s step: per topic its last word and since when (`now`), and everything
    /// said from `--since` on (`history`), each naming the entities it mentions. The same as
    /// `rpc`'s `why`.
    Why {
        run: PathBuf,
        /// The entity asked about (its id, as `inspect` shows it).
        #[arg(long)]
        entity: u64,
        /// The last tick heard (default: the run's last).
        #[arg(long)]
        tick: Option<u64>,
        /// The first tick of the history (default: 30 seconds before `--tick`).
        #[arg(long)]
        since: Option<u64>,
        /// One topic alone (`hunt`, `way`, ...; every topic heard is listed in `topics`).
        #[arg(long)]
        topic: Option<String>,
    },
    /// Continue a recording from a tick with bots in every seat, after optional edits.
    Fork {
        run: PathBuf,
        #[arg(long)]
        tick: u64,
        /// Ticks to run (at the game's tick rate).
        #[arg(long, default_value_t = 1800)]
        ticks: u64,
        #[arg(long, default_value_t = 1)]
        seed: u64,
        /// Edit before continuing (repeatable): ENTITY/COMPONENT[:FIELD.PATH]=JSON, where ENTITY
        /// is an id or `world`, or table/TABLE/ROW[:FIELD.PATH]=JSON for a row of a definition
        /// table. Examples: --set world/game.Tuning:gravity=12,
        /// --set table/game.Skill/12:cooldown_ticks=30
        #[arg(long = "set")]
        sets: Vec<String>,
        #[arg(long)]
        record: Option<PathBuf>,
    },
    /// How values change over time in a recording (by tick) or a client flight log
    /// (`*.flight.jsonl`, by frame): per entity/actor, component and field, a summary and
    /// thinned points; or only the changes (--changes), only the jumps (--jump DIST), or every
    /// sample into a file (--out).
    Trace(trace::TraceArgs),
    /// What is wrong with a scene that was played and drawn (`replay-client --layers`), before a
    /// player says it: the camera, the guides, the interface, the light, the bodies, the blows, the
    /// frames. A ranked list, a sheet of the worst moments and a JSON report; `--against` holds it
    /// against another take of the same scene.
    Review(review::ReviewArgs),
    /// Anti-cheat: replay a recording through the game's auditor and report, per actor (and
    /// account, for server recordings), what looks like an aimbot or a wallhack.
    Audit { run: PathBuf },
    /// What happened in a recorded episode (a battle): the chronicle the server kept with it
    /// (`episodes/<id>.jsonl`), or made again by replaying the recording, summed up by the game
    /// (harm by source, into combos and into health; charges and what they came to; reads won
    /// and lost; melee stacks earned, spent and lost, and the combo skills played on them; and
    /// whatever else the game's own rules count, such as the biggest combos, knock-outs, resources
    /// gained and lost, and what ended each phase of a round; pace); `--events` adds every line.
    /// Without an id, the run's episodes.
    #[command(visible_alias = "battle")]
    Episode(episode::EpisodeArgs),
    /// What a player's client saw of their own movement during a server recording: the states
    /// they were sent fed to the game's own prediction over a link of `--latency` ticks each
    /// way. Reports every correction of their own position (a jump, a jitter, a rubber band),
    /// grouped into episodes, each with its cause: the first tick the client got wrong and every
    /// field it got wrong there, their own player's first.
    Predict {
        run: PathBuf,
        /// The actor (see the run's `accounts.jsonl`).
        #[arg(long)]
        actor: u32,
        /// One-way latency, in ticks.
        #[arg(long, default_value_t = 3)]
        latency: u64,
        #[arg(long)]
        from: Option<u64>,
        #[arg(long)]
        to: Option<u64>,
        /// Corrections smaller than this (metres) are ignored.
        #[arg(long, default_value_t = 0.001)]
        min_error: f32,
        /// The most episodes reported in full.
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Describe the game: components with example values, systems in order, the command type,
    /// levels and operator tools.
    Schema,
    /// The game's operator tools (its dev toolkit): what each does, its parameters as JSON
    /// Schema and an example. Use them with `rpc`'s `op`, or on a live server with `POST /api/op`
    /// (a server adds its own, such as `bots`: `GET /api/tools`).
    Tools,
    /// Connect bot clients to a live server and report how client prediction holds up.
    Netcheck {
        #[arg(long, default_value = "ws://127.0.0.1:7878/ws")]
        url: String,
        #[arg(long, default_value_t = 4)]
        clients: u32,
        #[arg(long, default_value_t = 15)]
        seconds: u64,
        /// Added one-way latency, each direction.
        #[arg(long, default_value_t = 0)]
        latency_ms: u64,
        /// Random extra one-way latency, 0..jitter (delivery order is kept, as on TCP).
        #[arg(long, default_value_t = 0)]
        jitter_ms: u64,
        /// The fewest ticks between states the clients ask for (`Hello::state_interval`).
        #[arg(long, default_value_t = 1)]
        state_interval: u8,
        /// Predict in lite mode (`integra_client::Prediction::Lite`) instead of full.
        #[arg(long)]
        lite: bool,
        /// A replay budget in ms (`Predictor::set_replay_budget`, as the browser has one); 0,
        /// the default, for none.
        #[arg(long, default_value_t = 0.0)]
        replay_budget_ms: f64,
        /// Drop each client's connection after this many seconds and sign in again with its
        /// token, listing the content it holds (`Hello::known`), as a browser page does.
        #[arg(long)]
        reconnect_after: Option<u64>,
        /// Play over WebTransport (the server's `GET /webtransport`) instead of the WebSocket:
        /// states each on their own, deltas against acknowledged states, commands as datagrams.
        #[arg(long)]
        webtransport: bool,
        /// Clients sign in as `<prefix>-0`, `<prefix>-1`... (registered on first use).
        #[arg(long, default_value = "netcheck")]
        account_prefix: String,
        /// The password of those accounts.
        #[arg(long, env = "INTEGRA_NETCHECK_PASSWORD", default_value = "netcheck-password", hide_env_values = true)]
        password: String,
    },
    /// JSON-RPC 2.0 over stdin/stdout, one request per line. Methods: open, load, join, leave,
    /// op, step, inspect, set, snapshot, restore, fork, close, schema, tools, listen, why.
    Rpc,
    /// Model recipes (integra-model): bake and report, render a turnaround sheet or a scene,
    /// import motion capture.
    Model {
        #[command(subcommand)]
        command: ModelCommand,
    },
    /// Recorded sounds (integra-audio): pack a game's WAV masters for clients that fetch them.
    Sound {
        #[command(subcommand)]
        command: SoundCommand,
    },
    /// A game's web root: precompress its static files (gzip and brotli sidecars).
    Web {
        #[command(subcommand)]
        command: WebCommand,
    },
    /// UI documents (integra-ui): lay out, draw on the CPU and report.
    Ui {
        #[command(subcommand)]
        command: UiCommand,
    },
    /// Generate a map from a terrain recipe (integra-terrain) and report: fingerprint, stage
    /// timings, relief, lakes, zones, props. Optionally draw it from above (--map) and render it
    /// in 3D (--view, on the strongest adapter allowed: only a CPU one on WSL unless INTEGRA_GPU=host, as scripts/render.sh sets it).
    Terrain(terrain::TerrainArgs),
    /// Build a prop recipe (integra-props: a plant or a rock) for a few seeds and render them
    /// side by side on a patch of ground in daylight; report triangles per part and level of
    /// detail, bounds and warnings.
    Prop(prop::PropArgs),
    /// Break a prop recipe's rock (or a block) into pieces of itself at the game's presets'
    /// fragment counts and render the break over time as the renderer draws it: a contact
    /// sheet (a row a count, a column a moment) and what the fracture made and cost.
    Shatter(shatter::ShatterArgs),
    /// Build a kit recipe (integra-detail: a named part of detail meshes) at its three levels
    /// of detail and render them, near, mid and far; report triangles per level against its
    /// budget, bounds, generation time and memory.
    Kit(kit::KitArgs),
    /// Look at one material (a pattern and how it weathers, or a settlement recipe's material)
    /// as the renderer draws it: a wall as a box and as a building's mesh, and a top as ground,
    /// from arm's length to a quarter kilometre, side by side; with `--decals`, one of each kind
    /// on the wall. Reports each picture's drawing time.
    Surface(surface::SurfaceArgs),
    /// Look at PNGs: crop (by rect or by a render's named region) and zoom, montage, diff,
    /// before/after compare, pixel stats.
    Image {
        #[command(subcommand)]
        command: image::ImageCommand,
    },
}

#[derive(Subcommand)]
enum SoundCommand {
    Pack(integra_assets::sound::Pack),
}

#[derive(Subcommand)]
enum WebCommand {
    Precompress(integra_assets::web::Precompress),
}

#[derive(Subcommand)]
enum UiCommand {
    /// Draw a document into a PNG, on the CPU (no GPU is touched), and report every node with an
    /// `id` (where it landed), every warning (missing values, overflowing text, keep-clear zones
    /// covered) and the smallest text on it. Values are the game's (`Presenter::ui_values`) for a
    /// player who just joined, unless given; so are the pictures the game draws itself
    /// (`Presenter::ui_images`: a minimap).
    Render {
        doc: PathBuf,
        /// Where to write the PNG (default: next to the document, `<name>.png`).
        #[arg(long)]
        out: Option<PathBuf>,
        /// Screen size, WIDTHxHEIGHT in CSS pixels (what a document's `screens` go by).
        #[arg(long, default_value = "1920x1080")]
        size: String,
        /// Pixels of the PNG to a CSS pixel (a browser's `devicePixelRatio`): a phone's sharp
        /// screen, or a small one drawn large to be looked at.
        #[arg(long, default_value_t = 1.0)]
        density: f32,
        /// Values to bind: a JSON file, or an inline JSON object.
        #[arg(long)]
        values: Option<String>,
        /// The game's scripted UI preview (if it has one) at this many seconds, instead of live.
        #[arg(long)]
        preview: Option<f32>,
        /// Values laid over the game's own, object by object: a JSON file, or an inline JSON
        /// object (one state of one part, the rest as the game has it). Not with `--values`.
        #[arg(long, conflicts_with = "values")]
        patch: Option<String>,
        /// Background colour behind the UI, `#rrggbb`.
        #[arg(long, default_value = "#5f6b7d")]
        background: String,
        /// Seconds of frames run first, so eased bars, trails and fades settle.
        #[arg(long, default_value_t = 1.5)]
        settle: f32,
    },
}

#[derive(Subcommand)]
enum ModelCommand {
    /// Bake a recipe and report: counts, bounds, decal coverage, detail, hair, warnings.
    Bake {
        recipe: PathBuf,
        /// Also write the model's texture atlas here (base_color.png, normal.png, orm.png).
        #[arg(long)]
        textures: Option<PathBuf>,
        /// Also write its surface as it rests here, as Wavefront OBJ (positions and triangles):
        /// to measure it against something else (a level's stone under a model drawn over it).
        #[arg(long)]
        obj: Option<PathBuf>,
    },
    Pack(integra_assets::model::Pack),
    /// Render a recipe front, three-quarter, side, back and face into one PNG (on the strongest
    /// adapter allowed, only a CPU one on WSL unless INTEGRA_GPU=host, as scripts/render.sh sets it; set INTEGRA_ADAPTER to pick an adapter by name), under portrait lighting
    /// (key, fill, two rims, catchlights); `--portrait` for face close-ups. Writes
    /// `<name>.regions.json` beside it: each view's rect and its body regions (see `image crop`).
    Turnaround {
        recipe: PathBuf,
        /// Draw this packed asset of the recipe (`integra model pack`'s, one texture tier and
        /// format) instead of baking it: what a client is sent, its maps compressed as packed
        /// (decoded on the CPU where the adapter cannot sample the format).
        #[arg(long)]
        asset: Option<PathBuf>,
        /// Where to write the PNG (default: next to the recipe, `<name>.turnaround.png`).
        #[arg(long)]
        out: Option<PathBuf>,
        /// Width of each view in pixels (views are 1.4× as tall).
        #[arg(long, default_value_t = 384)]
        size: u32,
        /// rest; range (range-of-motion poses for checking deformation, by phase: with
        /// `--frames 9` all of them) or one of them by name (arms-down, arms-up, guard, arms-back,
        /// squat, kick, twist, stance); with a style: idle, a cycle by its clip's name (walk,
        /// jog, run, ...), sprint, jump, fall, land, sequence (stand, run, jump, land, dash, stop)
        /// or cut (run, reverse, cut left, stop: facing turned by `Heading`).
        #[arg(long, default_value = "rest")]
        pose: String,
        /// An action name from --actions, or `all` for a key-pose overview.
        #[arg(long, requires = "actions")]
        action: Option<String>,
        /// Generic action-set JSON (clip paths relative to it).
        #[arg(long)]
        actions: Option<PathBuf>,
        /// Where in the state (0..1): the gait cycle (0: left foot strikes), the jump (0:
        /// take-off, then push-off, flight and landing over 1.6 s), the fall, the landing, the
        /// idle loop.
        #[arg(long, default_value_t = 0.25)]
        phase: f32,
        /// A GaitStyle JSON file (and the clips it names) for every pose but rest.
        #[arg(long)]
        style: Option<PathBuf>,
        /// Ground speed (m/s) instead of the state's own.
        #[arg(long)]
        speed: Option<f32>,
        /// Render this many phases (evenly from `phase`, at most 240: 8 s of a clip at 30 a second)
        /// as a contact sheet, one row per view.
        #[arg(long, default_value_t = 1)]
        frames: u32,
        /// Views for a contact sheet: front, three-quarter, side, back, face (default: side).
        #[arg(long, value_delimiter = ',')]
        views: Vec<String>,
        /// Draw ink outlines.
        #[arg(long)]
        outlines: bool,
        /// A portrait sheet instead: the head and shoulders close up from the front, three-quarter
        /// and side, for judging faces, eyes, skin and hair.
        #[arg(long)]
        portrait: bool,
        /// Metres more of a portrait's view over the head, for tall hair or a crown.
        #[arg(long, default_value_t = 0.0, requires = "portrait")]
        headroom: f32,
        /// Seconds of the motion leading into the pose to simulate cloth over, so stills show
        /// it moving (0: cloth skinned like the body).
        #[arg(long, default_value_t = 1.5)]
        settle: f32,
        /// Frame every view on one body region at full resolution instead: head, face, torso,
        /// hands, hand.l, hand.r, feet, foot.l, foot.r, arm.l, arm.r, leg.l, leg.r, body.
        #[arg(long, conflicts_with = "portrait")]
        focus: Option<String>,
        /// `fit`: the camera widens to keep a pose that leaves the standing frame in view
        /// (airborne, kicking; a contact sheet's row over all its frames, ground included);
        /// `fixed`: the standing frame always, following a jump's height.
        #[arg(long, value_enum, default_value_t = model::Fit::Fit)]
        frame: model::Fit,
        /// Attachments drawn over it, posed by its bones (matched by name): recipes that `keep`
        /// only their hair or a mask, e.g. a character's `looks/<style>/hair-<hair>.json`.
        #[arg(long, value_delimiter = ',')]
        with: Vec<PathBuf>,
        /// Tint materials, by name, as a player's colours do: `hair=#cdc9c2,skin=#7a5442`
        /// (textures and hair are scaled to average the colour).
        #[arg(long, value_delimiter = ',')]
        tint: Vec<String>,
        /// Against a plain sky of this colour (`#rrggbb`) with no floor, instead of the grey
        /// studio: pictures of a look for a page of about that colour (a game's thumbnails).
        #[arg(long)]
        backdrop: Option<String>,
        /// Which level of detail to draw: `auto` as the renderer picks it by its size on screen,
        /// `full` its whole mesh, `far` its coarsest level up close.
        #[arg(long, value_enum, default_value_t = model::Level::Auto)]
        level: model::Level,
    },
    /// A recipe posed as a turnaround draws it (an action at a phase, a gait state, rest), as
    /// data: every joint where the pose puts it (model space: metres, +Y up, facing +Z, its left
    /// at +X, the point it stands on at the origin) and, with `--obj`, its skin and clothes as
    /// posed: what a prop fitted to a pose (a band of paper round a lying body's wrists) is
    /// modelled against.
    Pose {
        recipe: PathBuf,
        /// As `turnaround`'s: rest, a range-of-motion pose, or a gait state (with a style).
        #[arg(long, default_value = "idle")]
        pose: String,
        /// An action name from --actions.
        #[arg(long, requires = "actions")]
        action: Option<String>,
        /// Generic action-set JSON (clip paths relative to it).
        #[arg(long)]
        actions: Option<PathBuf>,
        /// Where in the state or action (0..1), as `turnaround`'s.
        #[arg(long, default_value_t = 0.0)]
        phase: f32,
        /// A GaitStyle JSON file (and the clips it names).
        #[arg(long)]
        style: Option<PathBuf>,
        /// Seconds of the motion leading into the pose to simulate cloth over (0: skinned).
        #[arg(long, default_value_t = 1.5)]
        settle: f32,
        /// Write the posed surface here as an OBJ (metres, model space).
        #[arg(long)]
        obj: Option<PathBuf>,
    },
    /// Time a recipe's cloth simulation: per character and for a crowd, over a motion.
    Cloth {
        recipe: PathBuf,
        /// A GaitStyle JSON file (and the clips it names).
        #[arg(long)]
        style: Option<PathBuf>,
        /// The motion: idle, a cycle (walk, run…), sprint.
        #[arg(long, default_value = "run")]
        pose: String,
        #[arg(long, default_value_t = 16)]
        characters: usize,
        #[arg(long, default_value_t = 4.0)]
        seconds: f32,
    },
    /// Measure how a recipe's skin deforms around its joints across the range-of-motion poses
    /// (`--pose range`) with linear blend, dual-quaternion and centre-of-rotation skinning (the
    /// renderer's): edge strain, volume change and folded triangles per joint, and how much
    /// skin shows through clothes.
    Deform { recipe: PathBuf },
    /// Measure motion (clips, or key-pose files compiled as they are played) against what a body
    /// does and report what is wrong with each, when and by how much: joints moving in unison,
    /// whole-body stops, velocity breaks, balance, flight, planted feet, joint limits. It can say
    /// a motion is stiff or broken, never that a clean one is good: watch that in the game.
    Critique {
        /// Clip or key-pose JSON files.
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// Key-pose files as their keys alone give them, the compiler's passes off: what the
        /// passes are to be credited with.
        #[arg(long)]
        plain: bool,
    },
    /// Convert BVH motion capture into clips, as a manifest lists them (each written next to
    /// the manifest as `<name>.json`), and report loops, speeds and foot contacts.
    ImportBvh {
        manifest: PathBuf,
        /// Directory holding the manifest's BVH files.
        #[arg(long)]
        bvh_dir: PathBuf,
        /// Only these clips (by name; default: all).
        #[arg(long)]
        only: Vec<String>,
        /// Report without writing clips.
        #[arg(long)]
        dry_run: bool,
    },
    /// Steps between a take and a clip for finishing scripts: compile a key file, the reference
    /// body, the anatomy pass over a clip, a figure's joints as the game plays its actions.
    Motion {
        #[command(subcommand)]
        command: motion::MotionCommand,
    },
    /// Render the game's level with a crowd of characters from a third-person camera into a PNG,
    /// and optionally time more frames (`--frames`): the renderer's in-game benchmark.
    Scene {
        /// Character recipes, used in turn.
        #[arg(required = true)]
        recipes: Vec<PathBuf>,
        /// Seed of the world whose level is drawn (the game's tick 0, its static geometry from
        /// `Presenter::scenery`).
        #[arg(long, default_value_t = 0)]
        seed: u64,
        #[arg(long)]
        out: Option<PathBuf>,
        /// How many characters.
        #[arg(long, default_value_t = 8)]
        count: usize,
        #[arg(long, default_value_t = 1920)]
        width: u32,
        #[arg(long, default_value_t = 1080)]
        height: u32,
        /// Coarsest voxel size to bake at (the game uses 0.011).
        #[arg(long, default_value_t = 0.011)]
        resolution: f32,
        /// Frames to time after the first.
        #[arg(long, default_value_t = 0)]
        frames: u32,
        #[arg(long)]
        style: Option<PathBuf>,
        /// Draw ink outlines.
        #[arg(long)]
        outlines: bool,
        /// Renderer features to turn off, comma-separated: shadows, ao, bloom, msaa.
        #[arg(long, value_delimiter = ',')]
        disable: Vec<String>,
        /// Seconds of each character's motion to simulate its cloth over (0: cloth skinned).
        #[arg(long, default_value_t = 1.5)]
        settle: f32,
        /// Camera position `x,y,z` (default: behind the crowd at eye height).
        #[arg(long, value_delimiter = ',', allow_hyphen_values = true)]
        eye: Option<Vec<f32>>,
        /// Point the camera looks at, `x,y,z`.
        #[arg(long, value_delimiter = ',', allow_hyphen_values = true)]
        target: Option<Vec<f32>>,
    },
}

/// The sides a picture may have, in pixels.
pub const PICTURE_SIDE: std::ops::RangeInclusive<u32> = 16..=8192;

/// A picture's size, `WIDTHxHEIGHT` (or `X`), each side within [`PICTURE_SIDE`]: what every
/// command that draws one takes (a clap `value_parser`). A side outside it is refused, saying the
/// range, never quietly changed.
pub fn parse_size(text: &str) -> Result<(u32, u32), String> {
    let (w, h) = text.split_once(['x', 'X']).ok_or_else(|| format!("`{text}`: expected WIDTHxHEIGHT"))?;
    let side = |s: &str| {
        let side = s.trim().parse::<u32>().map_err(|_| format!("`{text}`: expected WIDTHxHEIGHT"))?;
        if PICTURE_SIDE.contains(&side) {
            Ok(side)
        } else {
            Err(format!("`{text}`: each side is {} to {} pixels", PICTURE_SIDE.start(), PICTURE_SIDE.end()))
        }
    };
    Ok((side(w)?, side(h)?))
}

/// A command a game's own binary adds to the CLI (e.g. a `play` command running its client headless):
/// its arguments, and what it does with them. It prints JSON like every other command.
pub struct Extension {
    pub command: clap::Command,
    pub run: Handler,
}

/// What an [`Extension`] does with its arguments.
pub type Handler = Box<dyn Fn(&clap::ArgMatches) -> Result<serde_json::Value, String>>;

/// Parse the command line and run it against game `G`, printing JSON.
pub fn main<G: Observed + Hosting + Toolkit, P: Presenter<Game = G>>() -> ExitCode {
    main_with::<G, P>(Vec::new())
}

/// [`main`], with commands of the game's own (listed in `--help` with the engine's).
pub fn main_with<G: Observed + Hosting + Toolkit, P: Presenter<Game = G>>(extensions: Vec<Extension>) -> ExitCode {
    let command = extensions.iter().fold(Cli::command(), |cli, e| cli.subcommand(e.command.clone()));
    let matches = command.get_matches();
    if let Some((name, arguments)) = matches.subcommand()
        && let Some(extension) = extensions.iter().find(|e| e.command.get_name() == name)
    {
        return integra_assets::finish((extension.run)(arguments));
    }
    match Cli::from_arg_matches(&matches) {
        Ok(cli) => run::<G, P>(cli),
        Err(error) => error.exit(),
    }
}

fn run<G: Observed + Hosting + Toolkit, P: Presenter<Game = G>>(cli: Cli) -> ExitCode {
    let result = match cli.command {
        Command::Sim { seed, bots, ticks, record, level, from } => {
            let start = match from {
                Some(spec) => runs::Start::Stored(spec),
                None => runs::Start::Fresh { level },
            };
            runs::sim::<G>(start, seed, bots, ticks, record)
        }
        Command::Replay { run, until } => runs::replay::<G>(&run, until),
        Command::Costs { run, until, table, writes: true } => runs::writes::<G>(&run, until, table),
        Command::Costs { run, until, table, writes: false } => runs::costs::<G>(&run, until, table),
        Command::Inspect { run, tick, components, entities } => runs::inspect::<G>(&run, tick, components, entities),
        Command::Why { run, entity, tick, since, topic } => runs::why::<G>(
            &run,
            &integra_host::why::Ask { entity: integra_kernel::EntityId(entity), tick, since, topic },
        ),
        Command::Fork { run, tick, ticks, seed, sets, record } => {
            runs::fork::<G>(&run, tick, ticks, seed, &sets, record)
        }
        Command::Trace(args) => trace::run::<G>(args),
        Command::Review(args) => review::run(args),
        Command::Audit { run } => runs::audit::<G>(&run),
        Command::Episode(args) => episode::run::<G>(args),
        Command::Predict { run, actor, latency, from, to, min_error, limit } => predict::predict::<G>(
            &run,
            &predict::Options { actor: integra_kernel::ActorId(actor), latency, from, to, min_error, limit },
        ),
        Command::Schema => Ok(runs::schema::<G>()),
        Command::Tools => Ok(integra_kernel::tool::describe(&G::tools())),
        Command::Netcheck {
            url,
            clients,
            seconds,
            latency_ms,
            jitter_ms,
            state_interval,
            lite,
            replay_budget_ms,
            reconnect_after,
            webtransport,
            account_prefix,
            password,
        } => {
            let options = netcheck::Options {
                clients,
                seconds,
                latency_ms,
                jitter_ms,
                state_interval,
                lite,
                replay_budget_ms: (replay_budget_ms > 0.0).then_some(replay_budget_ms),
                reconnect_after,
                webtransport,
                accounts: netcheck::Accounts { prefix: account_prefix, password },
            };
            netcheck::run::<G>(&url, &options)
        }
        Command::Rpc => rpc::serve::<G>().map(|()| serde_json::Value::Null),
        Command::Model { command: ModelCommand::Pack(job) } => integra_assets::model::pack(job),
        Command::Model { command: ModelCommand::Bake { recipe, textures, obj } } => {
            model::bake_report(&recipe, textures.as_deref(), obj.as_deref())
        }
        Command::Model {
            command:
                ModelCommand::Turnaround {
                    recipe,
                    out,
                    size,
                    pose,
                    action,
                    actions,
                    phase,
                    style,
                    speed,
                    frames,
                    views,
                    outlines,
                    portrait,
                    headroom,
                    settle,
                    focus,
                    frame,
                    with,
                    tint,
                    backdrop,
                    asset,
                    level,
                },
        } => model::turnaround(
            &recipe,
            asset.as_deref(),
            &with,
            &tint,
            out,
            size.clamp(64, 2048),
            model::Shot { focus, fit: frame, backdrop },
            model::PoseChoice {
                name: pose,
                action,
                actions,
                phase,
                style,
                speed,
                frames: frames.clamp(1, 240),
                views,
                portrait: portrait.then_some(headroom.clamp(0.0, 1.0)),
                settle: settle.clamp(0.0, 30.0),
            },
            outlines,
            level,
        ),
        Command::Model { command: ModelCommand::Cloth { recipe, style, pose, characters, seconds } } => {
            model::cloth_bench(&recipe, &style, &pose, characters.clamp(1, 256), seconds.clamp(0.1, 60.0))
        }
        Command::Model { command: ModelCommand::Deform { recipe } } => model::deform(&recipe),
        Command::Model { command: ModelCommand::Pose { recipe, pose, action, actions, phase, style, settle, obj } } => {
            let choice = model::PoseChoice {
                action,
                actions,
                name: pose,
                phase,
                style,
                speed: None,
                frames: 1,
                views: Vec::new(),
                portrait: None,
                settle: settle.clamp(0.0, 30.0),
            };
            model::pose(&recipe, choice, obj.as_deref())
        }
        Command::Model { command: ModelCommand::Critique { files, plain } } => model::critique(&files, plain),
        Command::Model { command: ModelCommand::ImportBvh { manifest, bvh_dir, only, dry_run } } => {
            model::import_bvh(&manifest, &bvh_dir, &only, dry_run)
        }
        Command::Model { command: ModelCommand::Motion { command } } => motion::run(command),
        Command::Model {
            command:
                ModelCommand::Scene {
                    recipes,
                    seed,
                    out,
                    count,
                    width,
                    height,
                    resolution,
                    frames,
                    style,
                    outlines,
                    disable,
                    settle,
                    eye,
                    target,
                },
        } => {
            let point = |v: Option<Vec<f32>>| match v.as_deref() {
                None => Ok(None),
                Some(&[x, y, z]) => Ok(Some([x, y, z])),
                Some(_) => Err("--eye and --target take x,y,z".to_string()),
            };
            point(eye).and_then(|eye| Ok((eye, point(target)?))).and_then(|(eye, target)| {
                model::scene::<P>(
                    model::SceneChoice {
                        recipes,
                        seed,
                        count,
                        width,
                        height,
                        resolution,
                        frames,
                        style,
                        outlines,
                        disable,
                        settle: settle.clamp(0.0, 30.0),
                        eye,
                        target,
                    },
                    out,
                )
            })
        }
        Command::Ui {
            command: UiCommand::Render { doc, out, size, density, values, preview, patch, background, settle },
        } => {
            parse_size(&size).and_then(|(width, height)| {
                ui::render::<P>(ui::RenderArgs {
                    doc,
                    out,
                    width,
                    height,
                    density: density.clamp(0.25, 8.0),
                    values,
                    preview,
                    patch,
                    background,
                    settle: settle.clamp(0.0, 30.0),
                })
            })
        }
        Command::Sound { command: SoundCommand::Pack(job) } => integra_assets::sound::pack(job),
        Command::Web { command: WebCommand::Precompress(job) } => integra_assets::web::precompress(job),
        Command::Terrain(args) => terrain::run(args),
        Command::Prop(args) => prop::run(args),
        Command::Shatter(args) => shatter::run(args),
        Command::Kit(args) => kit::run(args),
        Command::Surface(args) => surface::run(args),
        Command::Image { command } => image::run(command),
    };
    integra_assets::finish(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_outside_the_sides_a_picture_may_have_is_refused_saying_them() {
        assert_eq!(parse_size("1280x720"), Ok((1280, 720)));
        assert_eq!(parse_size(" 16 X 8192 "), Ok((16, 8192)));
        let error = parse_size("0x720").unwrap_err();
        assert!(error.contains("16 to 8192"), "{error}");
        assert!(parse_size("9000x720").is_err(), "never quietly clamped");
        assert!(parse_size("1280").unwrap_err().contains("WIDTHxHEIGHT"));
    }
}
