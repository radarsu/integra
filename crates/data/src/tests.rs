use std::path::Path;

use super::*;

/// A data directory under the system's temporary one, written from `files`.
fn directory(name: &str, files: &[(&str, &[u8])]) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!("integra-data-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for (path, bytes) in files {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    root
}

const SPEC_TEXT: &[u8] = br#"{"parts": {
    "lazy": [{"dir": "levels", "extensions": ["json"], "except": ["tuning.json"]}, {"dir": "ui/icons", "extensions": ["svg"]}],
    "main": [{"dir": "", "extensions": ["json", "svg"]}, {"dir": "props", "extensions": ["glb"]}],
    "meshes": [{"dir": "characters", "extensions": ["glb"]}]
}}"#;

fn sample(name: &str) -> std::path::PathBuf {
    directory(
        name,
        &[
            ("pack.json", SPEC_TEXT),
            ("skills/kunai.json", b"{\"a\": 1}"),
            ("skills/dash.json", b"{\"b\": 2}"),
            ("skills/notes.md", b"not read"),
            ("props/barrel.glb", &[0, 159, 146, 150]),
            ("propsy/other.glb", &[1]),
            ("characters/body.glb", &[7, 7]),
            ("characters/looks/face.json", b"{}"),
            ("levels/gorge.json", b"{\"map\": 1}"),
            ("levels/pass.json", b"{\"map\": 2}"),
            ("levels/tuning.json", b"{}"),
            ("ui/icons/kunai.svg", b"<svg/>"),
            ("ui/icons/dash.svg", b"<svg id=\"dash\"/>"),
            ("ui/icons/fan.svg", b"<svg id=\"fan\"/>"),
            ("ui/icons/seal.svg", b"<svg id=\"seal\"/>"),
            ("ui/icons/smoke.svg", b"<svg id=\"smoke\"/>"),
            ("ui/icons/scroll.svg", b"<svg id=\"scroll\"/>"),
            ("ui/hud.json", b"{}"),
        ],
    )
}

/// The process's data installed as a browser installs it (once, from [`sample`]), held for one
/// test at a time: what is asked for and what has arrived is the process's, so each test asks for
/// files of its own and sees every one of them through.
fn browser() -> std::sync::MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    let one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    if get().is_none() {
        let pack = Pack::read(&sample("browser")).unwrap();
        install(vec![pack.encode("main").unwrap()]).unwrap();
    }
    one
}

fn wanted(requests: Vec<Request>) -> Vec<(&'static str, Need)> {
    requests.into_iter().map(|r| (r.path, r.need)).collect()
}

fn icon(name: &str) -> Vec<u8> {
    format!("<svg id=\"{name}\"/>").into_bytes()
}

#[test]
fn reads_what_the_spec_names_and_nothing_else() {
    let root = sample("spec");
    let pack = Pack::read(&root).unwrap();
    assert_eq!(pack.file("skills/kunai.json").unwrap().text, Some("{\"a\": 1}"));
    assert!(pack.file("skills/notes.md").is_none());
    assert!(pack.file("pack.json").is_none(), "the spec is no data");
    assert_eq!(pack.file("props/barrel.glb").unwrap().bytes, &[0, 159, 146, 150]);
    assert!(pack.file("propsy/other.glb").is_none(), "a directory's name is matched whole");
    assert_eq!(pack.file("characters/body.glb").unwrap().bytes, &[7, 7]);
    assert!(pack.file("characters/looks/face.json").is_some(), "the root's rule reaches every directory");
    assert_eq!(pack.weight("meshes"), (1, 2));
    assert_eq!(pack.stamp("levels/gorge.json").map(|(part, _)| part), Some(LAZY), "lazy before main, by name");
    assert_eq!(pack.stamp("ui/hud.json").map(|(part, _)| part), Some(MAIN));
    assert_eq!(pack.stamp("levels/tuning.json").map(|(part, _)| part), Some(MAIN), "a file a rule excepts");
}

#[test]
fn natively_a_file_is_held_once_it_is_read() {
    let pack = Pack::read(&sample("held")).unwrap();
    assert_eq!(pack.held_now(), (0, 0), "an index, nothing read");
    assert_eq!(pack.file("levels/gorge.json").unwrap().text, Some("{\"map\": 1}"));
    assert_eq!(pack.held_now(), (1, 10));
    assert_eq!(pack.paths("levels").collect::<Vec<_>>(), ["gorge.json", "pass.json", "tuning.json"]);
    assert_eq!(pack.held_now().0, 1, "listing reads nothing");
}

#[test]
fn a_file_changed_after_it_was_stamped_is_refused() {
    let root = sample("stale");
    let pack = Pack::read(&root).unwrap();
    std::fs::write(root.join("skills/kunai.json"), b"{\"a\": 9}").unwrap();
    assert!(pack.load("skills/kunai.json").unwrap_err().contains("changed"));
}

#[test]
fn a_directory_lists_its_files_in_path_order() {
    let pack = Pack::read(&sample("dir")).unwrap();
    let names: Vec<_> = pack.dir("skills").map(|(path, _)| path).collect();
    assert_eq!(names, ["dash.json", "kunai.json"]);
    assert!(pack.dir("").any(|(path, _)| path == "characters/looks/face.json"));
    assert_eq!(pack.dir("skill").count(), 0);
}

#[test]
fn parts_round_trip_with_their_fingerprints() {
    let pack = Pack::read(&sample("round")).unwrap();
    let mut installed = Pack::decode(pack.encode("main").unwrap()).unwrap();
    installed.merge(Pack::decode(pack.encode("meshes").unwrap()).unwrap()).unwrap();
    assert_eq!(installed.fingerprint("main"), pack.fingerprint("main"));
    assert_eq!(installed.fingerprint("meshes"), pack.fingerprint("meshes"));
    let packed = |p: &Pack| {
        p.dir("").filter(|(path, _)| p.stamp(path).unwrap().0 != LAZY).map(|(path, file)| (path, file.bytes)).collect::<Vec<_>>()
    };
    assert_eq!(packed(&installed), packed(&pack));
    assert_eq!(installed.entries().collect::<Vec<_>>(), pack.entries().collect::<Vec<_>>(), "the same index");
    assert!(installed.encode(LAZY).is_err() && pack.encode(LAZY).is_err(), "the lazy part is no blob");
    assert!(installed.merge(Pack::decode(pack.encode("main").unwrap()).unwrap()).is_err(), "a part twice");
}

#[test]
fn a_lazy_file_is_absent_in_a_browser_until_it_arrives_as_the_data_names_it() {
    let pack = Pack::read(&sample("lazy")).unwrap();
    let installed = Pack::decode(pack.encode("main").unwrap()).unwrap();
    assert!(installed.file("levels/gorge.json").is_none(), "listed, not sent");
    assert_eq!(installed.paths("levels").collect::<Vec<_>>(), ["gorge.json", "pass.json", "tuning.json"]);
    assert_eq!(installed.dir("levels").map(|(path, _)| path).collect::<Vec<_>>(), ["tuning.json"]);
    let url = installed.url("levels/gorge.json").unwrap();
    let hash = Stamp::of(b"{\"map\": 1}").hash;
    assert_eq!(url, format!("{URL_DIR}/levels/gorge.{hash:016x}.json"));
    assert_eq!(pack.served(url.strip_prefix(&format!("{URL_DIR}/")).unwrap()), Some("levels/gorge.json"));
    assert_eq!(pack.served(&format!("levels/gorge.{:016x}.json", hash ^ 1)), None, "another version");
    assert!(installed.url("ui/hud.json").is_none(), "a packed file is no lazy one");
    assert!(installed.arrive("levels/gorge.json", b"{\"map\": 3}".to_vec()).is_err(), "another version");
    assert!(installed.arrive("ui/hud.json", b"{}".to_vec()).is_err(), "no lazy file");
    installed.arrive("levels/gorge.json", b"{\"map\": 1}".to_vec()).unwrap();
    assert_eq!(installed.file("levels/gorge.json").unwrap().text, Some("{\"map\": 1}"));
    assert_eq!(installed.dir("levels").map(|(path, _)| path).collect::<Vec<_>>(), ["gorge.json", "tuning.json"]);
}

#[test]
fn a_lazy_file_changes_the_main_fingerprint() {
    let root = sample("lazy-change");
    let before = Pack::read(&root).unwrap();
    std::fs::write(root.join("levels/pass.json"), b"{\"map\": 5}").unwrap();
    let after = Pack::read(&root).unwrap();
    assert_ne!(before.fingerprint("main"), after.fingerprint("main"));
    assert_eq!(before.fingerprint("meshes"), after.fingerprint("meshes"));
}

#[test]
fn requested_files_are_handed_over_once_the_most_urgent_first() {
    let _browser = browser();
    request("levels/pass.json", Need::Soon);
    request("levels/gorge.json", Need::Later);
    request("levels/gorge.json", Need::Now);
    request("ui/hud.json", Need::Now);
    request("no/such.json", Need::Now);
    let paths = wanted;
    assert_eq!(paths(requests(0.0)), [("levels/gorge.json", Need::Now), ("levels/pass.json", Need::Soon)]);
    request("levels/pass.json", Need::Later);
    assert!(requests(0.0).is_empty(), "asked for as soon already");
    // Refused, it stays wanted: the loader fetches it again once its wait is over, however often
    // it is asked for meanwhile, as soon as it was last asked for.
    refused("levels/pass.json", 1_000.0);
    request("levels/pass.json", Need::Now);
    assert!(requests(1_000.0 + RETRY_MS - 1.0).is_empty(), "asked for again, it waits its turn");
    assert_eq!(paths(requests(1_000.0 + RETRY_MS)), [("levels/pass.json", Need::Now)], "its wait over");
    assert!(requests(1e9).is_empty(), "on its way again");
    refused("levels/pass.json", 2_000.0);
    assert!(requests(2_000.0 + RETRY_MS).is_empty(), "twice as long after a second failure");
    assert_eq!(paths(requests(2_000.0 + 2.0 * RETRY_MS)), [("levels/pass.json", Need::Now)]);
    for _ in 0..40 {
        refused("levels/pass.json", 3_000.0);
    }
    assert_eq!(
        paths(requests(3_000.0 + RETRY_MAX_MS)),
        [("levels/pass.json", Need::Now)],
        "never longer than the most"
    );
    refused("no/such.json", 0.0);
    assert!(requests(1e9).is_empty(), "what was never asked for is never fetched");
    // What arrives is counted; what is not the file named does not arrive.
    let before = arrivals();
    arrive("levels/gorge.json", b"{\"map\": 1}".to_vec()).unwrap();
    assert!(get().unwrap().file("levels/gorge.json").is_some());
    assert_eq!(arrivals(), before + 1);
    assert!(arrive("levels/pass.json", b"not it".to_vec()).is_err());
    assert_eq!(arrivals(), before + 1);
    request("levels/gorge.json", Need::Now);
    assert!(requests(1e9).is_empty(), "held already");
    arrive("levels/pass.json", b"{\"map\": 2}".to_vec()).unwrap();
}

#[test]
fn a_file_asked_for_later_is_only_warmed_one_at_a_time_while_nothing_sooner_is_on_its_way() {
    let _browser = browser();
    let (dash, fan, seal, smoke) = ("ui/icons/dash.svg", "ui/icons/fan.svg", "ui/icons/seal.svg", "ui/icons/smoke.svg");
    request(dash, Need::Later);
    request(fan, Need::Later);
    request(seal, Need::Soon);
    assert_eq!(wanted(requests(0.0)), [(seal, Need::Soon)], "what is wanted sooner goes alone");
    assert!(requests(0.0).is_empty(), "nothing later while it is on its way");
    arrive(seal, icon("seal")).unwrap();
    assert_eq!(wanted(requests(0.0)), [(dash, Need::Later)], "then one at a time, as asked");
    assert!(requests(0.0).is_empty(), "the next once it is warmed");
    let arrived = arrivals();
    warmed(dash);
    assert!(get().unwrap().file(dash).is_none(), "warmed, its bytes not kept");
    assert!(!get().unwrap().held_paths().contains(&dash));
    assert_eq!(arrivals(), arrived, "nothing for a reader to look at");
    // A warm that failed is forgotten the same way, never tried again.
    assert_eq!(wanted(requests(0.0)), [(fan, Need::Later)]);
    warmed(fan);
    request(dash, Need::Later);
    request(fan, Need::Later);
    assert!(requests(1e9).is_empty(), "warmed already: asked for later again, nothing");
    // Asked for sooner, a warmed file is fetched again (from the browser's cache) and held.
    request(dash, Need::Soon);
    assert_eq!(wanted(requests(0.0)), [(dash, Need::Soon)]);
    arrive(dash, icon("dash")).unwrap();
    assert_eq!(get().unwrap().file(dash).unwrap().bytes, icon("dash"));
    assert_eq!(arrivals(), arrived + 1);
    // Asked for sooner while it is being warmed: had as asked, whenever the warm ends.
    request(smoke, Need::Later);
    assert_eq!(wanted(requests(0.0)), [(smoke, Need::Later)]);
    request(smoke, Need::Now);
    assert_eq!(wanted(requests(0.0)), [(smoke, Need::Now)]);
    warmed(smoke);
    assert!(requests(1e9).is_empty(), "on its way");
    arrive(smoke, icon("smoke")).unwrap();
    assert!(get().unwrap().file(smoke).is_some());
}

#[test]
fn a_file_asked_for_once_is_handed_over_once_and_never_held() {
    let _browser = browser();
    let scroll = "ui/icons/scroll.svg";
    let arrived = arrivals();
    request_once(scroll, Need::Soon);
    assert_eq!(wanted(requests(0.0)), [(scroll, Need::Soon)]);
    assert!(arrive(scroll, b"not it".to_vec()).is_err());
    arrive(scroll, icon("scroll")).unwrap();
    assert_eq!(arrivals(), arrived + 1, "counted, so a reader waiting on it looks again");
    assert!(get().unwrap().file(scroll).is_none(), "not readable but by taking it");
    assert!(!get().unwrap().held_paths().contains(&scroll), "never held");
    request_once(scroll, Need::Now);
    assert!(requests(1e9).is_empty(), "there to be taken already");
    assert_eq!(take(scroll), Some(icon("scroll")));
    assert_eq!(take(scroll), None, "handed over once");
    request_once(scroll, Need::Now);
    assert_eq!(wanted(requests(0.0)), [(scroll, Need::Now)], "taken, it is fetched again when asked for");
    arrive(scroll, icon("scroll")).unwrap();
    assert_eq!(take(scroll), Some(icon("scroll")));
    assert!(get().unwrap().file(scroll).is_none());
    assert_eq!(take("ui/hud.json"), Some(b"{}".to_vec()), "a file installed with its part, copied");
    assert_eq!(take("no/such.json"), None);
}

#[test]
fn natively_a_file_taken_is_read_and_not_held() {
    let pack = Pack::read(&sample("take")).unwrap();
    assert_eq!(pack.take("props/barrel.glb"), Some(vec![0, 159, 146, 150]));
    assert_eq!(pack.take("levels/gorge.json"), Some(b"{\"map\": 1}".to_vec()));
    assert!(pack.held_paths().is_empty(), "read, not kept");
    assert_eq!(pack.file("props/barrel.glb").unwrap().bytes, &[0, 159, 146, 150]);
    assert_eq!(pack.take("props/barrel.glb"), Some(vec![0, 159, 146, 150]), "one held, copied");
    assert_eq!(pack.held_paths(), ["props/barrel.glb"]);
    assert_eq!(pack.take("no/such.json"), None);
}

/// A rule's `only` takes just the files it names (a folder by a trailing `/`), and its `except`
/// still leaves out what it names among them.
#[test]
fn a_rule_takes_only_what_its_only_names() {
    let spec = Spec::parse(
        r#"{"parts": {
            "lazy": [{"dir": "clips", "extensions": ["json"], "only": ["cut.json", "skills/"], "except": ["skills/stance.json"]}],
            "main": [{"dir": "", "extensions": ["json"]}]
        }}"#,
    )
    .unwrap();
    assert_eq!(spec.part_of("clips/cut.json"), Some(LAZY));
    assert_eq!(spec.part_of("clips/skills/thrust.json"), Some(LAZY));
    assert_eq!(spec.part_of("clips/skills/stance.json"), Some(MAIN));
    assert_eq!(spec.part_of("clips/walk.json"), Some(MAIN));
    assert_eq!(spec.part_of("cut.json"), Some(MAIN));
}

#[test]
fn a_change_changes_only_its_parts_fingerprint() {
    let root = sample("change");
    let before = Pack::read(&root).unwrap();
    std::fs::write(root.join("skills/kunai.json"), b"{\"a\": 2}").unwrap();
    let after = Pack::read(&root).unwrap();
    assert_ne!(before.fingerprint("main"), after.fingerprint("main"));
    assert_eq!(before.fingerprint("meshes"), after.fingerprint("meshes"));
}

#[test]
fn a_damaged_or_foreign_blob_is_refused() {
    let pack = Pack::read(&sample("damage")).unwrap();
    let mut blob = pack.encode("main").unwrap();
    let last = blob.len() - 1;
    blob[last] ^= 1;
    assert!(Pack::decode(blob).unwrap_err().contains("damaged"));
    assert!(Pack::decode(b"not a pack at all, really".to_vec()).is_err());
    let truncated = pack.encode("main").unwrap()[..30].to_vec();
    assert!(Pack::decode(truncated).is_err());
}

#[test]
fn a_directory_without_a_spec_says_so() {
    let root = directory("nospec", &[("skills/kunai.json", b"{}")]);
    let error = Pack::read(Path::new(&root)).unwrap_err();
    assert!(error.contains("pack.json"), "{error}");
}

#[test]
fn a_spec_needs_the_main_part() {
    let error = Spec::parse(r#"{"parts": {"meshes": [{"dir": "", "extensions": ["glb"]}]}}"#).unwrap_err();
    assert!(error.contains(MAIN), "{error}");
}

fn catalog_pack() -> &'static Pack {
    static PACK: OnceLock<Pack> = OnceLock::new();
    PACK.get_or_init(|| Pack::read(&sample("catalog")).unwrap())
}

static SKILLS: Catalog<String> = Catalog::new(catalog_pack, "skills", |key, text| Ok(format!("{key} {text}")));

#[test]
fn a_catalog_lists_its_definitions_without_reading_them_and_reads_each_once_asked() {
    let ids: Vec<&str> = SKILLS.keys().map(|(_, key)| key).collect();
    let mut by_id = [("dash", integra_kernel::DefId::of("dash")), ("kunai", integra_kernel::DefId::of("kunai"))];
    by_id.sort_by_key(|(_, id)| *id);
    assert_eq!(ids, by_id.iter().map(|(key, _)| *key).collect::<Vec<_>>(), "its json files, by id, not notes.md");
    assert_eq!(catalog_pack().held_now().0, 0, "knowing which there are reads nothing");
    let kunai = SKILLS.id("kunai").unwrap();
    assert_eq!(SKILLS.id("notes"), None);
    assert_eq!(SKILLS.key(kunai), Some("kunai"));
    assert_eq!(SKILLS.get(kunai).map(String::as_str), Some("kunai {\"a\": 1}"));
    assert!(std::ptr::eq(SKILLS.get(kunai).unwrap(), SKILLS.by_key("kunai").unwrap()), "parsed once");
    assert!(matches!(SKILLS.want(kunai, Need::Now), Wanted::Here(_)), "natively it is always here");
    assert!(matches!(SKILLS.want(integra_kernel::DefId::of("fan"), Need::Now), Wanted::Unknown));
    assert_eq!(SKILLS.every().len(), 2);
}

/// A number of the game's data (and one of a replay, a report or a tool's answer) is what was written,
/// not up to a bit off it.
#[test]
fn a_number_is_read_as_it_was_written() {
    let mut bits = 0x9e37_79b9_7f4a_7c15u64;
    for _ in 0..20_000 {
        // xorshift, its exponent held between 2^-64 and 2^63.
        bits ^= bits << 13;
        bits ^= bits >> 7;
        bits ^= bits << 17;
        let number = f64::from_bits(bits & 0x800f_ffff_ffff_ffff | (959 + (bits >> 52 & 127)) << 52);
        let text = serde_json::to_string(&number).unwrap();
        assert_eq!(serde_json::from_str::<f64>(&text).unwrap().to_bits(), number.to_bits(), "{text}");
    }
}

/// The first of four waits for the other three: no thread holds one back that another could do.
#[test]
fn work_is_taken_one_at_a_time() {
    let (done, others) = std::sync::mpsc::channel();
    let others = std::sync::Mutex::new(others);
    let given = one_at_a_time(4, 2, |i| {
        if i == 0 {
            let others = others.lock().unwrap();
            for _ in 1..4 {
                others.recv_timeout(std::time::Duration::from_secs(20)).expect("the others are done meanwhile");
            }
        } else {
            done.send(()).unwrap();
        }
        i * 10
    });
    assert_eq!(given, [0, 10, 20, 30]);
    assert!(one_at_a_time(0, 8, |i| i).is_empty());
}
