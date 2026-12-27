//! Opt-in COSMIC pointer. The device owner never waits for inference or loginctl.
#[path = "../../src/desktop_session.rs"]
mod desktop_session;

use anyhow::{Context, Result, ensure};
use desktop_session::DesktopSession;
use handrail::output::{PointerOutput, UinputPointerOutput};
use std::{
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const CHECK_INTERVAL: Duration = Duration::from_millis(100);
const MAX_DELAY: Duration = Duration::from_millis(80);
const HEARTBEAT: Duration = Duration::from_millis(180);

struct Tick {
    at: Instant,
    dx: i32,
    dy: i32,
    left: bool,
    wheel: i32,
}

struct Device<P: PointerOutput> {
    pointer: P,
    expires: Option<Instant>,
}

impl<P: PointerOutput> Device<P> {
    fn release(&mut self) -> Result<()> {
        if self.expires.is_some() {
            self.pointer.left_button(false)?;
            self.expires = None;
        }
        Ok(())
    }

    fn apply(&mut self, tick: Tick) -> Result<()> {
        if !tick.left {
            self.release()?;
        }
        ensure!(tick.at.elapsed() < MAX_DELAY, "Desktop sample expired");
        if tick.dx != 0 || tick.dy != 0 {
            self.pointer.move_cursor(tick.dx, tick.dy)?;
            // Never follow a blocked move with a delayed press or wheel event.
            ensure!(tick.at.elapsed() < MAX_DELAY, "Desktop sample expired");
        }
        if tick.left {
            // A failed press may have reached the kernel before the sync
            // failed. Record the release obligation before writing it.
            if self.expires.replace(tick.at + HEARTBEAT).is_none() {
                self.pointer.left_button(true)?;
            }
        } else if tick.wheel != 0 {
            self.pointer.scroll(tick.wheel)?;
        }
        Ok(())
    }

    fn run(mut self, input: mpsc::Receiver<Tick>, ack: mpsc::Sender<Result<()>>) {
        loop {
            // During a drag, expiry ends this owner permanently. A delayed
            // heartbeat can never recreate a drag after watchdog release.
            let tick = match self.expires {
                Some(deadline) => {
                    let wait = deadline.saturating_duration_since(Instant::now());
                    let Ok(tick) = input.recv_timeout(wait) else {
                        break;
                    };
                    if Instant::now() >= deadline {
                        break;
                    }
                    tick
                }
                None => {
                    let Ok(tick) = input.recv() else { break };
                    tick
                }
            };
            let result = self.apply(tick);
            let failed = result.is_err();
            // Never block the watchdog waiting for the caller to read an ack.
            if ack.send(result).is_err() || failed {
                break;
            }
        }
    }
}

impl<P: PointerOutput> Drop for Device<P> {
    fn drop(&mut self) {
        if self.release().is_err() {
            let _ = self.release();
        }
    }
}

pub struct Desktop {
    verify: Box<dyn FnMut() -> Result<()> + Send>,
    checked: Instant,
    held: bool,
    owner: Option<(mpsc::SyncSender<Tick>, thread::JoinHandle<()>)>,
    ack: mpsc::Receiver<Result<()>>,
}

impl Desktop {
    pub fn start() -> Result<Self> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let session = runtime.block_on(DesktopSession::current())?;
        Self::new(UinputPointerOutput::new()?, move || {
            runtime.block_on(async {
                tokio::time::timeout(MAX_DELAY, session.verify())
                    .await
                    .context("Desktop check timed out")?
            })
        })
    }

    fn new(
        pointer: impl PointerOutput + Send + 'static,
        verify: impl FnMut() -> Result<()> + Send + 'static,
    ) -> Result<Self> {
        let (tx, rx) = mpsc::sync_channel(0);
        let (reply, ack) = mpsc::channel();
        let device = Device {
            pointer,
            expires: None,
        };
        let owner = thread::Builder::new()
            .name("handrail-pointer".into())
            .spawn(move || device.run(rx, reply))?;
        Ok(Self {
            verify: Box::new(verify),
            checked: Instant::now(),
            held: false,
            owner: Some((tx, owner)),
            ack,
        })
    }

    fn stop(&mut self) {
        if let Some((tx, owner)) = self.owner.take() {
            drop(tx);
            let _ = owner.join();
        }
    }

    fn emit(&self, tick: Tick) -> Result<()> {
        let (tx, _) = self.owner.as_ref().context("Desktop stopped")?;
        tx.send(tick).context("Desktop watchdog expired")?;
        self.ack.recv().context("Desktop watchdog stopped")?
    }

    /// Supply current button state every control tick, including during a freeze.
    #[cfg(test)]
    fn send(&mut self, dx: i32, dy: i32, left: bool, wheel: i32) -> Result<()> {
        self.guarded(dx, dy, left, wheel, |_| true).map(|_| ())
    }

    pub fn guarded(
        &mut self,
        dx: i32,
        dy: i32,
        left: bool,
        wheel: i32,
        authorized: impl FnOnce(bool) -> bool,
    ) -> Result<bool> {
        let at = Instant::now();
        ensure!(self.owner.is_some(), "Desktop stopped");
        let result = (|| {
            // Release immediately even if verification will time out or fail.
            if self.held && !left {
                self.emit(Tick {
                    at,
                    dx: 0,
                    dy: 0,
                    left: false,
                    wheel: 0,
                })?;
            }
            if (left && !self.held) || self.checked.elapsed() >= CHECK_INTERVAL {
                (self.verify)()?;
                self.checked = at;
            }
            if left || dx != 0 || dy != 0 || wheel != 0 {
                // Session verification can take time. Recheck the Myo and
                // capture clock after it, immediately before authorizing input.
                let needs_frame = (left && !self.held) || dx != 0 || dy != 0 || wheel != 0;
                if !authorized(needs_frame) {
                    if self.held && left {
                        self.emit(Tick {
                            at: Instant::now(),
                            dx: 0,
                            dy: 0,
                            left: false,
                            wheel: 0,
                        })?;
                    }
                    self.held = false;
                    return Ok(false);
                }
                self.emit(Tick {
                    at,
                    dx,
                    dy,
                    left,
                    wheel,
                })?;
            }
            self.held = left;
            Ok(true)
        })();
        if result.is_err() {
            self.stop();
        }
        result
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, PartialEq)]
    enum Event {
        Move(i32, i32),
        Left(bool),
        Scroll(i32),
    }

    struct Recorder(mpsc::Sender<Event>, bool);
    impl PointerOutput for Recorder {
        fn move_cursor(&mut self, x: i32, y: i32) -> Result<()> {
            Ok(self.0.send(Event::Move(x, y))?)
        }
        fn left_button(&mut self, down: bool) -> Result<()> {
            self.0.send(Event::Left(down))?;
            ensure!(!self.1 || !down, "partial press");
            Ok(())
        }
        fn scroll(&mut self, wheel: i32) -> Result<()> {
            Ok(self.0.send(Event::Scroll(wheel))?)
        }
        fn right_button(&mut self, _: bool) -> Result<()> {
            unreachable!()
        }
        fn middle_button(&mut self, _: bool) -> Result<()> {
            unreachable!()
        }
    }

    #[test]
    fn held_ticks_and_recovery_never_press_twice_and_drop_releases() -> Result<()> {
        let (tx, trace) = mpsc::channel();
        let mut desktop = Desktop::new(Recorder(tx, false), || Ok(()))?;
        desktop.send(1, -2, true, 0)?;
        desktop.send(0, 0, true, 0)?;
        desktop.send(3, 4, true, 1)?;
        desktop.send(0, 0, false, -1)?;
        desktop.send(0, 0, true, 0)?;
        drop(desktop);
        use Event::*;
        assert_eq!(
            trace.try_iter().collect::<Vec<_>>(),
            [
                Move(1, -2),
                Left(true),
                Move(3, 4),
                Left(false),
                Scroll(-1),
                Left(true),
                Left(false)
            ]
        );
        Ok(())
    }

    #[test]
    fn every_new_press_needs_a_fresh_session_check() -> Result<()> {
        let (tx, trace) = mpsc::channel();
        let mut desktop = Desktop::new(Recorder(tx, false), || anyhow::bail!("locked"))?;
        assert!(desktop.send(1, 1, true, 0).is_err());
        assert!(desktop.send(2, 3, false, 0).is_err());
        assert!(trace.try_recv().is_err());
        Ok(())
    }

    #[test]
    fn session_loss_and_partial_press_both_force_release() -> Result<()> {
        for partial in [true, false] {
            let (tx, trace) = mpsc::channel();
            let mut first = true;
            let mut desktop = Desktop::new(Recorder(tx, partial), move || {
                ensure!(first, "locked");
                first = false;
                Ok(())
            })?;
            let pressed = desktop.send(0, 0, true, 0);
            if partial {
                assert!(pressed.is_err());
            } else {
                pressed?;
                desktop.checked -= CHECK_INTERVAL;
                assert!(desktop.send(1, 1, true, 0).is_err());
            }
            assert_eq!(
                trace.try_iter().collect::<Vec<_>>(),
                [Event::Left(true), Event::Left(false)]
            );
            assert!(desktop.send(0, 0, true, 0).is_err());
        }
        Ok(())
    }

    #[test]
    fn a_late_tick_cannot_move_press_or_scroll_but_still_releases() {
        for left in [false, true] {
            let (tx, trace) = mpsc::channel();
            let mut device = Device {
                pointer: Recorder(tx, false),
                expires: (!left).then(Instant::now),
            };
            assert!(
                device
                    .apply(Tick {
                        at: Instant::now() - MAX_DELAY,
                        dx: 5,
                        dy: 6,
                        left,
                        wheel: 1
                    })
                    .is_err()
            );
            if !left {
                assert_eq!(trace.try_recv(), Ok(Event::Left(false)));
            }
            assert!(trace.try_recv().is_err());
        }
    }

    #[test]
    fn a_stalled_session_check_cannot_extend_or_resurrect_a_drag() -> Result<()> {
        let (tx, trace) = mpsc::channel();
        let mut first = true;
        let mut desktop = Desktop::new(Recorder(tx, false), move || {
            if !first {
                // Verification is waiting for the independent expiry path.
                assert_eq!(
                    trace.recv_timeout(Duration::from_secs(1)),
                    Ok(Event::Left(true))
                );
                assert_eq!(
                    trace.recv_timeout(Duration::from_secs(1)),
                    Ok(Event::Left(false))
                );
            }
            first = false;
            Ok(())
        })?;
        desktop.send(0, 0, true, 0)?;
        desktop.checked -= CHECK_INTERVAL;
        assert!(desktop.send(1, 1, true, 0).is_err());
        assert!(desktop.send(0, 0, true, 0).is_err());
        Ok(())
    }

    #[test]
    fn disarm_during_verification_cannot_issue_a_click() -> Result<()> {
        let (tx, trace) = mpsc::channel();
        let mut desktop = Desktop::new(Recorder(tx, false), || Ok(()))?;
        assert!(!desktop.guarded(0, 0, true, 0, |needs_frame| !needs_frame)?);
        assert!(trace.try_recv().is_err());
        desktop.send(0, 0, true, 0)?;
        assert!(!desktop.guarded(0, 0, true, 0, |_| false)?);
        assert_eq!(
            trace.try_iter().collect::<Vec<_>>(),
            [Event::Left(true), Event::Left(false)]
        );
        Ok(())
    }
}
