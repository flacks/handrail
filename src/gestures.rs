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
    /// True while a pose bound to `PoseAction::EngagePointer` is held. When
    /// `cfg.engagement_required` is on, the daemon gates IMU cursor deltas
    /// on this flag.
    engaged: bool,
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
            engaged: false,
        }
    }

    pub fn set_config(&mut self, cfg: GestureConfig) {
        self.cfg = cfg;
    }

    /// True when cursor motion should be applied to uinput. False means the
    /// IMU layer can still update its internal reference, but the daemon
    /// must drop the resulting (dx, dy).
    pub fn pointer_active(&self) -> bool {
        self.mode == OperatingMode::Mouse && (!self.cfg.engagement_required || self.engaged)
    }

    /// Whether the engagement pose is currently held. Surfaced for telemetry
    /// (UIs render an "ENGAGED" indicator).
    pub fn engaged(&self) -> bool {
        self.engaged
    }

    /// Apply an externally-chosen operating mode. On a transition out of
    /// `Mouse`, releases any held buttons so we don't strand a press event.
    pub fn set_mode(&mut self, mode: OperatingMode) -> Vec<Action> {
        if self.mode == mode {
            return Vec::new();
        }
        let mut actions = Vec::new();
        if self.mode == OperatingMode::Mouse {
            actions.extend(self.release_all_buttons());
            self.current_hold = None;
            self.engaged = false;
        }
        self.mode = mode;
        actions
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
                actions.extend(self.release_all_buttons());
                self.current_hold = None;
                self.engaged = false;
                actions.push(Action::ArmDetected {
                    arm: *arm,
                    x_direction: *x_direction,
                });
                actions.push(Action::Vibrate(VibrationKind::Medium));
            }

            ClassifierEvent::ArmUnsynced => {
                actions.extend(self.release_all_buttons());
                self.current_hold = None;
                self.engaged = false;
                actions.push(Action::Vibrate(VibrationKind::Long));
            }

            ClassifierEvent::Pose(pose) => {
                actions.extend(self.handle_pose(*pose));
            }

            ClassifierEvent::Locked
            | ClassifierEvent::Unlocked
            | ClassifierEvent::SyncFailed
            | ClassifierEvent::Unknown => {}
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
                let pose = hold.pose;
                actions.extend(self.fire_pose_action(pose));
            }
        }

        actions
    }

    fn handle_pose(&mut self, pose: Pose) -> Vec<Action> {
        let mut actions = Vec::new();

        // Engagement is edge-triggered (not hold-timer driven) so the user
        // feels instant grab/release. Resolve the previous and new pose's
        // engage-binding before mutating any state.
        let prev_engage = self
            .current_hold
            .as_ref()
            .map(|h| self.is_engage_pose(h.pose))
            .unwrap_or(false);
        let new_engage = self.is_engage_pose(pose);

        // Release any held button if we're transitioning to a different pose.
        if let Some(hold) = &self.current_hold
            && hold.pose != pose
        {
            actions.extend(self.release_all_buttons());
        }

        if self.current_hold.as_ref().map(|h| h.pose) != Some(pose) {
            self.current_hold = Some(PoseHold {
                pose,
                started_at: Instant::now(),
                fired: false,
            });
        }

        // Engagement is observed in *every* mode — the calibration wizard
        // runs in Disabled mode and still needs to see `engaged=true` to
        // validate the pose binding. The mode-gated parts (cursor motion,
        // pose-fired clicks) live elsewhere; here we just track state and
        // emit the haptic + recenter so engagement always feels the same.
        match (prev_engage, new_engage) {
            (false, true) => {
                self.engaged = true;
                tracing::info!(
                    "engage ON — pose {} matched EngagePointer binding",
                    pose.default_name()
                );
                actions.push(Action::Recenter);
                actions.push(Action::Vibrate(VibrationKind::Short));
            }
            (true, false) => {
                self.engaged = false;
                tracing::info!("engage OFF — released to {}", pose.default_name());
                actions.extend(self.release_all_buttons());
            }
            _ => {}
        }

        // Diagnostic: if we're in Mouse mode with engagement_required and the
        // user just made a Custom pose that didn't match any EngagePointer
        // binding, log it so the user can confirm the wire-format hex matches
        // what they configured.
        if self.mode == OperatingMode::Mouse
            && self.cfg.engagement_required
            && !self.engaged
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

    /// Fire the configured action for a held pose.
    fn fire_pose_action(&mut self, pose: Pose) -> Vec<Action> {
        if self.mode != OperatingMode::Mouse {
            return vec![];
        }

        let action_kind = match pose {
            Pose::Fist => self.cfg.bindings.fist,
            Pose::FingersSpread => self.cfg.bindings.fingers_spread,
            Pose::WaveIn => self.cfg.bindings.wave_in,
            Pose::WaveOut => self.cfg.bindings.wave_out,
            Pose::Custom(raw) => {
                // Look up by raw hex value among user-defined custom bindings.
                match self
                    .cfg
                    .bindings
                    .custom
                    .iter()
                    .find(|c| c.raw_hex == raw)
                    .map(|c| c.action)
                {
                    Some(a) => a,
                    None => return vec![],
                }
            }
            Pose::Rest | Pose::DoubleTap | Pose::Unknown => return vec![],
        };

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

    /// Is the binding for `pose` configured as `PoseAction::EngagePointer`?
    fn is_engage_pose(&self, pose: Pose) -> bool {
        let action = match pose {
            Pose::Fist => self.cfg.bindings.fist,
            Pose::FingersSpread => self.cfg.bindings.fingers_spread,
            Pose::WaveIn => self.cfg.bindings.wave_in,
            Pose::WaveOut => self.cfg.bindings.wave_out,
            Pose::Custom(raw) => match self
                .cfg
                .bindings
                .custom
                .iter()
                .find(|c| c.raw_hex == raw)
                .map(|c| c.action)
            {
                Some(a) => a,
                None => return false,
            },
            Pose::Rest | Pose::DoubleTap | Pose::Unknown => return false,
        };
        matches!(action, PoseAction::EngagePointer)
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
