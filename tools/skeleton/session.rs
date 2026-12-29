//! User-started, time-limited original Leap recording for reproducible trials.
use anyhow::{Context, Result, ensure};
use handrail::leap::LeapFrame;
use std::{
    fs::File,
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
    sync::mpsc,
    time::{Duration, Instant},
};

const HEADER: &[u8] = b"handrail-1 f182:0003 640x240 IR8x2 ms+sequence le64\n";
const BYTES: usize = 640 * 240 * 2;
const COUNTDOWN: u64 = 3;
const STEP: Duration = Duration::from_secs(4);
const STALL: Duration = Duration::from_secs(2);
const CLEAR: (&str, &str) = ("CLEAR", "Keep both hands away");
const OPEN: (&str, &str) = ("OPEN", "One hand centred, palm down, fingers apart");
const PINCH: (&str, &str) = ("PINCH", "Touch thumb to index finger and hold");
const RELAX: (&str, &str) = ("RELAX", "Relax last 3, move palm 5 cm sideways from centre");
const CURL: (&str, &str) = ("CURL", "Hold there. Slowly curl the last three fingers");
const MOVE: (&str, &str) = ("MOVE", "Keep those 3 curled. Move palm back to centre");
const SPREAD: (&str, &str) = ("SPREAD", "Spread all fingers and hold still");
const SWEEP: (&str, &str) = ("SWEEP", "Open hand. Move 5 cm left, 5 cm right of centre");
const HOLD: (&str, &str) = ("HOLD", "Hold your hand open and still at centre");
const SLEEVE_STEPS: &[(&str, &str)] = &[CLEAR, OPEN, SWEEP, HOLD, PINCH, OPEN, SWEEP, CLEAR];
const PINCH_STEPS: &[(&str, &str)] = &[CLEAR, OPEN, PINCH, OPEN, PINCH, OPEN, PINCH, CLEAR];
const CURL_STEPS: &[(&str, &str)] = &[
    CLEAR, OPEN, RELAX, CURL, MOVE, SPREAD, RELAX, CURL, MOVE, SPREAD, CLEAR,
];

fn prompts(steps: &[(&str, &str)]) -> impl Iterator<Item = (Duration, String)> {
    let countdown = (1..=COUNTDOWN).rev().map(|n| {
        (
            Duration::from_secs(1),
            format!("Recording starts in {n}..."),
        )
    });
    countdown.chain(steps.iter().enumerate().map(|(i, (action, hint))| {
        let next = steps.get(i + 1).map_or("DONE", |step| step.0);
        (
            STEP,
            format!(
                "{}/{}  {action}   {hint}   |   Next {next}",
                i + 1,
                steps.len()
            ),
        )
    }))
}

fn write_frame(out: &mut impl Write, ms: u64, seq: u64, bytes: &[u8]) -> Result<()> {
    ensure!(bytes.len() == BYTES, "Incomplete stereo pair");
    out.write_all(&ms.to_le_bytes())?;
    out.write_all(&seq.to_le_bytes())?;
    out.write_all(bytes)?;
    Ok(())
}

pub type Frame = (u64, u64, Vec<u8>);

pub fn read_frame(input: &mut impl Read) -> Result<Option<Frame>> {
    let mut meta = [0u8; 16];
    if input.read(&mut meta[..1])? == 0 {
        return Ok(None);
    }
    input.read_exact(&mut meta[1..])?;
    let mut bytes = vec![0u8; BYTES];
    input.read_exact(&mut bytes)?;
    let ms = u64::from_le_bytes(meta[..8].try_into()?);
    let seq = u64::from_le_bytes(meta[8..].try_into()?);
    Ok(Some((ms, seq, bytes)))
}

pub fn open(path: &Path) -> Result<File> {
    let mut file = File::open(path)?;
    let mut header = vec![0; HEADER.len()];
    file.read_exact(&mut header)?;
    ensure!(header == HEADER, "Expected a Handrail stereo trial");
    Ok(file)
}

type Capture = Result<(Instant, LeapFrame)>;

// V4L2 can block on open or read. Keep draining on a separate thread and
// pass only fresh frames to the writer, with no queue to build up latency.
fn stream(tx: &mpsc::SyncSender<Capture>) -> Result<()> {
    let mut camera = super::camera()?;
    loop {
        let frame = camera.next_frame()?;
        if let Err(mpsc::TrySendError::Disconnected(_)) = tx.try_send(Ok((Instant::now(), frame))) {
            return Ok(());
        }
    }
}

fn receive(
    rx: &mpsc::Receiver<Capture>,
    until: Instant,
    stall: Instant,
) -> Result<Option<(Instant, LeapFrame)>> {
    loop {
        let now = Instant::now();
        ensure!(now < stall, "No complete stereo frames for two seconds");
        if now >= until {
            return Ok(None);
        }
        match rx.recv_timeout(until.min(stall) - now) {
            Ok(result) => {
                let (at, frame) = result?;
                ensure!(
                    (frame.width, frame.height) == (640, 240),
                    "Unexpected camera format"
                );
                if frame.complete_stereo() {
                    return Ok(Some((at, frame)));
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(e) => return Err(e).context("Camera stopped during the trial"),
        }
    }
}

pub enum Trial {
    Pinch,
    Curl,
    Sleeves,
}

pub fn record(path: &Path, trial: Trial) -> Result<()> {
    let (tx, rx) = mpsc::sync_channel(0);
    std::thread::spawn(move || {
        if let Err(e) = stream(&tx) {
            let _ = tx.send(Err(e));
        }
    });
    // Confirm the camera works before creating a private file or counting down.
    let startup = Instant::now() + STALL;
    receive(&rx, startup, startup)?;
    let mut out = File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .context("Choose a new path for this private sample")?;
    let steps = match trial {
        Trial::Pinch => PINCH_STEPS,
        Trial::Curl => CURL_STEPS,
        Trial::Sleeves => SLEEVE_STEPS,
    };
    println!(
        "Recording {} seconds of stereo infrared video to {}.",
        STEP.as_secs() * steps.len() as u64,
        path.display()
    );
    println!("Start with both hands away. Use one hand 20–30 cm above the centre of the Leap.");
    match trial {
        Trial::Sleeves => {
            println!("SWEEP slowly from centre to 5 cm left, then 5 cm right of centre.");
            println!("At PINCH, keep the last three fingers extended. Release at OPEN.");
        }
        Trial::Curl => {
            println!("Keep thumb and index apart. Curl only the middle, ring and little fingers.");
            println!("Relax those fingers as you move your palm 5 cm sideways away from centre.");
            println!("Curl them there. Keep them curled on the way back. Spread at centre.");
        }
        Trial::Pinch => println!(
            "Alternate an open palm and a thumb-to-index pinch three times, then move away."
        ),
    }
    println!(
        "Each step lasts {} seconds. Wait for the next line before changing.",
        STEP.as_secs()
    );
    out.write_all(HEADER)?;
    let mut until = Instant::now();
    let start = until + Duration::from_secs(COUNTDOWN);
    let mut stall = until + STALL;
    let mut next = start;
    let mut count = 0;
    for (duration, line) in prompts(steps) {
        println!("{line}");
        until += duration;
        while let Some((at, frame)) = receive(&rx, until, stall)? {
            stall = at + STALL;
            if at < next || at >= until {
                continue;
            }
            write_frame(
                &mut out,
                (at - start).as_millis() as u64,
                frame.frame,
                &frame.bytes,
            )?;
            next = at + Duration::from_millis(30);
            count += 1;
        }
    }
    ensure!(count > 0, "No complete frames");
    out.flush()?;
    println!("Saved {count} stereo pairs. Recording stopped.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn guided_trials_have_countdowns_and_four_second_steps_with_advance_notice() {
        check_prompts(
            PINCH_STEPS,
            &[
                "CLEAR", "OPEN", "PINCH", "OPEN", "PINCH", "OPEN", "PINCH", "CLEAR",
            ],
        );
        check_prompts(
            SLEEVE_STEPS,
            &[
                "CLEAR", "OPEN", "SWEEP", "HOLD", "PINCH", "OPEN", "SWEEP", "CLEAR",
            ],
        );
        check_prompts(
            CURL_STEPS,
            &[
                "CLEAR", "OPEN", "RELAX", "CURL", "MOVE", "SPREAD", "RELAX", "CURL", "MOVE",
                "SPREAD", "CLEAR",
            ],
        );
    }

    fn check_prompts(steps: &[(&str, &str)], actions: &[&str]) {
        let plan: Vec<_> = prompts(steps).collect();
        assert_eq!(plan.len(), 3 + actions.len());
        for (i, (duration, line)) in plan[..3].iter().enumerate() {
            assert_eq!(*duration, Duration::from_secs(1));
            assert!(line.contains(&(3 - i).to_string()));
        }
        for (i, (duration, line)) in plan[3..].iter().enumerate() {
            assert_eq!(*duration, Duration::from_secs(4));
            assert_eq!(line.lines().count(), 1);
            assert!(line.len() <= 80);
            let (now, next) = line.split_once("Next ").unwrap();
            assert!(now.contains(actions[i]));
            assert!(next.contains(actions.get(i + 1).unwrap_or(&"DONE")));
        }
    }

    #[test]
    fn cue_boundaries_are_normal_but_a_stalled_camera_is_an_error() {
        let (_tx, rx) = mpsc::sync_channel(0);
        let now = Instant::now();
        assert!(receive(&rx, now, now + STEP).unwrap().is_none());
        let error = receive(&rx, now + STEP, now).unwrap_err();
        assert!(error.to_string().contains("No complete stereo frames"));
    }

    #[test]
    fn incomplete_stereo_is_skipped_and_camera_errors_are_preserved() {
        let (tx, rx) = mpsc::sync_channel(3);
        let now = Instant::now();
        let frame = |seq, n| LeapFrame {
            frame: seq,
            width: 640,
            height: 240,
            bytes: vec![17; n],
        };
        tx.send(Ok((now, frame(5, 50)))).unwrap();
        tx.send(Ok((now, frame(6, BYTES)))).unwrap();
        tx.send(Err(anyhow::anyhow!("Camera unplugged"))).unwrap();
        let (_, complete) = receive(&rx, now + STEP, now + STALL).unwrap().unwrap();
        assert_eq!(complete.frame, 6);
        let error = receive(&rx, now + STEP, now + STALL).unwrap_err();
        assert_eq!(error.to_string(), "Camera unplugged");
    }

    #[test]
    fn timed_frames_round_trip_and_truncation_is_an_error() {
        let frame = vec![3u8; BYTES];
        let mut out = Vec::new();
        write_frame(&mut out, 100, 17, &frame).unwrap();
        write_frame(&mut out, 145, 23, &frame).unwrap();
        let mut cursor = Cursor::new(&out);
        assert_eq!(
            read_frame(&mut cursor).unwrap(),
            Some((100, 17, frame.clone()))
        );
        assert_eq!(read_frame(&mut cursor).unwrap(), Some((145, 23, frame)));
        assert!(read_frame(&mut cursor).unwrap().is_none());
        assert!(read_frame(&mut Cursor::new(&out[..out.len() / 2 - 1])).is_err());
        assert!(write_frame(&mut out, 1, 1, &[0; 5]).is_err());
    }
}
