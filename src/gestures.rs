/// Gesture state machine: classifier events → Actions.
///
/// In the post-OperatingMode redesign, this module is no longer the source
/// of truth for "is the mouse active?". The daemon owns an `OperatingMode`
/// that the GUI/TUI controls explicitly; the gesture processor is told the
/// current mode via `set_mode()` and gates pose actions accordingly.
///
/// Arm-sync events still flow through here (to vibrate, reset on sync, and
/// emit `ArmDetected` for axis-mapping), but the lock/unlock concept is gone.
/// Double-tap is a no-op by default; if the user opts into
/// `safety_double_tap_disable`, double-tap from `Mouse` mode flips to
/// `Disabled` so the user can kill cursor control from the band itself.
use crate::config::{GestureConfig, OperatingMode, PoseAction};
use crate::protocol::{Arm, ClassifierEvent, Pose, VibrationKind, XDirection};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    LeftButton(ButtonState),
    RightButton(ButtonState),
    MiddleButton(ButtonState),
    Scroll(i32),
    Vibrate(VibrationKind),
    /// Arm orientation reported by the Myo classifier — used by IMU layer to
    /// flip axis signs.
    ArmDetected {
        arm: Arm,
        x_direction: XDirection,
    },
    /// Force-recenter the IMU pointing reference (kills accumulated drift).
    Recenter,
    /// Request that the daemon switch to the given mode. Currently only used
    /// by the safety-double-tap path.
    RequestMode(OperatingMode),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonState {
    Pressed,
    Released,
}

struct PoseHold {
    pose: Pose,
    action: PoseAction,
    started_at: Instant,
    fired: bool,
}

pub struct GestureProcessor {
    cfg: GestureConfig,
    mode: OperatingMode,
    current_hold: Option<PoseHold>,
    lmb_pressed: bool,
    rmb_pressed: bool,
    mmb_pressed: bool,
}

impl GestureProcessor {
    pub fn new(cfg: GestureConfig, initial_mode: OperatingMode) -> Self {
        Self {
            cfg,
            mode: initial_mode,
            current_hold: None,
            lmb_pressed: false,
            rmb_pressed: false,
            mmb_pressed: false,
        }
    }

    pub fn set_config(&mut self, cfg: GestureConfig) {
        self.cfg = cfg;
    }

    /// Clear all transient state, leaving the configured mode unchanged.
    /// The caller must deliver any returned releases, even on source loss.
    pub fn reset_input(&mut self) -> Vec<Action> {
        self.current_hold = None;
        self.release_all_buttons()
    }

    /// True when cursor motion should be applied to uinput. False means the
    /// IMU layer can still update its internal reference, but the daemon
    /// must drop the resulting (dx, dy).
    pub fn pointer_active(&self) -> bool {
        self.mode == OperatingMode::Mouse && (!self.cfg.engagement_required || self.engaged())
    }

    /// An intentional drag retains motion until the button comes up.
    /// Only a fresh engage pose can authorize a subsequent action.
    pub fn engaged(&self) -> bool {
        self.engage_pose_held() || (self.cfg.engagement_required && self.lmb_pressed)
    }

    fn engage_pose_held(&self) -> bool {
        self.current_hold
            .as_ref()
            .is_some_and(|hold| hold.action == PoseAction::EngagePointer)
    }

    /// Do not carry either calibration poses or presses across a mode switch.
    pub fn set_mode(&mut self, mode: OperatingMode) -> Vec<Action> {
        if self.mode == mode {
            return Vec::new();
        }
        self.mode = mode;
        self.reset_input()
    }

    pub fn mode(&self) -> OperatingMode {
        self.mode
    }

    /// Convenience for the IMU forwarding path.
    pub fn mouse_active(&self) -> bool {
        self.mode == OperatingMode::Mouse
    }

    pub fn handle_event(&mut self, event: &ClassifierEvent) -> Vec<Action> {
        let mut actions = Vec::new();

        match event {
            ClassifierEvent::ArmSynced { arm, x_direction } => {
                actions.extend(self.reset_input());
                actions.push(Action::ArmDetected {
                    arm: *arm,
                    x_direction: *x_direction,
                });
                actions.push(Action::Vibrate(VibrationKind::Medium));
            }

            ClassifierEvent::ArmUnsynced => {
                actions.extend(self.reset_input());
                actions.push(Action::Vibrate(VibrationKind::Long));
            }

            ClassifierEvent::Pose(pose) => {
                actions.extend(self.handle_pose(*pose));
            }

            ClassifierEvent::Locked | ClassifierEvent::SyncFailed => {
                actions.extend(self.reset_input())
            }
            ClassifierEvent::Unlocked | ClassifierEvent::Unknown => {}
        }

        actions
    }

    /// Tick the hold timer (call at IMU rate). Fires actions for held poses
    /// once they pass `pose_hold_ms`.
    pub fn poll(&mut self) -> Vec<Action> {
        let mut actions = Vec::new();

        if let Some(hold) = &mut self.current_hold
            && !hold.fired
        {
            let elapsed = hold.started_at.elapsed();
            let threshold = Duration::from_millis(self.cfg.pose_hold_ms);
            if elapsed >= threshold {
                hold.fired = true;
                let action = hold.action;
                actions.extend(self.fire_pose_action(action));
            }
        }

        actions
    }

    fn handle_pose(&mut self, pose: Pose) -> Vec<Action> {
        if self
            .current_hold
            .as_ref()
            .is_some_and(|hold| hold.pose == pose)
        {
            return Vec::new();
        }
        let mut actions = self.release_all_buttons();

        // Engagement is edge-triggered (not hold-timer driven) so the user
        // feels instant grab/release. Resolve the previous and new pose's
        // engage-binding before mutating any state.
        let prev_engage = self.engage_pose_held();
        let binding = self.binding_for(pose);
        let new_engage = binding == PoseAction::EngagePointer;

        // A new pose consumes the preceding engage gesture once. Neither
        // duplicate classifier reports nor a sequence of other poses can
        // use the old engagement to start additional clicks or scrolling.
        let action = if self.cfg.engagement_required
            && !prev_engage
            && !matches!(binding, PoseAction::EngagePointer | PoseAction::Recenter)
        {
            PoseAction::None
        } else {
            binding
        };
        self.current_hold = Some(PoseHold {
            pose,
            action,
            started_at: Instant::now(),
            fired: false,
        });

        // Engagement is observed in *every* mode — the calibration wizard
        // runs in Disabled mode and still needs to see `engaged=true` to
        // validate the pose binding. The mode-gated parts (cursor motion,
        // pose-fired clicks) live elsewhere; here we just track state and
        // emit the haptic + recenter so engagement always feels the same.
        match (prev_engage, new_engage) {
            (false, true) => {
                tracing::info!(
                    "engage ON — pose {} matched EngagePointer binding",
                    pose.default_name()
                );
                actions.push(Action::Recenter);
                actions.push(Action::Vibrate(VibrationKind::Short));
            }
            (true, false) => {
                tracing::info!("engage OFF — released to {}", pose.default_name());
            }
            _ => {}
        }

        // Diagnostic: if we're in Mouse mode with engagement_required and the
        // user just made a Custom pose that didn't match any EngagePointer
        // binding, log it so the user can confirm the wire-format hex matches
        // what they configured.
        if self.mode == OperatingMode::Mouse
            && self.cfg.engagement_required
            && !self.engaged()
            && let Pose::Custom(raw) = pose
        {
            let bound = self
                .cfg
                .bindings
                .custom
                .iter()
                .find(|c| c.raw_hex == raw)
                .map(|c| c.action);
            match bound {
                None => tracing::warn!(
                    "Custom pose {:#06x} has no binding — cursor will stay frozen. Add a binding via GUI/TUI.",
                    raw
                ),
                Some(a) if !matches!(a, PoseAction::EngagePointer) => tracing::debug!(
                    "Custom pose {:#06x} bound to {:?}, not EngagePointer.",
                    raw,
                    a
                ),
                Some(_) => {} // EngagePointer — handled above
            }
        }

        // Double-tap: only acts if the user opted in to the safety toggle. From
        // Mouse mode we drop to Disabled (kill switch); from Disabled we stay
        // disabled (we deliberately don't auto-enable from the band — mode
        // changes are explicit through GUI/TUI by design).
        if pose == Pose::DoubleTap
            && self.cfg.safety_double_tap_disable
            && self.mode == OperatingMode::Mouse
        {
            actions.extend(self.release_all_buttons());
            self.current_hold = None;
            actions.push(Action::RequestMode(OperatingMode::Disabled));
            actions.push(Action::Vibrate(VibrationKind::Short));
        }

        actions
    }

    fn binding_for(&self, pose: Pose) -> PoseAction {
        match pose {
            Pose::Fist => self.cfg.bindings.fist,
            Pose::FingersSpread => self.cfg.bindings.fingers_spread,
            Pose::WaveIn => self.cfg.bindings.wave_in,
            Pose::WaveOut => self.cfg.bindings.wave_out,
            Pose::Custom(raw) => self
                .cfg
                .bindings
                .custom
                .iter()
                .find(|c| c.raw_hex == raw)
                .map_or(PoseAction::None, |c| c.action),
            Pose::Rest | Pose::DoubleTap | Pose::Unknown => PoseAction::None,
        }
    }

    /// Fire the configured action for a held pose.
    fn fire_pose_action(&mut self, action_kind: PoseAction) -> Vec<Action> {
        if self.mode != OperatingMode::Mouse {
            return vec![];
        }

        match action_kind {
            PoseAction::None => vec![],
            PoseAction::LeftClick => vec![
                Action::LeftButton(ButtonState::Pressed),
                Action::LeftButton(ButtonState::Released),
            ],
            PoseAction::RightClick => vec![
                Action::RightButton(ButtonState::Pressed),
                Action::RightButton(ButtonState::Released),
            ],
            PoseAction::MiddleClick => vec![
                Action::MiddleButton(ButtonState::Pressed),
                Action::MiddleButton(ButtonState::Released),
            ],
            PoseAction::LeftButtonHold => {
                if !self.lmb_pressed {
                    self.lmb_pressed = true;
                    vec![Action::LeftButton(ButtonState::Pressed)]
                } else {
                    vec![]
                }
            }
            PoseAction::ScrollUp => vec![Action::Scroll(3)],
            PoseAction::ScrollDown => vec![Action::Scroll(-3)],
            PoseAction::Recenter => vec![Action::Recenter],
            // Engagement is edge-triggered in `handle_pose` for
            // responsiveness; the hold-timer fire path is a no-op.
            PoseAction::EngagePointer => vec![],
        }
    }

    fn release_all_buttons(&mut self) -> Vec<Action> {
        let mut actions = Vec::new();
        if self.lmb_pressed {
            self.lmb_pressed = false;
            actions.push(Action::LeftButton(ButtonState::Released));
        }
        if self.rmb_pressed {
            self.rmb_pressed = false;
            actions.push(Action::RightButton(ButtonState::Released));
        }
        if self.mmb_pressed {
            self.mmb_pressed = false;
            actions.push(Action::MiddleButton(ButtonState::Released));
        }
        actions
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceAction {
    Previous,
    Next,
    MovePrevious,
    MoveNext,
}

/// Command mode consumes the same screen-relative deltas as pointer mode.
/// A spread must be held before a sweep. The next command requires rest.
#[derive(Default)]
pub struct WorkspaceGesture {
    phase: WorkspacePhase,
}

#[derive(Default)]
enum WorkspacePhase {
    #[default]
    Idle,
    Spreading(Instant),
    Armed {
        started: Instant,
        fist: Option<Instant>,
        sweep: Option<Sweep>,
    },
    WaitForRest,
}

struct Sweep {
    started: Instant,
    horizontal: i32,
    vertical: u32,
}

impl WorkspaceGesture {
    const SPREAD_HOLD: Duration = Duration::from_millis(180);
    const COMMAND_WINDOW: Duration = Duration::from_secs(2);
    // At 50 Hz and default Canvas Gyro gain, 125°/s maps to 18 units
    // per sample. Require about nine such samples and at least four
    // even for the fastest movements. Never integrate slow drift.
    const MIN_STEP: u32 = 6;
    const STEP_CAP: i32 = 40;
    const SWEEP_DISTANCE: i32 = 160;
    const MAX_VERTICAL: u32 = 60;
    const SWEEP_WINDOW: Duration = Duration::from_millis(360);

    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.phase = WorkspacePhase::Idle;
    }

    pub fn observe(&mut self, event: &ClassifierEvent, now: Instant) {
        use WorkspacePhase::*;
        match (&mut self.phase, event) {
            (_, ClassifierEvent::Pose(Pose::Rest) | ClassifierEvent::ArmSynced { .. }) => {
                self.reset()
            }
            (Idle, ClassifierEvent::Pose(Pose::FingersSpread)) => self.phase = Spreading(now),
            (Idle, ClassifierEvent::Unlocked) => {}
            (
                Spreading(_) | Armed { fist: None, .. },
                ClassifierEvent::Pose(Pose::FingersSpread),
            ) => {}
            (
                Armed {
                    sweep: None, fist, ..
                },
                ClassifierEvent::Pose(Pose::Fist),
            ) => {
                fist.get_or_insert(now);
            }
            (Armed { fist: Some(_), .. }, ClassifierEvent::Pose(Pose::Fist)) => {}
            _ => self.phase = WaitForRest,
        }
    }

    pub fn armed(&self) -> bool {
        matches!(self.phase, WorkspacePhase::Armed { .. })
    }

    pub fn sample(&mut self, dx: i32, dy: i32, now: Instant) -> Option<WorkspaceAction> {
        let still = dx.unsigned_abs().max(dy.unsigned_abs()) < Self::MIN_STEP;
        match &mut self.phase {
            WorkspacePhase::Spreading(started) | WorkspacePhase::Armed { started, .. }
                if now.duration_since(*started) >= Self::SPREAD_HOLD + Self::COMMAND_WINDOW =>
            {
                self.phase = WorkspacePhase::WaitForRest;
            }
            WorkspacePhase::Spreading(started)
                if still && now.duration_since(*started) >= Self::SPREAD_HOLD =>
            {
                self.phase = WorkspacePhase::Armed {
                    started: *started,
                    sweep: None,
                    fist: None,
                };
            }
            WorkspacePhase::Armed { sweep, fist, .. } => {
                if fist.is_some_and(|start| now.duration_since(start) < Duration::from_millis(100))
                {
                    return None;
                }
                if sweep.is_none() && still {
                    return None;
                }
                let sweep = sweep.get_or_insert(Sweep {
                    started: now,
                    horizontal: 0,
                    vertical: 0,
                });
                sweep.vertical += dy.unsigned_abs();
                if now.duration_since(sweep.started) > Self::SWEEP_WINDOW
                    || sweep.vertical > Self::MAX_VERTICAL
                    || (dx.unsigned_abs() >= Self::MIN_STEP && dx.signum() * sweep.horizontal < 0)
                {
                    self.phase = WorkspacePhase::WaitForRest;
                    return None;
                }
                if dx.unsigned_abs() >= Self::MIN_STEP {
                    sweep.horizontal += dx.clamp(-Self::STEP_CAP, Self::STEP_CAP);
                }
                if sweep.horizontal.abs() >= Self::SWEEP_DISTANCE {
                    let action = match (fist.is_some(), sweep.horizontal > 0) {
                        (false, false) => WorkspaceAction::Previous,
                        (false, true) => WorkspaceAction::Next,
                        (true, false) => WorkspaceAction::MovePrevious,
                        (true, true) => WorkspaceAction::MoveNext,
                    };
                    self.phase = WorkspacePhase::WaitForRest;
                    return Some(action);
                }
            }
            _ => {}
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{GestureConfig, OperatingMode, PoseAction, PoseBindings};
    use crate::protocol::{Arm, ClassifierEvent, Pose, XDirection};

    fn default_cfg() -> GestureConfig {
        GestureConfig {
            pose_hold_ms: 0,
            require_unlock: false,
            safety_double_tap_disable: false,
            engagement_required: false,
            bindings: PoseBindings::default(),
        }
    }

    fn arm_synced() -> ClassifierEvent {
        ClassifierEvent::ArmSynced {
            arm: Arm::Right,
            x_direction: XDirection::TowardWrist,
        }
    }

    #[test]
    fn workspace_requires_a_still_spread_before_a_sweep() {
        let start = Instant::now();
        let mut gesture = WorkspaceGesture::new();
        gesture.observe(&ClassifierEvent::Pose(Pose::FingersSpread), start);
        for i in 1..=25 {
            assert_eq!(
                gesture.sample(50, 0, start + Duration::from_millis(i * 20)),
                None
            );
            assert!(!gesture.armed());
        }
    }

    #[test]
    fn workspace_arms_normally_after_a_myo_unlock_notice() {
        let start = Instant::now();
        let mut gesture = WorkspaceGesture::new();
        gesture.observe(&arm_synced(), start);
        gesture.observe(&ClassifierEvent::Unlocked, start);
        gesture.observe(&ClassifierEvent::Pose(Pose::FingersSpread), start);
        gesture.sample(0, 0, start + Duration::from_millis(200));
        assert!(gesture.armed());
    }

    #[test]
    fn workspace_rejects_drift_diagonals_stale_and_reversed_motion() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        for (dx, dy, interval) in [
            (3, 0, 20),
            (19, 17, 20),
            (0, 80, 20),
            (8, 0, 60),
            (-12, 0, 20),
        ] {
            let mut gesture = WorkspaceGesture::new();
            gesture.observe(&ClassifierEvent::Pose(Pose::FingersSpread), start);
            gesture.sample(0, 0, at(200));
            assert!(gesture.armed());
            if dx < 0 {
                gesture.sample(20, 0, at(210));
            }
            for i in 1..=50 {
                assert_eq!(
                    gesture.sample(dx, dy, at(200 + i * interval)),
                    None,
                    "dx={dx}, dy={dy}, dt={interval}"
                );
            }
            if dy > 0 {
                assert!(!gesture.armed());
            }
        }
    }

    #[test]
    fn workspace_timeout_and_reset_discard_arming_and_partial_motion() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let spread = ClassifierEvent::Pose(Pose::FingersSpread);
        let mut gesture = WorkspaceGesture::new();
        gesture.observe(&spread, start);
        gesture.sample(0, 0, at(200));
        assert!(gesture.armed());
        gesture.sample(0, 0, at(2300));
        assert!(!gesture.armed());
        gesture.reset();
        gesture.observe(&spread, at(2400));
        gesture.sample(0, 0, at(4700));
        assert!(!gesture.armed());
        gesture.reset();
        gesture.observe(&spread, at(4800));
        gesture.sample(0, 0, at(5000));
        gesture.sample(60, 0, at(5020));
        gesture.reset();
        assert!(!gesture.armed());
        for i in 1..=10 {
            assert_eq!(gesture.sample(60, 0, at(5020 + i * 20)), None);
        }
    }

    #[test]
    fn workspace_fist_before_sweep_moves_window() {
        for (dx, expected) in [
            (-20, WorkspaceAction::MovePrevious),
            (20, WorkspaceAction::MoveNext),
        ] {
            let mut gesture = WorkspaceGesture::new();
            let start = Instant::now();
            let at = |ms| start + Duration::from_millis(ms);
            gesture.observe(&arm_synced(), start);
            gesture.observe(&ClassifierEvent::Pose(Pose::FingersSpread), start);
            gesture.sample(0, 0, at(200));
            gesture.observe(&ClassifierEvent::Pose(Pose::Fist), at(250));
            // Curling the hand can jerk the band. Ignore this transition.
            for i in 1..=4 {
                assert_eq!(gesture.sample(-80, 0, at(250 + 20 * i)), None);
            }
            assert!(gesture.armed());
            let actions: Vec<_> = (1..=20)
                .filter_map(|i| gesture.sample(dx, 1, at(350 + i * 20)))
                .collect();
            assert_eq!(actions, [expected]);
        }
    }

    #[test]
    fn workspace_spread_then_sweep_fires_once_until_rest() {
        let mut gesture = WorkspaceGesture::new();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let spread = ClassifierEvent::Pose(Pose::FingersSpread);
        gesture.observe(&spread, start);
        assert_eq!(gesture.sample(0, 0, at(100)), None);
        assert!(!gesture.armed());
        assert_eq!(gesture.sample(0, 0, at(200)), None);
        assert!(gesture.armed());
        let actions: Vec<_> = (1..=20)
            .filter_map(|i| gesture.sample(18, -1, at(200 + i * 20)))
            .collect();
        assert_eq!(actions, [WorkspaceAction::Next]);
        assert!(!gesture.armed());
        gesture.observe(&spread, at(700));
        assert_eq!(gesture.sample(0, 0, at(950)), None);
        assert!(!gesture.armed());
        gesture.observe(&ClassifierEvent::Pose(Pose::Rest), at(1000));
        gesture.observe(&spread, at(1050));
        gesture.sample(0, 0, at(1250));
        let actions: Vec<_> = (1..=20)
            .filter_map(|i| gesture.sample(-18, 1, at(1250 + i * 20)))
            .collect();
        assert_eq!(actions, [WorkspaceAction::Previous]);
    }

    #[test]
    fn defaults_to_disabled_and_ignores_poses() {
        let mut gp = GestureProcessor::new(default_cfg(), OperatingMode::default());
        assert!(!gp.mouse_active());
        gp.handle_event(&arm_synced());
        gp.handle_event(&ClassifierEvent::Pose(Pose::Fist));
        let actions = gp.poll();
        // Fist would normally do LeftButtonHold, but we're in Disabled mode.
        assert!(
            actions.is_empty(),
            "expected no actions while disabled, got {:?}",
            actions
        );
    }

    #[test]
    fn arm_sync_emits_arm_detected_in_any_mode() {
        let mut gp = GestureProcessor::new(default_cfg(), OperatingMode::Disabled);
        let actions = gp.handle_event(&arm_synced());
        assert!(actions.iter().any(|a| matches!(
            a,
            Action::ArmDetected {
                arm: Arm::Right,
                x_direction: XDirection::TowardWrist
            }
        )));
    }

    #[test]
    fn set_mode_to_mouse_enables_pose_actions() {
        let mut gp = GestureProcessor::new(default_cfg(), OperatingMode::Disabled);
        gp.set_mode(OperatingMode::Mouse);
        gp.handle_event(&arm_synced());
        gp.handle_event(&ClassifierEvent::Pose(Pose::Fist));
        let actions = gp.poll();
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, Action::LeftButton(ButtonState::Pressed)))
        );
    }

    #[test]
    fn safety_double_tap_disables_from_mouse() {
        let mut cfg = default_cfg();
        cfg.safety_double_tap_disable = true;
        let mut gp = GestureProcessor::new(cfg, OperatingMode::Mouse);
        let actions = gp.handle_event(&ClassifierEvent::Pose(Pose::DoubleTap));
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, Action::RequestMode(OperatingMode::Disabled)))
        );
    }

    #[test]
    fn safety_double_tap_does_not_enable_from_disabled() {
        let mut cfg = default_cfg();
        cfg.safety_double_tap_disable = true;
        let mut gp = GestureProcessor::new(cfg, OperatingMode::Disabled);
        let actions = gp.handle_event(&ClassifierEvent::Pose(Pose::DoubleTap));
        assert!(!actions.iter().any(|a| matches!(a, Action::RequestMode(_))));
    }

    #[test]
    fn double_tap_no_op_when_safety_off() {
        let mut gp = GestureProcessor::new(default_cfg(), OperatingMode::Mouse);
        let actions = gp.handle_event(&ClassifierEvent::Pose(Pose::DoubleTap));
        assert!(!actions.iter().any(|a| matches!(a, Action::RequestMode(_))));
    }

    #[test]
    fn set_mode_releases_held_buttons() {
        let mut gp = GestureProcessor::new(default_cfg(), OperatingMode::Mouse);
        gp.handle_event(&ClassifierEvent::Pose(Pose::Fist));
        gp.poll(); // press LMB
        let actions = gp.set_mode(OperatingMode::Disabled);
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, Action::LeftButton(ButtonState::Released)))
        );
    }

    #[test]
    fn entering_mouse_mode_never_uses_an_old_calibration_pose() {
        let mut cfg = default_cfg();
        cfg.engagement_required = true;
        let mut gp = GestureProcessor::new(cfg, OperatingMode::Disabled);
        gp.handle_event(&ClassifierEvent::Pose(Pose::FingersSpread));
        gp.set_mode(OperatingMode::Mouse);
        assert!(!gp.pointer_active());
        gp.handle_event(&ClassifierEvent::Pose(Pose::Fist));
        assert!(gp.poll().is_empty());
    }

    #[test]
    fn classifier_lock_or_sync_failure_cancels_held_buttons() {
        for event in [ClassifierEvent::Locked, ClassifierEvent::SyncFailed] {
            let mut gp = GestureProcessor::new(default_cfg(), OperatingMode::Mouse);
            gp.handle_event(&ClassifierEvent::Pose(Pose::Fist));
            assert_eq!(gp.poll(), [Action::LeftButton(ButtonState::Pressed)]);
            assert_eq!(
                gp.handle_event(&event),
                [Action::LeftButton(ButtonState::Released)]
            );
            assert!(gp.reset_input().is_empty());
        }
    }

    #[test]
    fn drag_moves_only_from_press_to_release_and_never_repeats() {
        let mut cfg = default_cfg();
        cfg.engagement_required = true;
        let mut gp = GestureProcessor::new(cfg, OperatingMode::Mouse);
        gp.handle_event(&ClassifierEvent::Pose(Pose::FingersSpread));
        assert!(gp.pointer_active());
        let fist = ClassifierEvent::Pose(Pose::Fist);
        gp.handle_event(&fist);
        assert!(
            !gp.pointer_active(),
            "wait out the hold timer before moving"
        );
        assert_eq!(gp.poll(), [Action::LeftButton(ButtonState::Pressed)]);
        assert!(gp.pointer_active() && gp.engaged());
        assert!(gp.handle_event(&fist).is_empty());
        assert!(gp.poll().is_empty());
        assert!(gp.pointer_active());
        assert_eq!(
            gp.handle_event(&ClassifierEvent::Pose(Pose::Rest)),
            [Action::LeftButton(ButtonState::Released)]
        );
        assert!(!gp.engaged() && !gp.pointer_active());
        assert!(gp.reset_input().is_empty());
        gp.handle_event(&fist);
        assert!(gp.poll().is_empty());
    }

    #[test]
    fn mouse_requires_a_fresh_engage_pose_before_each_action() {
        let mut cfg = default_cfg();
        cfg.engagement_required = true;
        let mut gp = GestureProcessor::new(cfg, OperatingMode::Mouse);
        for pose in [Pose::Fist, Pose::WaveOut, Pose::WaveIn] {
            assert!(gp.handle_event(&ClassifierEvent::Pose(pose)).is_empty());
            assert!(gp.poll().is_empty(), "unexpected idle pose action {pose:?}");
        }
        gp.handle_event(&ClassifierEvent::Pose(Pose::FingersSpread));
        gp.handle_event(&ClassifierEvent::Pose(Pose::WaveOut));
        assert_eq!(gp.poll(), [Action::Scroll(-3)]);
        assert!(!gp.pointer_active());
        gp.handle_event(&ClassifierEvent::Pose(Pose::Fist));
        assert!(gp.poll().is_empty());
    }

    #[test]
    fn reset_releases_once_and_cancels_pending_poses_without_changing_mode() {
        let mut gp = GestureProcessor::new(default_cfg(), OperatingMode::Mouse);
        gp.handle_event(&ClassifierEvent::Pose(Pose::Fist));
        assert_eq!(gp.poll(), [Action::LeftButton(ButtonState::Pressed)]);
        assert_eq!(
            gp.reset_input(),
            [Action::LeftButton(ButtonState::Released)]
        );
        assert!(gp.reset_input().is_empty());
        assert!(gp.mouse_active());
        gp.handle_event(&ClassifierEvent::Pose(Pose::Fist));
        assert!(gp.reset_input().is_empty());
        assert!(gp.poll().is_empty());
        gp.handle_event(&ClassifierEvent::Pose(Pose::FingersSpread));
        assert!(gp.engaged());
        assert!(gp.reset_input().is_empty());
        assert!(!gp.engaged());
    }

    #[test]
    fn fingers_spread_default_engages_pointer() {
        // After the engagement-gating redesign, fingers-spread is the
        // default "engage pointer" gesture. Detecting it should immediately
        // (edge-triggered, not after the hold timer) flip engaged=true and
        // emit a Recenter so the engaging arm motion isn't re-emitted.
        let mut gp = GestureProcessor::new(default_cfg(), OperatingMode::Mouse);
        gp.handle_event(&arm_synced());
        let actions = gp.handle_event(&ClassifierEvent::Pose(Pose::FingersSpread));
        assert!(actions.iter().any(|a| matches!(a, Action::Recenter)));
        assert!(gp.engaged());
        // Releasing (band reports Rest) disengages.
        gp.handle_event(&ClassifierEvent::Pose(Pose::Rest));
        assert!(!gp.engaged());
    }

    #[test]
    fn engagement_gates_pointer_active() {
        // engagement_required=true: pointer_active is gated on engaged.
        let mut cfg = default_cfg();
        cfg.engagement_required = true;
        let mut gp = GestureProcessor::new(cfg, OperatingMode::Mouse);
        assert!(!gp.pointer_active(), "not engaged yet");
        gp.handle_event(&arm_synced());
        gp.handle_event(&ClassifierEvent::Pose(Pose::FingersSpread));
        assert!(gp.pointer_active(), "engaged → active");
        gp.handle_event(&ClassifierEvent::Pose(Pose::Rest));
        assert!(!gp.pointer_active(), "released → inactive");
    }

    #[test]
    fn engagement_state_tracks_in_disabled_mode_too() {
        // Calibration runs the daemon in Disabled mode but still needs
        // `engaged` to flip when the user holds the engagement pose, so
        // the GUI can validate the pose binding visually. Pointer still
        // stays inactive (mode != Mouse).
        let mut cfg = default_cfg();
        cfg.engagement_required = true;
        let mut gp = GestureProcessor::new(cfg, OperatingMode::Disabled);
        gp.handle_event(&arm_synced());
        gp.handle_event(&ClassifierEvent::Pose(Pose::FingersSpread));
        assert!(gp.engaged(), "engaged must reflect pose in Disabled mode");
        assert!(
            !gp.pointer_active(),
            "pointer_active must stay false in Disabled mode"
        );
    }

    #[test]
    fn custom_pose_can_engage_pointer() {
        // Custom binding 0x1024 → EngagePointer must engage on pose enter
        // and disengage on pose exit. Mirrors the user's reported
        // configuration ("0x1024 pose as custom pose doesn't engage pointer").
        let mut cfg = default_cfg();
        cfg.engagement_required = true;
        cfg.bindings.custom.push(crate::config::CustomPoseBinding {
            raw_hex: 0x1024,
            name: "pinky_thumb".into(),
            action: PoseAction::EngagePointer,
        });
        let mut gp = GestureProcessor::new(cfg, OperatingMode::Mouse);
        gp.handle_event(&arm_synced());
        let actions = gp.handle_event(&ClassifierEvent::Pose(Pose::Custom(0x1024)));
        assert!(
            gp.engaged(),
            "engaged=false after custom 0x1024 pose, actions={:?}",
            actions
        );
        assert!(actions.iter().any(|a| matches!(a, Action::Recenter)));
        assert!(gp.pointer_active());
        gp.handle_event(&ClassifierEvent::Pose(Pose::Rest));
        assert!(!gp.engaged(), "engaged=true after release");
    }

    #[test]
    fn engagement_off_makes_pointer_always_active_in_mouse_mode() {
        let mut cfg = default_cfg();
        cfg.engagement_required = false;
        let gp = GestureProcessor::new(cfg, OperatingMode::Mouse);
        assert!(gp.pointer_active(), "no gate when not required");
    }

    #[test]
    fn disabled_mode_pointer_inactive_regardless_of_engagement() {
        let mut cfg = default_cfg();
        cfg.engagement_required = false;
        let gp = GestureProcessor::new(cfg, OperatingMode::Disabled);
        assert!(!gp.pointer_active());
    }

    #[test]
    fn custom_binding_recenter() {
        let mut cfg = default_cfg();
        cfg.bindings.fist = PoseAction::Recenter;
        let mut gp = GestureProcessor::new(cfg, OperatingMode::Mouse);
        gp.handle_event(&arm_synced());
        gp.handle_event(&ClassifierEvent::Pose(Pose::Fist));
        let actions = gp.poll();
        assert!(actions.iter().any(|a| matches!(a, Action::Recenter)));
    }

    #[test]
    fn scroll_up_from_wave_in() {
        let mut gp = GestureProcessor::new(default_cfg(), OperatingMode::Mouse);
        gp.handle_event(&arm_synced());
        gp.handle_event(&ClassifierEvent::Pose(Pose::WaveIn));
        let actions = gp.poll();
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, Action::Scroll(v) if *v > 0))
        );
    }
}
