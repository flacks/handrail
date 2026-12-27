//! Optional Myo engagement control, independent of the camera and inference loop.

#[path = "../../src/ble.rs"]
#[allow(dead_code)]
mod ble;

use anyhow::{Context, Result};
use ble::{MyoEvent, STALE_AFTER};
use handrail::{
    config,
    protocol::{Arm, ClassifierEvent, Pose, VibrationKind},
};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};

const WAVE_HOLD: Duration = Duration::from_millis(120);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Offline,
    Disarmed,
    Armed,
    Scroll,
}

/// The band can reconnect with working gestures without repeating ArmSynced.
/// Never infer sync from a working motion stream alone.
#[derive(Default)]
enum ArmSync {
    #[default]
    Unconfirmed,
    Synced,
    Lost,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Band {
    Connecting,
    NoMotion,
    Locked,
    Unsynced,
    SyncFailed,
    Waiting,
    Synced,
    Poses,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    pub mode: State,
    pub band: Band,
    pub pose: Option<Pose>,
}

impl Status {
    pub fn pose_name(self) -> String {
        match self.pose {
            None => "none".into(),
            Some(Pose::Custom(_)) => "custom".into(),
            Some(pose) => pose.default_name(),
        }
    }

    pub fn guidance(self) -> &'static str {
        match self.band {
            Band::Connecting => "Connecting. Wake the unplugged band and close other Myo clients.",
            Band::NoMotion => "Waiting for motion data.",
            Band::Locked => "Band locked. If it stays locked, restart the controller.",
            Band::Unsynced => {
                "Arm sync needed. Flex your wrist outward gently and hold until the band vibrates."
            }
            Band::SyncFailed => "Sync failed. Relax, then try a gentler outward wrist flex.",
            Band::Waiting => {
                "Motion data only. Tap thumb to middle finger twice quickly. If no poses appear, sync the band."
            }
            Band::Synced | Band::Poses => match self.mode {
                State::Armed => "Myo engaged. Spread your fingers over the Leap to aim.",
                State::Scroll => "Wave held. Move vertically to scroll.",
                _ => "Myo paused. Tap thumb to middle finger twice quickly, then relax.",
            },
        }
    }
}

#[derive(Default)]
struct Gate {
    streaming: bool,
    locked: bool,
    sync: ArmSync,
    last_imu: Option<Instant>,
    last_pose: Option<(Pose, Instant)>,
    armed: bool,
    pending_release: bool,
}

impl Gate {
    fn disarm(&mut self) {
        self.pending_release |= self.armed;
        self.armed = false;
    }

    // Never carry a tap or a scroll pose through loss of the input stream.
    // Ordinary tap-to-pause still needs duplicate suppression until release.
    fn interrupt(&mut self) {
        self.disarm();
        self.last_pose = None;
    }

    fn expire(&mut self, now: Instant) {
        if self
            .last_imu
            .is_some_and(|t| now.saturating_duration_since(t) >= STALE_AFTER)
        {
            self.interrupt();
            self.last_imu = None;
        }
    }

    fn band(&self) -> Band {
        match self.sync {
            _ if !self.streaming => Band::Connecting,
            ArmSync::Lost => Band::Unsynced,
            ArmSync::Failed => Band::SyncFailed,
            _ if self.locked => Band::Locked,
            _ if self.last_imu.is_none() => Band::NoMotion,
            ArmSync::Synced => Band::Synced,
            ArmSync::Unconfirmed if self.last_pose.is_some() => Band::Poses,
            ArmSync::Unconfirmed => Band::Waiting,
        }
    }

    fn ready(&self) -> bool {
        matches!(self.band(), Band::Waiting | Band::Synced | Band::Poses)
    }

    fn status(&mut self, now: Instant) -> Status {
        Status {
            mode: self.read(now),
            band: self.band(),
            pose: self.last_pose.map(|(pose, _)| pose),
        }
    }

    // Even two taps between frames must deliver a release to the pointer.
    fn read(&mut self, now: Instant) -> State {
        self.expire(now);
        let released = std::mem::take(&mut self.pending_release);
        if !self.ready() {
            State::Offline
        } else if released || !self.armed {
            State::Disarmed
        } else if let Some((Pose::WaveIn | Pose::WaveOut, since)) = self.last_pose
            && now.saturating_duration_since(since) >= WAVE_HOLD
        {
            State::Scroll
        } else {
            State::Armed
        }
    }

    fn event(&mut self, at: Instant, now: Instant, event: MyoEvent) -> Option<VibrationKind> {
        self.expire(now);
        match event {
            MyoEvent::Disconnected | MyoEvent::Hunting { .. } | MyoEvent::Streaming(_) => {
                // BLE initialization explicitly unlocks the Myo. A previously
                // synced band need not send ArmSynced on a new connection.
                *self = Self {
                    streaming: matches!(event, MyoEvent::Streaming(_)),
                    pending_release: self.pending_release || self.armed,
                    ..Self::default()
                };
            }
            MyoEvent::Battery(_) => {}
            _ if !self.streaming => {}
            MyoEvent::Classifier(ClassifierEvent::Locked) => {
                self.interrupt();
                self.locked = true;
            }
            MyoEvent::Classifier(ClassifierEvent::ArmUnsynced) => {
                self.interrupt();
                self.sync = ArmSync::Lost;
            }
            MyoEvent::Classifier(ClassifierEvent::SyncFailed) => {
                self.interrupt();
                self.sync = ArmSync::Failed;
            }
            _ if at > now || now - at >= STALE_AFTER => {
                self.interrupt();
                self.last_imu = None;
            }
            MyoEvent::Imu(_) => self.last_imu = Some(at),
            MyoEvent::Classifier(ClassifierEvent::Unlocked) => self.locked = false,
            MyoEvent::Classifier(ClassifierEvent::ArmSynced { arm, .. }) => {
                self.interrupt();
                self.sync = if arm == Arm::Unknown {
                    ArmSync::Lost
                } else {
                    ArmSync::Synced
                };
                self.last_imu = None;
            }
            MyoEvent::Classifier(ClassifierEvent::Pose(pose)) => {
                if !self.ready() {
                    return None;
                }
                if self.last_pose.is_some_and(|(previous, _)| previous == pose) {
                    return None;
                }
                self.last_pose = Some((pose, at));
                if pose == Pose::DoubleTap {
                    if self.armed {
                        self.disarm();
                        return Some(VibrationKind::Medium);
                    }
                    self.armed = true;
                    return Some(VibrationKind::Short);
                }
            }
            MyoEvent::Classifier(ClassifierEvent::Unknown) => {}
        }
        None
    }
}

pub struct Clutch {
    gate: Arc<Mutex<Gate>>,
    stop: Option<oneshot::Sender<()>>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Clutch {
    pub fn start() -> Result<Self> {
        let path = config::default_config_path().context("Missing Handrail config location")?;
        let address = config::Config::load(&path)?
            .device_address
            .context("Set device_address in the Handrail config to use the Myo clutch")?;
        address
            .parse::<bluer::Address>()
            .context("Invalid Myo device_address")?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let gate = Arc::new(Mutex::new(Gate::default()));
        let shared = gate.clone();
        let (stop, done) = oneshot::channel();
        let worker = std::thread::Builder::new()
            .name("handrail-myo".into())
            .spawn(move || {
                if let Err(e) = runtime.block_on(listen(shared, address, done)) {
                    eprintln!("Myo stopped. {e:#}");
                }
            })?;
        Ok(Self {
            gate,
            stop: Some(stop),
            worker: Some(worker),
        })
    }

    /// Poll from a single controller, including during camera stalls.
    pub fn status(&self) -> Status {
        self.gate.lock().map_or(
            Status {
                mode: State::Offline,
                band: Band::Connecting,
                pose: None,
            },
            |mut gate| gate.status(Instant::now()),
        )
    }
}

impl Drop for Clutch {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

async fn listen(
    gate: Arc<Mutex<Gate>>,
    address: String,
    mut done: oneshot::Receiver<()>,
) -> Result<()> {
    let (tx, mut rx) = mpsc::channel(16);
    let (commands, cmd_rx) = mpsc::channel(2);
    let task = tokio::spawn(ble::run(Some(address), tx, cmd_rx));
    loop {
        let (at, event) = tokio::select! {
            biased;
            _ = &mut done => break,
            event = rx.recv() => match event { Some(value) => value, None => break },
        };
        let Ok(mut gate) = gate.lock() else {
            break;
        };
        if let Some(pulse) = gate.event(at, Instant::now(), event) {
            let _ = commands.try_send(ble::BleCommand::Vibrate(pulse));
        }
    }
    if let Ok(mut gate) = gate.lock() {
        *gate = Gate::default();
    }
    // Closing both channels lets the existing BLE task restore sleep and
    // disconnect cleanly, including during discovery or a pending connect.
    rx.close();
    drop(commands);
    tokio::time::timeout(Duration::from_secs(4), task)
        .await
        .context("BLE shutdown timed out")??
}

#[cfg(test)]
mod tests {
    use super::*;
    use handrail::protocol::ImuData;

    fn imu() -> MyoEvent {
        MyoEvent::Imu(ImuData {
            orientation: [1., 0., 0., 0.],
            accelerometer: [0., 0., 1.],
            gyroscope: [0.; 3],
        })
    }

    fn pose(p: Pose) -> MyoEvent {
        MyoEvent::Classifier(ClassifierEvent::Pose(p))
    }

    fn arm(now: Instant) -> Gate {
        let mut gate = Gate::default();
        gate.event(now, now, MyoEvent::Streaming([0; 6].into()));
        assert_eq!(gate.read(now), State::Offline);
        gate.event(now, now, imu());
        assert_eq!(gate.read(now), State::Disarmed);
        assert_eq!(
            gate.event(now, now, pose(Pose::DoubleTap)),
            Some(VibrationKind::Short)
        );
        assert_eq!(gate.read(now), State::Armed);
        gate
    }

    #[test]
    fn status_separates_motion_pose_sync_and_engagement() {
        use ClassifierEvent::{ArmSynced, ArmUnsynced, Locked, SyncFailed, Unlocked};
        let now = Instant::now();
        let mut gate = Gate::default();
        assert_eq!(gate.status(now).band, Band::Connecting);
        gate.event(now, now, MyoEvent::Streaming([0; 6].into()));
        assert_eq!(gate.status(now).band, Band::NoMotion);
        gate.event(now, now, imu());
        assert_eq!(gate.status(now).band, Band::Waiting);
        gate.event(now, now, pose(Pose::FingersSpread));
        let seen = gate.status(now);
        assert_eq!(seen.mode, State::Disarmed);
        assert_eq!(seen.band, Band::Poses);
        assert_eq!(seen.pose, Some(Pose::FingersSpread));
        for (event, band) in [
            (Locked, Band::Locked),
            (ArmUnsynced, Band::Unsynced),
            (SyncFailed, Band::SyncFailed),
        ] {
            gate.event(now, now, MyoEvent::Classifier(event));
            let status = gate.status(now);
            assert_eq!(status.mode, State::Offline);
            assert_eq!(status.band, band);
            assert_eq!(status.pose, None);
        }
        gate.event(now, now, MyoEvent::Classifier(Unlocked));
        gate.event(
            now,
            now,
            MyoEvent::Classifier(ArmSynced {
                arm: Arm::Left,
                x_direction: handrail::protocol::XDirection::TowardElbow,
            }),
        );
        assert_eq!(gate.status(now).band, Band::NoMotion);
        gate.event(now, now, imu());
        assert_eq!(gate.status(now).band, Band::Synced);
        assert_eq!(gate.status(now).mode, State::Disarmed);
        gate.event(now, now, pose(Pose::DoubleTap));
        assert_eq!(gate.status(now).mode, State::Armed);
        let stale = gate.status(now + STALE_AFTER);
        assert_eq!(stale.band, Band::NoMotion);
        assert_eq!(stale.pose, None);
        assert_eq!(stale.mode, State::Offline);
    }

    #[test]
    fn ignored_early_tap_does_not_consume_the_next_real_tap() {
        let now = Instant::now();
        let mut gate = Gate::default();
        gate.event(now, now, MyoEvent::Streaming([0; 6].into()));
        assert_eq!(gate.event(now, now, pose(Pose::DoubleTap)), None);
        gate.event(now, now, imu());
        assert_eq!(gate.read(now), State::Disarmed);
        let later = now + Duration::from_secs(1);
        gate.event(later, later, imu());
        assert_eq!(
            gate.event(later, later, pose(Pose::DoubleTap)),
            Some(VibrationKind::Short)
        );
        assert_eq!(gate.read(later), State::Armed);
    }

    #[test]
    fn sync_and_lock_transitions_clear_old_taps_without_engaging() {
        use ClassifierEvent::{ArmSynced, ArmUnsynced, Locked, Unlocked};
        let now = Instant::now();
        for (lost, restored) in [
            (Locked, Unlocked),
            (
                ArmUnsynced,
                ArmSynced {
                    arm: Arm::Right,
                    x_direction: handrail::protocol::XDirection::TowardWrist,
                },
            ),
        ] {
            let mut gate = arm(now);
            gate.event(now, now, MyoEvent::Classifier(lost));
            gate.event(now, now, pose(Pose::DoubleTap));
            assert_eq!(gate.read(now), State::Offline);
            gate.event(now, now, MyoEvent::Classifier(restored));
            gate.event(now, now, imu());
            assert_eq!(gate.read(now), State::Disarmed);
            assert_eq!(
                gate.event(now, now, pose(Pose::DoubleTap)),
                Some(VibrationKind::Short)
            );
        }
    }

    #[test]
    fn distinct_taps_toggle_and_waving_only_modifies_an_active_clutch() {
        let now = Instant::now();
        let mut gate = arm(now);
        assert_eq!(gate.event(now, now, pose(Pose::DoubleTap)), None);
        gate.event(now, now, pose(Pose::Rest));
        assert_eq!(
            gate.event(now, now, pose(Pose::DoubleTap)),
            Some(VibrationKind::Medium)
        );
        gate.event(now, now, pose(Pose::WaveIn));
        assert_eq!(gate.read(now), State::Disarmed);
    }

    #[test]
    fn scrolling_needs_a_stable_wave_but_rest_ends_it_without_delay() {
        for wave in [Pose::WaveIn, Pose::WaveOut] {
            let now = Instant::now();
            let mut gate = arm(now);
            gate.event(now, now, pose(wave));
            assert_eq!(gate.read(now), State::Armed);
            let early = now + Duration::from_millis(119);
            gate.event(early, early, pose(wave));
            assert_eq!(gate.read(early), State::Armed);
            let held = now + Duration::from_millis(120);
            assert_eq!(gate.read(held), State::Scroll);
            gate.event(held, held, pose(Pose::Rest));
            assert_eq!(gate.read(held), State::Armed);
        }
    }

    #[test]
    fn disengagement_cannot_be_hidden_between_polls() {
        let now = Instant::now();
        let mut gate = arm(now);
        for p in [Pose::Rest, Pose::DoubleTap, Pose::Rest, Pose::DoubleTap] {
            gate.event(now, now, pose(p));
        }
        assert_eq!(gate.read(now), State::Disarmed);
        assert_eq!(gate.read(now), State::Armed);
    }

    #[test]
    fn stalls_expire_without_a_ble_event_and_fresh_motion_cannot_resume_a_drag() {
        for poll in [true, false] {
            let now = Instant::now();
            let mut gate = arm(now);
            let later = now + STALE_AFTER;
            if poll {
                assert_eq!(gate.read(later), State::Offline);
            }
            gate.event(later, later, imu());
            assert_eq!(gate.read(later), State::Disarmed);
            gate.event(later, later, pose(Pose::Rest));
            gate.event(now, later, pose(Pose::DoubleTap));
            gate.event(later, later, imu());
            assert_eq!(gate.read(later), State::Disarmed);
        }
    }

    #[test]
    fn lock_and_sync_loss_are_independent_and_reconnection_needs_a_new_tap() {
        use ClassifierEvent::{ArmSynced, ArmUnsynced, Locked, SyncFailed, Unlocked};
        use handrail::protocol::XDirection;
        let now = Instant::now();
        let mut gate = arm(now);
        for event in [Locked, ArmUnsynced, SyncFailed, Unlocked] {
            gate.event(now, now, MyoEvent::Classifier(event));
            gate.event(now, now, imu());
            gate.event(now, now, pose(Pose::Rest));
            gate.event(now, now, pose(Pose::DoubleTap));
            assert_eq!(gate.read(now), State::Offline);
        }
        gate.event(
            now,
            now,
            MyoEvent::Classifier(ArmSynced {
                arm: Arm::Left,
                x_direction: XDirection::TowardWrist,
            }),
        );
        gate.event(now, now, imu());
        assert_eq!(gate.read(now), State::Disarmed);
        gate.event(now, now, pose(Pose::Rest));
        gate.event(now, now, pose(Pose::DoubleTap));
        assert_eq!(gate.read(now), State::Armed);
        gate.event(now, now, MyoEvent::Disconnected);
        gate.event(now, now, imu());
        assert_eq!(gate.read(now), State::Offline);
        gate.event(now, now, MyoEvent::Streaming([0; 6].into()));
        gate.event(now, now, imu());
        assert_eq!(gate.read(now), State::Disarmed);
    }
}
