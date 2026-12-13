//! Chains of event names, most particular first ([`Chain`]), and what one comes to in a bank
//! ([`Resolved`], [`Bank::resolve`](crate::Bank::resolve)).
//!
//! A game names many of its events from what is happening: a shot's flight is its skill's own
//! (`shot.<skill>.fly`), else its shooter's kind's, else its element's; a step is its surface's
//! (`step.<surface>`), else a plain one. Building those names as text every frame, for every shot
//! in the air and every foot that strikes, and looking each up, is work a frame need not do: the
//! same chain comes to the same event until the bank's events change. So a chain is given as its
//! names' parts ([`Chain::or`]: borrowed, joined with `.`, nothing allocated), and the bank works
//! out what it comes to once ([`Bank::resolve`](crate::Bank::resolve)), keeping it by the chain's
//! hash until an event is added or taken out.
//!
//! What a chain comes to is the first name the data has (an event of no layers too: silent on
//! purpose, it stops the chain), or, should a name before it be one the game is still waiting for
//! (a file of its events not added yet), that it waits ([`Resolved::Pending`]): nothing plainer
//! stands in for an event on its way.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};


use crate::bank::EventId;

/// Event names to try, most particular first, each a few parts joined by `.` (see the [module
/// docs](self)). At most [`Chain::NAMES`] names of [`Chain::PARTS`] parts in all; a name of no
/// parts is left out.
#[derive(Clone, Copy, Debug)]
pub struct Chain<'a> {
    parts: [&'a str; Chain::PARTS],
    /// Where each name's parts end in `parts`.
    ends: [u8; Chain::NAMES],
    names: usize,
}

impl Default for Chain<'_> {
    fn default() -> Self {
        Chain::new()
    }
}

impl<'a> Chain<'a> {
    /// The most names a chain holds.
    pub const NAMES: usize = 8;
    /// The most parts all its names hold together.
    pub const PARTS: usize = 32;

    /// A chain of no names (it comes to nothing).
    pub const fn new() -> Self {
        Chain { parts: [""; Chain::PARTS], ends: [0; Chain::NAMES], names: 0 }
    }

    /// A chain of one name, of `parts`.
    pub fn of(parts: &[&'a str]) -> Self {
        Chain::new().or(parts)
    }

    /// This chain, then the name of `parts` (tried after every name before it).
    pub fn or(mut self, parts: &[&'a str]) -> Self {
        self.push(parts);
        self
    }

    /// The name of `parts` tried after every name before it. None of parts: nothing. Panics past
    /// [`Chain::NAMES`] names or [`Chain::PARTS`] parts.
    pub fn push(&mut self, parts: &[&'a str]) {
        if parts.is_empty() {
            return;
        }
        let start = self.end(self.names);
        assert!(self.names < Chain::NAMES && start + parts.len() <= Chain::PARTS, "a chain holds at most {} names of {} parts", Chain::NAMES, Chain::PARTS);
        self.parts[start..start + parts.len()].copy_from_slice(parts);
        self.ends[self.names] = (start + parts.len()) as u8;
        self.names += 1;
    }

    /// How many names it holds.
    pub fn len(&self) -> usize {
        self.names
    }

    pub fn is_empty(&self) -> bool {
        self.names == 0
    }

    /// The parts of name `i`.
    pub fn name(&self, i: usize) -> &[&'a str] {
        &self.parts[self.end(i)..self.ends[i] as usize]
    }

    /// Name `i`, joined, into `out` (cleared first).
    pub fn write(&self, i: usize, out: &mut String) {
        out.clear();
        for (k, part) in self.name(i).iter().enumerate() {
            if k > 0 {
                out.push('.');
            }
            out.push_str(part);
        }
    }

    /// Where the parts of the names before name `i` end.
    fn end(&self, i: usize) -> usize {
        if i == 0 { 0 } else { self.ends[i - 1] as usize }
    }

    /// Its names joined and laid end to end, each ended by a byte no name holds (what it is kept
    /// by), handed to `f` a piece at a time until `f` says stop (false). Whether it went through.
    fn pieces(&self, mut f: impl FnMut(&[u8]) -> bool) -> bool {
        let mut start = 0;
        for &end in &self.ends[..self.names] {
            let end = end as usize;
            for (k, part) in self.parts[start..end].iter().enumerate() {
                if (k > 0 && !f(b".")) || !f(part.as_bytes()) {
                    return false;
                }
            }
            if !f(b"\xff") {
                return false;
            }
            start = end;
        }
        true
    }

    /// A hash of its parts, eight bytes at a time (a name's parts are short: a word or two each).
    /// The same names cut into other parts hash otherwise: kept twice, they come to the same.
    fn hash(&self) -> u64 {
        const K: u64 = 0x9E37_79B9_7F4A_7C15;
        let mix = |h: u64, word: u64| (h.rotate_left(26) ^ word).wrapping_mul(K);
        let mut h = 0u64;
        let mut start = 0;
        for &end in &self.ends[..self.names] {
            let end = end as usize;
            for part in &self.parts[start..end] {
                let (words, rest) = part.as_bytes().as_chunks::<8>();
                for &word in words {
                    h = mix(h, u64::from_le_bytes(word));
                }
                let mut tail = [0u8; 8];
                tail[..rest.len()].copy_from_slice(rest);
                h = mix(h, u64::from_le_bytes(tail) ^ ((part.len() as u64) << 56));
            }
            h = mix(h, u64::MAX);
            start = end;
        }
        h ^ (h >> 31)
    }

    /// Its pieces ([`Chain::pieces`]) as one text.
    fn text(&self) -> Box<[u8]> {
        let mut text = Vec::new();
        self.pieces(|bytes| {
            text.extend_from_slice(bytes);
            true
        });
        text.into()
    }

    /// Whether it is the chain `text` was laid down from ([`Chain::text`]).
    fn is(&self, text: &[u8]) -> bool {
        let mut rest = text;
        self.pieces(|bytes| match rest.strip_prefix(bytes) {
            Some(after) => {
                rest = after;
                true
            }
            None => false,
        }) && rest.is_empty()
    }
}

/// What a [`Chain`] comes to in a bank (see the [module docs](self)).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resolved {
    /// The first of its names the data has: that event, and which of the chain's names it is.
    Named(EventId, usize),
    /// A name before any the data has is one the game is waiting for: nothing plays, and nothing
    /// plainer stands in for it.
    Pending,
    /// The data has none of its names.
    Unnamed,
}

impl Resolved {
    /// The event it came to, if any.
    pub fn event(self) -> Option<EventId> {
        match self {
            Resolved::Named(id, _) => Some(id),
            Resolved::Pending | Resolved::Unnamed => None,
        }
    }

    /// Which of the chain's names it came to, if it came to one the data has.
    pub fn name(self) -> Option<usize> {
        match self {
            Resolved::Named(_, name) => Some(name),
            Resolved::Pending | Resolved::Unnamed => None,
        }
    }

    /// Whether the chain stopped at one of its names: one the data has, or one waited for.
    pub fn stopped(self) -> bool {
        self != Resolved::Unnamed
    }

    /// This, or what `plainer` comes to where it named nothing (one waited for stays waited for).
    pub fn or_else(self, plainer: impl FnOnce() -> Resolved) -> Resolved {
        if self.stopped() { self } else { plainer() }
    }
}

/// The most chains a bank keeps what they came to: past it, it starts again (a game meets that
/// many only by naming events from unbounded text).
pub(crate) const KEPT: usize = 4096;

/// What chains came to, by their hash ([`Chain::hash`]), each with the chain it was for (its text:
/// two chains of one hash are told apart by it).
#[derive(Clone, Debug, Default)]
pub(crate) struct Kept(RefCell<HashMap<u64, Came, BuildHasherDefault<Hashed>>>);

/// What a chain came to, and its text ([`Chain::text`]).
type Came = (Box<[u8]>, Resolved);

impl Kept {
    /// What `chain` came to, worked out by `work` the first time (and again once forgotten).
    pub(crate) fn of(&self, chain: &Chain<'_>, work: impl FnOnce() -> Resolved) -> Resolved {
        let hash = chain.hash();
        if let Some((text, resolved)) = self.0.borrow().get(&hash)
            && chain.is(text)
        {
            return *resolved;
        }
        let resolved = work();
        let mut kept = self.0.borrow_mut();
        if kept.len() >= KEPT {
            kept.clear();
        }
        kept.insert(hash, (chain.text(), resolved));
        resolved
    }

    /// Forget every chain (the bank's events changed).
    pub(crate) fn forget(&self) {
        self.0.borrow_mut().clear();
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.0.borrow().len()
    }
}

/// A hasher for keys that are hashes already: the key as it is.
#[derive(Default)]
pub(crate) struct Hashed(u64);

impl Hasher for Hashed {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 << 8) | b as u64;
        }
    }

    fn write_u64(&mut self, n: u64) {
        self.0 = n;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A chain's names are its parts joined, empty ones left out; two chains are one only if every
    /// name is.
    #[test]
    fn a_chain_is_its_names_joined_and_kept_by_them() {
        let skill = String::from("great-fireball");
        let chain = Chain::of(&["shot", &skill, "fly"]).or(&[]).or(&["shot", "fire", "fly"]);
        assert_eq!(chain.len(), 2);
        let mut name = String::new();
        chain.write(1, &mut name);
        assert_eq!(name, "shot.fire.fly");
        let text = chain.text();
        assert!(chain.is(&text));
        // The same names however cut are the same chain; other names are another.
        assert!(Chain::of(&["shot.great-fireball", "fly"]).or(&["shot", "fire", "fly"]).is(&text));
        assert!(!Chain::of(&["shot", "great-fireball", "fly"]).is(&text));
        assert_ne!(Chain::of(&["a", "b"]).hash(), Chain::of(&["a"]).or(&["b"]).hash());
    }

    /// What a chain came to is worked out once, until forgotten.
    #[test]
    fn what_a_chain_came_to_is_worked_out_once() {
        let kept = Kept::default();
        let chain = Chain::of(&["step", "grass"]).or(&["step", "soil"]);
        assert_eq!(kept.of(&chain, || Resolved::Named(EventId(3), 0)), Resolved::Named(EventId(3), 0));
        assert_eq!(kept.of(&chain, || panic!("kept")), Resolved::Named(EventId(3), 0));
        kept.forget();
        assert_eq!(kept.of(&chain, || Resolved::Pending), Resolved::Pending);
        assert_eq!(kept.len(), 1);
    }

    #[test]
    #[should_panic(expected = "a chain holds at most")]
    fn a_chain_holds_so_many_names() {
        let mut chain = Chain::new();
        for _ in 0..=Chain::NAMES {
            chain.push(&["x"]);
        }
    }
}
