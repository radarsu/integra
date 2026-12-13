//! What the control plane keeps on disk: one SQLite database (WAL, `synchronous=FULL`), written in
//! a transaction before any answer that depends on it goes out.
//!
//! - `meta`: the format of this database ([`FORMAT`]), the game it is for, and the counters that
//!   never go back: the next account id, the next character id, the next [`Epoch`].
//! - `accounts`: name (and its lowercase key), Argon2id PHC string (empty: a provisional account),
//!   when made, admin flag, and the account's newest claim to play (its epoch, and the character it plays while it is in play).
//! - `characters`: per account, its name (and key), when made and last played, profile, newest
//!   record and the `(claim, seq)` that wrote it.
//! - `sessions`: a hash of each session token (never the token) and when it was last used.
//! - `partitions`: every durable partition (the game's own and every place founded for good), with
//!   its level, seed, region, newest lease epoch and its order of hosting.
//! - `names`: every name a place was ever founded under (never founded over again).
//!
//! A database of another format or game is [`Incompatible`](crate::OpenError::Incompatible): there
//! is no migration, the game starts over.

use std::path::Path;

use integra_cluster::Epoch;
use integra_kernel::{Profile, Record};
use rusqlite::{Connection, OptionalExtension, Transaction, params};

/// The layout of the database. A database of another is not read: the game starts over.
pub(crate) const FORMAT: i64 = 2;

const SCHEMA: &str = "
CREATE TABLE meta (key TEXT PRIMARY KEY, value ANY) STRICT;
CREATE TABLE accounts (
    id INTEGER PRIMARY KEY,
    key TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    password TEXT NOT NULL,
    created INTEGER NOT NULL,
    admin INTEGER NOT NULL,
    claim INTEGER NOT NULL,
    playing INTEGER NOT NULL
) STRICT;
CREATE TABLE characters (
    id INTEGER PRIMARY KEY,
    account INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    key TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    created INTEGER NOT NULL,
    played INTEGER NOT NULL,
    profile BLOB NOT NULL,
    record BLOB NOT NULL,
    claim INTEGER NOT NULL,
    seq INTEGER NOT NULL,
    region INTEGER NOT NULL
) STRICT;
CREATE TABLE sessions (
    hash BLOB PRIMARY KEY,
    account INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    used INTEGER NOT NULL
) STRICT;
CREATE TABLE partitions (
    name TEXT PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('game', 'founded')),
    level TEXT NOT NULL,
    seed INTEGER NOT NULL,
    region INTEGER NOT NULL,
    epoch INTEGER NOT NULL,
    ord INTEGER NOT NULL
) STRICT;
CREATE TABLE names (name TEXT PRIMARY KEY) STRICT;
";

/// Open (or make) the database at `path`, or one in memory with `None`.
pub(crate) fn connect(path: Option<&Path>) -> rusqlite::Result<Connection> {
    let connection = match path {
        Some(path) => {
            if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
                std::fs::create_dir_all(dir).map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
            }
            Connection::open(path)?
        }
        None => Connection::open_in_memory()?,
    };
    connection.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get::<_, String>(0))?;
    connection.pragma_update(None, "synchronous", "FULL")?;
    connection.pragma_update(None, "foreign_keys", "ON")?;
    Ok(connection)
}

/// What the database is: one of ours of this format for `game`, an empty one, or something else
/// (why not ours).
pub(crate) enum Found {
    Ours,
    Empty,
    Other(String),
}

pub(crate) fn identify(connection: &Connection, game: &str) -> rusqlite::Result<Found> {
    let tables: i64 =
        connection.query_row("SELECT count(*) FROM sqlite_schema WHERE type = 'table'", [], |r| r.get(0))?;
    if tables == 0 {
        return Ok(Found::Empty);
    }
    let has_meta: i64 =
        connection
            .query_row("SELECT count(*) FROM sqlite_schema WHERE type = 'table' AND name = 'meta'", [], |r| r.get(0))?;
    if has_meta == 0 {
        return Ok(Found::Other("it is not a control plane's database".into()));
    }
    let meta = |key: &str| {
        connection
            .query_row("SELECT value FROM meta WHERE key = ?1", params![key], |r| r.get::<_, rusqlite::types::Value>(0))
            .optional()
    };
    let format = meta("format")?;
    if format != Some(rusqlite::types::Value::Integer(FORMAT)) {
        return Ok(Found::Other(format!("its format is {format:?}, this build's {FORMAT}")));
    }
    let stored = meta("game")?;
    if stored != Some(rusqlite::types::Value::Text(game.to_string())) {
        return Ok(Found::Other(format!("it is for game {stored:?}, not `{game}`")));
    }
    Ok(Found::Ours)
}

/// Lay out an empty database for `game`.
pub(crate) fn create(connection: &mut Connection, game: &str) -> rusqlite::Result<()> {
    let tx = connection.transaction()?;
    tx.execute_batch(SCHEMA)?;
    tx.execute("INSERT INTO meta (key, value) VALUES ('format', ?1)", params![FORMAT])?;
    tx.execute("INSERT INTO meta (key, value) VALUES ('game', ?1)", params![game])?;
    for counter in ["next_account", "next_character", "next_epoch"] {
        tx.execute("INSERT INTO meta (key, value) VALUES (?1, 1)", params![counter])?;
    }
    tx.commit()
}

pub(crate) fn counter(connection: &Connection, key: &str) -> rusqlite::Result<u64> {
    connection
        .query_row("SELECT value FROM meta WHERE key = ?1", params![key], |r| r.get::<_, i64>(0))
        .map(|v| v as u64)
}

pub(crate) fn set_counter(tx: &Transaction<'_>, key: &str, value: u64) -> rusqlite::Result<()> {
    tx.execute("UPDATE meta SET value = ?2 WHERE key = ?1", params![key, value as i64]).map(drop)
}

// ---- rows as read ----

pub(crate) struct AccountRow {
    pub id: u64,
    pub name: String,
    pub password: String,
    pub created: u64,
    pub admin: bool,
    pub claim: Epoch,
    /// The character the newest claim plays, while it is in play.
    pub playing: Option<u64>,
}

pub(crate) struct CharacterRow {
    pub id: u64,
    pub account: u64,
    pub name: String,
    pub created: u64,
    pub played: u64,
    pub profile: Profile,
    pub record: Record,
    pub written: (Epoch, u64),
    /// The region it last played from (0: never played).
    pub region: u16,
}

pub(crate) struct PartitionRow {
    pub name: String,
    pub founded: bool,
    pub level: String,
    pub seed: u64,
    pub region: u16,
    pub epoch: Epoch,
    pub order: u64,
}

pub(crate) fn accounts(connection: &Connection) -> rusqlite::Result<Vec<AccountRow>> {
    let mut statement =
        connection.prepare("SELECT id, name, password, created, admin, claim, playing FROM accounts ORDER BY id")?;
    let rows = statement.query_map([], |r| {
        Ok(AccountRow {
            id: r.get::<_, i64>(0)? as u64,
            name: r.get(1)?,
            password: r.get(2)?,
            created: r.get::<_, i64>(3)? as u64,
            admin: r.get(4)?,
            claim: Epoch(r.get::<_, i64>(5)? as u64),
            playing: Some(r.get::<_, i64>(6)? as u64).filter(|&c| c != 0),
        })
    })?;
    rows.collect()
}

/// Every character, or why one cannot be read by this build (a profile of the wrong size).
pub(crate) fn characters(connection: &Connection) -> rusqlite::Result<Result<Vec<CharacterRow>, String>> {
    let mut statement = connection.prepare(
        "SELECT id, account, name, created, played, profile, record, claim, seq, region FROM characters ORDER BY id",
    )?;
    let rows = statement.query_map([], |r| {
        let profile: Vec<u8> = r.get(5)?;
        Ok((
            profile,
            CharacterRow {
                id: r.get::<_, i64>(0)? as u64,
                account: r.get::<_, i64>(1)? as u64,
                name: r.get(2)?,
                created: r.get::<_, i64>(3)? as u64,
                played: r.get::<_, i64>(4)? as u64,
                profile: Profile::NONE,
                record: Record(r.get(6)?),
                written: (Epoch(r.get::<_, i64>(7)? as u64), r.get::<_, i64>(8)? as u64),
                region: r.get::<_, i64>(9)? as u16,
            },
        ))
    })?;
    let mut characters = Vec::new();
    for row in rows {
        let (bytes, mut character) = row?;
        let Ok(profile) = <[u8; Profile::LEN]>::try_from(bytes.as_slice()) else {
            return Ok(Err(format!("character `{}`: a profile of {} bytes", character.name, bytes.len())));
        };
        character.profile = Profile(profile);
        characters.push(character);
    }
    Ok(Ok(characters))
}

pub(crate) fn sessions(connection: &Connection) -> rusqlite::Result<Vec<([u8; 32], u64, u64)>> {
    let mut statement = connection.prepare("SELECT hash, account, used FROM sessions")?;
    let rows = statement.query_map([], |r| {
        let hash: Vec<u8> = r.get(0)?;
        Ok((hash, r.get::<_, i64>(1)? as u64, r.get::<_, i64>(2)? as u64))
    })?;
    let mut sessions = Vec::new();
    for row in rows {
        let (hash, account, used) = row?;
        // A hash of another length is no token this build hands out: forgotten.
        if let Ok(hash) = <[u8; 32]>::try_from(hash.as_slice()) {
            sessions.push((hash, account, used));
        }
    }
    Ok(sessions)
}

pub(crate) fn partitions(connection: &Connection) -> rusqlite::Result<Vec<PartitionRow>> {
    let mut statement =
        connection.prepare("SELECT name, kind, level, seed, region, epoch, ord FROM partitions ORDER BY ord")?;
    let rows = statement.query_map([], |r| {
        Ok(PartitionRow {
            name: r.get(0)?,
            founded: r.get::<_, String>(1)? == "founded",
            level: r.get(2)?,
            seed: r.get::<_, i64>(3)? as u64,
            region: r.get::<_, i64>(4)? as u16,
            epoch: Epoch(r.get::<_, i64>(5)? as u64),
            order: r.get::<_, i64>(6)? as u64,
        })
    })?;
    rows.collect()
}

pub(crate) fn names(connection: &Connection) -> rusqlite::Result<Vec<String>> {
    let mut statement = connection.prepare("SELECT name FROM names")?;
    let rows = statement.query_map([], |r| r.get(0))?;
    rows.collect()
}

// ---- writes ----

pub(crate) fn insert_account(tx: &Transaction<'_>, row: &AccountRow) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT INTO accounts (id, key, name, password, created, admin, claim, playing) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            row.id as i64,
            row.name.to_ascii_lowercase(),
            row.name,
            row.password,
            row.created as i64,
            row.admin,
            row.claim.0 as i64,
            row.playing.unwrap_or(0) as i64
        ],
    )
    .map(drop)
}

pub(crate) fn set_admin(tx: &Transaction<'_>, account: u64) -> rusqlite::Result<()> {
    tx.execute("UPDATE accounts SET admin = 1 WHERE id = ?1", params![account as i64]).map(drop)
}

pub(crate) fn update_seed_admin(tx: &Transaction<'_>, account: u64, password: &str) -> rusqlite::Result<()> {
    tx.execute("UPDATE accounts SET admin = 1, password = ?2 WHERE id = ?1", params![account as i64, password])
        .map(drop)
}

pub(crate) fn set_claim(
    tx: &Transaction<'_>,
    account: u64,
    claim: Epoch,
    playing: Option<u64>,
) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE accounts SET claim = ?2, playing = ?3 WHERE id = ?1",
        params![account as i64, claim.0 as i64, playing.unwrap_or(0) as i64],
    )
    .map(drop)
}

pub(crate) fn insert_character(tx: &Transaction<'_>, row: &CharacterRow) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT INTO characters (id, account, key, name, created, played, profile, record, claim, seq, region) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            row.id as i64,
            row.account as i64,
            row.name.to_ascii_lowercase(),
            row.name,
            row.created as i64,
            row.played as i64,
            row.profile.0.as_slice(),
            row.record.0,
            row.written.0.0 as i64,
            row.written.1 as i64,
            row.region as i64
        ],
    )
    .map(drop)
}

/// Account `id` is called `name` and signs in with `password` (a PHC string) from now on.
pub(crate) fn secure_account(tx: &Transaction<'_>, id: u64, name: &str, password: &str) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE accounts SET key = ?2, name = ?3, password = ?4 WHERE id = ?1",
        params![id as i64, name.to_ascii_lowercase(), name, password],
    )
    .map(drop)
}

/// Account `id` is gone, with its characters and sessions.
pub(crate) fn delete_account(tx: &Transaction<'_>, id: u64) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM accounts WHERE id = ?1", params![id as i64]).map(drop)
}

/// Character `id` is called `name` from now on.
pub(crate) fn rename_character(tx: &Transaction<'_>, id: u64, name: &str) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE characters SET key = ?2, name = ?3 WHERE id = ?1",
        params![id as i64, name.to_ascii_lowercase(), name],
    )
    .map(drop)
}

/// Character `id` has `profile` from now on (the rules changed it).
pub(crate) fn set_profile(tx: &Transaction<'_>, id: u64, profile: &Profile) -> rusqlite::Result<()> {
    tx.execute("UPDATE characters SET profile = ?2 WHERE id = ?1", params![id as i64, profile.0.as_slice()]).map(drop)
}

pub(crate) fn delete_character(tx: &Transaction<'_>, id: u64) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM characters WHERE id = ?1", params![id as i64]).map(drop)
}

/// Character `id` entered play now, from `region`.
pub(crate) fn set_played(tx: &Transaction<'_>, id: u64, played: u64, region: u16) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE characters SET played = ?2, region = ?3 WHERE id = ?1",
        params![id as i64, played as i64, region as i64],
    )
    .map(drop)
}

pub(crate) fn set_record(
    tx: &Transaction<'_>,
    id: u64,
    record: &Record,
    written: (Epoch, u64),
) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE characters SET record = ?2, claim = ?3, seq = ?4 WHERE id = ?1",
        params![id as i64, record.0, written.0.0 as i64, written.1 as i64],
    )
    .map(drop)
}

pub(crate) fn insert_session(tx: &Transaction<'_>, hash: &[u8; 32], account: u64, used: u64) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT OR REPLACE INTO sessions (hash, account, used) VALUES (?1, ?2, ?3)",
        params![hash.as_slice(), account as i64, used as i64],
    )
    .map(drop)
}

pub(crate) fn delete_session(tx: &Transaction<'_>, hash: &[u8; 32]) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM sessions WHERE hash = ?1", params![hash.as_slice()]).map(drop)
}

pub(crate) fn delete_sessions_before(tx: &Transaction<'_>, used: u64) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM sessions WHERE used < ?1", params![used as i64]).map(drop)
}

pub(crate) fn upsert_partition(tx: &Transaction<'_>, row: &PartitionRow) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT OR REPLACE INTO partitions (name, kind, level, seed, region, epoch, ord) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            row.name,
            if row.founded { "founded" } else { "game" },
            row.level,
            row.seed as i64,
            row.region as i64,
            row.epoch.0 as i64,
            row.order as i64
        ],
    )
    .map(drop)
}

pub(crate) fn delete_partition(tx: &Transaction<'_>, name: &str) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM partitions WHERE name = ?1", params![name]).map(drop)
}

pub(crate) fn set_region(tx: &Transaction<'_>, name: &str, region: u16) -> rusqlite::Result<()> {
    tx.execute("UPDATE partitions SET region = ?2 WHERE name = ?1", params![name, region as i64]).map(drop)
}

pub(crate) fn set_epoch(tx: &Transaction<'_>, name: &str, epoch: Epoch) -> rusqlite::Result<()> {
    tx.execute("UPDATE partitions SET epoch = ?2 WHERE name = ?1", params![name, epoch.0 as i64]).map(drop)
}

pub(crate) fn insert_name(tx: &Transaction<'_>, name: &str) -> rusqlite::Result<()> {
    tx.execute("INSERT OR IGNORE INTO names (name) VALUES (?1)", params![name]).map(drop)
}

/// Erase everything but the account `keep` (made account 1, with no characters, no claim and no
/// session) and the game's partitions; every counter starts over, but the epoch's.
pub(crate) fn reset(tx: &Transaction<'_>, keep: Option<&AccountRow>) -> rusqlite::Result<()> {
    tx.execute_batch(
        "DELETE FROM sessions; DELETE FROM characters; DELETE FROM accounts; DELETE FROM names; \
         DELETE FROM partitions WHERE kind = 'founded';",
    )?;
    if let Some(admin) = keep {
        insert_account(tx, admin)?;
    }
    set_counter(tx, "next_account", if keep.is_some() { 2 } else { 1 })?;
    set_counter(tx, "next_character", 1)
}

/// The login (name and PHC string) of admin `name` in the database at `path`, if it can be read
/// at all: what starting over keeps of a database this build cannot otherwise read.
pub(crate) fn admin_login(path: &Path, name: &str) -> Option<(String, String)> {
    let connection = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    connection
        .query_row(
            "SELECT name, password FROM accounts WHERE key = ?1 AND admin = 1",
            params![name.to_ascii_lowercase()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok()
}
