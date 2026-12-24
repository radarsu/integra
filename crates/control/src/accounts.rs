//! Accounts and their characters, as the control plane keeps them in memory (the database holds
//! the same, written first), and what checking a password takes.
//!
//! - An account is a name and a password, and a number: a stable id, given out in order and never
//!   reused, which is what an account is known by. Passwords are stored as Argon2id hashes (the PHC
//!   string, salt included); nothing stores or logs a password.
//! - Signing in (or registering) hands out a random 256-bit session token, which the client keeps
//!   and sends instead of the password next time, to any node. Only a hash of each token is kept
//!   (with when it was last used), so tokens survive restarts and a copy of the database signs
//!   nobody in; a token unused for [`SESSION_IDLE`] expires.
//! - Guessing is throttled, fleet-wide and in memory: a name gets [`NAME_FAILURES`] wrong
//!   passwords per [`FAILURE_WINDOW`], an address [`ADDRESS_FAILURES`], and an address may
//!   register [`REGISTRATIONS`] accounts per [`REGISTRATION_WINDOW`]. Once they are used up nothing
//!   is told of any password, right or wrong, however many were asked about at once. An address is
//!   a household's: of IPv6, its first 64 bits. Unknown names cost as much time as wrong
//!   passwords, so they reveal nothing.
//! - `Enter` signs in when the name has an account and creates the account otherwise.
//! - A **provisional** account (`Provisional`) has no password: it is made on the spot with a
//!   name and one character the game makes up (`Hosting::newcomer`), and only its session token
//!   signs it in, until its player secures it with a name and a password of their own (`Secure`,
//!   its character renamed with it). It makes no other character meanwhile. One nobody has
//!   played for [`PROVISIONAL_IDLE`] is deleted, its character forgotten in every place.
//! - An account may be an **admin**, set only by the operator (`grant_admin`, `seed_admin`).
//! - An account plays as one of its **characters** at a time (up to `max_characters`). A
//!   character has a name of its own (unique among characters regardless of case) and an id of
//!   its own, given out in order and never reused: the identity the game knows it by. It keeps a
//!   **profile**, picked when it is made, and a **record**, which the rules rewrite: a record is
//!   kept only when the `(claim, seq)` it was written under is newer than the kept one's.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::net::{IpAddr, Ipv6Addr};
use std::time::{Duration, Instant};

use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use argon2::{Algorithm, Argon2, Params, Version};
use integra_cluster::{Epoch, Kept, NodeId};
use integra_kernel::{Profile, Record};

/// A session token unused this long expires.
pub const SESSION_IDLE: Duration = Duration::from_secs(30 * 24 * 3600);
/// Wrong passwords allowed per name, and per address, in each [`FAILURE_WINDOW`].
pub const NAME_FAILURES: usize = 5;
pub const ADDRESS_FAILURES: usize = 20;
pub const FAILURE_WINDOW: Duration = Duration::from_secs(10 * 60);
/// Accounts one address may create per [`REGISTRATION_WINDOW`] (provisional ones too).
pub const REGISTRATIONS: usize = 20;
pub const REGISTRATION_WINDOW: Duration = Duration::from_secs(3600);
/// How many names and addresses are counted at most. Each costs whoever makes it a password hashed
/// or an account made, so there are never so many; if there are, nobody new is let through.
pub const MOST_COUNTED: usize = 1_000_000;
/// A provisional account nobody has signed in with or played for this long is deleted.
pub const PROVISIONAL_IDLE: Duration = Duration::from_secs(7 * 24 * 3600);
/// How often the control plane looks for sessions and provisional accounts left idle that long.
pub const EXPIRY_EVERY: Duration = Duration::from_secs(60);

pub(crate) struct Account {
    pub id: u64,
    pub name: String,
    /// Argon2id PHC string; empty for a provisional account, which has none.
    pub password: String,
    /// When it was made (Unix seconds).
    pub created: u64,
    pub admin: bool,
    /// Its characters' ids, in the order they were made.
    pub characters: Vec<u64>,
    /// Its newest claim to play, the character it plays while it is in play, and on which node
    /// (not kept: unknown after a restart, when an older claim is ended on every node).
    pub claim: Epoch,
    pub playing: Option<u64>,
    pub claim_node: Option<NodeId>,
}

pub(crate) struct Character {
    pub id: u64,
    pub name: String,
    pub created: u64,
    pub played: u64,
    pub profile: Profile,
    pub record: Record,
    /// The `(claim, seq)` the kept record was written under.
    pub written: (Epoch, u64),
    /// The region it last played from ([`Origin`](integra_kernel::Origin) of its claim; 0: never
    /// played): what the place it lives in follows.
    pub region: u16,
}

#[derive(Default)]
pub(crate) struct Accounts {
    pub next_account: u64,
    pub next_character: u64,
    /// By lowercase name.
    pub accounts: BTreeMap<String, Account>,
    /// Lowercase name by account id.
    pub keys: HashMap<u64, String>,
    pub characters: BTreeMap<u64, Character>,
    /// The id of the account each character is of ([`Accounts::add_character`] keeps it).
    pub owners: HashMap<u64, u64>,
    /// By token hash: the account id and when last used (Unix seconds).
    pub sessions: HashMap<[u8; 32], (u64, u64)>,
    /// Recent failures (or registrations), by throttle key ([`MOST_COUNTED`] at most).
    pub attempts: HashMap<String, VecDeque<Instant>>,
    /// Characters a record too long to keep was reported for (logged once each).
    pub refused: HashSet<u64>,
}

impl Account {
    /// It has no password yet: only its session token signs it in.
    pub fn provisional(&self) -> bool {
        self.password.is_empty()
    }
}

impl Accounts {
    pub fn by_id(&self, id: u64) -> Option<&Account> {
        self.keys.get(&id).and_then(|key| self.accounts.get(key))
    }

    pub fn by_id_mut(&mut self, id: u64) -> Option<&mut Account> {
        self.keys.get(&id).and_then(|key| self.accounts.get_mut(key))
    }

    pub fn insert(&mut self, account: Account) {
        let key = account.name.to_ascii_lowercase();
        self.keys.insert(account.id, key.clone());
        self.accounts.insert(key, account);
    }

    /// Keep `character` as account `owner`'s newest; false when there is no such account.
    pub fn add_character(&mut self, owner: u64, character: Character) -> bool {
        let Some(account) = self.by_id_mut(owner) else { return false };
        account.characters.push(character.id);
        self.owners.insert(character.id, owner);
        self.characters.insert(character.id, character);
        true
    }

    /// Let character `id` go, from its account too (if that is still kept).
    pub fn remove_character(&mut self, id: u64) {
        self.characters.remove(&id);
        if let Some(owner) = self.owners.remove(&id)
            && let Some(account) = self.by_id_mut(owner)
        {
            account.characters.retain(|&c| c != id);
        }
    }

    /// The account character `id` is of.
    pub fn owner(&self, id: u64) -> Option<&Account> {
        self.by_id(*self.owners.get(&id)?)
    }

    /// Whether `name` is free for account `id` (none: a new one) and its character `character`
    /// (none: a new one): no other account, and no other character, is called that.
    pub fn free(&self, name: &str, id: Option<u64>, character: Option<u64>) -> bool {
        let account = self.accounts.get(&name.to_ascii_lowercase()).is_none_or(|a| Some(a.id) == id);
        account && !self.characters.values().any(|c| Some(c.id) != character && c.name.eq_ignore_ascii_case(name))
    }

    /// The provisional accounts nobody plays that were last of use (made, signed in with, or
    /// played) before `before`.
    pub fn idle(&self, before: u64) -> Vec<&Account> {
        let signed: HashSet<u64> =
            self.sessions.values().filter(|(_, used)| *used >= before).map(|(account, _)| *account).collect();
        let played = |id: &u64| self.characters.get(id).is_some_and(|c| c.played >= before);
        self.accounts
            .values()
            .filter(|a| a.provisional() && a.playing.is_none() && a.created < before)
            .filter(|a| !signed.contains(&a.id) && !a.characters.iter().any(played))
            .collect()
    }

    /// `account`'s characters as they stand, the one that entered play last first (then the
    /// newest), each with its home as `home` says.
    pub fn kept(&self, account: &Account, home: impl Fn(u64) -> Option<String>) -> Vec<Kept> {
        let mut kept: Vec<Kept> = account
            .characters
            .iter()
            .filter_map(|id| self.characters.get(id))
            .map(|c| Kept {
                id: c.id,
                name: c.name.clone(),
                profile: c.profile,
                record: c.record.clone(),
                created: c.created,
                played: c.played,
                home: home(c.id),
            })
            .collect();
        kept.sort_by_key(|c| std::cmp::Reverse((c.played, c.created, c.id)));
        kept
    }

    /// Whether this name or address has failed too often lately.
    pub fn throttled(&mut self, name: &str, address: IpAddr) -> bool {
        !integra_kernel::fault!("control.sign_in_not_throttled")
            && (self.over(&format!("name:{name}"), NAME_FAILURES)
                || self.over(&format!("address:{address}"), ADDRESS_FAILURES))
    }

    /// Whether `key` was noted at least `most` times lately ([`window`]).
    pub fn over(&mut self, key: &str, most: usize) -> bool {
        let now = Instant::now();
        let counted = self.attempts.len();
        let Some(times) = self.attempts.get_mut(key) else { return counted >= MOST_COUNTED };
        while times.front().is_some_and(|&t| now - t > window(key)) {
            times.pop_front();
        }
        times.len() >= most
    }

    pub fn note(&mut self, key: String) {
        self.attempts.entry(key).or_default().push_back(Instant::now());
    }

    /// Forget who has done nothing lately.
    pub fn forget_attempts(&mut self, now: Instant) {
        let lately = |key: &str, t: &Instant| now.saturating_duration_since(*t) <= window(key);
        self.attempts.retain(|key, times| times.back().is_some_and(|t| lately(key, t)));
    }
}

/// How long what is noted under a throttle key counts.
fn window(key: &str) -> Duration {
    if key.starts_with("register:") { REGISTRATION_WINDOW } else { FAILURE_WINDOW }
}

/// Who an address is to a throttle and to a count of connections: an IPv4 address (one written as IPv6 too), and all of what one
/// household is given of IPv6, its first 64 bits.
pub fn household(address: IpAddr) -> IpAddr {
    match address.to_canonical() {
        IpAddr::V6(ip) => IpAddr::V6(Ipv6Addr::from_bits(ip.to_bits() >> 64 << 64)),
        v4 => v4,
    }
}

pub(crate) fn hash(password: &str) -> Result<String, String> {
    Argon2::default().hash_password(password.as_bytes()).map(|h| h.to_string()).map_err(|e| e.to_string())
}

pub(crate) fn verify(password: &str, phc: &str) -> bool {
    PasswordHash::new(phc).is_ok_and(|parsed| Argon2::default().verify_password(password.as_bytes(), &parsed).is_ok())
}

/// What is kept of a session token: a hash of it. The token is 256 random bits, so the cheapest
/// Argon2 settings hide it as well as any; it is never compared to anything a person picked.
pub(crate) fn token_hash(token: &str) -> [u8; 32] {
    let params = Params::new(Params::MIN_M_COST, 1, 1, Some(32)).expect("valid Argon2 parameters");
    let mut out = [0u8; 32];
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(token.as_bytes(), b"integra session token", &mut out)
        .expect("a token hashes");
    out
}
