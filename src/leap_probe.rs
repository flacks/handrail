//! One-shot capture diagnostics. Only aggregate values leave the worker.
use crate::{
    config::LeapSourceConfig,
    leap::{LeapCapture, LeapConfig, LeapFrame, resolve_device_path},
};
use anyhow::{Context, Result, ensure};
use std::time::{Duration, Instant};

const WINDOW: Duration = Duration::from_secs(5);
const FRAME_LIMIT: u32 = 500;

pub fn run(config: &LeapSourceConfig) -> Result<()> {
    // V4L2 can block indefinitely in next_frame. A stalled probe exits the CLI.
    let config = config.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(capture(&config));
    });
    let stats = rx
        .recv_timeout(WINDOW + Duration::from_secs(3))
        .context("Leap capture stalled or stopped")??;

    println!(
        "Leap preview {}x{} frames={} complete_stereo={} identical_consecutive={} elapsed_s={:.3} fps={:.2} max_gap_ms={:.2}",
        stats.width,
        stats.height,
        stats.frames,
        stats.complete,
        stats.repeats,
        stats.elapsed.as_secs_f64(),
        stats.fps(),
        stats.max_gap.as_secs_f64() * 1000.
    );
    ensure!(stats.complete > 0, "No complete two-byte stereo frames");
    for (eye, name) in ["left", "right"].iter().enumerate() {
        println!(
            "{name} mean_luma={:.2} min={} max={}",
            stats.mean(eye),
            stats.min[eye],
            stats.max[eye]
        );
    }
    Ok(())
}

fn capture(config: &LeapSourceConfig) -> Result<Stats> {
    let path = resolve_device_path(config.device_path.as_deref())?;
    let mut camera = LeapCapture::open(LeapConfig {
        device_path: path.to_string_lossy().into_owned(),
        width: config.width,
        height: config.height,
    })?;
    let first = camera.next_frame()?;
    let start = Instant::now();
    let mut stats = Stats::new(first);
    while stats.frames < FRAME_LIMIT && start.elapsed() < WINDOW {
        let frame = camera.next_frame()?;
        stats.record(frame, start.elapsed());
    }
    stats.previous = Vec::new();
    Ok(stats)
}

#[derive(Default)]
struct Stats {
    width: u32,
    height: u32,
    frames: u32,
    complete: u32,
    repeats: u32,
    previous: Vec<u8>,
    sum: [u64; 2],
    min: [u8; 2],
    max: [u8; 2],
    elapsed: Duration,
    max_gap: Duration,
}

impl Stats {
    fn new(first: LeapFrame) -> Self {
        let mut stats = Self {
            width: first.width,
            height: first.height,
            min: [255; 2],
            ..Self::default()
        };
        stats.record(first, Duration::ZERO);
        stats
    }

    fn record(&mut self, frame: LeapFrame, elapsed: Duration) {
        self.frames += 1;
        self.max_gap = self.max_gap.max(elapsed - self.elapsed);
        self.elapsed = elapsed;

        let (pairs, _) = frame.bytes.as_chunks::<2>();
        if frame.width != self.width || frame.height != self.height || !frame.complete_stereo() {
            self.previous.clear();
            return;
        }
        self.complete += 1;
        for pair in pairs {
            for (eye, &value) in pair.iter().enumerate() {
                self.min[eye] = self.min[eye].min(value);
                self.max[eye] = self.max[eye].max(value);
                self.sum[eye] += u64::from(value);
            }
        }
        self.repeats += u32::from(self.previous == frame.bytes);
        self.previous = frame.bytes;
    }

    fn mean(&self, eye: usize) -> f64 {
        self.sum[eye] as f64
            / (f64::from(self.width) * f64::from(self.height) * f64::from(self.complete))
    }

    fn fps(&self) -> f64 {
        if self.elapsed.is_zero() {
            return 0.;
        }
        f64::from(self.frames - 1) / self.elapsed.as_secs_f64()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(bytes: &[u8]) -> LeapFrame {
        LeapFrame {
            frame: 1,
            width: 2,
            height: 1,
            bytes: bytes.to_vec(),
        }
    }

    #[test]
    fn rate_uses_receipt_intervals_and_measures_the_longest_gap() {
        let mut stats = Stats::new(frame(&[5; 4]));
        assert_eq!(stats.fps(), 0.);
        stats.record(frame(&[6; 4]), Duration::from_millis(12));
        stats.record(frame(&[7; 4]), Duration::from_millis(40));
        assert_eq!(stats.fps(), 50.);
        assert_eq!(stats.max_gap, Duration::from_millis(28));
    }

    #[test]
    fn only_complete_stereo_pairs_contribute_to_per_eye_statistics() {
        let mut stats = Stats::new(frame(&[10, 40, 20, 100]));
        stats.record(frame(&[255, 0, 55]), Duration::from_millis(10));
        stats.record(frame(&[255, 0, 55, 12, 4]), Duration::from_millis(20));
        stats.record(frame(&[20, 50, 30, 90]), Duration::from_millis(30));
        assert_eq!((stats.frames, stats.complete), (4, 2));
        assert_eq!(stats.min, [10, 40]);
        assert_eq!(stats.max, [30, 100]);
        assert_eq!(stats.mean(0), 20.);
        assert_eq!(stats.mean(1), 70.);
    }

    #[test]
    fn a_partial_frame_breaks_an_identical_run() {
        let mut stats = Stats::new(frame(&[9; 4]));
        stats.record(frame(&[9; 4]), Duration::from_millis(10));
        stats.record(frame(&[]), Duration::from_millis(20));
        stats.record(frame(&[9; 4]), Duration::from_millis(30));
        stats.record(frame(&[9, 9, 9, 8]), Duration::from_millis(40));
        assert_eq!(stats.repeats, 1);
    }
}
