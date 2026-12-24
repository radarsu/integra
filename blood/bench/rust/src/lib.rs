//! The Rust engine's side of the comparison with its Blood port: every case of the performance arena
//! (`integra/bench/src/cases`, the same source) and those of [`extra`], behind the functions the Blood
//! side (`../abi.blood`) exports too, so that one host times both alike, natively and as WebAssembly.
//!
//! Neither side reads a file or knows a size of its own: the host gives both the same bytes
//! ([`bench_give`]) and Blood the parameters of the [`Case`] here.

#[path = "../../../../bench/src/cases/mod.rs"]
pub mod cases;
pub mod extra;

use serde::Serialize;
use serde_json::Value;

/// One side of a case, as in the arena: built untimed, then run again and again.
pub trait Workload {
    fn prepare(&mut self, _runs: usize) {}
    fn run(&mut self) -> f64;
    /// Everything the last run made or left, as one number, where the check value is a count or a sum of some of
    /// it. Asked for untimed; 0 where there is no more to say.
    fn state(&mut self) -> u64 {
        0
    }
    fn notes(&self) -> Option<Value> {
        None
    }
}

/// How close the arena's competitors must come. Blood is held to the same bits.
#[derive(Clone, Copy, Debug, Serialize)]
pub enum Agree {
    Exact,
    Relative(f64),
}

#[derive(Clone, Serialize)]
pub struct Case {
    pub id: &'static str,
    pub title: &'static str,
    pub mechanism: &'static str,
    pub params: Value,
    #[serde(skip)]
    pub agree: Agree,
    #[serde(skip)]
    pub integra: fn(&Value) -> Box<dyn Workload>,
}

impl Case {
    pub fn param(&self, name: &str) -> usize {
        param(&self.params, name)
    }
}

pub fn param(params: &Value, name: &str) -> usize {
    params.get(name).and_then(Value::as_u64).unwrap_or_else(|| panic!("case parameter `{name}`")) as usize
}

/// The arena's cases, then the others.
pub fn all() -> Vec<Case> {
    let mut all = cases::all();
    all.extend(extra::cases());
    all
}

pub fn case(id: &str) -> Option<Case> {
    all().into_iter().find(|c| c.id == id)
}

/// The arena's cases ask for the data of a game that joined it: none does here.
pub struct Game {
    pub fixture_json: fn(&str) -> Option<String>,
}

pub fn game() -> Option<&'static Game> {
    None
}

/// The arena's generator (Mulberry32).
#[derive(Clone)]
pub struct Rng(u32);

impl Rng {
    pub fn new(seed: u32) -> Rng {
        Rng(seed)
    }

    pub fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x6D2B_79F5);
        let mut t = self.0;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
        ((t ^ (t >> 14)) as f64) / 4_294_967_296.0
    }

    pub fn range(&mut self, low: f64, high: f64) -> f64 {
        low + (high - low) * self.next()
    }

    pub fn below(&mut self, n: usize) -> usize {
        ((self.next() * n as f64) as usize).min(n - 1)
    }

    pub fn permutation(&mut self, n: usize) -> Vec<usize> {
        let mut out: Vec<usize> = (0..n).collect();
        for i in (1..n).rev() {
            out.swap(i, self.below(i + 1));
        }
        out
    }
}

/// What a case reads: what the host gave.
pub mod fixture {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    static FILES: Mutex<BTreeMap<String, Vec<u8>>> = Mutex::new(BTreeMap::new());

    pub fn give(name: &str, bytes: &[u8]) {
        FILES.lock().unwrap().insert(name.to_owned(), bytes.to_vec());
    }

    pub fn read(name: &str) -> Option<Vec<u8>> {
        FILES.lock().unwrap().get(name).cloned()
    }

    pub fn bytes(name: &str) -> Vec<u8> {
        read(name).unwrap_or_else(|| panic!("fixture `{name}` was not given"))
    }

    pub fn text(name: &str) -> String {
        String::from_utf8(bytes(name)).unwrap()
    }
}

// ---- What a host calls, as `../abi.blood` exports it ----

/// Text of the host's.
///
/// # Safety
/// `len` bytes of UTF-8 at `text`.
unsafe fn text<'a>(text: *const u8, len: usize) -> &'a str {
    std::str::from_utf8(unsafe { std::slice::from_raw_parts(text, len) }).unwrap()
}

/// The cases as JSON, their length first (4 bytes, little-endian). Never given back.
#[unsafe(no_mangle)]
pub extern "C" fn bench_cases() -> *const u8 {
    let json = serde_json::to_vec(&all()).unwrap();
    let mut out = (json.len() as u32).to_le_bytes().to_vec();
    out.extend(json);
    out.leak().as_ptr()
}

/// Room for `size` bytes of the host's, given back with [`bench_free`].
#[unsafe(no_mangle)]
pub extern "C" fn bench_alloc(size: usize) -> *mut u8 {
    Box::leak(vec![0u8; size].into_boxed_slice()).as_mut_ptr()
}

/// # Safety
/// `at` is from [`bench_alloc`] of `size`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bench_free(at: *mut u8, size: usize) {
    drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(at, size)) });
}

/// Where files are put: one place here, whatever it is called by.
#[unsafe(no_mangle)]
pub extern "C" fn bench_files() -> u64 {
    0
}

/// # Safety
/// The slices are the host's.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bench_give(_files: u64, name: *const u8, name_len: usize, data: *const u8, len: usize) {
    fixture::give(unsafe { text(name, name_len) }, unsafe { std::slice::from_raw_parts(data, len) });
}

/// Builds case `id`; `params` are its own here.
///
/// # Safety
/// The slices are the host's.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bench_open(_files: u64, id: *const u8, id_len: usize, _params: *const u8, _len: usize) -> u64 {
    let id = unsafe { text(id, id_len) };
    let case = case(id).unwrap_or_else(|| panic!("no case `{id}`"));
    Box::into_raw(Box::new((case.integra)(&case.params))) as u64
}

/// # Safety
/// `work` is from [`bench_open`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bench_prepare(work: u64, runs: u32) {
    unsafe { &mut *(work as *mut Box<dyn Workload>) }.prepare(runs as usize)
}

/// `runs` runs, and what the last one checked.
///
/// # Safety
/// `work` is from [`bench_open`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bench_run(work: u64, runs: u32) -> f64 {
    let work = unsafe { &mut *(work as *mut Box<dyn Workload>) };
    let mut check = 0.0;
    for _ in 0..runs {
        check = std::hint::black_box(work.run());
    }
    check
}

/// What the last run made or left ([`Workload::state`]).
///
/// # Safety
/// `work` is from [`bench_open`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bench_state(work: u64) -> u64 {
    unsafe { &mut *(work as *mut Box<dyn Workload>) }.state()
}

/// # Safety
/// `work` is from [`bench_open`], and not used after.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bench_close(work: u64) {
    drop(unsafe { Box::from_raw(work as *mut Box<dyn Workload>) });
}
