//! # integra-control
//!
//! The **control plane** of a fleet of integra servers ([`integra_cluster`]): what no single node
//! can see. A lone server runs it in its own process, with itself as the one node of one region; a
//! fleet runs it as a process of its own, every node linked to it. It is generic over the game
//! (`G: Hosting`) and knows nothing of its links: [`Control::handle`] answers one
//! [`ControlRequest`] from a node, and [`Control::attach`] hands it the channel a node's
//! [`ControlPush`]es go down.
//!
//! ## What it keeps, and why
//!
//! - **Accounts** ([`accounts`]): every account, its characters with their profiles and newest
//!   records, hashed session tokens (so a token signs in on any node, and survives restarts), and
//!   each account's newest **claim** to play. An account plays one character at a time, fleet-wide:
//!   a [`ControlRequest::Claim`] numbers the session ([`Epoch`]) and ends whichever session of the
//!   account played before ([`ControlPush::Kick`] to its node, or to every node when that is not
//!   known after a restart). A record write is kept only if the `(claim, seq)` it carries is newer
//!   than the kept one's, so a node that lost a character can never write over a newer session.
//! - **The directory** (`directory`): every node and how busy it is; every partition (the game's
//!   own, every place players founded, every instance), the node hosting it and its lease; which
//!   identity each place calls home and what it lists, from the nodes' reports. Routing a
//!   signing-in character, the public listing and founding read it.
//! - **Words said to a home** (`chat`): nothing, since the claims say who plays where and the
//!   directory who lives where: a [`ControlRequest::SayHome`] goes from the speaker's node to
//!   every node one of its home's people plays on, as one [`ControlPush::Heard`] each, and never
//!   into a world. Words never wait for room in a node's link: when there is none they are
//!   dropped, so they never hold up a push that may not be.
//! - **Durability** (`store`): everything that must outlive the process (accounts, characters,
//!   profiles, records, session hashes, claims, durable partitions with their level, seed, region
//!   and newest epoch, every name a place was ever founded under, and the counters behind ids and
//!   epochs) is in one SQLite database, written in a transaction before the answer that depends on
//!   it goes out. What is only true while nodes run (nodes, loads, homes, listings, instances,
//!   throttles) is kept in memory and rebuilt from the nodes when they register and report.
//!
//! ## Leases
//!
//! A node hosts a partition under a **lease**: an [`Epoch`] the control plane hands out, one higher
//! than any it handed out before (one counter for every partition and every claim, kept in the
//! database, so epochs never go back, across restarts too). Only the newest lease's holder writes
//! what is stored of a partition; a node that lost one and does not know it yet writes under an
//! older epoch, which nothing reads.
//!
//! Every durable partition (the game's own, inserted the first time the database opens with this
//! game, in the home region [`ControlConfig::home`]; and every place founded, in its founder's
//! region at founding) is always given to a live node: one of its region, the least busy, else,
//! once it has waited [`ControlConfig::grace`] for one, any node. The node is told
//! [`ControlPush::Host`] (queued until the link layer attaches it) and answers
//! [`ControlRequest::Hosted`]. A node silent for [`ControlConfig::lease`] is **lost**: its push
//! channel is dropped (the link layer ends its link), its durable partitions are given to others
//! under new epochs (they load what the lost node stored), its instances are forgotten.
//!
//! A node that stops hands its durable partitions back once their last saves are written
//! ([`ControlRequest::Unhosted`]): it is **leaving** from then on, given nothing more, and each
//! partition goes to another node at once (one of its region first, as always), under a new
//! epoch, instead of waiting for the stopping node's lease to run out.
//!
//! ## Places follow their people
//!
//! A durable place lives in a region: the home region for the game's own, its founder's for one
//! founded. Every [`ControlRequest::Claim`] says where its player plays from, and the control
//! plane keeps, for each character, the region it last played from, and for each place, the
//! region most of those it calls home play from ([`Directory::drift`](directory)). When that is
//! not the place's own for [`ControlConfig::follow`] (the drift is noted on every report and
//! claim; a drift to yet another region starts afresh), the place moves at a calm moment: when
//! nobody is in it (its reports say how many are). An operator moves one at once
//! ([`ControlRequest::Move`], `/api/fleet/move`).
//!
//! A move never loses a tick: the holder is told [`ControlPush::Unhost`] with nowhere to send its
//! players (there are none, or an operator's move signs them out to sign in again), saves the
//! partition, flushes its journal and lets it go, and says [`ControlRequest::Unhosted`]; only then
//! is the partition given, under a new epoch, to a node of the new region (which loads it, journal
//! and all), or to any node once it has waited [`ControlConfig::grace`] for one there. A holder
//! lost mid-move leaves the partition to the new region all the same, and one that comes back with
//! it still hosted is told to let it go again. Nobody is seated in it meanwhile: a character whose
//! home waits for a node is asked to come back in a moment.
//!
//! ## Episodes
//!
//! Every node says what there is to watch on it ([`ControlRequest::Showing`]: its live episodes
//! and the ones it keeps to replay, as it changes), and any node asks for all of it
//! ([`ControlRequest::Episodes`]) to list for its players; a watcher of an episode on another node
//! is served by that node over the peer link (`integra_cluster::peer`). A lost node's episodes go
//! with it.
//!
//! A node that registers lists what it hosts already: a lease still current is kept, any other
//! partition is told [`ControlPush::Unhost`] (with where it is hosted now, if anywhere). After the
//! control plane itself restarts, durable partitions that were leased wait
//! [`ControlConfig::adopt`] for the nodes holding them to register again before they are given to
//! others. A node registering with the URL of a node already registered replaces it.
//!
//! Instances are placed on demand ([`ControlRequest::Place`]): where hosted already, else on a node
//! of the region of the players they are for, the asking node itself when it is in that region and
//! has room. Places are founded the same way ([`ControlRequest::Found`]) and become durable once
//! their node says [`ControlRequest::Hosted`].
//!
//! ## Answers and notices
//!
//! Every request is answered quickly from what the control plane holds: nothing waits on another
//! node. [`ControlRequest::Records`], [`ControlRequest::Report`], [`ControlRequest::Release`],
//! [`ControlRequest::Unhosted`] and [`ControlRequest::Heartbeat`] are notices: [`Control::handle`]
//! answers them `None`. Every other request is answered, an [`ControlReply::Error`] when it cannot
//! be done (a request only a node may make, from no node; a database that cannot be written).
//! Passwords are hashed outside the lock, few at once ([`MOST_HASHING`]), so nobody waits for
//! another's but those who come with one.

pub mod accounts;
mod chat;
mod directory;
mod store;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::marker::PhantomData;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use integra_cluster::{
    Build, Claimed, ControlPush, ControlReply, ControlRequest, Epoch, Founder, Founding, Load, NodeId, NodeInfo,
    PartitionReport, Region, SignedIn,
};
use integra_kernel::{Hosting, Listed, Origin, Profile, Record};
use integra_protocol::{Auth, PARTITION_NAME_LENGTH, Refusal, Secret, check_name, check_password};
use rusqlite::{Connection, Transaction};
use serde_json::{Value, json};
use tokio::sync::Semaphore;
use tokio::sync::mpsc::Sender;

use accounts::{Account, Accounts, Character, EXPIRY_EVERY, PROVISIONAL_IDLE, SESSION_IDLE, hash, token_hash, verify};
use directory::{Directory, Kind, Node, Part};
use integra_protocol::unix_now;
use store::{AccountRow, CharacterRow, PartitionRow};

pub use rusqlite::Error as StoreError;

/// How long a node may stay silent before it is lost: a suggestion for [`ControlConfig::lease`].
pub const LEASE: Duration = Duration::from_secs(10);
/// How long a durable partition waits for a node of its region before any node will do: a
/// suggestion for [`ControlConfig::grace`].
pub const GRACE: Duration = Duration::from_secs(30);
/// How often [`Control::watch`] looks for lost nodes and partitions waiting for one.
pub const SWEEP: Duration = Duration::from_secs(1);
/// How many passwords may be hashed or wait for it: whoever comes with one more is asked to come
/// back. A few seconds' worth, less than a call waits for its answer. As many are hashed at once
/// (each a few hundredths of a second and 19 MiB) as half the processors there are.
pub const MOST_HASHING: usize = 128;
/// How many made-up names a provisional account is offered before its making gives up.
const NEWCOMER_TRIES: u64 = 64;
/// How long most of a place's people must have played from another region before the place
/// moves there (at a calm moment): a suggestion for [`ControlConfig::follow`].
pub const FOLLOW: Duration = Duration::from_secs(30 * 60);

/// What a control plane is opened with.
#[derive(Clone, Debug)]
pub struct ControlConfig {
    /// The database; `None` keeps everything in memory (`--ephemeral`, tests).
    pub db: Option<PathBuf>,
    /// What every node must run.
    pub build: Build,
    /// The fleet's regions (a lone server: one).
    pub regions: Vec<Region>,
    /// The region the game's own partitions live in, by name.
    pub home: String,
    /// The seed the game's own partitions are built from when never stored.
    pub seed: u64,
    /// Host this one level instead of the game's partitions (`--level`): players found no places.
    pub level: Option<String>,
    /// Characters one account keeps at most.
    pub max_characters: usize,
    /// Places players may found at most.
    pub max_founded: usize,
    /// The admin whose login a reset keeps (`--seed-admin`), if any; else the operator asking.
    pub seed_admin: Option<String>,
    /// A node silent this long is lost.
    pub lease: Duration,
    /// A durable partition waits this long for a node of its region before any node will do.
    pub grace: Duration,
    /// A place whose people have mostly played from another region this long moves there, once
    /// nobody is in it.
    pub follow: Duration,
    /// After the control plane opens, durable partitions that were leased wait this long for the
    /// nodes holding them to register again (zero for a lone server, whose one node starts with
    /// it).
    pub adopt: Duration,
}

/// Why a control plane cannot open.
#[derive(Debug, PartialEq, Eq)]
pub enum OpenError {
    /// What is stored does not fit this build (another format, another game, a profile or record
    /// the game refuses, a place no build could have founded): the game starts over
    /// ([`Control::start_over`]).
    Incompatible(String),
    /// Anything else (the database cannot be opened or read, a configuration that makes no sense).
    Failed(String),
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OpenError::Incompatible(why) => write!(f, "what is stored does not fit this build: {why}"),
            OpenError::Failed(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for OpenError {}

impl From<rusqlite::Error> for OpenError {
    fn from(e: rusqlite::Error) -> Self {
        OpenError::Failed(format!("the control plane's database: {e}"))
    }
}

/// The control plane: see the [crate docs](crate). Cheap to clone; every clone is the same one.
pub struct Control<G> {
    shared: Arc<Shared<G>>,
}

impl<G> Clone for Control<G> {
    fn clone(&self) -> Self {
        Control { shared: self.shared.clone() }
    }
}

struct Shared<G> {
    config: ControlConfig,
    /// The home region's number.
    home: u16,
    /// Whether players found places.
    founds: bool,
    /// Verified against when a name is unknown, so that takes as long as a wrong password.
    dummy_hash: String,
    /// Places to hash a password or wait for it ([`MOST_HASHING`]), and turns to.
    hashing: Semaphore,
    turns: Semaphore,
    core: Mutex<Core>,
    game: PhantomData<fn() -> G>,
}

struct Core {
    db: Connection,
    accounts: Accounts,
    dir: Directory,
    next_epoch: u64,
    /// When sessions and provisional accounts were last looked over for expiry.
    expired: Instant,
}

impl Core {
    fn epoch(&mut self) -> Epoch {
        let epoch = Epoch(self.next_epoch);
        self.next_epoch += 1;
        epoch
    }
}

/// Run `f` in one transaction of `db`.
fn write<T>(db: &mut Connection, f: impl FnOnce(&Transaction<'_>) -> rusqlite::Result<T>) -> rusqlite::Result<T> {
    let tx = db.transaction()?;
    let value = f(&tx)?;
    tx.commit()?;
    Ok(value)
}

fn unsaved(e: rusqlite::Error) -> ControlReply {
    eprintln!("integra-control: cannot write the database: {e}");
    ControlReply::Error(format!("the control plane could not save: {e}"))
}

/// The game's own partitions: name, level, seed.
fn game_partitions<G: Hosting>(config: &ControlConfig) -> Vec<(String, String, u64)> {
    if let Some(level) = &config.level {
        vec![(level.clone(), level.clone(), config.seed)]
    } else if G::partitions().is_empty() {
        // The single world `Game::init` builds: no level.
        vec![("main".to_string(), String::new(), config.seed)]
    } else {
        G::partitions()
            .into_iter()
            .map(|name| (name.to_string(), name.to_string(), config.seed ^ name_hash(name)))
            .collect()
    }
}

/// A stable hash of a partition's name, so partitions built fresh from the same seed differ. The
/// server mixes it into the seeds it builds partitions from too, so the two must agree: this is
/// the one function both call.
pub fn name_hash(name: &str) -> u64 {
    integra_math::hash::fnv64(name.as_bytes())
}

/// Why `name` cannot be a founded place's name, if it cannot: it is the first part of every key
/// its world is stored under (`integra_host::Store`), and a partition's name everywhere else (at
/// most [`PARTITION_NAME_LENGTH`] bytes, never like a visit's copy of a level, `<level>@<seed>`).
pub fn check_place_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > PARTITION_NAME_LENGTH {
        return Err(format!("a place's name needs 1 to {PARTITION_NAME_LENGTH} bytes"));
    }
    if name.starts_with('.') || name.chars().any(|c| c.is_control() || "/\\@:".contains(c)) {
        return Err(format!("`{name}` cannot name a place"));
    }
    Ok(())
}

impl<G: Hosting> Control<G> {
    /// Open the control plane `config` describes: its database read (or made), checked against
    /// this build and game, and the game's own partitions in it.
    pub fn open(config: ControlConfig) -> Result<Control<G>, OpenError> {
        let home =
            config.regions.iter().find(|r| r.name == config.home).map(|r| r.id).ok_or_else(|| {
                OpenError::Failed(format!("the home region `{}` is not one of the fleet's", config.home))
            })?;
        if config.regions.iter().any(|r| r.id == 0) {
            return Err(OpenError::Failed("region 0 is no region: number them from 1".into()));
        }
        let mut db = store::connect(config.db.as_deref())?;
        match store::identify(&db, G::NAME)? {
            store::Found::Empty => store::create(&mut db, G::NAME)?,
            store::Found::Other(why) => return Err(OpenError::Incompatible(why)),
            store::Found::Ours => {}
        }
        let now = Instant::now();
        let mut accounts = Accounts {
            next_account: store::counter(&db, "next_account")?,
            next_character: store::counter(&db, "next_character")?,
            ..Accounts::default()
        };
        let next_epoch = store::counter(&db, "next_epoch")?;
        for row in store::accounts(&db)? {
            accounts.insert(Account {
                id: row.id,
                name: row.name,
                password: row.password,
                created: row.created,
                admin: row.admin,
                characters: Vec::new(),
                claim: row.claim,
                playing: row.playing,
                claim_node: None,
            });
        }
        let characters = store::characters(&db)?.map_err(OpenError::Incompatible)?;
        for row in characters {
            if !row.profile.is_none() {
                G::check_profile(&row.profile)
                    .map_err(|e| OpenError::Incompatible(format!("character `{}`: profile: {e}", row.name)))?;
            }
            G::check_record(&row.record)
                .map_err(|e| OpenError::Incompatible(format!("character {}: record: {e}", row.id)))?;
            let (id, account) = (row.id, row.account);
            let character = Character {
                id,
                name: row.name,
                created: row.created,
                played: row.played,
                profile: row.profile,
                record: row.record,
                written: row.written,
                region: row.region,
            };
            if !accounts.add_character(account, character) {
                return Err(OpenError::Failed(format!("character {id} has no account")));
            }
        }
        let expired = unix_now().saturating_sub(SESSION_IDLE.as_secs());
        write(&mut db, |tx| store::delete_sessions_before(tx, expired))?;
        accounts.sessions =
            store::sessions(&db)?.into_iter().map(|(hash, account, used)| (hash, (account, used))).collect();

        // The game's own partitions, as this build and configuration name them; any other the
        // database has of the game's is not hosted any more.
        let wanted = game_partitions::<G>(&config);
        let mut rows = store::partitions(&db)?;
        for row in rows.iter().filter(|r| r.founded) {
            check_place_name(&row.name).map_err(|e| OpenError::Incompatible(format!("a founded place: {e}")))?;
        }
        let gone: Vec<String> = rows
            .iter()
            .filter(|r| !r.founded && wanted.iter().all(|(n, ..)| *n != r.name))
            .map(|r| r.name.clone())
            .collect();
        rows.retain(|r| !gone.contains(&r.name));
        let mut games = Vec::new();
        for (order, (name, level, seed)) in wanted.into_iter().enumerate() {
            let epoch = rows.iter().find(|r| r.name == name).map_or(Epoch(0), |r| r.epoch);
            games.push(PartitionRow { name, founded: false, level, seed, region: home, epoch, order: order as u64 });
        }
        write(&mut db, |tx| {
            for name in &gone {
                store::delete_partition(tx, name)?;
            }
            for row in &games {
                store::upsert_partition(tx, row)?;
            }
            Ok(())
        })?;
        rows.retain(|r| r.founded);
        rows.extend(games);

        let mut dir = Directory { regions: config.regions.clone(), next_node: 1, ..Directory::default() };
        dir.used = store::names(&db)?.into_iter().collect();
        for row in rows {
            let kind = if row.founded { Kind::Founded } else { Kind::Game };
            let mut part = Part::new(kind, row.level, row.seed, row.region, row.order, now);
            part.epoch = row.epoch;
            part.adopt_until = (row.epoch.0 > 0).then(|| now + config.adopt);
            dir.next_order = dir.next_order.max(row.order + 1);
            dir.parts.insert(row.name, part);
        }
        let founds = G::founded_places() && config.level.is_none() && !G::partitions().is_empty();
        let shared = Shared {
            home,
            founds,
            dummy_hash: hash("not a password of anyone's").map_err(OpenError::Failed)?,
            hashing: Semaphore::new(MOST_HASHING),
            turns: Semaphore::new(std::thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2))),
            core: Mutex::new(Core { db, accounts, dir, next_epoch, expired: now }),
            config,
            game: PhantomData,
        };
        Ok(Control { shared: Arc::new(shared) })
    }

    /// Erase what the database of `config` keeps because it does not fit this build, keeping only
    /// `admin`'s login if it can be read there; the next [`Control::open`] starts the game over.
    /// Nothing to do for a database in memory.
    pub fn start_over(config: &ControlConfig, admin: Option<&str>) -> Result<(), OpenError> {
        let Some(path) = &config.db else { return Ok(()) };
        let login = admin.and_then(|name| store::admin_login(path, name));
        for suffix in ["", "-wal", "-shm"] {
            let mut file = path.clone().into_os_string();
            file.push(suffix);
            match std::fs::remove_file(&file) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(OpenError::Failed(format!("cannot remove {}: {e}", Path::new(&file).display()))),
            }
        }
        let mut db = store::connect(Some(path))?;
        store::create(&mut db, G::NAME)?;
        match &login {
            Some((name, password)) => {
                let admin = admin_row(name.clone(), password.clone());
                write(&mut db, |tx| store::reset(tx, Some(&admin)))?;
                println!("integra-control: the game starts over; admin `{name}` keeps its login");
            }
            None => println!("integra-control: the game starts over; no accounts kept"),
        }
        Ok(())
    }

    /// Answer `request` from node `from` (`None` before it registered: a [`ControlRequest::Register`]
    /// answers the [`NodeId`] the link tags every later request with). Notices are answered `None`
    /// (see the [crate docs](crate)). Slow work (password hashing, the database) runs off the
    /// async threads.
    pub async fn handle(&self, from: Option<NodeId>, request: ControlRequest) -> Option<ControlReply> {
        let shared = self.shared.clone();
        match tokio::task::spawn_blocking(move || shared.handle(from, request)).await {
            Ok(reply) => reply,
            Err(e) => std::panic::resume_unwind(e.into_panic()),
        }
    }

    /// Pushes to `node` go down `pushes` from now on, those queued since it registered first.
    /// A push never waits for room in the channel: when it is full, it follows in its order from a
    /// task of the tokio runtime this is called in (words, [`ControlPush::Heard`], are dropped
    /// instead).
    pub fn attach(&self, node: NodeId, pushes: Sender<ControlPush>) {
        if let Some(node) = self.shared.lock().dir.nodes.get_mut(&node) {
            node.attach(pushes);
        }
    }

    /// `node`'s link is gone: its pushes wait for it to be attached again (or for it to be lost).
    pub fn detach(&self, node: NodeId) {
        if let Some(node) = self.shared.lock().dir.nodes.get_mut(&node) {
            node.sender = None;
        }
    }

    /// Lose the nodes silent past their lease, and give every durable partition waiting for a
    /// node one.
    pub async fn sweep(&self) {
        let shared = self.shared.clone();
        tokio::task::spawn_blocking(move || shared.sweep(Instant::now())).await.expect("the sweep ran");
    }

    /// [`Control::sweep`] every [`SWEEP`], for as long as it runs.
    pub async fn watch(self) {
        let mut every = tokio::time::interval(SWEEP);
        loop {
            every.tick().await;
            self.sweep().await;
        }
    }

    /// How many accounts there are.
    pub fn count(&self) -> usize {
        self.shared.lock().accounts.accounts.len()
    }

    /// The names of the admin accounts.
    pub fn admins(&self) -> Vec<String> {
        self.shared.lock().accounts.accounts.values().filter(|a| a.admin).map(|a| a.name.clone()).collect()
    }

    /// Make the existing accounts `names` admins. Returns the names no account has.
    pub fn grant_admin(&self, names: &[String]) -> Result<Vec<String>, StoreError> {
        let mut core = self.shared.lock();
        let mut missing = Vec::new();
        let mut granted = Vec::new();
        for name in names {
            match core.accounts.accounts.get(&name.to_ascii_lowercase()) {
                Some(account) if !account.admin => granted.push(account.id),
                Some(_) => {}
                None => missing.push(name.clone()),
            }
        }
        write(&mut core.db, |tx| granted.iter().try_for_each(|&id| store::set_admin(tx, id)))?;
        for id in granted {
            core.accounts.by_id_mut(id).expect("found above").admin = true;
        }
        Ok(missing)
    }

    /// Ensure `name` is an admin and can sign in with `password`.
    pub fn seed_admin(&self, name: &str, password: &str) -> Result<(), String> {
        check_name(name)?;
        check_password(password)?;
        let mut core = self.shared.lock();
        let core = &mut *core;
        if let Some(account) = core.accounts.accounts.get_mut(&name.to_ascii_lowercase()) {
            let password_matches = verify(password, &account.password);
            if password_matches && account.admin {
                return Ok(());
            }
            let phc = if password_matches { account.password.clone() } else { hash(password)? };
            write(&mut core.db, |tx| store::update_seed_admin(tx, account.id, &phc)).map_err(|e| e.to_string())?;
            account.admin = true;
            account.password = phc;
            return Ok(());
        }
        let row = AccountRow { id: core.accounts.next_account, ..admin_row(name.to_string(), hash(password)?) };
        write(&mut core.db, |tx| {
            store::insert_account(tx, &row)?;
            store::set_counter(tx, "next_account", row.id + 1)
        })
        .map_err(|e| format!("cannot save the accounts: {e}"))?;
        core.accounts.next_account = row.id + 1;
        core.accounts.insert(account_of(row));
        Ok(())
    }
}

/// Admin `name`'s row as a fresh database keeps it: account 1, made now.
fn admin_row(name: String, password: String) -> AccountRow {
    AccountRow { id: 1, name, password, created: unix_now(), admin: true, claim: Epoch(0), playing: None }
}

fn account_of(row: AccountRow) -> Account {
    Account {
        id: row.id,
        name: row.name,
        password: row.password,
        created: row.created,
        admin: row.admin,
        characters: Vec::new(),
        claim: row.claim,
        playing: row.playing,
        claim_node: None,
    }
}

impl<G: Hosting> Shared<G> {
    fn lock(&self) -> MutexGuard<'_, Core> {
        self.core.lock().expect("the control plane's state")
    }

    fn handle(&self, from: Option<NodeId>, request: ControlRequest) -> Option<ControlReply> {
        let needs_node = || ControlReply::Error("only a registered node asks that".into());
        Some(match request {
            ControlRequest::Register { node, hosting } => match from {
                Some(_) => ControlReply::Error("this node is registered already".into()),
                None => self.register(node, hosting),
            },
            ControlRequest::Heartbeat { load } => {
                if let Some(from) = from {
                    self.heartbeat(from, load);
                }
                return None;
            }
            ControlRequest::Authenticate { auth, address } => self.authenticate(auth, address),
            ControlRequest::Characters { account } => {
                let core = self.lock();
                let kept = core
                    .accounts
                    .accounts
                    .get(&account.to_ascii_lowercase())
                    .map(|a| core.accounts.kept(a, |id| core.dir.home(id)))
                    .unwrap_or_default();
                ControlReply::Characters(kept)
            }
            ControlRequest::CreateCharacter { account, name, profile, record } => {
                self.create(&account, name, profile, record)
            }
            ControlRequest::DeleteCharacter { account, character } => self.delete(&account, character),
            ControlRequest::Held { identities } => {
                let core = self.lock();
                ControlReply::Identity(identities.into_iter().find(|&i| core.dir.held(i).is_some()))
            }
            ControlRequest::Records { writes } => {
                self.records(writes);
                return None;
            }
            ControlRequest::Secure { account, name, password } => self.secure(&account, name, &password.0),
            ControlRequest::Claim { account, character, origin } => match from {
                Some(from) => self.claim(from, &account, character, origin),
                None => needs_node(),
            },
            ControlRequest::Release { account, claim } => {
                self.release(&account, claim);
                return None;
            }
            ControlRequest::SayHome { account, text } => match from {
                Some(from) => {
                    let mut core = self.lock();
                    let core = &mut *core;
                    chat::say_home(&core.accounts, &mut core.dir, from, &account, &text)
                }
                None => needs_node(),
            },
            ControlRequest::Route { identity, kin, wanted, found, settle } => {
                let mut core = self.lock();
                ControlReply::Routed(core.dir.route(identity, &kin, wanted.as_deref(), found, settle, self.founds))
            }
            ControlRequest::Locate { partition } => ControlReply::Located(self.lock().dir.location(&partition)),
            ControlRequest::Report { partitions } => {
                if let Some(from) = from {
                    self.report(from, partitions);
                }
                return None;
            }
            ControlRequest::Listing => {
                let core = self.lock();
                ControlReply::Json(core.dir.listing(self.founds, self.config.max_founded).to_string())
            }
            ControlRequest::Place { partition, level, seed, keep, origin } => {
                self.place(from, partition, level, seed, keep, origin)
            }
            ControlRequest::Found { request, founder, origin } => self.found(from, request, founder, origin),
            ControlRequest::Hosted { partition, epoch } => match from {
                Some(from) => self.hosted(from, &partition, epoch),
                None => needs_node(),
            },
            ControlRequest::Unhosted { partition, epoch } => {
                if let Some(from) = from {
                    self.unhosted(from, &partition, epoch);
                }
                return None;
            }
            ControlRequest::Showing { episodes } => {
                if let Some(from) = from
                    && let Some(node) = self.lock().dir.nodes.get_mut(&from)
                {
                    node.showing = episodes;
                }
                return None;
            }
            ControlRequest::Episodes => ControlReply::Episodes(self.lock().dir.episodes()),
            ControlRequest::Fleet => ControlReply::Json(self.lock().dir.fleet(Instant::now()).to_string()),
            ControlRequest::Reset { operator, args } => self.reset(&operator, &args),
            ControlRequest::Move { partition, region } => self.move_to(&partition, &region),
        })
    }

    // ---- the fleet ----

    fn register(&self, info: NodeInfo, hosting: Vec<(String, Epoch)>) -> ControlReply {
        if info.build != self.config.build {
            let b = &self.config.build;
            return ControlReply::Error(format!(
                "this fleet runs `{}` (schema {:016x}, protocol {}, commit {}), not {:?}",
                b.game,
                b.schema,
                b.protocol,
                b.commit.as_deref().unwrap_or("unknown"),
                info.build
            ));
        }
        let Some(region) = self.config.regions.iter().find(|r| r.name == info.region).cloned() else {
            let names: Vec<&str> = self.config.regions.iter().map(|r| r.name.as_str()).collect();
            return ControlReply::Error(format!(
                "there is no region `{}` in this fleet ({})",
                info.region,
                names.join(", ")
            ));
        };
        let now = Instant::now();
        let mut core = self.lock();
        let replaced: Vec<NodeId> =
            core.dir.nodes.iter().filter(|(_, n)| n.info.url == info.url).map(|(id, _)| *id).collect();
        for old in replaced {
            println!("integra-control: {old} ({}) registers again", info.url);
            lose(&mut core, old, now);
        }
        let id = NodeId(core.dir.next_node);
        core.dir.next_node += 1;
        println!(
            "integra-control: {id} joins in `{}` at {} hosting {} partitions",
            region.name,
            info.url,
            hosting.len()
        );
        let node = Node {
            info,
            region: region.id,
            load: Load::default(),
            beat: now,
            sender: None,
            queued: Default::default(),
            leaving: false,
            showing: Vec::new(),
        };
        core.dir.nodes.insert(id, node);
        let next_epoch = core.next_epoch;
        for (name, epoch) in hosting {
            let kept = match core.dir.parts.get_mut(&name) {
                Some(part) if part.epoch == epoch && epoch.0 > 0 && part.node.is_none() => {
                    part.node = Some(id);
                    part.hosted = true;
                    part.adopt_until = None;
                    true
                }
                Some(_) => false,
                // An instance the control plane does not know (it restarted): adopted as it is.
                None => match G::instance(&name).filter(|_| epoch.0 > 0 && epoch.0 < next_epoch) {
                    Some(instance) => {
                        let order = core.dir.next_order;
                        core.dir.next_order += 1;
                        let kind = Kind::Instance { keep: instance.keep };
                        let mut part = Part::new(kind, instance.level, instance.seed, region.id, order, now);
                        (part.epoch, part.node, part.hosted) = (epoch, Some(id), true);
                        core.dir.parts.insert(name.clone(), part);
                        true
                    }
                    None => false,
                },
            };
            // One it left with mid-move is let go still.
            if !kept || core.dir.parts.get(&name).is_some_and(|p| p.moving.is_some()) {
                let to = core.dir.location(&name);
                core.dir.push(id, ControlPush::Unhost { partition: name, to });
            }
        }
        self.assign(&mut core, now);
        ControlReply::Registered { node: id, region, regions: self.config.regions.clone() }
    }

    fn heartbeat(&self, from: NodeId, load: Load) {
        let now = Instant::now();
        let mut core = self.lock();
        if let Some(node) = core.dir.nodes.get_mut(&from) {
            node.load = load;
            node.beat = now;
        }
    }

    fn sweep(&self, now: Instant) {
        let mut core = self.lock();
        let lost: Vec<NodeId> = core
            .dir
            .nodes
            .iter()
            .filter(|(_, n)| now.saturating_duration_since(n.beat) > self.config.lease)
            .map(|(id, _)| *id)
            .collect();
        for node in lost {
            println!("integra-control: {node} is lost (silent past its lease)");
            lose(&mut core, node, now);
        }
        // Places whose people have played from elsewhere for long enough move there, now that
        // nobody is in them.
        let due: Vec<(String, u16)> = core
            .dir
            .parts
            .iter()
            .filter(|(_, p)| p.durable() && p.hosted && p.moving.is_none() && p.present == 0 && p.routed == 0)
            .filter_map(|(name, p)| {
                let (region, since) = p.drift?;
                (now.saturating_duration_since(since) >= self.config.follow).then(|| (name.clone(), region))
            })
            .collect();
        for (name, region) in due {
            println!("integra-control: `{name}`'s people play from region {region}: it follows them");
            self.start_move(&mut core, &name, region, now);
        }
        self.assign(&mut core, now);
        self.expire(&mut core, now);
    }

    /// Move durable partition `name` to `region` (see the module docs): its holder lets it go
    /// first; one waiting for a node goes to the new region's at once.
    fn start_move(&self, core: &mut Core, name: &str, region: u16, now: Instant) {
        let Some(part) = core.dir.parts.get_mut(name) else { return };
        part.moving = Some(region);
        match part.node {
            // Hosted, or given to a node that has not hosted it yet: either way the node lets it
            // go and says so, and the partition goes on then.
            Some(node) => core.dir.push(node, ControlPush::Unhost { partition: name.to_string(), to: None }),
            None => self.moved(core, name, now),
        }
    }

    /// Partition `name`, let go by its holder (or its holder lost) mid-move, is in its new region
    /// from now on, waiting for a node there.
    fn moved(&self, core: &mut Core, name: &str, now: Instant) {
        let Some(part) = core.dir.parts.get_mut(name) else { return };
        let Some(region) = part.moving.take() else { return };
        (part.region, part.drift, part.node, part.hosted, part.waiting) = (region, None, None, false, now);
        if let Err(e) = write(&mut core.db, |tx| store::set_region(tx, name, region)) {
            eprintln!("integra-control: cannot keep `{name}`'s region: {e}");
        }
        println!("integra-control: `{name}` is in region {region} now");
    }

    fn move_to(&self, name: &str, region: &str) -> ControlReply {
        let now = Instant::now();
        let mut core = self.lock();
        let Some(region) = core.dir.regions.iter().find(|r| r.name == region).map(|r| r.id) else {
            return ControlReply::Error(format!("`{region}` is not a region of the fleet"));
        };
        let Some(part) = core.dir.parts.get(name) else {
            return ControlReply::Error(format!("there is no partition `{name}`"));
        };
        if !part.durable() {
            return ControlReply::Error(format!("`{name}` is not a place that moves (an instance, or being founded)"));
        }
        if part.moving.is_some() && part.node.is_some() {
            return ControlReply::Error(format!("`{name}` is moving already"));
        }
        if part.region == region {
            return ControlReply::Ok;
        }
        println!("integra-control: `{name}` moves to region {region} (an operator's word)");
        self.start_move(&mut core, name, region, now);
        self.assign(&mut core, now);
        ControlReply::Ok
    }

    /// Note whether place `name` is where its people play from (see the module docs).
    fn note_drift(core: &mut Core, name: &str, now: Instant) {
        let Core { accounts, dir, .. } = core;
        dir.drift(name, |identity| accounts.characters.get(&identity).map(|c| c.region).filter(|r| *r != 0), now);
    }

    /// Give every durable partition waiting for a node one, under a new epoch, and tell it.
    fn assign(&self, core: &mut Core, now: Instant) {
        let waiting: Vec<String> = core
            .dir
            .parts
            .iter()
            .filter(|(_, p)| p.durable() && p.node.is_none() && p.adopt_until.is_none_or(|until| now >= until))
            .map(|(name, _)| name.clone())
            .collect();
        let mut given = Vec::new();
        for name in waiting {
            let part = &core.dir.parts[&name];
            let node = core.dir.pick(Some(part.region), None).or_else(|| {
                (now.saturating_duration_since(part.waiting) >= self.config.grace)
                    .then(|| core.dir.pick(None, None))
                    .flatten()
            });
            if let Some(node) = node {
                // Given at once, so the next is weighed against it; taken back below if not saved.
                core.dir.parts.get_mut(&name).expect("waiting above").node = Some(node);
                given.push((name, node, core.epoch()));
            }
        }
        if given.is_empty() {
            return;
        }
        let next_epoch = core.next_epoch - u64::from(integra_kernel::fault!("control.epoch_counter_saved_behind"));
        let saved = write(&mut core.db, |tx| {
            for (name, _, epoch) in &given {
                store::set_epoch(tx, name, *epoch)?;
            }
            store::set_counter(tx, "next_epoch", next_epoch)
        });
        if let Err(e) = saved {
            eprintln!("integra-control: cannot give partitions to nodes: {e}");
            for (name, ..) in given {
                core.dir.parts.get_mut(&name).expect("waiting above").node = None;
            }
            return;
        }
        for (name, node, epoch) in given {
            let part = core.dir.parts.get_mut(&name).expect("waiting above");
            (part.epoch, part.hosted, part.adopt_until, part.moving) = (epoch, false, None, None);
            let spec = part.spec(&name);
            println!("integra-control: `{name}` goes to {node} (epoch {})", epoch.0);
            core.dir.push(node, ControlPush::Host { spec });
        }
    }

    fn report(&self, from: NodeId, reports: Vec<PartitionReport>) {
        let now = Instant::now();
        let mut core = self.lock();
        for report in reports {
            let Some(part) = core.dir.parts.get_mut(&report.name) else { continue };
            if part.node != Some(from) || part.epoch != report.epoch {
                continue;
            }
            part.routed = 0;
            if let Some(listing) = report.listing {
                part.listing = serde_json::from_str(&listing).unwrap_or(Value::Null);
            }
            if let Some(vacancies) = report.vacancies {
                part.vacancies = Some(vacancies);
            }
            if let Some(present) = report.present {
                part.present = present;
            }
            if let Some(homes) = report.homes {
                core.dir.set_homes(&report.name, homes);
            }
            Self::note_drift(&mut core, &report.name, now);
        }
    }

    // ---- placement ----

    /// The region a partition for players from `origin` lives in: theirs if it is one of the
    /// fleet's, else the asking node's, else the home region.
    fn region_for(&self, core: &Core, origin: Origin, from: Option<NodeId>) -> u16 {
        if self.config.regions.iter().any(|r| r.id == origin.region) {
            return origin.region;
        }
        from.and_then(|n| core.dir.nodes.get(&n)).map_or(self.home, |n| n.region)
    }

    fn place(
        &self,
        from: Option<NodeId>,
        name: String,
        level: String,
        seed: u64,
        keep: bool,
        origin: Origin,
    ) -> ControlReply {
        let now = Instant::now();
        let mut core = self.lock();
        if core.dir.parts.contains_key(&name) {
            return ControlReply::Located(core.dir.location(&name));
        }
        let region = self.region_for(&core, origin, from);
        let Some(node) = core.dir.pick(Some(region), from).or_else(|| core.dir.pick(None, from)) else {
            return ControlReply::Located(None);
        };
        let epoch = core.epoch();
        let next_epoch = core.next_epoch;
        if let Err(e) = write(&mut core.db, |tx| store::set_counter(tx, "next_epoch", next_epoch)) {
            return unsaved(e);
        }
        let order = core.dir.next_order;
        core.dir.next_order += 1;
        let mut part = Part::new(Kind::Instance { keep }, level, seed, region, order, now);
        (part.node, part.epoch) = (Some(node), epoch);
        let spec = part.spec(&name);
        core.dir.parts.insert(name.clone(), part);
        if Some(node) != from {
            core.dir.push(node, ControlPush::Host { spec });
        }
        ControlReply::Located(core.dir.location(&name))
    }

    /// Found the place `request` asks for: refused, with why, past `max_founded`, while the same
    /// account founds another, when the game will not charter it (shown every place of the fleet,
    /// those being founded and every name ever founded under), or when the partition it names is
    /// taken (by any partition, one being founded, a level, or a name ever used).
    fn found(&self, from: Option<NodeId>, request: String, founder: Founder, origin: Origin) -> ControlReply {
        let refuse = |why: String| ControlReply::PlaceNeeded(why);
        if !self.founds {
            return refuse("places are not founded here".into());
        }
        let now = Instant::now();
        let mut core = self.lock();
        let max = self.config.max_founded;
        if core.dir.founded() + core.dir.founding() >= max {
            return refuse(format!("no more places can be founded here (this server keeps at most {max})"));
        }
        let mine = core.dir.parts.iter().find(|(_, p)| {
            p.founding.as_ref().is_some_and(|f| f.founder.account.eq_ignore_ascii_case(&founder.account))
        });
        if let Some((other, _)) = mine {
            return refuse(format!("you are founding `{other}` already"));
        }
        let (charter, request) = {
            let ordered = core.dir.ordered();
            let mut places: Vec<Listed<'_>> = ordered
                .iter()
                .filter(|(_, p)| p.is_place())
                .map(|(name, p)| Listed { name, listing: &p.listing })
                .collect();
            places.extend(
                ordered
                    .iter()
                    .filter(|(_, p)| p.founding.is_some())
                    .map(|(name, p)| Listed { name, listing: &p.charter_listing }),
            );
            let unlisted = Value::Null;
            places.extend(
                core.dir
                    .used
                    .iter()
                    .filter(|n| !core.dir.parts.contains_key(*n))
                    .map(|name| Listed { name, listing: &unlisted }),
            );
            // An empty request founds the game's spare, for a newcomer seated where there is room.
            let request = match request.is_empty() {
                true => match G::spare_charter(&places) {
                    Some(spare) => spare,
                    None => return refuse("every place is full".into()),
                },
                false => request,
            };
            match G::charter(&request, &places) {
                Ok(charter) => (charter, request),
                Err(why) => return refuse(why),
            }
        };
        let name = charter.partition.clone();
        if let Err(why) = check_place_name(&name) {
            eprintln!("integra-control: the game chartered a place no node can keep: {why}");
            return refuse(why);
        }
        if core.dir.parts.contains_key(&name) || G::levels().contains(&name.as_str()) || core.dir.used.contains(&name) {
            return refuse(format!("there is a place called `{name}` already"));
        }
        let region = self.region_for(&core, origin, from);
        let Some(node) = core.dir.pick(Some(region), from).or_else(|| core.dir.pick(None, from)) else {
            return refuse("no server can found a place now: try again later".into());
        };
        let epoch = core.epoch();
        let next_epoch = core.next_epoch;
        let saved = write(&mut core.db, |tx| {
            store::insert_name(tx, &name)?;
            store::set_counter(tx, "next_epoch", next_epoch)
        });
        if let Err(e) = saved {
            return unsaved(e);
        }
        core.dir.used.insert(name.clone());
        let order = core.dir.next_order;
        core.dir.next_order += 1;
        let mut part = Part::new(Kind::Founded, charter.level.clone(), charter.seed, region, order, now);
        (part.node, part.epoch) = (Some(node), epoch);
        part.founding = Some(Founding { request, founder: founder.clone() });
        part.charter_listing = charter.listing;
        let spec = part.spec(&name);
        core.dir.parts.insert(name.clone(), part);
        println!(
            "integra-control: `{}` founds `{name}` on {node} (level `{}`, seed {})",
            founder.name, charter.level, charter.seed
        );
        if Some(node) != from {
            core.dir.push(node, ControlPush::Host { spec: spec.clone() });
        }
        let location = core.dir.location(&name).expect("just placed on a node");
        ControlReply::Chartered { spec, location }
    }

    fn hosted(&self, from: NodeId, name: &str, epoch: Epoch) -> ControlReply {
        let mut core = self.lock();
        let core = &mut *core;
        let Some(part) = core.dir.parts.get_mut(name).filter(|p| p.node == Some(from) && p.epoch == epoch) else {
            return ControlReply::Error(format!("`{name}` is not this node's under epoch {}", epoch.0));
        };
        part.hosted = true;
        if part.founding.is_some() {
            let row = PartitionRow {
                name: name.to_string(),
                founded: true,
                level: part.level.clone(),
                seed: part.seed,
                region: part.region,
                epoch,
                order: part.order,
            };
            if let Err(e) = write(&mut core.db, |tx| store::upsert_partition(tx, &row)) {
                return unsaved(e);
            }
            let founding = part.founding.take().expect("founding above");
            println!(
                "integra-control: founded `{name}` for `{}` ({} of {} founded)",
                founding.founder.name,
                core.dir.founded(),
                self.config.max_founded
            );
        }
        ControlReply::Ok
    }

    fn unhosted(&self, from: NodeId, name: &str, epoch: Epoch) {
        let now = Instant::now();
        let mut core = self.lock();
        let Some(part) = core.dir.parts.get_mut(name).filter(|p| p.node == Some(from) && p.epoch == epoch) else {
            return;
        };
        if part.moving.is_some() {
            // Let go as asked, for a move: it goes to its new region now.
            self.moved(&mut core, name, now);
            self.assign(&mut core, now);
        } else if part.durable() {
            // Otherwise only a node that stops gives a durable partition back: it is given
            // nothing more, and the partition goes to another node now, not once the node's lease
            // runs out.
            (part.node, part.hosted, part.waiting) = (None, false, now);
            if let Some(node) = core.dir.nodes.get_mut(&from) {
                node.leaving = true;
            }
            self.assign(&mut core, now);
        } else {
            core.dir.remove(name);
        }
    }

    // ---- accounts ----

    fn authenticate(&self, auth: Auth, address: IpAddr) -> ControlReply {
        let address = accounts::household(address);
        let result = match auth {
            Auth::Token(token) => self.resume(token),
            // A ticket is checked by the node it is for, before the control plane is asked.
            Auth::Ticket(_) => Err((Refusal::Unauthorized, "that ticket is not for this server".into())),
            Auth::SignIn { name, password } => self.sign_in(&name, &password, address, "wrong name or password"),
            Auth::Register { name, password } => self.register_account(name, &password, address),
            Auth::Provisional => self.provisional(address),
            Auth::Enter { name, password } => {
                let known = self.lock().accounts.accounts.contains_key(&name.to_ascii_lowercase());
                if known {
                    let wrong = format!("wrong password for {name}. New here? That name is taken: pick another");
                    self.sign_in(&name, &password, address, &wrong)
                } else {
                    self.register_account(name, &password, address)
                }
            }
        };
        match result {
            Ok(signed_in) => ControlReply::SignedIn(signed_in),
            Err((kind, reason)) => ControlReply::Refused { kind, reason },
        }
    }

    fn resume(&self, token: String) -> Result<SignedIn, (Refusal, String)> {
        let hash = token_hash(&token);
        let now = unix_now();
        let mut core = self.lock();
        let core = &mut *core;
        let unauthorized = |why: &str| Err((Refusal::Unauthorized, why.to_string()));
        let Some((account, used)) = core.accounts.sessions.get(&hash).copied() else {
            return unauthorized("your session has expired: sign in again");
        };
        if now.saturating_sub(used) >= SESSION_IDLE.as_secs() {
            core.accounts.sessions.remove(&hash);
            let _ = write(&mut core.db, |tx| store::delete_session(tx, &hash));
            return unauthorized("your session has expired: sign in again");
        }
        if write(&mut core.db, |tx| store::insert_session(tx, &hash, account, now)).is_ok() {
            core.accounts.sessions.insert(hash, (account, now));
        }
        match core.accounts.by_id(account) {
            Some(a) => Ok(SignedIn {
                id: a.id,
                name: a.name.clone(),
                token: Secret(token),
                admin: a.admin,
                provisional: a.provisional(),
                characters: core.accounts.kept(a, |id| core.dir.home(id)),
            }),
            None => unauthorized("that account no longer exists"),
        }
    }

    /// Hash a password (`work`) in its turn: [`MOST_HASHING`] may wait for theirs.
    fn in_turn<T>(&self, work: impl FnOnce() -> T) -> Result<T, (Refusal, String)> {
        let Ok(_place) = self.hashing.try_acquire() else {
            return Err((Refusal::Full, "the server is busy: try again in a moment".into()));
        };
        let _turn = tokio::runtime::Handle::current().block_on(self.turns.acquire()).expect("never closed");
        Ok(work())
    }

    /// Check `password` against the account `name`, answering `wrong` if it does not match. Much may
    /// have changed once it is hashed, so everything that depends on it is asked again then.
    fn sign_in(&self, name: &str, password: &str, address: IpAddr, wrong: &str) -> Result<SignedIn, (Refusal, String)> {
        let key = name.to_ascii_lowercase();
        let throttled = || Err((Refusal::Unauthorized, "too many wrong passwords: wait a few minutes".to_string()));
        let stored = {
            let mut core = self.lock();
            if core.accounts.throttled(&key, address) {
                return throttled();
            }
            core.accounts.accounts.get(&key).map(|a| (a.id, a.password.clone()))
        };
        // A name nobody can have is not kept to count by: it may be of any length.
        let counted = stored.is_some() || check_name(name).is_ok();
        // A provisional account has no password: nothing signs it in but its token.
        let (id, phc) = stored.filter(|(_, phc)| !phc.is_empty()).unwrap_or_else(|| (0, self.dummy_hash.clone()));
        let right = self.in_turn(|| verify(password, &phc))? && id != 0;
        let mut core = self.lock();
        // However many were asked about at once, no more are told of than may be wrong.
        if core.accounts.throttled(&key, address) {
            return throttled();
        }
        // The account it was right for, if that still has it: a reset gives its number to another.
        if right && core.accounts.by_id(id).is_some_and(|a| a.password == phc) {
            return start_session(&mut core, id);
        }
        if counted {
            core.accounts.note(format!("name:{key}"));
        }
        core.accounts.note(format!("address:{address}"));
        Err((Refusal::Unauthorized, wrong.to_string()))
    }

    /// Create the account `name`, then sign it in.
    fn register_account(&self, name: String, password: &str, address: IpAddr) -> Result<SignedIn, (Refusal, String)> {
        check_name(&name).map_err(|e| (Refusal::BadName, e))?;
        check_password(password).map_err(|e| (Refusal::BadName, e))?;
        let registrations = format!("register:{address}");
        let throttled = |core: &mut Core| match core.accounts.over(&registrations, accounts::REGISTRATIONS) {
            true => Err((Refusal::Unauthorized, "too many new accounts from your address: try again later".to_string())),
            false => Ok(()),
        };
        throttled(&mut self.lock())?;
        let phc = self.in_turn(|| hash(password))?.map_err(|e| (Refusal::Unauthorized, e))?;
        let mut core = self.lock();
        let core = &mut *core;
        // Others from there may have registered meanwhile.
        throttled(core)?;
        if core.accounts.accounts.contains_key(&name.to_ascii_lowercase()) {
            return Err((Refusal::BadName, format!("the name `{name}` is taken")));
        }
        let id = core.accounts.next_account;
        let row = AccountRow {
            id,
            name: name.clone(),
            password: phc,
            created: unix_now(),
            admin: false,
            claim: Epoch(0),
            playing: None,
        };
        let saved = write(&mut core.db, |tx| {
            store::insert_account(tx, &row)?;
            store::set_counter(tx, "next_account", id + 1)
        });
        if let Err(e) = saved {
            eprintln!("integra-control: cannot save accounts: {e}");
            return Err((Refusal::Unauthorized, "the server could not save your account".into()));
        }
        core.accounts.next_account = id + 1;
        core.accounts.insert(account_of(row));
        core.accounts.note(registrations);
        println!("integra-control: account `{name}` registered as #{id}");
        start_session(core, id)
    }

    /// Make a provisional account and its one character, both named as the game makes up a
    /// newcomer (`Hosting::newcomer`: a seed tried after another while the name is taken), then
    /// sign it in. Throttled per address as registering is.
    fn provisional(&self, address: IpAddr) -> Result<SignedIn, (Refusal, String)> {
        let registrations = format!("register:{address}");
        let mut core = self.lock();
        let core = &mut *core;
        if core.accounts.over(&registrations, accounts::REGISTRATIONS) {
            return Err((Refusal::Unauthorized, "too many new accounts from your address: try again later".into()));
        }
        let start = name_hash(&integra_cluster::key::token());
        let mut made = None;
        for k in 0..NEWCOMER_TRIES {
            let Some((name, profile)) = G::newcomer(start.wrapping_add(k)) else {
                return Err((Refusal::Unauthorized, format!("`{}` takes no provisional accounts", G::NAME)));
            };
            if check_name(&name).is_ok() && core.accounts.free(&name, None, None) {
                made = Some((name, profile));
                break;
            }
        }
        let Some((name, profile)) = made else {
            return Err((Refusal::Unauthorized, "no name is free for a newcomer now: try again".into()));
        };
        if let Err(why) = G::check_profile(&profile) {
            eprintln!("integra-control: the game made up a newcomer's profile it refuses: {why}");
            return Err((Refusal::Unauthorized, "the server could not make you a character".into()));
        }
        let (id, character, created) = (core.accounts.next_account, core.accounts.next_character, unix_now());
        let account = AccountRow {
            id,
            name: name.clone(),
            password: String::new(),
            created,
            admin: false,
            claim: Epoch(0),
            playing: None,
        };
        let row = CharacterRow {
            id: character,
            account: id,
            name: name.clone(),
            created,
            played: 0,
            profile,
            record: Record::NONE,
            written: (Epoch(0), 0),
            region: 0,
        };
        let saved = write(&mut core.db, |tx| {
            store::insert_account(tx, &account)?;
            store::insert_character(tx, &row)?;
            store::set_counter(tx, "next_account", id + 1)?;
            store::set_counter(tx, "next_character", character + 1)
        });
        if let Err(e) = saved {
            eprintln!("integra-control: cannot save accounts: {e}");
            return Err((Refusal::Unauthorized, "the server could not save your account".into()));
        }
        core.accounts.next_account = id + 1;
        core.accounts.next_character = character + 1;
        core.accounts.insert(account_of(account));
        core.accounts.add_character(
            id,
            Character {
                id: character,
                name: name.clone(),
                created,
                played: 0,
                profile,
                record: Record::NONE,
                written: (Epoch(0), 0),
                region: 0,
            },
        );
        core.accounts.note(registrations);
        println!("integra-control: provisional account `{name}` made as #{id}, its character #{character}");
        start_session(core, id)
    }

    /// Secure the provisional `account`: it signs in as `name` with `password` from now on, and
    /// its character goes by `name` (see [`ControlRequest::Secure`]).
    fn secure(&self, account: &str, name: String, password: &str) -> ControlReply {
        if let Err(why) = check_name(&name).and_then(|()| check_password(password)) {
            return ControlReply::Error(why);
        }
        let phc = match self.in_turn(|| hash(password)) {
            Ok(Ok(phc)) => phc,
            Ok(Err(why)) | Err((_, why)) => return ControlReply::Error(why),
        };
        let mut core = self.lock();
        let core = &mut *core;
        let key = account.to_ascii_lowercase();
        let Some(owner) = core.accounts.accounts.get(&key) else {
            return ControlReply::Error("that account no longer exists".into());
        };
        if !owner.provisional() {
            return ControlReply::Error("this account has a password already".into());
        }
        let (id, character) = (owner.id, owner.characters.first().copied());
        if !core.accounts.free(&name, Some(id), character) {
            return ControlReply::Error(format!("the name `{name}` is taken: pick another"));
        }
        let saved = write(&mut core.db, |tx| {
            store::secure_account(tx, id, &name, &phc)?;
            character.map_or(Ok(()), |c| store::rename_character(tx, c, &name))
        });
        if let Err(e) = saved {
            return unsaved(e);
        }
        let mut owner = core.accounts.accounts.remove(&key).expect("found above");
        let old = std::mem::replace(&mut owner.name, name.clone());
        owner.password = phc;
        core.accounts.insert(owner);
        if let Some(c) = character.and_then(|c| core.accounts.characters.get_mut(&c)) {
            c.name = name.clone();
        }
        println!("integra-control: provisional account `{old}` (#{id}) is secured as `{name}`");
        ControlReply::Secured { account: name.clone(), name }
    }

    /// Every [`EXPIRY_EVERY`], forget the failures too old to count, let go of every session
    /// unused for [`SESSION_IDLE`], and delete every provisional account nobody has signed in with
    /// or played for [`PROVISIONAL_IDLE`] (one in play, held by a match or founding a place waits):
    /// its character is forgotten in every place, so its home and seat are free again.
    fn expire(&self, core: &mut Core, now: Instant) {
        if now.saturating_duration_since(core.expired) < EXPIRY_EVERY {
            return;
        }
        core.expired = now;
        core.accounts.forget_attempts(now);
        Self::expire_sessions(core, unix_now().saturating_sub(SESSION_IDLE.as_secs()));
        Self::expire_before(core, unix_now().saturating_sub(PROVISIONAL_IDLE.as_secs()));
    }

    /// Let go of every session last used before `before` (Unix seconds).
    fn expire_sessions(core: &mut Core, before: u64) {
        let unused: Vec<[u8; 32]> =
            core.accounts.sessions.iter().filter(|(_, (_, used))| *used < before).map(|(hash, _)| *hash).collect();
        if unused.is_empty() {
            return;
        }
        let saved = write(&mut core.db, |tx| unused.iter().try_for_each(|hash| store::delete_session(tx, hash)));
        if let Err(e) = saved {
            eprintln!("integra-control: cannot delete unused sessions: {e}");
            return;
        }
        for hash in unused {
            core.accounts.sessions.remove(&hash);
        }
    }

    /// Delete every provisional account last of use before `before` (Unix seconds): see
    /// [`Shared::expire`].
    fn expire_before(core: &mut Core, before: u64) {
        let busy = |dir: &Directory, id: u64| {
            dir.held(id).is_some()
                || dir.parts.values().any(|p| p.founding.as_ref().is_some_and(|f| f.founder.identity == id))
        };
        let idle: Vec<(u64, String, Vec<u64>)> = core
            .accounts
            .idle(before)
            .into_iter()
            .filter(|a| !a.characters.iter().any(|&c| busy(&core.dir, c)))
            .map(|a| (a.id, a.name.clone(), a.characters.clone()))
            .collect();
        if idle.is_empty() {
            return;
        }
        let saved = write(&mut core.db, |tx| idle.iter().try_for_each(|(id, ..)| store::delete_account(tx, *id)));
        if let Err(e) = saved {
            eprintln!("integra-control: cannot delete idle provisional accounts: {e}");
            return;
        }
        let gone: HashSet<u64> = idle.iter().map(|(id, ..)| *id).collect();
        core.accounts.sessions.retain(|_, (account, _)| !gone.contains(account));
        for (id, name, characters) in idle {
            for &character in &characters {
                core.accounts.remove_character(character);
            }
            if let Some(key) = core.accounts.keys.remove(&id) {
                core.accounts.accounts.remove(&key);
            }
            for character in characters {
                core.dir.push_all(&ControlPush::Forget { identity: character });
            }
            println!("integra-control: provisional account `{name}` (#{id}) left unplayed: deleted, its character forgotten");
        }
    }

    fn create(&self, account: &str, name: String, profile: Profile, record: Record) -> ControlReply {
        if let Err(why) = check_name(&name) {
            return ControlReply::Error(why);
        }
        let max = self.config.max_characters;
        let mut core = self.lock();
        let core = &mut *core;
        let taken = core.accounts.characters.values().any(|c| c.name.eq_ignore_ascii_case(&name));
        let Some(owner) = core.accounts.accounts.get(&account.to_ascii_lowercase()) else {
            return ControlReply::Error("that account no longer exists".into());
        };
        if owner.provisional() {
            return ControlReply::Error("keep this character first (a name and a password): then make another".into());
        }
        if owner.characters.len() >= max + usize::from(integra_kernel::fault!("control.one_character_past_max")) {
            return ControlReply::Error(format!(
                "an account keeps at most {max} characters: delete one to make another"
            ));
        }
        if taken {
            return ControlReply::Error(format!("a character called `{name}` exists already: pick another name"));
        }
        let (owner_id, owner_name) = (owner.id, owner.name.clone());
        let id = core.accounts.next_character;
        let row = CharacterRow {
            id,
            account: owner_id,
            name: name.clone(),
            created: unix_now(),
            played: 0,
            profile,
            record: record.clone(),
            written: (Epoch(0), 0),
            region: 0,
        };
        let saved = write(&mut core.db, |tx| {
            store::insert_character(tx, &row)?;
            store::set_counter(tx, "next_character", id + 1)
        });
        if let Err(e) = saved {
            eprintln!("integra-control: cannot save accounts: {e}");
            return ControlReply::Error("the server could not save your character".into());
        }
        core.accounts.next_character = id + 1;
        let created = row.created;
        core.accounts.add_character(
            owner_id,
            Character {
                id,
                name: name.clone(),
                created,
                played: 0,
                profile,
                record: record.clone(),
                written: (Epoch(0), 0),
                region: 0,
            },
        );
        println!("integra-control: `{owner_name}` made character `{name}` (#{id})");
        ControlReply::Character(integra_cluster::Kept {
            id,
            name,
            profile,
            record,
            created,
            played: 0,
            home: None,
        })
    }

    /// Delete `account`'s character `id` for good: refused while it is in play, a match holds a
    /// place for it, or it is founding a place; else every node forgets it.
    fn delete(&self, account: &str, id: u64) -> ControlReply {
        let mut core = self.lock();
        let core = &mut *core;
        let Some(owner) = core.accounts.accounts.get(&account.to_ascii_lowercase()) else {
            return ControlReply::Error("that account no longer exists".into());
        };
        if !owner.characters.contains(&id) {
            return ControlReply::Error("that character no longer exists".into());
        }
        let (owner_name, playing) = (owner.name.clone(), owner.playing);
        let name = core.accounts.characters[&id].name.clone();
        if playing == Some(id) {
            return ControlReply::Error(format!("{name} is in play now: switch to another character first"));
        }
        if core.dir.held(id).is_some() {
            return ControlReply::Error(format!("{name} is still in a battle: wait for it to end"));
        }
        if core.dir.parts.values().any(|p| p.founding.as_ref().is_some_and(|f| f.founder.identity == id)) {
            return ControlReply::Error(format!("{name} is founding a place now"));
        }
        if let Err(e) = write(&mut core.db, |tx| store::delete_character(tx, id)) {
            eprintln!("integra-control: cannot save accounts: {e}");
            return ControlReply::Error("the server could not delete your character".into());
        }
        core.accounts.remove_character(id);
        core.dir.push_all(&ControlPush::Forget { identity: id });
        println!("integra-control: `{owner_name}` deleted character `{name}` (#{id}), forgotten in every place");
        ControlReply::Ok
    }

    /// Keep each record that is newer than the kept one, with the profile the rules changed with
    /// it (one the game accepts), all in one transaction.
    fn records(&self, writes: Vec<integra_cluster::RecordWrite>) {
        let mut core = self.lock();
        let core = &mut *core;
        let mut newest: std::collections::BTreeMap<u64, (Record, (Epoch, u64))> = Default::default();
        let mut profiles: std::collections::BTreeMap<u64, Profile> = Default::default();
        for write in writes {
            let Some(character) = core.accounts.characters.get(&write.identity) else { continue };
            if write.record.0.len() > Record::MAX_LEN {
                if core.accounts.refused.insert(write.identity) {
                    eprintln!(
                        "integra-control: a record of {} bytes for character #{} (at most {} are kept): the previous one stays",
                        write.record.0.len(),
                        write.identity,
                        Record::MAX_LEN
                    );
                }
                continue;
            }
            let order = (write.claim, write.seq);
            let kept = newest.get(&write.identity).map_or(character.written, |(_, order)| *order);
            if order > kept || (integra_kernel::fault!("control.older_claim_record_kept") && order.1 > kept.1) {
                match write.profile.map(|p| (G::check_profile(&p), p)) {
                    Some((Ok(()), profile)) => drop(profiles.insert(write.identity, profile)),
                    Some((Err(why), _)) => eprintln!("integra-control: character #{}: a profile refused: {why}", write.identity),
                    None => {}
                }
                newest.insert(write.identity, (write.record, order));
            }
        }
        if newest.is_empty() {
            return;
        }
        let saved = write(&mut core.db, |tx| {
            newest.iter().try_for_each(|(id, (record, order))| store::set_record(tx, *id, record, *order))?;
            profiles.iter().try_for_each(|(id, profile)| store::set_profile(tx, *id, profile))
        });
        if let Err(e) = saved {
            eprintln!("integra-control: cannot keep {} records: {e}", newest.len());
            return;
        }
        for (id, (record, order)) in newest {
            let character = core.accounts.characters.get_mut(&id).expect("found above");
            (character.record, character.written) = (record, order);
            if let Some(profile) = profiles.get(&id) {
                character.profile = *profile;
            }
        }
    }

    // ---- play ----

    fn claim(&self, from: NodeId, account: &str, character: u64, origin: Origin) -> ControlReply {
        let now = Instant::now();
        let mut core = self.lock();
        let core = &mut *core;
        let region = self.region_for(core, origin, Some(from));
        let Some(owner) = core.accounts.accounts.get(&account.to_ascii_lowercase()) else {
            return ControlReply::Error("that account no longer exists".into());
        };
        if !owner.characters.contains(&character) {
            return ControlReply::Error("that character is not this account's".into());
        }
        let (owner_id, owner_name) = (owner.id, owner.name.clone());
        let older = owner.playing.map(|_| (owner.claim, owner.claim_node));
        let claim = core.epoch();
        let (next_epoch, played) = (core.next_epoch, unix_now());
        let saved = write(&mut core.db, |tx| {
            store::set_claim(tx, owner_id, claim, Some(character))?;
            store::set_played(tx, character, played, region)?;
            store::set_counter(tx, "next_epoch", next_epoch)
        });
        if let Err(e) = saved {
            return unsaved(e);
        }
        let owner = core.accounts.by_id_mut(owner_id).expect("found above");
        (owner.claim, owner.playing, owner.claim_node) = (claim, Some(character), Some(from));
        let kept = core.accounts.characters.get_mut(&character).expect("the account's");
        (kept.played, kept.region) = (played, region);
        let record = kept.record.clone();
        // Where it lives may be in the wrong region now.
        let homes: Vec<String> = core.dir.homes.get(&character).into_iter().flatten().cloned().collect();
        for home in homes {
            Self::note_drift(core, &home, now);
        }
        if let Some((older, node)) = older {
            let kick = ControlPush::Kick { account: owner_name, claim: older };
            match node.filter(|n| core.dir.nodes.contains_key(n)) {
                Some(node) => core.dir.push(node, kick),
                // Played on a node not known since a restart: whichever has it ends it.
                None => core.dir.push_all(&kick),
            }
        }
        ControlReply::Claimed(Claimed { claim, record })
    }

    fn release(&self, account: &str, claim: Epoch) {
        let mut core = self.lock();
        let core = &mut *core;
        let Some(owner) = core.accounts.accounts.get(&account.to_ascii_lowercase()) else { return };
        if (owner.claim != claim && !integra_kernel::fault!("control.release_any_claim")) || owner.playing.is_none() {
            return;
        }
        let id = owner.id;
        if let Err(e) = write(&mut core.db, |tx| store::set_claim(tx, id, claim, None)) {
            eprintln!("integra-control: cannot release a claim: {e}");
            return;
        }
        let owner = core.accounts.by_id_mut(id).expect("found above");
        (owner.playing, owner.claim_node) = (None, None);
    }

    // ---- operators ----

    /// Start the whole game over: every node lets its partitions go and erases them, the accounts
    /// are erased but the admin's login (the seed admin's, else the operator's, if an admin; none
    /// kept otherwise: a standalone server starting over by itself, `integra-server`), every place
    /// founded and every name used is forgotten, and the game's own partitions are given to nodes
    /// again under new epochs.
    fn reset(&self, operator: &str, args: &str) -> ControlReply {
        let args: Value = serde_json::from_str(args).unwrap_or(Value::Null);
        if args["confirm"].as_str() != Some("RESET") {
            return ControlReply::Error("Type RESET in confirm to erase all worlds and accounts".into());
        }
        let admin = self.config.seed_admin.as_deref().unwrap_or(operator);
        let now = Instant::now();
        let mut core = self.lock();
        let core = &mut *core;
        let row = core
            .accounts
            .accounts
            .get(&admin.to_ascii_lowercase())
            .filter(|a| a.admin)
            .map(|kept| admin_row(kept.name.clone(), kept.password.clone()));
        if let Err(e) = write(&mut core.db, |tx| store::reset(tx, row.as_ref())) {
            return unsaved(e);
        }
        let attempts = std::mem::take(&mut core.accounts.attempts);
        let next_account = if row.is_some() { 2 } else { 1 };
        core.accounts = Accounts { next_account, next_character: 1, attempts, ..Accounts::default() };
        let admin = row.map(|row| {
            let name = row.name.clone();
            core.accounts.insert(account_of(row));
            name
        });
        core.dir.push_all(&ControlPush::Reset);
        let names: Vec<String> = core.dir.parts.keys().cloned().collect();
        for name in names {
            match core.dir.parts[&name].kind {
                Kind::Game => {
                    core.dir.set_homes(&name, Vec::new());
                    let part = core.dir.parts.get_mut(&name).expect("listed above");
                    *part = Part::new(Kind::Game, part.level.clone(), part.seed, part.region, part.order, now);
                }
                _ => {
                    core.dir.remove(&name);
                }
            }
        }
        core.dir.used.clear();
        self.assign(core, now);
        match &admin {
            Some(admin) => println!(
                "integra-control: game reset by `{operator}`; re-seeded admin `{admin}` (same login, fresh character)"
            ),
            None => println!("integra-control: game reset by `{operator}`; no admin to keep, every account erased"),
        }
        let message = match admin {
            Some(_) => "Reload and sign in with the same admin login. Create a new character.",
            None => "Reload and make a new account.",
        };
        ControlReply::Json(json!({ "restarting": true, "admin": admin, "message": message }).to_string())
    }
}

/// Hand out a session token for account `id`.
fn start_session(core: &mut Core, id: u64) -> Result<SignedIn, (Refusal, String)> {
    let token = integra_cluster::key::token();
    let hash = token_hash(&token);
    let now = unix_now();
    if let Err(e) = write(&mut core.db, |tx| store::insert_session(tx, &hash, id, now)) {
        eprintln!("integra-control: cannot save a session: {e}");
        return Err((Refusal::Unauthorized, "the server could not sign you in".into()));
    }
    core.accounts.sessions.insert(hash, (id, now));
    let account =
        core.accounts.by_id(id).ok_or((Refusal::Unauthorized, "that account no longer exists".to_string()))?;
    Ok(SignedIn {
        id,
        name: account.name.clone(),
        token: Secret(token),
        admin: account.admin,
        provisional: account.provisional(),
        characters: core.accounts.kept(account, |c| core.dir.home(c)),
    })
}

/// Node `node` is gone: its link dropped, its durable partitions wait for another node, its
/// instances and the places it was founding are forgotten.
fn lose(core: &mut Core, node: NodeId, now: Instant) {
    core.dir.nodes.remove(&node);
    let names: Vec<String> =
        core.dir.parts.iter().filter(|(_, p)| p.node == Some(node)).map(|(name, _)| name.clone()).collect();
    let mut moved = Vec::new();
    for name in names {
        let part = core.dir.parts.get_mut(&name).expect("listed above");
        if part.durable() {
            (part.node, part.hosted, part.waiting) = (None, false, now);
            // Lost mid-move: it is in its new region all the same, and still moving should the
            // node come back with it.
            if let Some(region) = part.moving {
                (part.region, part.drift) = (region, None);
                moved.push((name, region));
            }
        } else {
            core.dir.remove(&name);
        }
    }
    if !moved.is_empty()
        && let Err(e) = write(&mut core.db, |tx| moved.iter().try_for_each(|(name, region)| store::set_region(tx, name, *region)))
    {
        eprintln!("integra-control: cannot keep moved partitions' regions: {e}");
    }
    for account in core.accounts.accounts.values_mut().filter(|a| a.claim_node == Some(node)) {
        account.claim_node = None;
    }
}
