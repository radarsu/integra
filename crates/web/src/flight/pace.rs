//! The pace of a client's frames, for its stats panel and its analytics: over each half second
//! ([`WINDOW_MS`]) the frame rate, the longest wait between two frames, what a frame cost the
//! page's thread (its laps, [`super::Laps`]) and the GPU (where it times its passes) on average,
//! and the bytes per second that came down the link ([`FramePace`]).

/// How long the figures of pace gather before they change, ms: long enough to read.
pub const WINDOW_MS: f64 = 500.0;

/// The frames over the last [`WINDOW_MS`], and what a stats panel shows of them (see the
/// [module docs](self)).
#[derive(Default)]
pub struct FramePace {
    start_ms: f64,
    frames: u32,
    longest_ms: f64,
    cpu_ms: f64,
    cpu_frames: u32,
    gpu_ms: f64,
    gpu_frames: u32,
    gpu_frame: Option<u64>,
    received: Option<u64>,
    /// When the window that closed with the last frame began, if one did.
    closed: Option<f64>,
    /// The last window's figures: frames a second, the longest wait between two frames (ms), what
    /// a frame cost the page's thread and the GPU (ms, none unknown), bytes a second down the link.
    pub fps: f32,
    pub worst_ms: f64,
    pub cpu: Option<f64>,
    pub gpu: Option<f64>,
    pub down: Option<f64>,
}

impl FramePace {
    /// A frame was shown at `now_ms`, `gap_ms` after the one before; it cost the page `cpu_ms`
    /// and, for a frame whose timestamps came back (`gpu`: its number and ms), the GPU; the link
    /// has brought `received` bytes in all. When a window closes with it, when that window began
    /// ([`FramePace::closed`]).
    pub fn tick(
        &mut self,
        now_ms: f64,
        gap_ms: f64,
        cpu_ms: Option<f64>,
        gpu: Option<(u64, f64)>,
        received: Option<u64>,
    ) -> Option<f64> {
        self.closed = None;
        self.frames += 1;
        self.longest_ms = self.longest_ms.max(gap_ms);
        if let Some(ms) = cpu_ms {
            self.cpu_ms += ms;
            self.cpu_frames += 1;
        }
        if let Some((frame, ms)) = gpu
            && self.gpu_frame != Some(frame)
        {
            self.gpu_frame = Some(frame);
            self.gpu_ms += ms;
            self.gpu_frames += 1;
        }
        let began = self.start_ms;
        let elapsed = now_ms - began;
        if elapsed < WINDOW_MS {
            return None;
        }
        self.fps = (self.frames as f64 * 1000.0 / elapsed) as f32;
        self.worst_ms = self.longest_ms;
        self.cpu = (self.cpu_frames > 0).then(|| self.cpu_ms / self.cpu_frames as f64);
        self.gpu = (self.gpu_frames > 0).then(|| self.gpu_ms / self.gpu_frames as f64);
        self.down = match (self.received, received) {
            (Some(before), Some(now)) => Some(now.saturating_sub(before) as f64 * 1000.0 / elapsed),
            _ => None,
        };
        *self = FramePace {
            start_ms: now_ms,
            gpu_frame: self.gpu_frame,
            received,
            fps: self.fps,
            worst_ms: self.worst_ms,
            cpu: self.cpu,
            gpu: self.gpu,
            down: self.down,
            closed: Some(began),
            ..FramePace::default()
        };
        Some(began)
    }

    /// When the window that closed with the last frame began, if one did: the figures are that
    /// window's.
    pub fn closed(&self) -> Option<f64> {
        self.closed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_says_its_frames_once_it_is_whole() {
        let mut pace = FramePace::default();
        assert_eq!(pace.tick(100.0, 16.0, Some(4.0), Some((1, 2.0)), Some(1000)), None);
        // The same GPU frame twice counts once.
        assert_eq!(pace.tick(300.0, 200.0, Some(6.0), Some((1, 2.0)), Some(1500)), None);
        assert_eq!(pace.tick(500.0, 200.0, None, Some((2, 4.0)), Some(2000)), Some(0.0));
        assert_eq!(pace.closed(), Some(0.0));
        assert_eq!((pace.fps, pace.worst_ms, pace.cpu, pace.gpu), (6.0, 200.0, Some(5.0), Some(3.0)));
        assert_eq!(pace.down, None, "nothing received before the window to measure from");
        assert_eq!(pace.tick(1000.0, 500.0, None, None, Some(3000)), Some(500.0));
        assert_eq!(pace.down, Some(2000.0));
        assert_eq!(pace.tick(1001.0, 1.0, None, None, Some(3000)), None);
        assert_eq!(pace.closed(), None, "none closed with this frame");
    }
}
