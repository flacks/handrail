//! Only the main loop owns the clutch, gesture state, and optional outputs.
//! The drawing process receives positions and status only, never IR frames.
use crate::{
    Cli,
    clutch::{Clutch, State, Status},
    control::Control,
    desktop::Desktop,
};
use anyhow::{Context, Result, ensure};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

struct Window {
    child: Child,
    reset: mpsc::Receiver<()>,
    replay: bool,
}

impl Window {
    fn open(args: &Cli) -> Result<Self> {
        let mut child = Command::new("python3")
            .args(["-B", "-u", "sandbox.py"])
            .current_dir(&args.lab)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let stdout = child.stdout.take().unwrap();
        let (tx, reset) = mpsc::sync_channel(1);
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if line == "reset" {
                    let _ = tx.try_send(());
                }
            }
        });
        Ok(Self {
            child,
            reset,
            replay: args.replay.is_some(),
        })
    }

    fn show(&mut self, c: &Control, myo: Option<Status>) -> Result<()> {
        let b = &c.board;
        let [x, y] = b.cursor;
        let [px, py] = b.puck;
        let [gx, gy] = b.target();
        let mode = if self.replay {
            "Replay"
        } else if myo.is_none() {
            "Leap"
        } else {
            match c.mode {
                State::Armed => "Armed",
                State::Scroll => "Scroll",
                State::Offline => "Offline",
                State::Disarmed => "Disarmed",
            }
        };
        let phase = if c.preview.frozen() {
            "Frozen"
        } else if c.show_parked() {
            "Recenter"
        } else if c.preview.pointing() && !c.preview.armed() && c.mode == State::Armed {
            "Aim"
        } else if !c.tracked {
            "Lost"
        } else if c.down {
            "Pinch"
        } else if c.preview.armed() {
            "Ready"
        } else {
            "Spread"
        };
        let details = myo.map_or_else(String::new, |status| {
            format!(" {:?} {}", status.band, status.pose_name())
        });
        writeln!(
            self.child.stdin.as_mut().unwrap(),
            "{mode} {phase} {x} {y} {px} {py} {gx} {gy} {} {} {}{details}",
            u8::from(b.grab.is_some()),
            b.score,
            b.scroll
        )?;
        Ok(())
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        for _ in 0..30 {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn stop_signal() -> Result<mpsc::Receiver<()>> {
    use tokio::signal::unix::{SignalKind, signal};
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let (mut int, mut term, mut hup) = runtime.block_on(async {
        Ok::<_, std::io::Error>((
            signal(SignalKind::interrupt())?,
            signal(SignalKind::terminate())?,
            signal(SignalKind::hangup())?,
        ))
    })?;
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        runtime.block_on(async move {
            tokio::select! { _=int.recv()=>{}, _=term.recv()=>{}, _=hup.recv()=>{} }
            let _ = tx.send(());
        })
    });
    Ok(rx)
}

pub struct Pilot {
    // Drop the mouse before waiting for the BLE task or UI to finish.
    desktop: Option<Desktop>,
    clutch: Option<Clutch>,
    status: Option<Status>,
    window: Option<Window>,
    stop: mpsc::Receiver<()>,
    pub control: Control,
    pub start: Instant,
    deadline: Option<Instant>,
}

impl Pilot {
    pub fn start(args: &Cli) -> Result<Self> {
        let stop = stop_signal()?;
        let clutch = (args.myo || args.desktop).then(Clutch::start).transpose()?;
        let desktop = args.desktop.then(Desktop::start).transpose()?;
        let window = args.sandbox.then(|| Window::open(args)).transpose()?;
        let start = Instant::now();
        let deadline = args.replay.is_none().then(|| start + args.duration());
        let mut pilot = Self {
            desktop,
            clutch,
            status: None,
            window,
            stop,
            start,
            deadline,
            control: Control::new([args.invert_x, args.invert_y].map(|inv| {
                let gain = f32::from(args.gain) / 100.;
                if inv { -gain } else { gain }
            })),
        };
        pilot.tick()?;
        pilot.send([0; 3])?;
        Ok(pilot)
    }

    pub fn send(&mut self, [dx, dy, wheel]: [i32; 3]) -> Result<()> {
        if let Some(mouse) = &mut self.desktop {
            let accepted = mouse.guarded(dx, dy, self.control.down, wheel, |needs_frame| {
                let mode = self
                    .clutch
                    .as_ref()
                    .map_or(State::Offline, |clutch| clutch.status().mode);
                let now = self.start.elapsed().as_millis() as u64;
                mode == self.control.mode
                    && matches!(mode, State::Armed | State::Scroll)
                    && !self.control.preview.expired(now)
                    && (!needs_frame || self.control.preview.fresh(now))
                    && self.deadline.is_some_and(|d| Instant::now() < d)
                    && matches!(self.stop.try_recv(), Err(mpsc::TryRecvError::Empty))
            })?;
            if !accepted {
                self.control.cancel();
            }
        }
        if let Some(window) = &mut self.window {
            window.show(&self.control, self.status)?;
        }
        Ok(())
    }

    fn tick(&mut self) -> Result<bool> {
        if !matches!(self.stop.try_recv(), Err(mpsc::TryRecvError::Empty))
            || self.deadline.is_some_and(|d| Instant::now() >= d)
        {
            return Ok(false);
        }
        let mut changed = false;
        if let Some(window) = &mut self.window {
            if let Some(status) = window.child.try_wait()? {
                ensure!(status.success(), "Sandbox exited with {status}");
                return Ok(false);
            }
            if window.reset.try_recv().is_ok() {
                self.control.reset();
                changed = true;
            }
        }
        if self.deadline.is_some() {
            // Read once so diagnostics cannot consume a pending release.
            let status = self.clutch.as_ref().map(Clutch::status);
            if let Some(next) = status
                && status != self.status
            {
                if self
                    .status
                    .is_none_or(|old| old.band != next.band || old.mode != next.mode)
                {
                    println!("Myo {:?} · {:?}. {}", next.band, next.mode, next.guidance());
                }
                if next.pose.is_some() && self.status.is_none_or(|old| old.pose != next.pose) {
                    println!("Myo pose  {}", next.pose_name());
                }
                changed = true;
            }
            self.status = status;
            let mode = status.map_or(State::Armed, |s| s.mode);
            changed |= self
                .control
                .poll(self.start.elapsed().as_millis() as u64, mode);
        }
        if changed {
            self.send([0; 3])?;
        }
        Ok(true)
    }

    /// Poll the clutch and clock even if capture or the numerical worker blocks.
    pub fn receive<T>(&mut self, rx: &mpsc::Receiver<T>) -> Result<Option<T>> {
        let waiting = Instant::now();
        loop {
            match rx.recv_timeout(Duration::from_millis(16)) {
                Ok(value) => return Ok(self.tick()?.then_some(value)),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if !self.tick()? {
                        return Ok(None);
                    }
                    if self.desktop.is_some() {
                        self.send([0; 3])?;
                    }
                    ensure!(
                        waiting.elapsed() < Duration::from_secs(2),
                        "No fresh stereo result for two seconds"
                    );
                }
                Err(_) if self.deadline.is_some_and(|end| Instant::now() >= end) => {
                    return Ok(None);
                }
                Err(e) => return Err(e).context("Capture or tracking worker stopped"),
            }
        }
    }
}
