use crate::spatial::{LeapCalibrationStep, LeapTrackingState, LeapTrackingTelemetry};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeapIntentKind {
    None,
    Presence,
    Hover,
    PinchCandidate,
    PinchConfirmed,
    GrabCandidate,
    ScrollCandidate,
    HandLeavingFrame,
}

#[derive(Debug, Clone, Copy)]
pub struct LeapIntentSample {
    pub kind: LeapIntentKind,
    pub confidence: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct MyoMotionSample {
    pub dx: i32,
    pub dy: i32,
    pub mouse_active: bool,
    pub engaged: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct FusionConfig {
    pub intent_threshold: f32,
    pub click_suppression_frames: u8,
    pub leap_hover_suppression_frames: u8,
    pub leap_pointer_activation_frames: u8,
    pub leap_pointer_release_frames: u8,
    pub leap_pointer_pixels_per_unit: f32,
    pub leap_pointer_max_delta: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FusionAction {
    None,
    SuppressMyoMotion,
    LeapPointerMove,
    LeftClick,
}

#[derive(Debug, Clone, Copy)]
pub struct FusionDecision {
    pub action: FusionAction,
    pub dx: i32,
    pub dy: i32,
    pub confidence: f32,
    pub label: &'static str,
}

#[derive(Debug, Clone)]
pub struct FusionState {
    config: FusionConfig,
    suppression_remaining: u8,
    pending_click_confidence: Option<f32>,
    last_intent: LeapIntentSample,
    leap_pointer_active: bool,
    leap_pointer_stable_frames: u8,
    leap_pointer_missing_frames: u8,
    last_leap_fingertip: Option<crate::spatial::LeapFingerTarget>,
}

impl Default for FusionConfig {
    fn default() -> Self {
        Self {
            intent_threshold: 0.75,
            click_suppression_frames: 3,
            leap_hover_suppression_frames: 1,
            leap_pointer_activation_frames: 2,
            leap_pointer_release_frames: 4,
            leap_pointer_pixels_per_unit: 2400.0,
            leap_pointer_max_delta: 180,
        }
    }
}

impl FusionState {
    pub fn new(config: FusionConfig) -> Self {
        Self {
            config,
            suppression_remaining: 0,
            pending_click_confidence: None,
            last_intent: LeapIntentSample {
                kind: LeapIntentKind::None,
                confidence: 0.0,
            },
            leap_pointer_active: false,
            leap_pointer_stable_frames: 0,
            leap_pointer_missing_frames: 0,
            last_leap_fingertip: None,
        }
    }

    pub fn observe_leap(&mut self, intent: LeapIntentSample) {
        self.last_intent = intent;
        if intent.kind == LeapIntentKind::PinchConfirmed
            && intent.confidence >= self.config.intent_threshold
        {
            self.pending_click_confidence = Some(intent.confidence);
            self.suppression_remaining = self.config.click_suppression_frames;
        } else if matches!(
            intent.kind,
            LeapIntentKind::Hover | LeapIntentKind::GrabCandidate | LeapIntentKind::ScrollCandidate
        ) && intent.confidence >= self.config.intent_threshold
        {
            self.suppression_remaining = self.config.leap_hover_suppression_frames;
        }
    }

    pub fn observe_leap_tracking(&mut self, tracking: &LeapTrackingTelemetry) {
        self.observe_leap(leap_intent_from_tracking(tracking));
    }

    pub fn handle_leap_tracking(
        &mut self,
        tracking: &LeapTrackingTelemetry,
    ) -> Option<FusionDecision> {
        if tracking.calibration_step != LeapCalibrationStep::Complete {
            self.clear_leap_output_claim();
            return None;
        }
        self.observe_leap_tracking(tracking);
        let Some(fingertip) = tracking.fingertip else {
            self.observe_missing_leap_pointer();
            return None;
        };

        if !matches!(tracking.state, LeapTrackingState::Pointing)
            || !tracking.mouse_locked
            || tracking.confidence < self.config.intent_threshold
        {
            self.observe_missing_leap_pointer();
            return None;
        }

        self.leap_pointer_missing_frames = 0;
        self.leap_pointer_stable_frames = self.leap_pointer_stable_frames.saturating_add(1);
        if self.leap_pointer_stable_frames < self.config.leap_pointer_activation_frames {
            self.last_leap_fingertip = Some(fingertip);
            return None;
        }

        if !self.leap_pointer_active {
            self.leap_pointer_active = true;
            self.last_leap_fingertip = Some(fingertip);
            return None;
        }

        let previous = self.last_leap_fingertip.replace(fingertip)?;
        let dx = leap_pointer_delta(
            fingertip.x - previous.x,
            self.config.leap_pointer_pixels_per_unit,
            self.config.leap_pointer_max_delta,
        );
        let dy = leap_pointer_delta(
            fingertip.y - previous.y,
            self.config.leap_pointer_pixels_per_unit,
            self.config.leap_pointer_max_delta,
        );

        if dx == 0 && dy == 0 {
            return None;
        }

        Some(FusionDecision {
            action: FusionAction::LeapPointerMove,
            dx,
            dy,
            confidence: tracking.confidence,
            label: "leap_pointer_move",
        })
    }

    fn observe_missing_leap_pointer(&mut self) {
        self.leap_pointer_missing_frames = self.leap_pointer_missing_frames.saturating_add(1);
        if self.leap_pointer_missing_frames >= self.config.leap_pointer_release_frames {
            self.leap_pointer_active = false;
            self.leap_pointer_stable_frames = 0;
            self.last_leap_fingertip = None;
        }
    }

    fn clear_leap_output_claim(&mut self) {
        self.suppression_remaining = 0;
        self.pending_click_confidence = None;
        self.last_intent = LeapIntentSample {
            kind: LeapIntentKind::None,
            confidence: 0.0,
        };
        self.leap_pointer_active = false;
        self.leap_pointer_stable_frames = 0;
        self.leap_pointer_missing_frames = 0;
        self.last_leap_fingertip = None;
    }

    pub fn handle_myo_motion(&mut self, motion: MyoMotionSample) -> FusionDecision {
        if self.suppression_remaining > 0 {
            self.suppression_remaining = self.suppression_remaining.saturating_sub(1);
            let (action, confidence) =
                if let Some(confidence) = self.pending_click_confidence.take() {
                    (FusionAction::LeftClick, confidence)
                } else {
                    (FusionAction::SuppressMyoMotion, self.last_intent.confidence)
                };
            let label = if matches!(action, FusionAction::LeftClick) {
                "leap_click_suppressed_myo"
            } else {
                match self.last_intent.kind {
                    LeapIntentKind::Hover => "leap_hover_suppressed_myo",
                    LeapIntentKind::GrabCandidate => "leap_grab_suppressed_myo",
                    LeapIntentKind::ScrollCandidate => "leap_scroll_suppressed_myo",
                    _ => "leap_intent_suppressed_myo",
                }
            };
            return FusionDecision {
                action,
                dx: 0,
                dy: 0,
                confidence,
                label,
            };
        }

        FusionDecision {
            action: FusionAction::None,
            dx: motion.dx,
            dy: motion.dy,
            confidence: if motion.mouse_active && motion.engaged {
                1.0
            } else {
                0.5
            },
            label: "myo_passthrough",
        }
    }
}

fn leap_pointer_delta(delta: f32, pixels_per_unit: f32, max_delta: i32) -> i32 {
    (delta * pixels_per_unit)
        .round()
        .clamp(-(max_delta as f32), max_delta as f32) as i32
}

pub fn leap_intent_from_tracking(tracking: &LeapTrackingTelemetry) -> LeapIntentSample {
    if tracking.calibration_step != LeapCalibrationStep::Complete {
        return LeapIntentSample {
            kind: LeapIntentKind::None,
            confidence: 0.0,
        };
    }

    let kind = match tracking.state {
        LeapTrackingState::Pointing if tracking.fingertip.is_some() && tracking.mouse_locked => {
            LeapIntentKind::Hover
        }
        LeapTrackingState::Palm if tracking.mouse_locked => LeapIntentKind::GrabCandidate,
        LeapTrackingState::Uncertain => LeapIntentKind::Presence,
        LeapTrackingState::TrackingLost => LeapIntentKind::HandLeavingFrame,
        LeapTrackingState::NoHand | LeapTrackingState::Pointing | LeapTrackingState::Palm => {
            LeapIntentKind::None
        }
    };

    LeapIntentSample {
        kind,
        confidence: tracking.confidence,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn motion(dx: i32, dy: i32) -> MyoMotionSample {
        MyoMotionSample {
            dx,
            dy,
            mouse_active: true,
            engaged: true,
        }
    }

    #[test]
    fn myo_motion_passes_through_without_leap_intent() {
        let mut fusion = FusionState::new(FusionConfig::default());
        let decision = fusion.handle_myo_motion(motion(4, -2));

        assert_eq!(decision.action, FusionAction::None);
        assert_eq!(decision.dx, 4);
        assert_eq!(decision.dy, -2);
        assert_eq!(decision.label, "myo_passthrough");
    }

    #[test]
    fn low_confidence_pinch_confirmed_does_not_click() {
        let mut fusion = FusionState::new(FusionConfig::default());
        fusion.observe_leap(LeapIntentSample {
            kind: LeapIntentKind::PinchConfirmed,
            confidence: 0.3,
        });
        let decision = fusion.handle_myo_motion(motion(5, 1));

        assert_eq!(decision.action, FusionAction::None);
        assert_eq!(decision.dx, 5);
        assert_eq!(decision.dy, 1);
        assert_eq!(decision.label, "myo_passthrough");
    }

    #[test]
    fn pinch_candidate_does_not_click() {
        let mut fusion = FusionState::new(FusionConfig::default());
        fusion.observe_leap(LeapIntentSample {
            kind: LeapIntentKind::PinchCandidate,
            confidence: 0.9,
        });
        let decision = fusion.handle_myo_motion(motion(5, 1));

        assert_eq!(decision.action, FusionAction::None);
        assert_eq!(decision.dx, 5);
        assert_eq!(decision.dy, 1);
        assert_eq!(decision.label, "myo_passthrough");
    }

    #[test]
    fn high_confidence_pinch_suppresses_click_drift() {
        let mut fusion = FusionState::new(FusionConfig::default());
        fusion.observe_leap(LeapIntentSample {
            kind: LeapIntentKind::PinchConfirmed,
            confidence: 0.9,
        });

        let first = fusion.handle_myo_motion(motion(7, 3));
        let second = fusion.handle_myo_motion(motion(6, 2));

        assert_eq!(first.action, FusionAction::LeftClick);
        assert_eq!(first.dx, 0);
        assert_eq!(first.dy, 0);
        assert_eq!(first.label, "leap_click_suppressed_myo");
        assert_eq!(second.action, FusionAction::SuppressMyoMotion);
        assert_eq!(second.dx, 0);
        assert_eq!(second.dy, 0);
    }

    #[test]
    fn pending_click_survives_later_non_confirmed_leap_observation() {
        let mut fusion = FusionState::new(FusionConfig::default());
        fusion.observe_leap(LeapIntentSample {
            kind: LeapIntentKind::PinchConfirmed,
            confidence: 0.9,
        });
        fusion.observe_leap(LeapIntentSample {
            kind: LeapIntentKind::Presence,
            confidence: 0.4,
        });

        let decision = fusion.handle_myo_motion(motion(7, 3));

        assert_eq!(decision.action, FusionAction::LeftClick);
        assert_eq!(decision.dx, 0);
        assert_eq!(decision.dy, 0);
        assert_eq!(decision.confidence, 0.9);
        assert_eq!(decision.label, "leap_click_suppressed_myo");
    }

    #[test]
    fn pinch_at_exact_threshold_clicks() {
        let mut fusion = FusionState::new(FusionConfig::default());
        fusion.observe_leap(LeapIntentSample {
            kind: LeapIntentKind::PinchConfirmed,
            confidence: 0.75,
        });

        let decision = fusion.handle_myo_motion(motion(7, 3));

        assert_eq!(decision.action, FusionAction::LeftClick);
        assert_eq!(decision.dx, 0);
        assert_eq!(decision.dy, 0);
        assert_eq!(decision.confidence, 0.75);
    }

    #[test]
    fn suppression_exhausts_after_configured_frames() {
        let mut fusion = FusionState::new(FusionConfig {
            intent_threshold: 0.75,
            click_suppression_frames: 3,
            leap_hover_suppression_frames: 1,
            leap_pointer_activation_frames: 2,
            leap_pointer_release_frames: 4,
            leap_pointer_pixels_per_unit: 2400.0,
            leap_pointer_max_delta: 180,
        });
        fusion.observe_leap(LeapIntentSample {
            kind: LeapIntentKind::PinchConfirmed,
            confidence: 0.9,
        });

        let first = fusion.handle_myo_motion(motion(7, 3));
        let second = fusion.handle_myo_motion(motion(6, 2));
        let third = fusion.handle_myo_motion(motion(5, 1));
        let fourth = fusion.handle_myo_motion(motion(4, -2));

        assert_eq!(first.action, FusionAction::LeftClick);
        assert_eq!(first.dx, 0);
        assert_eq!(first.dy, 0);
        assert_eq!(second.action, FusionAction::SuppressMyoMotion);
        assert_eq!(second.dx, 0);
        assert_eq!(second.dy, 0);
        assert_eq!(third.action, FusionAction::SuppressMyoMotion);
        assert_eq!(third.dx, 0);
        assert_eq!(third.dy, 0);
        assert_eq!(fourth.action, FusionAction::None);
        assert_eq!(fourth.dx, 4);
        assert_eq!(fourth.dy, -2);
    }

    fn tracking(
        state: LeapTrackingState,
        confidence: f32,
        fingertip: bool,
    ) -> LeapTrackingTelemetry {
        LeapTrackingTelemetry {
            frame: 1,
            state,
            reason: String::new(),
            shape_score: confidence,
            stereo_score: confidence,
            temporal_score: confidence,
            confidence,
            fingertip: fingertip.then_some(crate::spatial::LeapFingerTarget { x: 0.5, y: 0.5 }),
            calibration_step: crate::spatial::LeapCalibrationStep::Complete,
            calibration_progress: 1.0,
            mouse_locked: true,
            capture_fps: 60.0,
            tracking_fps: 60.0,
            preview_fps: 30.0,
        }
    }

    #[test]
    fn leap_pointing_hover_temporarily_suppresses_myo_motion() {
        let mut fusion = FusionState::new(FusionConfig::default());
        fusion.observe_leap_tracking(&tracking(LeapTrackingState::Pointing, 0.9, true));

        let first = fusion.handle_myo_motion(motion(5, -2));
        let second = fusion.handle_myo_motion(motion(4, -1));

        assert_eq!(first.action, FusionAction::SuppressMyoMotion);
        assert_eq!(first.dx, 0);
        assert_eq!(first.dy, 0);
        assert_eq!(first.label, "leap_hover_suppressed_myo");
        assert_eq!(second.action, FusionAction::None);
        assert_eq!(second.dx, 4);
        assert_eq!(second.dy, -1);
    }

    #[test]
    fn incomplete_pointing_tracking_does_not_claim_myo_motion() {
        let mut fusion = FusionState::new(FusionConfig::default());
        fusion.observe_leap_tracking(&tracking(LeapTrackingState::Pointing, 0.95, false));

        let decision = fusion.handle_myo_motion(motion(5, -2));

        assert_eq!(decision.action, FusionAction::None);
        assert_eq!(decision.dx, 5);
        assert_eq!(decision.dy, -2);
    }

    #[test]
    fn incomplete_calibration_cannot_claim_output_through_fusion() {
        let mut fusion = FusionState::new(FusionConfig {
            leap_pointer_activation_frames: 1,
            ..FusionConfig::default()
        });
        let mut sample = tracking_at(0.50, 0.50, 0.95);
        sample.calibration_step = crate::spatial::LeapCalibrationStep::PointFinger;

        assert!(fusion.handle_leap_tracking(&sample).is_none());
        sample.fingertip = Some(crate::spatial::LeapFingerTarget { x: 0.55, y: 0.48 });
        assert!(fusion.handle_leap_tracking(&sample).is_none());

        let myo = fusion.handle_myo_motion(motion(5, -2));
        assert_eq!(myo.action, FusionAction::None);
        assert_eq!((myo.dx, myo.dy), (5, -2));
    }

    #[test]
    fn stable_index_pointing_produces_relative_leap_pointer_motion() {
        let mut fusion = FusionState::new(FusionConfig {
            intent_threshold: 0.75,
            click_suppression_frames: 3,
            leap_hover_suppression_frames: 1,
            leap_pointer_activation_frames: 2,
            leap_pointer_release_frames: 2,
            leap_pointer_pixels_per_unit: 2000.0,
            leap_pointer_max_delta: 160,
        });

        assert!(
            fusion
                .handle_leap_tracking(&tracking_at(0.50, 0.50, 0.90))
                .is_none()
        );
        assert!(
            fusion
                .handle_leap_tracking(&tracking_at(0.52, 0.50, 0.90))
                .is_none()
        );

        let decision = fusion
            .handle_leap_tracking(&tracking_at(0.55, 0.48, 0.90))
            .expect("active pointing should produce pointer motion after acquisition");

        assert_eq!(decision.action, FusionAction::LeapPointerMove);
        assert_eq!(decision.dx, 60);
        assert_eq!(decision.dy, -40);
        assert_eq!(decision.label, "leap_pointer_move");
    }

    #[test]
    fn leap_pointer_clamps_large_relative_motion_for_comfortable_wide_desktops() {
        let mut fusion = FusionState::new(FusionConfig {
            intent_threshold: 0.75,
            click_suppression_frames: 3,
            leap_hover_suppression_frames: 1,
            leap_pointer_activation_frames: 1,
            leap_pointer_release_frames: 2,
            leap_pointer_pixels_per_unit: 4000.0,
            leap_pointer_max_delta: 120,
        });

        assert!(
            fusion
                .handle_leap_tracking(&tracking_at(0.20, 0.20, 0.90))
                .is_none()
        );
        let decision = fusion
            .handle_leap_tracking(&tracking_at(0.95, 0.95, 0.90))
            .expect("large fingertip delta should be clamped, not discarded");

        assert_eq!(decision.action, FusionAction::LeapPointerMove);
        assert_eq!(decision.dx, 120);
        assert_eq!(decision.dy, 120);
    }

    #[test]
    fn leap_pointer_releases_after_missing_fingertip_without_jump() {
        let mut fusion = FusionState::new(FusionConfig {
            intent_threshold: 0.75,
            click_suppression_frames: 3,
            leap_hover_suppression_frames: 1,
            leap_pointer_activation_frames: 1,
            leap_pointer_release_frames: 2,
            leap_pointer_pixels_per_unit: 2000.0,
            leap_pointer_max_delta: 160,
        });

        assert!(
            fusion
                .handle_leap_tracking(&tracking_at(0.50, 0.50, 0.90))
                .is_none()
        );
        assert!(
            fusion
                .handle_leap_tracking(&tracking(LeapTrackingState::Pointing, 0.90, false))
                .is_none()
        );
        assert!(
            fusion
                .handle_leap_tracking(&tracking(LeapTrackingState::Pointing, 0.90, false))
                .is_none()
        );
        assert!(
            fusion
                .handle_leap_tracking(&tracking_at(0.90, 0.90, 0.90))
                .is_none()
        );

        let decision = fusion
            .handle_leap_tracking(&tracking_at(0.92, 0.89, 0.90))
            .expect("newly reacquired pointer should only move after a fresh stable baseline");
        assert_eq!(decision.dx, 40);
        assert_eq!(decision.dy, -20);
    }

    fn tracking_at(x: f32, y: f32, confidence: f32) -> LeapTrackingTelemetry {
        let mut tracking = tracking(LeapTrackingState::Pointing, confidence, true);
        tracking.fingertip = Some(crate::spatial::LeapFingerTarget { x, y });
        tracking
    }
}
