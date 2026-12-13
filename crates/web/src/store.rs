//! A store of answers kept between visits: bytes the client made once and would otherwise make
//! again on every visit (a map's start, a town's lit chunks), each under a key naming exactly what
//! it is the answer to, so a later visit hands it back instead of making it again.
//!
//! **What a key names.** An answer is a pure function of what it answers and of the program that
//! made it: the same question asked of another build (other code, other data) may answer
//! otherwise. So a key is a strong hash ([`key`]: 128 bits of xxh3) of the build's identity
//! (what the caller says identifies its code and data, bit for bit) and the question's own bytes:
//! an answer made by another build can never be handed back.
//!
//! **What is kept.** At most [`cap`]'s bytes ([`CAP`], or less where the browser grants the
//! origin little), as whole entries. To make room for a new one, the entries of other builds go
//! first, which no lookup of this build can hit, then this build's least recently used
//! ([`Index::room`]). Every hit counts as a use.
//!
//! **Where.** In a browser, IndexedDB (`Store`): it holds binary values as they are (no
//! `Response` to wrap them in, as the Cache API would want), it reads and writes off the page's
//! thread, it is there in every browser and in workers, and the small records of what is kept
//! (each entry's build, size and last use) sit beside the answers in the same database, written
//! in the same transaction, so the [`Index`] the store keeps in memory is read back whole when it
//! opens. Another tab of the same page may evict what this one holds: a record without its
//! answer is a miss, never an error.
//!
//! **When it fails** (no IndexedDB, a private window, the origin's quota spent, a database
//! another tab holds on an older version), the caller hears why once and does without: a store is
//! only ever a shortcut. The index, the key and the policy are plain Rust, the same everywhere
//! and tested natively; a headless client keeps no store.

use std::collections::BTreeMap;

/// The most a store keeps, bytes: room for the answers of every place a player goes in a while,
/// far under what a browser grants an origin.
pub const CAP: u64 = 256 << 20;

/// The share of the origin's quota (`navigator.storage.estimate()`) a store keeps at most:
/// what the browser grants an origin is shared by everything it stores, and a browser that
/// grants little should not have it all taken by answers that can be made again.
pub const QUOTA_SHARE: f64 = 0.25;

/// What a store keeps at most, bytes, for an origin granted `quota` bytes (if the browser
/// says): [`CAP`], or [`QUOTA_SHARE`] of the quota if that is less.
pub fn cap(quota: Option<f64>) -> u64 {
    match quota.filter(|q| q.is_finite() && *q >= 0.0) {
        Some(quota) => CAP.min((quota * QUOTA_SHARE) as u64),
        None => CAP,
    }
}

/// The key the answer to `question` (its bytes) is kept under by the build `build`: 128 bits of
/// xxh3 over both, as hex. The build is length-prefixed, so no two (build, question) pairs hash
/// the same bytes.
pub fn key(build: &str, question: &[u8]) -> String {
    let mut hash = xxhash_rust::xxh3::Xxh3::new();
    hash.update(&(build.len() as u64).to_le_bytes());
    hash.update(build.as_bytes());
    hash.update(question);
    format!("{:032x}", hash.digest128())
}

/// What a store records of an entry beside its answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Kept {
    /// The identity of the build that made it.
    pub build: String,
    /// The answer's size.
    pub bytes: u64,
    /// When it was last made or handed back (ms since the epoch).
    pub used: f64,
}

/// What a store holds, by key: what it decides what to keep by.
#[derive(Clone, Debug, Default)]
pub struct Index {
    kept: BTreeMap<String, Kept>,
    total: u64,
}

impl Index {
    pub fn new(kept: impl IntoIterator<Item = (String, Kept)>) -> Index {
        let mut index = Index::default();
        for (key, entry) in kept {
            index.insert(key, entry);
        }
        index
    }

    /// Whether an answer is kept under `key`.
    pub fn holds(&self, key: &str) -> bool {
        self.kept.contains_key(key)
    }

    /// The bytes of every answer kept.
    pub fn total(&self) -> u64 {
        self.total
    }

    /// The entry under `key`, if one is kept.
    pub fn get(&self, key: &str) -> Option<&Kept> {
        self.kept.get(key)
    }

    /// Keep `entry` under `key`, in place of any kept there.
    pub fn insert(&mut self, key: String, entry: Kept) {
        self.total += entry.bytes;
        if let Some(was) = self.kept.insert(key, entry) {
            self.total -= was.bytes;
        }
    }

    /// The entry under `key` was used `now`.
    pub fn touch(&mut self, key: &str, now: f64) {
        if let Some(entry) = self.kept.get_mut(key) {
            entry.used = entry.used.max(now);
        }
    }

    pub fn remove(&mut self, key: &str) {
        if let Some(was) = self.kept.remove(key) {
            self.total -= was.bytes;
        }
    }

    /// The entries to drop, in order, so that `incoming` bytes more fit in `cap` beside what
    /// stays: the other builds' first (no lookup of `build` hits them), then `build`'s least
    /// recently used. None when `incoming` alone is more than `cap`: it is not kept at all.
    pub fn room(&self, build: &str, cap: u64, incoming: u64) -> Option<Vec<String>> {
        if incoming > cap {
            return None;
        }
        let mut order: Vec<(&String, &Kept)> = self.kept.iter().collect();
        order.sort_by(|(ka, a), (kb, b)| {
            (a.build == build).cmp(&(b.build == build)).then(a.used.total_cmp(&b.used)).then(ka.cmp(kb))
        });
        let mut total = self.total;
        let mut dropped = Vec::new();
        for (key, entry) in order {
            if total + incoming <= cap {
                break;
            }
            total -= entry.bytes;
            dropped.push(key.clone());
        }
        Some(dropped)
    }
}

#[cfg(target_arch = "wasm32")]
pub use browser::Store;

#[cfg(target_arch = "wasm32")]
mod browser {
    use std::cell::RefCell;

    use js_sys::{Promise, Reflect, Uint8Array};
    use wasm_bindgen::prelude::Closure;
    use wasm_bindgen::{JsCast, JsValue};
    use wasm_bindgen_futures::JsFuture;
    use web_sys::{
        IdbDatabase, IdbObjectStoreParameters, IdbOpenDbRequest, IdbRequest, IdbTransaction, IdbTransactionMode,
    };

    use super::{Index, Kept, cap};

    /// The database's schema: bumped (and its stores made again) when what it holds changes.
    const VERSION: u32 = 1;
    /// The answers, each its bytes under its key.
    const ANSWERS: &str = "answers";
    /// What is kept of each answer (`{ key, build, bytes, used }`, by `key`).
    const KEPT: &str = "kept";

    /// A store of answers in IndexedDB (see the module's docs), for the build `build`.
    pub struct Store {
        db: IdbDatabase,
        build: String,
        cap: u64,
        index: RefCell<Index>,
    }

    /// Why something failed, as the browser said.
    fn why(error: JsValue) -> String {
        Reflect::get(&error, &"message".into()).ok().and_then(|m| m.as_string()).unwrap_or_else(|| format!("{error:?}"))
    }

    /// What `request` answered, once it has.
    async fn answered(request: &IdbRequest) -> Result<JsValue, String> {
        let settled = Promise::new(&mut |resolve, reject| {
            request.set_onsuccess(Some(&resolve));
            request.set_onerror(Some(&reject));
        });
        let outcome = JsFuture::from(settled).await;
        request.set_onsuccess(None);
        request.set_onerror(None);
        if outcome.is_err() {
            let error = request.error().ok().flatten();
            return Err(error.map_or_else(|| "the request failed".to_owned(), |e| e.message()));
        }
        request.result().map_err(why)
    }

    /// `transaction` done: everything it wrote is kept.
    async fn committed(transaction: &IdbTransaction) -> Result<(), String> {
        let settled = Promise::new(&mut |resolve, reject| {
            transaction.set_oncomplete(Some(&resolve));
            transaction.set_onerror(Some(&reject));
            transaction.set_onabort(Some(&reject));
        });
        JsFuture::from(settled)
            .await
            .map(drop)
            .map_err(|_| transaction.error().map_or_else(|| "the transaction was aborted".to_owned(), |e| e.message()))
    }

    fn now() -> f64 {
        js_sys::Date::now()
    }

    impl Store {
        /// Open the store `name` of this origin for the build `build`, reading what it holds.
        pub async fn open(name: &str, build: String) -> Result<Store, String> {
            let window = web_sys::window().ok_or("no window")?;
            let factory = window.indexed_db().map_err(why)?.ok_or("no IndexedDB")?;
            let request: IdbOpenDbRequest = factory.open_with_u32(name, VERSION).map_err(why)?;
            let upgrading = request.clone();
            let upgrade = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                let Ok(db) = upgrading.result().and_then(|db| db.dyn_into::<IdbDatabase>().map_err(JsValue::from))
                else {
                    return;
                };
                // What an older schema held is dropped whole: an answer is made again at need.
                let stores = db.object_store_names();
                for store in (0..stores.length()).filter_map(|i| stores.item(i)) {
                    let _ = db.delete_object_store(&store);
                }
                let _ = db.create_object_store(ANSWERS);
                let parameters = IdbObjectStoreParameters::new();
                parameters.set_key_path(&"key".into());
                let _ = db.create_object_store_with_optional_parameters(KEPT, &parameters);
            });
            request.set_onupgradeneeded(Some(upgrade.as_ref().unchecked_ref()));
            // Blocked (another tab holds an older schema open and will not let go): done without.
            let settled = Promise::new(&mut |resolve, reject| {
                request.set_onsuccess(Some(&resolve));
                request.set_onerror(Some(&reject));
                request.set_onblocked(Some(&reject));
            });
            let outcome = JsFuture::from(settled).await;
            request.set_onupgradeneeded(None);
            request.set_onblocked(None);
            request.set_onsuccess(None);
            request.set_onerror(None);
            drop(upgrade);
            if outcome.is_err() {
                let error = request.error().ok().flatten();
                return Err(error.map_or_else(|| "blocked by another tab".to_owned(), |e| e.message()));
            }
            let db: IdbDatabase = request.result().map_err(why)?.dyn_into().map_err(why)?;
            // Another tab opening a newer schema waits for this one to let go.
            let closing = db.clone();
            let version_change = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| closing.close());
            db.set_onversionchange(Some(version_change.as_ref().unchecked_ref()));
            version_change.forget();

            let transaction = db.transaction_with_str(KEPT).map_err(why)?;
            let all = transaction.object_store(KEPT).map_err(why)?.get_all().map_err(why)?;
            let records: js_sys::Array = answered(&all).await?.dyn_into().map_err(why)?;
            let field = |record: &JsValue, name: &str| Reflect::get(record, &name.into()).ok();
            let index = Index::new(records.iter().filter_map(|record| {
                let key = field(&record, "key")?.as_string()?;
                let build = field(&record, "build")?.as_string()?;
                let bytes = field(&record, "bytes")?.as_f64()? as u64;
                let used = field(&record, "used")?.as_f64()?;
                Some((key, Kept { build, bytes, used }))
            }));
            let quota = match Reflect::get(&window.navigator(), &"storage".into()) {
                Ok(storage) if !storage.is_undefined() => {
                    let manager: web_sys::StorageManager = storage.unchecked_into();
                    match manager.estimate() {
                        Ok(estimate) => JsFuture::from(estimate)
                            .await
                            .ok()
                            .and_then(|e| Reflect::get(&e, &"quota".into()).ok())
                            .and_then(|q| q.as_f64()),
                        Err(_) => None,
                    }
                }
                _ => None,
            };
            Ok(Store { db, build, cap: cap(quota), index: RefCell::new(index) })
        }

        /// Whether an answer is kept under `key` (as far as this page knows).
        pub fn holds(&self, key: &str) -> bool {
            self.index.borrow().holds(key)
        }

        /// The answer kept under `key`, if there is one; counted as used.
        pub async fn get(&self, key: &str) -> Result<Option<Vec<u8>>, String> {
            if !self.holds(key) {
                return Ok(None);
            }
            let transaction = self.db.transaction_with_str(ANSWERS).map_err(why)?;
            let request = transaction.object_store(ANSWERS).map_err(why)?.get(&key.into()).map_err(why)?;
            let found = answered(&request).await?;
            if found.is_undefined() {
                // Evicted by another tab of this page.
                self.index.borrow_mut().remove(key);
                return Ok(None);
            }
            let bytes = Uint8Array::new(&found).to_vec();
            let used = now();
            let kept = {
                let mut index = self.index.borrow_mut();
                index.touch(key, used);
                index.get(key).cloned()
            };
            if let Some(kept) = kept {
                let transaction =
                    self.db.transaction_with_str_and_mode(KEPT, IdbTransactionMode::Readwrite).map_err(why)?;
                transaction.object_store(KEPT).map_err(why)?.put(&record(key, &kept)).map_err(why)?;
                committed(&transaction).await?;
            }
            Ok(Some(bytes))
        }

        /// Keep `bytes` as the answer under `key` (unless one is kept there already), dropping
        /// what has to go to make room for it ([`Index::room`]). Too big to keep at all, it is
        /// not. The bytes are the page's as they are (an answer a worker moved over, say): they
        /// are never copied into the client's memory to be kept.
        pub async fn put(&self, key: &str, bytes: &Uint8Array) -> Result<(), String> {
            let kept = Kept { build: self.build.clone(), bytes: bytes.length() as u64, used: now() };
            // The index changes before the database does, so a second answer kept while this one
            // is written makes room beside it, not in its place.
            let dropped = {
                let mut index = self.index.borrow_mut();
                if index.holds(key) {
                    return Ok(());
                }
                let Some(dropped) = index.room(&self.build, self.cap, kept.bytes) else { return Ok(()) };
                for key in &dropped {
                    index.remove(key);
                }
                index.insert(key.to_owned(), kept.clone());
                dropped
            };
            let names = js_sys::Array::of2(&ANSWERS.into(), &KEPT.into());
            let transaction =
                self.db.transaction_with_str_sequence_and_mode(&names, IdbTransactionMode::Readwrite).map_err(why)?;
            let answers = transaction.object_store(ANSWERS).map_err(why)?;
            let records = transaction.object_store(KEPT).map_err(why)?;
            for gone in &dropped {
                answers.delete(&gone.into()).map_err(why)?;
                records.delete(&gone.into()).map_err(why)?;
            }
            answers.put_with_key(bytes, &key.into()).map_err(why)?;
            records.put(&record(key, &kept)).map_err(why)?;
            committed(&transaction).await
        }
    }

    /// The record kept of the answer under `key`.
    fn record(key: &str, kept: &Kept) -> JsValue {
        let record = js_sys::Object::new();
        let _ = Reflect::set(&record, &"key".into(), &key.into());
        let _ = Reflect::set(&record, &"build".into(), &kept.build.as_str().into());
        let _ = Reflect::set(&record, &"bytes".into(), &(kept.bytes as f64).into());
        let _ = Reflect::set(&record, &"used".into(), &kept.used.into());
        record.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept(build: &str, bytes: u64, used: f64) -> Kept {
        Kept { build: build.to_owned(), bytes, used }
    }

    #[test]
    fn a_key_names_the_build_and_the_question() {
        let here = key("wasm-a data-1", b"order");
        assert_eq!(here, key("wasm-a data-1", b"order"), "the same question of the same build");
        assert_eq!(here.len(), 32, "128 bits, as hex");
        assert_ne!(here, key("wasm-b data-1", b"order"), "another build's code");
        assert_ne!(here, key("wasm-a data-2", b"order"), "another build's data");
        assert_ne!(here, key("wasm-a data-1", b"orders"), "another question");
        // The build is length-prefixed: moving bytes between the two never collides.
        assert_ne!(key("ab", b"c"), key("a", b"bc"));
    }

    #[test]
    fn the_cap_is_a_share_of_a_small_quota() {
        assert_eq!(cap(None), CAP);
        assert_eq!(cap(Some(100e9)), CAP);
        assert_eq!(cap(Some(400e6)), 100_000_000);
        assert_eq!(cap(Some(f64::NAN)), CAP);
        assert_eq!(cap(Some(0.0)), 0);
    }

    #[test]
    fn room_is_made_from_other_builds_first_then_the_least_recently_used() {
        let index = Index::new([
            ("old-recent".to_owned(), kept("old", 30, 900.0)),
            ("new-stale".to_owned(), kept("new", 30, 100.0)),
            ("new-fresh".to_owned(), kept("new", 30, 800.0)),
            ("old-stale".to_owned(), kept("old", 30, 200.0)),
        ]);
        assert_eq!(index.total(), 120);
        assert_eq!(index.room("new", 200, 50), Some(vec![]), "it fits beside them all");
        assert_eq!(index.room("new", 150, 50), Some(vec!["old-stale".to_owned()]));
        assert_eq!(index.room("new", 120, 50), Some(vec!["old-stale".to_owned(), "old-recent".to_owned()]));
        assert_eq!(
            index.room("new", 90, 50),
            Some(vec!["old-stale".to_owned(), "old-recent".to_owned(), "new-stale".to_owned()]),
            "this build's least recently used goes once no other build's is left"
        );
        assert_eq!(index.room("new", 49, 50), None, "too big to keep at all");
        assert_eq!(index.room("new", 50, 50).map(|d| d.len()), Some(4), "everything for one as big as the cap");
    }

    #[test]
    fn a_use_keeps_an_entry_longer() {
        let mut index = Index::new([("a".to_owned(), kept("b", 10, 1.0)), ("b".to_owned(), kept("b", 10, 2.0))]);
        index.touch("a", 3.0);
        assert_eq!(index.room("b", 20, 10), Some(vec!["b".to_owned()]));
        index.touch("a", 0.5);
        assert_eq!(index.get("a").map(|k| k.used), Some(3.0), "a use never makes it older");
    }

    #[test]
    fn the_total_follows_what_is_kept() {
        let mut index = Index::default();
        index.insert("a".to_owned(), kept("b", 10, 1.0));
        index.insert("a".to_owned(), kept("b", 15, 2.0));
        index.insert("c".to_owned(), kept("b", 5, 2.0));
        assert_eq!(index.total(), 20);
        index.remove("a");
        index.remove("missing");
        assert_eq!(index.total(), 5);
        assert!(index.holds("c") && !index.holds("a"));
    }
}
