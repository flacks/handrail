use crate::ipc::ImuTelemetry;
use std::collections::VecDeque;

pub const MOTION_TRAIL_LEN: usize = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScenarioStatus {
    NotMeasured,
    Pass,
    Watch,
    Fail,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct ScenarioCard {
    pub title: &'static str,
    pub description: &'static str,
    pub status: ScenarioStatus,
    pub score: Option<f32>,
    pub detail: String,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy)]
pub struct ImuScenarioSample {
    pub dx: i32,
    pub dy: i32,
    pub mouse_active: bool,
    pub pointer_active: bool,
    pub engaged: bool,
}

impl From<&ImuTelemetry> for ImuScenarioSample {
    fn from(value: &ImuTelemetry) -> Self {
        Self {
            dx: value.dx,
            dy: value.dy,
            mouse_active: value.mouse_active,
            pointer_active: value.pointer_active,
            engaged: value.engaged,
        }
    }
}

pub fn default_scenarios() -> Vec<ScenarioCard> {
    vec![
        card(
            "Precision pointing",
            "Small target acquisition and cursor settling.",
        ),
        card(
            "Fast traversal",
            "Cross-screen movement without runaway motion.",
        ),
        card(
            "Click without drift",
            "Click intent should not move the cursor.",
        ),
        card(
            "Drag and drop",
            "Hold, move, and release without stuck buttons.",
        ),
        card("Scrolling", "Clear scroll entry, speed control, and exit."),
        card(
            "Typing nearby",
            "Hands near keyboard should not produce ghost pointer motion.",
        ),
        card(
            "Mode switching",
            "Enter and exit mouse mode with visible confirmation.",
        ),
        card("Fatigue posture", "Use relaxed arm and hand positions."),
    ]
}

pub fn typing_nearby_card(samples: &VecDeque<ImuScenarioSample>) -> ScenarioCard {
    let mut card = card(
        "Typing nearby",
        "Hands near keyboard should not produce ghost pointer motion.",
    );
    if samples.len() < 25 {
        card.detail = format!("collecting samples: {} / 25", samples.len());
        return card;
    }

    let idle_samples: Vec<_> = samples.iter().filter(|s| !s.engaged).collect();
    if idle_samples.is_empty() {
        card.status = ScenarioStatus::Watch;
        card.score = Some(0.5);
        card.detail = "no idle samples yet; release engagement pose near the keyboard".into();
        return card;
    }
    if idle_samples.len() < 25 {
        card.detail = format!("collecting idle samples: {} / 25", idle_samples.len());
        return card;
    }

    let ghost_motion = idle_samples
        .iter()
        .filter(|s| s.pointer_active && (s.dx.abs() + s.dy.abs()) > 0)
        .count();
    let ratio = ghost_motion as f32 / idle_samples.len() as f32;
    let score = (1.0 - ratio).clamp(0.0, 1.0);

    card.score = Some(score);
    card.status = if ratio <= 0.02 {
        ScenarioStatus::Pass
    } else if ratio <= 0.10 {
        ScenarioStatus::Watch
    } else {
        ScenarioStatus::Fail
    };
    card.detail = format!(
        "{} / {} idle samples produced cursor motion",
        ghost_motion,
        idle_samples.len()
    );
    card
}

fn card(title: &'static str, description: &'static str) -> ScenarioCard {
    ScenarioCard {
        title,
        description,
        status: ScenarioStatus::NotMeasured,
        score: None,
        detail: "not yet measured".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(dx: i32, dy: i32, engaged: bool) -> ImuScenarioSample {
        sample_with_pointer(dx, dy, engaged, true)
    }

    fn sample_with_pointer(
        dx: i32,
        dy: i32,
        engaged: bool,
        pointer_active: bool,
    ) -> ImuScenarioSample {
        ImuScenarioSample {
            dx,
            dy,
            mouse_active: true,
            pointer_active,
            engaged,
        }
    }

    fn idle_samples(total: usize, ghost_motion: usize) -> VecDeque<ImuScenarioSample> {
        (0..total)
            .map(|i| {
                if i < ghost_motion {
                    sample(1, 0, false)
                } else {
                    sample(0, 0, false)
                }
            })
            .collect()
    }

    #[test]
    fn default_scenarios_include_required_cards() {
        let cards = default_scenarios();
        let titles: Vec<_> = cards.iter().map(|c| c.title).collect();

        assert_eq!(
            titles,
            vec![
                "Precision pointing",
                "Fast traversal",
                "Click without drift",
                "Drag and drop",
                "Scrolling",
                "Typing nearby",
                "Mode switching",
                "Fatigue posture",
            ]
        );
    }

    #[test]
    fn typing_nearby_passes_when_idle_motion_is_suppressed() {
        let samples = (0..30).map(|_| sample(0, 0, false)).collect();
        let card = typing_nearby_card(&samples);

        assert_eq!(card.status, ScenarioStatus::Pass);
        assert_eq!(card.score, Some(1.0));
    }

    #[test]
    fn typing_nearby_fails_when_idle_motion_leaks() {
        let samples = (0..30).map(|_| sample(1, 0, false)).collect();
        let card = typing_nearby_card(&samples);

        assert_eq!(card.status, ScenarioStatus::Fail);
        assert_eq!(card.score, Some(0.0));
    }

    #[test]
    fn typing_nearby_passes_when_raw_motion_is_not_pointer_output() {
        let samples = (0..30)
            .map(|_| sample_with_pointer(1, 0, false, false))
            .collect();
        let card = typing_nearby_card(&samples);

        assert_eq!(card.status, ScenarioStatus::Pass);
        assert_eq!(card.score, Some(1.0));
    }

    #[test]
    fn typing_nearby_waits_for_enough_idle_samples() {
        let samples = (0..24)
            .map(|_| sample(0, 0, true))
            .chain(std::iter::once(sample(0, 0, false)))
            .collect();
        let card = typing_nearby_card(&samples);

        assert_eq!(card.status, ScenarioStatus::NotMeasured);
        assert_eq!(card.score, None);
        assert_eq!(card.detail, "collecting idle samples: 1 / 25");
    }

    #[test]
    fn typing_nearby_passes_at_two_percent_boundary() {
        let samples = idle_samples(50, 1);
        let card = typing_nearby_card(&samples);

        assert_eq!(card.status, ScenarioStatus::Pass);
    }

    #[test]
    fn typing_nearby_watches_at_ten_percent_boundary() {
        let samples = idle_samples(50, 5);
        let card = typing_nearby_card(&samples);

        assert_eq!(card.status, ScenarioStatus::Watch);
    }

    #[test]
    fn typing_nearby_fails_above_ten_percent() {
        let samples = idle_samples(50, 6);
        let card = typing_nearby_card(&samples);

        assert_eq!(card.status, ScenarioStatus::Fail);
    }
}
