//! Standalone Myo workspace mode. This path never starts the mouse, Leap or IPC.
use crate::{
    ble::{BleCommand, MyoEvent},
    config::{Config, ImuConfig},
    gestures::{WorkspaceAction, WorkspaceGesture},
    imu::{ArmOrientation, ImuProcessor},
    protocol::{ClassifierEvent, Pose, VibrationKind},
    workspace_output::WorkspaceOutput,
};
use anyhow::{Context, Result, ensure};
#[path = "desktop_session.rs"]
mod desktop_session;
use desktop_session::DesktopSession;
use std::time::{Duration, Instant};
use tokio::{
    signal::unix::{SignalKind, signal},
    sync::mpsc,
};
use tracing::{info, warn};

#[derive(Clone, Copy, Debug, Eq, PartialEq, clap::ValueEnum)]
pub enum Mode {
    Preview,
    Live,
}

struct Controller {
    imu: ImuProcessor,
    gesture: WorkspaceGesture,
    streaming: bool,
    ready: bool,
    last_frame: Option<Instant>,
}

impl Controller {
    fn new(cfg: ImuConfig) -> Self {
        Self {
            imu: ImuProcessor::new(cfg),
            gesture: WorkspaceGesture::new(),
            streaming: false,
            ready: false,
            last_frame: None,
        }
    }

    fn reset(&mut self) {
        self.gesture.reset();
        self.imu.reset();
        self.ready = false;
        self.last_frame = None;
    }

    fn expire(&mut self, now: Instant) {
        if self
            .last_frame
            .is_some_and(|t| now.saturating_duration_since(t) >= crate::ble::STALE_AFTER)
        {
            warn!("IMU stream stalled. Gesture cancelled");
            self.reset();
        }
    }

    fn event(&mut self, event: MyoEvent, now: Instant) -> Option<WorkspaceAction> {
        self.expire(now);
        match event {
            MyoEvent::Streaming(_) => {
                self.reset();
                self.streaming = true;
                info!("Connected. Hold still until the Myo is ready");
            }
            MyoEvent::Hunting { .. } | MyoEvent::Disconnected => {
                self.reset();
                self.streaming = false;
            }
            MyoEvent::Imu(sample) if self.streaming => {
                if self.last_frame.is_none() {
                    info!("Receiving Myo motion");
                }
                self.last_frame = Some(now);
                // The IMU fits bias from every warm-up sample. Restart on motion
                // above the 25°/s rest threshold to avoid learning a sweep as bias.
                let quiet = sample.gyroscope.iter().map(|v| v * v).sum::<f32>() < 25.0 * 25.0;
                if !self.ready && !quiet {
                    self.imu.reset();
                    return None;
                }
                let (dx, dy) =
                    self.imu
                        .process(sample.orientation, sample.gyroscope, sample.accelerometer);
                // Warm-up and rejected samples return (0, 0) even during motion.
                // Require real rest before accepting the first spread of a stream.
                if !self.ready {
                    if self.imu.is_at_rest() {
                        self.ready = true;
                        info!("Myo ready. Spread your fingers to arm");
                    }
                    return None;
                }
                if !self.gesture.armed() && !quiet {
                    return None;
                }
                return self.gesture.sample(dx, dy, now);
            }
            MyoEvent::Classifier(event) if self.streaming => {
                info!(?event, "Myo");
                match event {
                    ClassifierEvent::ArmSynced { arm, x_direction } => {
                        self.reset();
                        self.imu.set_arm(ArmOrientation { arm, x_direction });
                    }
                    ClassifierEvent::ArmUnsynced
                    | ClassifierEvent::Locked
                    | ClassifierEvent::SyncFailed => self.reset(),
                    ClassifierEvent::Pose(_) if self.ready => self.gesture.observe(&event, now),
                    _ => {}
                }
            }
            _ => {}
        }
        None
    }
}

#[derive(Debug, PartialEq, Eq)]
enum EventPolicy {
    Stop,
    Reset,
    Process,
}

fn event_policy(event: &MyoEvent, age: Duration) -> EventPolicy {
    match event {
        MyoEvent::Classifier(ClassifierEvent::Pose(Pose::DoubleTap)) => EventPolicy::Stop,
        MyoEvent::Imu(_) | MyoEvent::Classifier(_) if age >= crate::ble::STALE_AFTER => {
            EventPolicy::Reset
        }
        _ => EventPolicy::Process,
    }
}

pub async fn run(mode: Mode, cfg: Config) -> Result<()> {
    let live = mode == Mode::Live;
    let session = if live {
        Some(DesktopSession::current().await?)
    } else {
        None
    };
    let mut output = WorkspaceOutput::new(live)?;
    let mut term = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut hangup = signal(SignalKind::hangup())?;
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last_check = Instant::now();
    let mut controller = Controller::new(cfg.imu);
    let (tx, mut rx) = mpsc::channel(16);
    let myo = super::spawn_myo_task(cfg.device_address, tx);
    if live {
        info!("LIVE workspace shortcuts enabled");
    } else {
        info!("PREVIEW only. No mouse or keyboard events will be sent");
    }
    info!(
        "Spread until the pulse. Keep spread to switch, or make a fist to carry the focused window. Sweep left or right. Rest between gestures. Double tap or Ctrl+C to stop"
    );
    let mut samples = 0_u64;
    let mut actions = 0_u64;
    let result: Result<()> = async {
        loop {
            tokio::select! {
                biased;
                _ = term.recv() => break,
                _ = interrupt.recv() => break,
                _ = hangup.recv() => break,
                _ = tick.tick() => {
                    controller.expire(Instant::now());
                    if let Some(desktop) = &session && last_check.elapsed() >= Duration::from_secs(1) {
                        desktop.verify().await?;
                        last_check = Instant::now();
                    }
                }
                event = rx.recv() => {
                    let (started, event) = event.context("Myo task stopped")?;
                    match event_policy(&event, started.elapsed()) {
                        EventPolicy::Stop => {
                            info!("Double tap. Stopping");
                            break;
                        }
                        EventPolicy::Reset => {
                            controller.reset();
                            continue;
                        }
                        EventPolicy::Process => {}
                    }
                    if matches!(event, MyoEvent::Imu(_)) { samples += 1; }
                    let armed = controller.gesture.armed();
                    let action = controller.event(event, started);
                    let just_armed = !armed && controller.gesture.armed();
                    if (just_armed || action.is_some()) && let Some(desktop) = &session {
                        desktop.verify().await?;
                        ensure!(started.elapsed() < crate::ble::STALE_AFTER, "Workspace action expired");
                    }
                    if just_armed {
                        info!("Armed");
                        let _ = myo.command_tx.try_send(BleCommand::Vibrate(VibrationKind::Short));
                    }
                    if let Some(action) = action {
                        output.send(action)?;
                        actions += 1;
                        info!(?mode, ?action, "Workspace gesture");
                        let _ = myo.command_tx.try_send(BleCommand::Vibrate(VibrationKind::Medium));
                    } else if armed && !controller.gesture.armed() {
                        info!("Disarmed");
                    }
                }
            }
        }
        Ok(())
    }.await;
    let released = output.release_all();
    drop(output);
    info!(samples, actions, "Workspace controller stopped");
    myo.stop(&mut rx).await;
    released?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{ClassifierEvent, ImuData, Pose};
    use std::time::Duration;
    use tokio::process::Command;

    fn sample(dx: f32) -> MyoEvent {
        MyoEvent::Imu(ImuData {
            orientation: [1., 0., 0., 0.],
            accelerometer: [0., 0., 1.],
            gyroscope: [0., dx, 0.],
        })
    }

    #[test]
    fn a_queued_double_tap_always_stops_even_when_motion_is_stale() {
        let late = crate::ble::STALE_AFTER;
        let stop = MyoEvent::Classifier(ClassifierEvent::Pose(Pose::DoubleTap));
        let spread = MyoEvent::Classifier(ClassifierEvent::Pose(Pose::FingersSpread));
        assert_eq!(event_policy(&stop, Duration::ZERO), EventPolicy::Stop);
        assert_eq!(event_policy(&stop, late), EventPolicy::Stop);
        assert_eq!(event_policy(&spread, late), EventPolicy::Reset);
        assert_eq!(event_policy(&sample(225.), late), EventPolicy::Reset);
        assert_eq!(event_policy(&spread, Duration::ZERO), EventPolicy::Process);
        assert_eq!(
            event_policy(&MyoEvent::Disconnected, late),
            EventPolicy::Process
        );
    }

    #[test]
    fn a_spread_during_imu_warmup_cannot_arm_or_survive_settling() {
        for speed in [0., 225.] {
            let mut controller = Controller::new(ImuConfig::default());
            let start = Instant::now();
            for n in 0..64 {
                let event = match n {
                    0 => MyoEvent::Streaming([0; 6].into()),
                    2 => MyoEvent::Classifier(ClassifierEvent::Pose(Pose::FingersSpread)),
                    1..=26 => sample(speed),
                    27..=54 => sample(0.),
                    _ => sample(225.),
                };
                assert_eq!(
                    controller.event(event, start + Duration::from_millis(20 * n)),
                    None
                );
                assert!(
                    !controller.gesture.armed(),
                    "armed on frame {n} at {speed} deg/s"
                );
            }
        }
    }

    #[test]
    fn a_rejected_gyro_spike_does_not_count_as_still_for_arming() {
        let mut controller = Controller::new(ImuConfig::default());
        let start = Instant::now();
        for n in 0..42 {
            let event = match n {
                0 => MyoEvent::Streaming([0; 6].into()),
                30 => MyoEvent::Classifier(ClassifierEvent::Pose(Pose::FingersSpread)),
                39 => sample(900.),
                _ => sample(0.),
            };
            controller.event(event, start + Duration::from_millis(20 * n));
            assert_eq!(controller.gesture.armed(), n >= 40, "frame {n}");
        }
    }

    #[test]
    fn moving_during_warmup_cannot_poison_the_next_deliberate_sweep() {
        let mut controller = Controller::new(ImuConfig::default());
        let start = Instant::now();
        let mut sent = Vec::new();
        for n in 0..95 {
            let event = match n {
                0 => MyoEvent::Streaming([0; 6].into()),
                1..=28 => sample(225.),
                58 => MyoEvent::Classifier(ClassifierEvent::Pose(Pose::FingersSpread)),
                73.. => sample(225.),
                _ => sample(0.),
            };
            if let Some(action) = controller.event(event, start + Duration::from_millis(20 * n)) {
                sent.push(action);
            }
        }
        assert_eq!(sent, vec![WorkspaceAction::Next]);
    }

    #[test]
    fn preview_from_imu_and_classifier_emits_one_carry_command() {
        let mut controller = Controller::new(ImuConfig::default());
        let start = Instant::now();
        let mut sent = Vec::new();
        for n in 0..72 {
            let event = match n {
                0 => MyoEvent::Streaming([0; 6].into()),
                30 => MyoEvent::Classifier(ClassifierEvent::Pose(Pose::FingersSpread)),
                43 => MyoEvent::Classifier(ClassifierEvent::Pose(Pose::Fist)),
                51.. => sample(225.),
                _ => sample(0.),
            };
            if let Some(action) = controller.event(event, start + Duration::from_millis(20 * n)) {
                sent.push(action);
            }
        }
        assert_eq!(sent, vec![WorkspaceAction::MoveNext]);
    }

    #[test]
    fn stale_or_disconnected_stream_cannot_complete_a_sweep() {
        for lost in [true, false] {
            let mut controller = Controller::new(ImuConfig::default());
            let start = Instant::now();
            controller.event(MyoEvent::Streaming([0; 6].into()), start);
            for n in 1..42 {
                let event = if n == 30 {
                    MyoEvent::Classifier(ClassifierEvent::Pose(Pose::FingersSpread))
                } else {
                    sample(0.)
                };
                controller.event(event, start + Duration::from_millis(20 * n));
            }
            assert!(controller.gesture.armed());
            let later = start + Duration::from_millis(850);
            if lost {
                controller.event(MyoEvent::Disconnected, later);
            } else {
                controller.expire(later + crate::ble::STALE_AFTER);
            }
            assert!(!controller.gesture.armed());
            for n in 1..35 {
                assert_eq!(
                    controller.event(sample(225.), later + Duration::from_millis(200 + 20 * n)),
                    None
                );
            }
        }
    }

    // An explicit opt-in smoke test for the target machine. Never call send().
    #[tokio::test]
    #[ignore = "requires an active COSMIC session and writable /dev/uinput"]
    async fn cosmic_session_and_udev_keyboard_without_keypresses() -> Result<()> {
        DesktopSession::current().await?;
        let _instance = super::super::acquire_controller_lock()?;
        let _keyboard = WorkspaceOutput::new(true)?;
        for _ in 0..30 {
            for entry in std::fs::read_dir("/sys/class/input")? {
                let path = entry?.path();
                let name = path.file_name().unwrap().to_string_lossy();
                if !name.starts_with("event") {
                    continue;
                }
                if std::fs::read_to_string(path.join("device/name"))
                    .unwrap_or_default()
                    .trim()
                    != "handrail workspace keyboard"
                {
                    continue;
                }
                let properties = Command::new("udevadm")
                    .args(["info", "--query=property", "--name"])
                    .arg(format!("/dev/input/{name}"))
                    .output()
                    .await?;
                if properties.status.success()
                    && String::from_utf8_lossy(&properties.stdout)
                        .lines()
                        .any(|line| line == "ID_INPUT_KEYBOARD=1")
                {
                    return Ok(());
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        anyhow::bail!("udev did not identify the Handrail device as a keyboard")
    }
}
