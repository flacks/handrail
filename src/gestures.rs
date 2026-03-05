/// Gesture state machine: classifier events → Actions.
///
/// State diagram:
///
///   [Disconnected]
///     → ArmSynced  → [Locked]          (vibrate Medium)
///
///   [Locked]
///     → ArmUnsynced → [Disconnected]   (vibrate Long)
///     → DoubleTap   → [Unlocked]       (vibrate Short)
///     → Other poses → ignored
///
///   [Unlocked] — mouse is active
///     → rest pose → no action (IMU mouse movement continues)
///     → fist      → LMB press/release
///     → wave_in   → scroll up
///     → wave_out  → scroll down
///     → fingers_spread → RMB click
///     → double_tap → [Locked]          (vibrate Short)
///     → ArmUnsynced → [Disconnected]   (vibrate Long)
///
/// When `require_unlock = false`, ArmSynced goes directly to [Unlocked].
use crate::config::GestureConfig;
use crate::protocol::{ClassifierEvent, Pose};
use std::time::{Duration, Instant};

/// High-level actions emitted to the input layer.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Press or release mouse button 1 (left click).
    LeftButton(ButtonState),
    /// Press or release mouse button 2 (right click).
    RightButton(ButtonState),
    /// Scroll wheel: positive = up, negative = down.
    Scroll(i32),
    /// Vibrate the armband.
    Vibrate(crate::protocol::VibrationKind),
    /// Mouse mode toggled — used for logging/display.
    MouseModeChanged(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonState {
    Pressed,
    Released,
}

/// Internal FSM state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// No arm sync yet (or after arm_unsynced).
    Unsynced,
    /// Arm synced, but mouse locked (double_tap required to unlock).
    Locked,
    /// Mouse active: IMU drives cursor, poses drive clicks.
    Unlocked,
}

/// Tracks the current pose being held and when it started, to apply hold_ms gating.
struct PoseHold {
    pose: Pose,
    started_at: Instant,
    /// Has this hold already fired its action?
    fired: bool,
}

pub struct GestureProcessor {
    cfg: GestureConfig,
    state: State,
    current_hold: Option<PoseHold>,
    /// Whether a button is currently pressed (to generate release events).
    lmb_pressed: bool,
    rmb_pressed: bool,
}

impl GestureProcessor {
    pub fn new(cfg: GestureConfig) -> Self {
        Self {
            cfg,
            state: State::Unsynced,
            current_hold: None,
            lmb_pressed: false,
            rmb_pressed: false,
        }
    }

    /// Returns true if the mouse should currently be active (sending cursor deltas).
    pub fn mouse_active(&self) -> bool {
        self.state == State::Unlocked
    }

    /// Process a classifier event. Returns a list of actions to perform.
    pub fn handle_event(&mut self, event: &ClassifierEvent) -> Vec<Action> {
        let mut actions = Vec::new();

        match event {
            ClassifierEvent::ArmSynced { .. } => {
                // Release any held buttons on arm resync
                actions.extend(self.release_all_buttons());
                self.current_hold = None;

                if self.cfg.require_unlock {
                    self.state = State::Locked;
                } else {
                    self.state = State::Unlocked;
                    actions.push(Action::MouseModeChanged(true));
                }
                actions.push(Action::Vibrate(crate::protocol::VibrationKind::Medium));
            }

            ClassifierEvent::ArmUnsynced => {
                actions.extend(self.release_all_buttons());
                self.current_hold = None;

                let was_active = self.state == State::Unlocked;
                self.state = State::Unsynced;
                if was_active {
                    actions.push(Action::MouseModeChanged(false));
                }
                actions.push(Action::Vibrate(crate::protocol::VibrationKind::Long));
            }

            ClassifierEvent::Pose(pose) => {
                actions.extend(self.handle_pose(*pose));
            }

            // Locked/Unlocked events from firmware (we manage our own lock state,
            // but we can use these for diagnostics if needed)
            ClassifierEvent::Locked | ClassifierEvent::Unlocked | ClassifierEvent::SyncFailed => {}
        }

        actions
    }

    /// Poll — call this at IMU rate (50 Hz) to check for held pose timeouts.
    /// Returns any actions triggered by pose-hold timers expiring.
    pub fn poll(&mut self) -> Vec<Action> {
        let mut actions = Vec::new();

        if let Some(hold) = &mut self.current_hold {
            if !hold.fired {
                let elapsed = hold.started_at.elapsed();
                let threshold = Duration::from_millis(self.cfg.pose_hold_ms);
                if elapsed >= threshold {
                    hold.fired = true;
                    let pose = hold.pose;
                    actions.extend(self.fire_pose_action(pose));
                }
            }
        }

        actions
    }

    fn handle_pose(&mut self, pose: Pose) -> Vec<Action> {
        let mut actions = Vec::new();

        // Release button if transitioning away from a held pose
        if let Some(hold) = &self.current_hold {
            if hold.pose != pose {
                actions.extend(self.release_all_buttons());
            }
        }

        // Update hold tracker
        if self.current_hold.as_ref().map(|h| h.pose) != Some(pose) {
            self.current_hold = Some(PoseHold {
                pose,
                started_at: Instant::now(),
                fired: false,
            });
        }

        // Immediate actions for state-changing poses (don't wait for hold timer)
        match (self.state, pose) {
            (State::Locked, Pose::DoubleTap) => {
                self.state = State::Unlocked;
                self.current_hold = None;
                actions.push(Action::MouseModeChanged(true));
                actions.push(Action::Vibrate(crate::protocol::VibrationKind::Short));
            }
            (State::Unlocked, Pose::DoubleTap) => {
                actions.extend(self.release_all_buttons());
                self.state = State::Locked;
                self.current_hold = None;
                actions.push(Action::MouseModeChanged(false));
                actions.push(Action::Vibrate(crate::protocol::VibrationKind::Short));
            }
            _ => {
                // Other pose actions are gated by hold timer (via poll())
            }
        }

        actions
    }

    /// Fire the action corresponding to a held pose (called after hold_ms).
    fn fire_pose_action(&mut self, pose: Pose) -> Vec<Action> {
        if self.state != State::Unlocked {
            return vec![];
        }

        match pose {
            Pose::Fist => {
                if !self.lmb_pressed {
                    self.lmb_pressed = true;
                    vec![Action::LeftButton(ButtonState::Pressed)]
                } else {
                    vec![]
                }
            }
            Pose::FingersSpread => {
                // Right click: press + immediate release (single click, not hold)
                vec![
                    Action::RightButton(ButtonState::Pressed),
                    Action::RightButton(ButtonState::Released),
                ]
            }
            Pose::WaveIn => {
                vec![Action::Scroll(3)] // scroll up
            }
            Pose::WaveOut => {
                vec![Action::Scroll(-3)] // scroll down
            }
            Pose::Rest | Pose::DoubleTap | Pose::Unknown => vec![],
        }
    }

    /// Release all currently-pressed buttons.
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
        actions
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::GestureConfig;
    use crate::protocol::{Arm, ClassifierEvent, Pose, XDirection};

    fn default_cfg() -> GestureConfig {
        GestureConfig {
            pose_hold_ms: 0, // Instant fire for tests
            require_unlock: true,
        }
    }

    fn arm_synced() -> ClassifierEvent {
        ClassifierEvent::ArmSynced {
            arm: Arm::Right,
            x_direction: XDirection::TowardWrist,
        }
    }

    #[test]
    fn test_initial_state_unsynced() {
        let mut gp = GestureProcessor::new(default_cfg());
        assert!(!gp.mouse_active());
        // Pose events before sync are ignored
        let actions = gp.handle_event(&ClassifierEvent::Pose(Pose::Fist));
        assert!(actions.is_empty());
    }

    #[test]
    fn test_arm_sync_enters_locked() {
        let mut gp = GestureProcessor::new(default_cfg());
        let actions = gp.handle_event(&arm_synced());
        assert!(!gp.mouse_active()); // require_unlock=true → stays locked
        assert!(actions
            .iter()
            .any(|a| matches!(a, Action::Vibrate(crate::protocol::VibrationKind::Medium))));
    }

    #[test]
    fn test_double_tap_unlocks() {
        let mut gp = GestureProcessor::new(default_cfg());
        gp.handle_event(&arm_synced());
        let actions = gp.handle_event(&ClassifierEvent::Pose(Pose::DoubleTap));
        assert!(gp.mouse_active());
        assert!(actions
            .iter()
            .any(|a| matches!(a, Action::MouseModeChanged(true))));
    }

    #[test]
    fn test_double_tap_locks_again() {
        let mut gp = GestureProcessor::new(default_cfg());
        gp.handle_event(&arm_synced());
        gp.handle_event(&ClassifierEvent::Pose(Pose::DoubleTap)); // unlock
        let actions = gp.handle_event(&ClassifierEvent::Pose(Pose::DoubleTap)); // lock
        assert!(!gp.mouse_active());
        assert!(actions
            .iter()
            .any(|a| matches!(a, Action::MouseModeChanged(false))));
    }

    #[test]
    fn test_arm_unsynced_from_unlocked() {
        let mut gp = GestureProcessor::new(default_cfg());
        gp.handle_event(&arm_synced());
        gp.handle_event(&ClassifierEvent::Pose(Pose::DoubleTap)); // unlock
        let actions = gp.handle_event(&ClassifierEvent::ArmUnsynced);
        assert!(!gp.mouse_active());
        assert!(actions
            .iter()
            .any(|a| matches!(a, Action::MouseModeChanged(false))));
        assert!(actions
            .iter()
            .any(|a| matches!(a, Action::Vibrate(crate::protocol::VibrationKind::Long))));
    }

    #[test]
    fn test_no_unlock_required_mode() {
        let cfg = GestureConfig {
            require_unlock: false,
            ..default_cfg()
        };
        let mut gp = GestureProcessor::new(cfg);
        gp.handle_event(&arm_synced());
        assert!(gp.mouse_active()); // should be immediately active
    }

    #[test]
    fn test_fist_fires_lmb_after_hold() {
        let mut gp = GestureProcessor::new(default_cfg()); // pose_hold_ms=0 → instant
        gp.handle_event(&arm_synced());
        gp.handle_event(&ClassifierEvent::Pose(Pose::DoubleTap)); // unlock
        gp.handle_event(&ClassifierEvent::Pose(Pose::Fist)); // start hold
        let actions = gp.poll(); // poll with hold_ms=0 → fires immediately
        assert!(actions
            .iter()
            .any(|a| matches!(a, Action::LeftButton(ButtonState::Pressed))));
    }

    #[test]
    fn test_scroll_up_from_wave_in() {
        let mut gp = GestureProcessor::new(default_cfg());
        gp.handle_event(&arm_synced());
        gp.handle_event(&ClassifierEvent::Pose(Pose::DoubleTap));
        gp.handle_event(&ClassifierEvent::Pose(Pose::WaveIn));
        let actions = gp.poll();
        assert!(actions
            .iter()
            .any(|a| matches!(a, Action::Scroll(v) if *v > 0)));
    }
}
