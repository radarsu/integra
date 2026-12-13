//! The screen of the machine the server runs on, recorded (`--record-screen <monitor>`): for a
//! server run beside its player (the Run dialog's `local-server`), what the player saw, every
//! layer of it (the game's canvas as their GPU drew it, the page's panels, the browser), kept
//! beside the session's recording so a moment named in a journal or a flight log can be watched
//! as it was.
//!
//! ffmpeg (`--ffmpeg`) captures the monitor (Windows' desktop duplication, `ddagrab`) and writes
//! it in short Matroska segments into `<recording>/screen/`. Every frame is stamped with the wall
//! clock it was captured at (`-use_wallclock_as_timestamps`, kept by `-copyts`), and
//! `screen.csv` lists each finished segment with the first and last of them (unix seconds, the
//! first segment's start reads zero), so a journal's moment (`time_origin_unix_ms` + its page
//! time) is found in a segment to the frame.
//!
//! Segments older than `--screen-minutes` are deleted, except those around a flight log's arrival
//! (`pin`: a mark, F8 or an anomaly, sends one), which are kept with the session. ffmpeg runs in a
//! job of the server's on Windows, so it ends with the server however the server ends.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How long each segment is (s): what a moment costs to fetch, and the granularity of pruning.
const SEGMENT_SECONDS: u32 = 10;
/// Frames captured each second.
const FRAMES_PER_SECOND: u32 = 30;
/// The tallest the recording is (pixels): a taller monitor is scaled down to it.
const HEIGHT: u32 = 1080;
/// What is kept around a flight log's arrival (s before, s after): the browser's flight log
/// covers the frames before it was sent, and an anomaly's goes a moment after the anomaly.
const PIN_BEFORE: f64 = 120.0;
const PIN_AFTER: f64 = 30.0;
/// How often old segments are pruned.
const PRUNE_EVERY: Duration = Duration::from_secs(SEGMENT_SECONDS as u64);
/// The segment list ffmpeg writes beside the segments.
pub const LIST: &str = "screen.csv";

pub struct Options {
    /// The monitor (the desktop duplication's output index: 0 is the first).
    pub monitor: u32,
    pub ffmpeg: PathBuf,
    /// How long segments nobody pinned are kept.
    pub keep: Duration,
}

/// A screen being recorded into `dir`.
pub struct Screen {
    dir: PathBuf,
    keep: Duration,
    /// Spans of wall-clock time (unix s) whose segments are kept with the session.
    pins: Mutex<Vec<(f64, f64)>>,
    ffmpeg: Mutex<Option<Child>>,
    #[cfg(windows)]
    _job: job::Job,
}

/// Start recording the screen into `dir`, and pruning it.
pub fn start(options: &Options, dir: &Path) -> Result<Arc<Screen>, String> {
    if !cfg!(windows) {
        return Err("--record-screen records a Windows desktop (ffmpeg's ddagrab); this is not Windows".into());
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("--record-screen: {}: {e}", dir.display()))?;
    let capture = format!("ddagrab=output_idx={}:framerate={FRAMES_PER_SECOND}", options.monitor);
    let scale = format!("hwdownload,format=bgra,scale=-2:'min(ih,{HEIGHT})',format=yuv420p");
    let child = Command::new(&options.ffmpeg)
        .current_dir(dir)
        .args(["-hide_banner", "-loglevel", "error", "-use_wallclock_as_timestamps", "1", "-f", "lavfi", "-i"])
        .arg(capture)
        .args(["-vf", &scale])
        // On the CPU, away from the GPU whose frames the game times; a keyframe each second, so a
        // moment is reached without decoding far. Nothing held back (no lookahead, a cluster each
        // second, written as it is made): a server ended by force loses about a second.
        .args(["-c:v", "libx264", "-preset", "veryfast", "-tune", "zerolatency", "-crf", "26"])
        .args(["-g", &FRAMES_PER_SECOND.to_string()])
        .args(["-copyts", "-f", "segment", "-segment_atclocktime", "1", "-segment_time"])
        .arg(SEGMENT_SECONDS.to_string())
        .args(["-segment_format", "matroska", "-segment_format_options", "flush_packets=1:cluster_time_limit=1000"])
        .args(["-segment_list", LIST, "-segment_list_type", "csv"])
        .args(["-strftime", "1", "%Y%m%d-%H%M%S.mkv"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .map_err(|e| {
            format!(
                "--record-screen: cannot start {} ({e}): install ffmpeg (`winget install Gyan.FFmpeg`) and name it with --ffmpeg",
                options.ffmpeg.display()
            )
        })?;
    #[cfg(windows)]
    let job = job::Job::holding(&child).map_err(|e| format!("--record-screen: {e}"))?;
    let screen = Arc::new(Screen {
        dir: dir.to_path_buf(),
        keep: options.keep,
        pins: Mutex::new(Vec::new()),
        ffmpeg: Mutex::new(Some(child)),
        #[cfg(windows)]
        _job: job,
    });
    let pruning = Arc::downgrade(&screen);
    tokio::spawn(async move {
        let mut every = tokio::time::interval(PRUNE_EVERY);
        loop {
            every.tick().await;
            let Some(screen) = pruning.upgrade() else { return };
            if !screen.watch() {
                return;
            }
            let _ = tokio::task::spawn_blocking(move || screen.prune()).await;
        }
    });
    Ok(screen)
}

impl Screen {
    /// Keep the segments around now with the session (a flight log has just come).
    pub fn pin(&self) {
        let now = unix_seconds(SystemTime::now());
        self.pins.lock().unwrap().push((now - PIN_BEFORE, now + PIN_AFTER));
    }

    /// Whether ffmpeg still records; said once in the log when it stopped by itself.
    fn watch(&self) -> bool {
        let mut ffmpeg = self.ffmpeg.lock().unwrap();
        let Some(child) = ffmpeg.as_mut() else { return false };
        match child.try_wait() {
            Ok(None) => true,
            Ok(Some(status)) => {
                eprintln!("integra-server: the screen recording stopped by itself ({status})");
                *ffmpeg = None;
                false
            }
            Err(e) => {
                eprintln!("integra-server: the screen recording cannot be watched: {e}");
                false
            }
        }
    }

    /// Delete the finished segments that ended longer than `keep` ago and that no pin covers.
    fn prune(&self) {
        let Ok(list) = std::fs::read_to_string(self.dir.join(LIST)) else { return };
        let oldest = unix_seconds(SystemTime::now()) - self.keep.as_secs_f64();
        let pins = self.pins.lock().unwrap().clone();
        let mut previous_end = None;
        for (name, start, end) in segments(&list) {
            // The first segment's start reads zero: it starts where its predecessor ended, or
            // a segment's length before its end.
            let start = if start > 0.0 { start } else { previous_end.unwrap_or(end - SEGMENT_SECONDS as f64) };
            previous_end = Some(end);
            let pinned = pins.iter().any(|&(from, to)| start <= to && end >= from);
            if end < oldest && !pinned {
                let path = self.dir.join(name);
                if path.exists()
                    && let Err(e) = std::fs::remove_file(&path)
                {
                    eprintln!("integra-server: cannot prune the screen recording's {}: {e}", path.display());
                }
            }
        }
    }

    /// Stop recording: ffmpeg is asked to finish its segment, and ended if it does not.
    pub fn stop(&self) {
        let Some(mut child) = self.ffmpeg.lock().unwrap().take() else { return };
        if let Some(stdin) = child.stdin.as_mut() {
            let _ = stdin.write_all(b"q");
            let _ = stdin.flush();
        }
        let asked = std::time::Instant::now();
        while asked.elapsed() < Duration::from_secs(5) {
            if let Ok(Some(_)) = child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// The finished segments of a segment list: each one's file, and its first and last frame's
/// wall-clock time (unix s).
pub fn segments(list: &str) -> impl Iterator<Item = (&str, f64, f64)> {
    list.lines().filter_map(|line| {
        let mut fields = line.rsplitn(3, ',');
        let end = fields.next()?.trim().parse().ok()?;
        let start = fields.next()?.trim().parse().ok()?;
        let name = fields.next()?.trim();
        // Only a segment's own name: the list is read from the recording's directory.
        (!name.is_empty() && !name.contains(['/', '\\']) && name != "..").then_some((name, start, end))
    })
}

fn unix_seconds(at: SystemTime) -> f64 {
    at.duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

#[cfg(windows)]
mod job {
    //! A job object that ends its processes when the server ends, even by force.
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
    };

    pub struct Job(HANDLE);

    // The handle is only closed, once, on drop.
    unsafe impl Send for Job {}
    unsafe impl Sync for Job {}

    impl Job {
        pub fn holding(child: &std::process::Child) -> Result<Job, String> {
            // SAFETY: plain Win32 calls on a job created here and the live child's own handle.
            unsafe {
                let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if job.is_null() {
                    return Err(format!("no job object: {}", std::io::Error::last_os_error()));
                }
                let job = Job(job);
                let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let set = SetInformationJobObject(
                    job.0,
                    JobObjectExtendedLimitInformation,
                    (&raw const limits).cast(),
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                if set == 0 {
                    return Err(format!("the job object refused its limit: {}", std::io::Error::last_os_error()));
                }
                if AssignProcessToJobObject(job.0, child.as_raw_handle() as HANDLE) == 0 {
                    return Err(format!("ffmpeg cannot join the job object: {}", std::io::Error::last_os_error()));
                }
                Ok(job)
            }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            // SAFETY: the handle CreateJobObjectW returned, closed once.
            unsafe { CloseHandle(self.0) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::segments;

    #[test]
    fn a_segment_list_reads_as_files_and_wall_clock_spans() {
        let list = "20261107-131939.mkv,0.000000,1794053983.866000\n\
                    20261107-131945.mkv,1794053983.867000,1794053988.866000\n\
                    ../evil.mkv,1.0,2.0\n\
                    broken line\n";
        let read: Vec<_> = segments(list).collect();
        assert_eq!(
            read,
            vec![("20261107-131939.mkv", 0.0, 1794053983.866), ("20261107-131945.mkv", 1794053983.867, 1794053988.866),]
        );
    }
}
