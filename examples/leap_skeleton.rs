//! Live and offline skeleton preview. Only --desktop creates a mouse.
use handrail::{protocol, spatial};
#[path = "../tools/skeleton/clutch.rs"]
mod clutch;
#[path = "../tools/skeleton/control.rs"]
mod control;
#[path = "../tools/skeleton/desktop.rs"]
mod desktop;
#[path = "../tools/skeleton/hand.rs"]
#[allow(dead_code)]
mod hand;
#[path = "../tools/skeleton/motion.rs"]
mod motion;
#[path = "../tools/skeleton/session.rs"]
mod session;

use anyhow::{Context, Result, bail, ensure};
use clap::Parser;
use hand::Hand;
#[path = "../tools/skeleton/pilot.rs"]
mod pilot;
use handrail::leap::{LeapCapture, LeapConfig, resolve_device_path};
use std::{
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

#[derive(Parser)]
#[command(name = "handrail-skeleton", bin_name = "handrail-skeleton")]
struct Cli {
    /// Directory containing mercury.py, models and optional lens.json.
    #[arg(long)]
    lab: PathBuf,
    /// Duration in seconds. Default 20 for text preview, 120 for interactive use.
    #[arg(long, value_parser=clap::value_parser!(u64).range(1..=300))]
    seconds: Option<u64>,
    /// Show a ghost cursor and drag targets in a private window. No desktop input.
    #[arg(long, conflicts_with_all=["record","desktop"])]
    sandbox: bool,
    /// Tap thumb to middle finger twice to engage the Myo. Hold a wave to scroll.
    #[arg(long, conflicts_with_all=["record","replay"])]
    myo: bool,
    /// Enable a real COSMIC mouse. Requires --myo and a live camera.
    #[arg(long, requires="myo", conflicts_with_all=["record","replay","sandbox"])]
    desktop: bool,
    /// Base sensitivity from 25 to 200 percent. Quick pointer sweeps travel farther.
    #[arg(long,default_value_t=100,value_parser=clap::value_parser!(u16).range(25..=200),conflicts_with="record")]
    gain: u16,
    /// Reverse horizontal travel. By default, decreasing camera X moves right.
    #[arg(long, conflicts_with = "record")]
    invert_x: bool,
    /// Reverse vertical travel. By default, increasing camera Y moves down.
    #[arg(long, conflicts_with = "record")]
    invert_y: bool,
    /// Record a guided 32 s stereo trial to a new private file, without inference.
    #[arg(long, conflicts_with_all = ["seconds", "replay"])]
    record: Option<PathBuf>,
    /// Run a recorded trial with the original timestamps, without opening a camera.
    #[arg(long, conflicts_with = "seconds")]
    replay: Option<PathBuf>,
}

impl Cli {
    fn duration(&self) -> Duration {
        Duration::from_secs(self.seconds.unwrap_or(if self.desktop || self.sandbox {
            120
        } else {
            20
        }))
    }
}

fn decode(line: &str, captured: u64) -> Result<Option<Hand>> {
    let mut fields = line.split_whitespace();
    match fields.next() {
        Some("none" | "pair" | "ambiguous") => return Ok(None),
        Some("xyz") => (),
        _ => bail!("Unrecognized tracker message"),
    }
    let id = fields.next().context("missing track id")?.parse()?;
    let mut joints = [[0.; 3]; 21];
    for v in joints.iter_mut().flatten() {
        *v = fields.next().context("short skeleton")?.parse()?;
    }
    let mut ratios = [0.; 4];
    for value in &mut ratios {
        *value = fields
            .next()
            .context("missing stereo measurements")?
            .parse()?;
    }
    ensure!(fields.next().is_none(), "unexpected extra coordinates");
    Ok(Hand::from_mm(id, captured, joints).and_then(|h| h.with_aperture(ratios)))
}

fn camera() -> Result<LeapCapture> {
    LeapCapture::open(LeapConfig {
        device_path: resolve_device_path(None)?.to_string_lossy().into_owned(),
        width: 640,
        height: 240,
    })
}

fn camera_lock() -> Result<std::fs::File> {
    let lock_dir = std::env::var_os("XDG_RUNTIME_DIR")
        .or_else(|| std::env::var_os("HOME"))
        .context("Missing runtime directory")?;
    let lock = std::fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(PathBuf::from(lock_dir).join(".handrail.lock"))?;
    lock.try_lock()
        .context("Stop other Handrail controllers first")?;
    Ok(lock)
}

fn main() -> Result<()> {
    let args = Cli::parse();
    let mut replay = args.replay.as_deref().map(session::open).transpose()?;
    let _camera_lock = replay.is_none().then(camera_lock).transpose()?;
    if let Some(path) = &args.record {
        return session::record(path);
    }
    let mut child = Command::new("python3")
        .args(["-B", "-u", "mercury.py"])
        .current_dir(&args.lab)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut input = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let run = (|| -> Result<()> {
        ensure!(
            lines.next().context("Tracker initialization failed")?? == "ready stereo-3",
            "Expected the matching mercury.py stereo-3 worker"
        );
        // Only one inference request is outstanding. Keep both pipe operations
        // off the controller so a hung model cannot leave a button pressed.
        let (request, frames) = mpsc::sync_channel::<(u64, Vec<u8>)>(1);
        let (reply, results) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            while let Ok((ms, bytes)) = frames.recv() {
                let line = (|| -> Result<String> {
                    input.write_all(&ms.to_le_bytes())?;
                    input.write_all(&bytes)?;
                    Ok(lines.next().context("Tracking worker exited")??)
                })();
                let failed = line.is_err();
                if reply.send(line).is_err() || failed {
                    break;
                }
            }
        });
        let (tx, rx) = mpsc::sync_channel(0);
        let mut pilot = pilot::Pilot::start(&args)?;
        let start = pilot.start;
        let deadline = start + args.duration();
        if replay.is_none() {
            let mut camera = camera()?;
            // Only accept a new frame when inference is waiting.
            std::thread::spawn(move || {
                while Instant::now() < deadline {
                    let Ok(frame) = camera.next_frame() else {
                        break;
                    };
                    if (frame.width, frame.height, frame.bytes.len()) != (640, 240, 307200) {
                        continue;
                    }
                    if let Err(mpsc::TrySendError::Disconnected(_)) =
                        tx.try_send((start.elapsed(), frame.bytes))
                    {
                        break;
                    }
                }
            });
        }

        let (mut processed, mut paired, mut valid, mut pinches) = (0, 0, 0, 0);
        let mut previous = None;
        let mut recoveries = 0;
        let mut last_usable = Duration::ZERO;
        let mut started = Duration::ZERO;
        let mut report = Duration::ZERO;
        let mut last = Duration::ZERO;
        if args.myo {
            if args.desktop {
                println!("COSMIC mouse enabled. Ctrl+C stops the controller.");
            } else {
                println!("Preview only. No desktop input.");
            }
            println!(
                "The first Myo pulse means connected. On the banded arm, tap thumb to middle finger twice quickly, then relax."
            );
            println!(
                "If no poses appear, gently flex the wrist outward and hold for vibration. Retry the double tap."
            );
            println!(
                "After engagement, spread over the Leap to aim. Pinch thumb and index to drag, then open to release."
            );
            println!(
                "Myo controls pause and scroll. Hold a wave and move over the Leap to scroll. Double-tap again to pause."
            );
        } else if replay.is_none() {
            println!(
                "Preview only. Hold one open hand above the centre of the Leap. Spread until ready, then touch thumb to index with the other fingers extended."
            );
        }
        if args.sandbox && replay.is_none() {
            println!(
                "The Leap tracks every grab and drop. Between drags, curl the last three fingers to park, recenter your hand, then spread."
            );
        }
        loop {
            let (at, bytes) = if let Some(file) = &mut replay {
                let Some((ms, _, bytes)) = session::read_frame(file)? else {
                    break;
                };
                let at = Duration::from_millis(ms);
                if args.sandbox {
                    let wait = at.saturating_sub(start.elapsed());
                    ensure!(wait <= Duration::from_secs(2), "Unexpected replay gap");
                    std::thread::sleep(wait);
                }
                (at, bytes)
            } else {
                let Some(value) = pilot.receive(&rx)? else {
                    break;
                };
                value
            };
            ensure!(at >= last, "Out-of-order capture time");
            last = at;
            request
                .send((at.as_millis() as u64, bytes))
                .map_err(|_| anyhow::anyhow!("Worker stopped"))?;
            let Some(line) = pilot.receive(&results)? else {
                break;
            };
            let line = line?;
            processed += 1;
            paired += u32::from(line == "pair" || line.starts_with("xyz "));
            let sample = decode(&line, at.as_millis() as u64)?;
            let now = if replay.is_some() {
                at
            } else {
                start.elapsed()
            };
            let was_armed = pilot.control.preview.armed();
            let was_frozen = pilot.control.preview.frozen();
            let invalid = sample.is_none() && !matches!(line.as_str(), "pair" | "none");
            let (state, step) =
                pilot
                    .control
                    .observe(now.as_millis() as u64, sample.as_ref(), invalid);
            pilot.send(step)?;
            let preview = &pilot.control.preview;
            if state.is_some() {
                valid += 1;
            }
            if args.myo && pilot.control.mode != clutch::State::Armed {
                previous = None;
                continue;
            }
            if preview.armed() && !was_armed {
                println!("Ready to pinch");
            }
            if preview.frozen() {
                if !was_frozen {
                    println!(
                        "Position frozen at {:.2} s. Looking for the held pinch",
                        at.as_secs_f32()
                    );
                }
                continue;
            }
            if was_frozen && state == Some(true) {
                recoveries += 1;
                println!(
                    "Pinch resumed at {:.2} s after {} ms",
                    at.as_secs_f32(),
                    (at - last_usable).as_millis()
                );
            }
            if state.is_some() {
                last_usable = at;
            }
            if previous != state {
                match state {
                    Some(true) => {
                        started = at;
                        pinches += 1;
                        println!("Pinch candidate at {:.2} s", at.as_secs_f32());
                    }
                    Some(false) if was_frozen => println!(
                        "Pinch cancelled at {:.2} s. Spread to arm",
                        at.as_secs_f32()
                    ),
                    Some(false) if previous == Some(true) => {
                        println!(
                            "Released at {:.2} s after {:.2} s",
                            at.as_secs_f32(),
                            (at - started).as_secs_f32()
                        )
                    }
                    Some(false) => println!(
                        "Tracking one hand at {:.2} s. Spread to arm",
                        at.as_secs_f32()
                    ),
                    None if previous == Some(true) => println!(
                        "Tracking lost at {:.2} s. Pinch reset after {:.2} s",
                        at.as_secs_f32(),
                        (at - started).as_secs_f32()
                    ),
                    None => println!("Tracking lost at {:.2} s", at.as_secs_f32()),
                }
                previous = state;
            }
            if at - report >= Duration::from_secs(1) {
                let status = match sample.as_ref().filter(|_| state.is_some()) {
                    Some(h) => format!(
                        "{}  gap {:.0} mm, {:.2} palm lengths",
                        if state == Some(true) {
                            "pinching"
                        } else if preview.armed() {
                            "ready"
                        } else {
                            "spread to arm"
                        },
                        h.pinch_gap_mm(),
                        h.relative_gap().context("Missing stereo gap")?
                    ),
                    None => "no reliable hand".to_string(),
                };
                println!(
                    "{:.1} s  {valid}/{processed} usable  {status}",
                    at.as_secs_f32()
                );
                report = at;
            }
        }
        println!(
            "Processed {processed} pairs in {:.2} s, {paired} paired detections, {valid} usable skeletons, {pinches} pinch candidates, {recoveries} recoveries",
            last.as_secs_f32()
        );
        ensure!(processed > 0, "No frames processed");
        Ok(())
    })();
    if run.is_err() {
        let _ = child.kill();
    }
    // A user may close the sandbox with one inference still in flight.
    for _ in 0..50 {
        if child.try_wait()?.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let timed_out = child.try_wait()?.is_none();
    if timed_out {
        let _ = child.kill();
    }
    let status = child.wait()?;
    run?;
    ensure!(
        status.success() || timed_out,
        "Worker stopped with {status}"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_requires_myo_and_excludes_replay_and_sandbox() {
        let valid = |extra: &[&str]| {
            Cli::try_parse_from(
                ["preview", "--lab", "."]
                    .into_iter()
                    .chain(extra.iter().copied()),
            )
            .is_ok()
        };
        assert!(!valid(&["--desktop"]));
        assert!(!valid(&["--desktop", "--myo", "--replay", "trial.ir"]));
        assert!(!valid(&["--desktop", "--myo", "--sandbox"]));
        assert!(!valid(&["--myo", "--replay", "trial.ir"]));
        assert!(!valid(&["--record", "trial.ir", "--sandbox"]));
        assert!(valid(&["--sandbox", "--replay", "trial.ir"]));
        assert!(valid(&["--sandbox", "--myo"]));
        assert!(valid(&["--desktop", "--myo"]));
        assert!(valid(&["--sandbox", "--gain", "75", "--invert-y"]));
        assert!(!valid(&["--desktop", "--myo", "--gain", "500"]));
    }

    #[test]
    fn partial_or_lost_hands_are_never_usable() {
        assert!(decode("pair", 0).unwrap().is_none());
        assert!(decode("none", 0).unwrap().is_none());
        assert!(decode("ambiguous", 0).unwrap().is_none());
        assert!(decode("xyz 1 2 3", 0).is_err());
        let points = (0..63).map(|v| v.to_string()).collect::<Vec<_>>().join(" ");
        assert!(decode(&format!("xyz 4 {points}"), 10).is_err());
        assert!(
            decode(&format!("xyz 4 {points} 0.4 NaN 0.4 1.7"), 10)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            decode(&format!("xyz 4 {points} 0.6 0.7 0.45 1.7"), 10)
                .unwrap()
                .unwrap()
                .joints_mm()[8],
            [24., 25., 26.]
        );
    }
}
