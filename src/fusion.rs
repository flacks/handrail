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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FusionAction {
    None,
    SuppressMyoMotion,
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
}

impl Default for FusionConfig {
    fn default() -> Self {
        Self {
            intent_threshold: 0.75,
            click_suppression_frames: 3,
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
        }
    }

    pub fn observe_leap(&mut self, intent: LeapIntentSample) {
        self.last_intent = intent;
        if intent.kind == LeapIntentKind::PinchConfirmed
            && intent.confidence >= self.config.intent_threshold
        {
            self.pending_click_confidence = Some(intent.confidence);
            self.suppression_remaining = self.config.click_suppression_frames;
        }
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
            return FusionDecision {
                action,
                dx: 0,
                dy: 0,
                confidence,
                label: "leap_click_suppressed_myo",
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
}
