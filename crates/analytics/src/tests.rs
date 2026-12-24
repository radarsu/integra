use super::*;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("integra-analytics-{name}-{}-{}", std::process::id(), now_ms()));
    let _ = fs::remove_dir_all(&dir);
    dir
}

#[test]
fn days_are_utc_calendar_days() {
    assert_eq!(day(0), "1970-01-01");
    assert_eq!(day(951_782_400_000), "2000-02-29");
    assert_eq!(day(1_794_700_799_999), "2026-11-14");
    assert_eq!(day(1_794_700_800_000), "2026-11-15");
}

#[test]
fn a_full_queue_drops_and_never_waits() {
    // A writer that never takes anything: the queue fills, then every offer is dropped at once.
    let (tx, _rx) = sync_channel(2);
    let sink = Sink { tx: Some(tx), stats: Arc::default() };
    let started = std::time::Instant::now();
    for _ in 0..10_000 {
        sink.offer(Event::new(Source::Server, "where"));
    }
    assert!(started.elapsed() < Duration::from_secs(1), "offering never waits");
    assert_eq!(sink.stats().dropped(), 9_998);
    assert_eq!(sink.stats().queued(), 2);
}

#[test]
fn off_drops_everything() {
    let sink = Sink::off();
    sink.offer(Event::new(Source::Server, "session_start"));
    assert!(!sink.on());
    assert_eq!(sink.stats().dropped(), 1);
}

#[test]
fn events_are_lines_of_their_day() {
    let dir = scratch("lines");
    let config = Config { dir: dir.clone(), node: "node a".into(), build: "abc".into(), queue: QUEUE };
    let (sink, writer) = Sink::start(config).unwrap();
    let mut fact = Event::new(Source::Rules, "welcome_step").account(7).character(9).partition("village-1".into());
    fact.props = Props::Named(&["step", "coins", "xp"], [2, 30, 40, 0, 0, 0]);
    fact.t = 1_794_700_799_000;
    sink.offer(fact);
    let mut next = Event::new(Source::Server, "travel").props(serde_json::json!({"to": "territory-1-2"}).as_object().unwrap().clone());
    next.t = 1_794_700_801_000;
    sink.offer(next);
    drop(sink);
    writer.join().unwrap();

    let files = |day: &str| -> Vec<String> {
        let dir = dir.join("raw").join(day);
        let file = fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
        assert!(file.file_name().unwrap().to_str().unwrap().starts_with("node_a-"));
        fs::read_to_string(file).unwrap().lines().map(str::to_owned).collect()
    };
    let first: Value = serde_json::from_str(&files("2026-11-14")[0]).unwrap();
    assert_eq!(first["kind"], "welcome_step");
    assert_eq!(first["src"], "rules");
    assert_eq!(first["account"], 7);
    assert_eq!(first["character"], 9);
    assert_eq!(first["partition"], "village-1");
    assert_eq!(first["build"], "abc");
    assert_eq!(first["props"], serde_json::json!({"step": 2, "coins": 30, "xp": 40}));
    let second: Value = serde_json::from_str(&files("2026-11-15")[0]).unwrap();
    assert_eq!(second["day"], "2026-11-15");
    assert_eq!(second["props"]["to"], "territory-1-2");
    assert_eq!(second["account"], Value::Null);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_writer_that_fails_stops_analytics_counts_what_it_lost_and_nothing_else() {
    let dir = scratch("fails");
    fs::write(&dir, b"a file where the directory should be").unwrap();
    let config = Config { dir: dir.clone(), node: "n".into(), build: "b".into(), queue: QUEUE };
    let (sink, writer) = Sink::start(config).unwrap();
    for _ in 0..5 {
        sink.offer(Event::new(Source::Server, "session_start"));
    }
    writer.join().unwrap();
    assert!(sink.stats().failed());
    assert_eq!((sink.stats().written(), sink.stats().dropped(), sink.stats().queued()), (0, 5, 0));
    assert!(!sink.on());
    let started = std::time::Instant::now();
    for _ in 0..1000 {
        sink.offer(Event::new(Source::Server, "where"));
    }
    assert!(started.elapsed() < Duration::from_secs(1));
    assert_eq!((sink.stats().dropped(), sink.stats().queued()), (1005, 0));
    let _ = fs::remove_file(dir);
}

/// A full disk is told as the file is flushed: what waited in its buffer was not written.
#[cfg(target_os = "linux")]
#[test]
fn events_count_as_written_once_they_are_in_their_file() {
    let dir = scratch("full");
    let mut event = Event::new(Source::Server, "where");
    event.t = 0;
    fs::create_dir_all(dir.join(day(0))).unwrap();
    std::os::unix::fs::symlink("/dev/full", dir.join(day(0)).join("full.jsonl")).unwrap();
    let (tx, rx) = sync_channel(QUEUE);
    let stats: Arc<Stats> = Arc::default();
    let writer = Writer {
        raw: dir.clone(),
        file_name: "full.jsonl".into(),
        build: "b".into(),
        node: "n".into(),
        stats: stats.clone(),
        open: None,
        unflushed: 0,
    };
    let sink = Sink { tx: Some(tx), stats };
    (0..3).for_each(|_| sink.offer(event.clone()));
    writer.run(rx);
    assert!(sink.stats().failed());
    assert_eq!((sink.stats().written(), sink.stats().dropped(), sink.stats().queued()), (0, 3, 0));
    let _ = fs::remove_dir_all(dir);
}
