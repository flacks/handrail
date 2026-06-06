use crate::config::{GyroAxis, ImuConfig, PointingMode};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MappingPrompt {
    MoveRight,
    MoveLeft,
    MoveUp,
    MoveDown,
    HoldStill,
}

#[derive(Debug, Clone, Copy)]
pub struct MappingSample {
    pub prompt: MappingPrompt,
    pub gyro: [f32; 3],
    pub at_rest: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MappingQuality {
    Good,
    WeakMovement,
    AmbiguousDirection,
    HighStillnessDrift,
}

#[derive(Debug, Clone)]
pub struct MappingRecommendation {
    pub config: ImuConfig,
    pub quality: MappingQuality,
    pub explanation: String,
    pub dominant_x_axis: GyroAxis,
    pub dominant_y_axis: GyroAxis,
}

const MIN_PROMPT_MAGNITUDE: f32 = 8.0;
const MAX_STILLNESS_MAGNITUDE: f32 = 8.0;
const MIN_REPEAT_COSINE_SIMILARITY: f32 = 0.80;
const MAX_SKEW_RATIO: f32 = 0.75;

pub fn recommend_mapping(samples: &[MappingSample], base: &ImuConfig) -> MappingRecommendation {
    recommend_mapping_with_arm_signs(samples, base, 1.0, 1.0)
}

pub fn recommend_mapping_with_arm_signs(
    samples: &[MappingSample],
    base: &ImuConfig,
    arm_sign_x: f32,
    arm_sign_y: f32,
) -> MappingRecommendation {
    let mut config = base.clone();
    let arm_sign_x = normalize_arm_sign(arm_sign_x);
    let arm_sign_y = normalize_arm_sign(arm_sign_y);

    if samples
        .iter()
        .any(|sample| sample.gyro.iter().any(|value| !value.is_finite()))
    {
        return recommendation(
            config,
            MappingQuality::AmbiguousDirection,
            GyroAxis::Y,
            GyroAxis::Z,
            "gyro samples contain invalid values; retake the prompts".into(),
        );
    }

    let Some(stillness) = max_magnitude_for(samples, MappingPrompt::HoldStill) else {
        return recommendation(
            config,
            MappingQuality::AmbiguousDirection,
            GyroAxis::Y,
            GyroAxis::Z,
            "hold-still samples are missing; retake the prompts".into(),
        );
    };
    if samples
        .iter()
        .any(|sample| sample.prompt == MappingPrompt::HoldStill && !sample.at_rest)
    {
        return recommendation(
            config,
            MappingQuality::HighStillnessDrift,
            GyroAxis::Y,
            GyroAxis::Z,
            "hold-still samples were not stable; redo rest calibration".into(),
        );
    }
    if stillness > MAX_STILLNESS_MAGNITUDE {
        return recommendation(
            config,
            MappingQuality::HighStillnessDrift,
            GyroAxis::Y,
            GyroAxis::Z,
            "hold-still drift is high; redo rest calibration".into(),
        );
    }

    if has_inconsistent_repeated_prompts(samples) {
        return recommendation(
            config,
            MappingQuality::AmbiguousDirection,
            GyroAxis::Y,
            GyroAxis::Z,
            "repeated movement prompts are inconsistent; retake the prompts".into(),
        );
    }

    let right = average_for(samples, MappingPrompt::MoveRight);
    let left = average_for(samples, MappingPrompt::MoveLeft);
    let up = average_for(samples, MappingPrompt::MoveUp);
    let down = average_for(samples, MappingPrompt::MoveDown);
    let Some(right) = right else {
        return weak(config);
    };
    let Some(left) = left else {
        return weak(config);
    };
    let Some(up) = up else {
        return weak(config);
    };
    let Some(down) = down else {
        return weak(config);
    };

    if [right, left, up, down]
        .iter()
        .any(|gyro| magnitude(*gyro) < MIN_PROMPT_MAGNITUDE)
    {
        return weak(config);
    }

    let x_vector = subtract(right, left);
    let y_vector = subtract(down, up);
    if !vector_is_finite(x_vector) || !vector_is_finite(y_vector) {
        return recommendation(
            config,
            MappingQuality::AmbiguousDirection,
            GyroAxis::Y,
            GyroAxis::Z,
            "movement samples are invalid; retake the prompts".into(),
        );
    }
    let (x_axis, x_score) = dominant_axis(x_vector);
    let (y_axis, y_score) = dominant_axis(y_vector);

    if x_axis == y_axis || x_score < MIN_PROMPT_MAGNITUDE || y_score < MIN_PROMPT_MAGNITUDE {
        return recommendation(
            config,
            MappingQuality::AmbiguousDirection,
            x_axis,
            y_axis,
            "movement directions are ambiguous; retake the prompts".into(),
        );
    }

    let right_x = component(right, x_axis);
    let left_x = component(left, x_axis);
    let down_y = component(down, y_axis);
    let up_y = component(up, y_axis);
    if opposing_prompt_pair_is_ambiguous(right_x, left_x)
        || opposing_prompt_pair_is_ambiguous(down_y, up_y)
    {
        return recommendation(
            config,
            MappingQuality::AmbiguousDirection,
            x_axis,
            y_axis,
            "opposing movement prompts are ambiguous; retake the prompts".into(),
        );
    }

    let gyro_invert_x = component(x_vector, x_axis) * arm_sign_x < 0.0;
    let gyro_invert_y = component(y_vector, y_axis) * arm_sign_y < 0.0;

    let x_mag = component(x_vector, x_axis).abs().max(1.0);
    let y_mag = component(y_vector, y_axis).abs().max(1.0);
    let target = ((x_mag + y_mag) * 0.5).max(1.0);
    let gyro_gain_x = (target / x_mag).clamp(0.25, 4.0);
    let gyro_gain_y = (target / y_mag).clamp(0.25, 4.0);

    if !gyro_gain_x.is_finite() || !gyro_gain_y.is_finite() {
        return recommendation(
            config,
            MappingQuality::AmbiguousDirection,
            GyroAxis::Y,
            GyroAxis::Z,
            "movement samples are invalid; retake the prompts".into(),
        );
    }

    let x_intended = signed_component(x_vector, x_axis, gyro_invert_x) * arm_sign_x * gyro_gain_x;
    let x_leaked_y = signed_component(x_vector, y_axis, gyro_invert_y) * arm_sign_y * gyro_gain_y;
    let y_intended = signed_component(y_vector, y_axis, gyro_invert_y) * arm_sign_y * gyro_gain_y;
    let y_leaked_x = signed_component(y_vector, x_axis, gyro_invert_x) * arm_sign_x * gyro_gain_x;

    let skew_y_from_x = safe_ratio(-x_leaked_y, x_intended);
    let skew_x_from_y = safe_ratio(-y_leaked_x, y_intended);
    if !skew_y_from_x.is_finite() || !skew_x_from_y.is_finite() {
        return recommendation(
            config,
            MappingQuality::AmbiguousDirection,
            GyroAxis::Y,
            GyroAxis::Z,
            "movement samples are invalid; retake the prompts".into(),
        );
    }
    if skew_y_from_x.abs() > MAX_SKEW_RATIO || skew_x_from_y.abs() > MAX_SKEW_RATIO {
        return recommendation(
            config,
            MappingQuality::AmbiguousDirection,
            x_axis,
            y_axis,
            "movement was too diagonal; retake the prompts".into(),
        );
    }

    config.pointing_mode = PointingMode::ManualGyro;
    config.gyro_x_axis = x_axis;
    config.gyro_y_axis = y_axis;
    config.gyro_invert_x = gyro_invert_x;
    config.gyro_invert_y = gyro_invert_y;
    config.gyro_gain_x = gyro_gain_x;
    config.gyro_gain_y = gyro_gain_y;
    config.gyro_skew_y_from_x = skew_y_from_x;
    config.gyro_skew_x_from_y = skew_x_from_y;

    let explanation = format!(
        "cursor X uses gyro {}, cursor Y uses gyro {}; apply only if this matches the live cursor feel",
        x_axis.as_str(),
        y_axis.as_str()
    );
    recommendation(config, MappingQuality::Good, x_axis, y_axis, explanation)
}

fn normalize_arm_sign(sign: f32) -> f32 {
    if sign.is_finite() && sign < 0.0 {
        -1.0
    } else {
        1.0
    }
}

fn average_for(samples: &[MappingSample], prompt: MappingPrompt) -> Option<[f32; 3]> {
    let mut total = [0.0; 3];
    let mut count = 0.0;
    for sample in samples.iter().filter(|sample| sample.prompt == prompt) {
        total[0] += sample.gyro[0];
        total[1] += sample.gyro[1];
        total[2] += sample.gyro[2];
        count += 1.0;
    }
    if count == 0.0 {
        None
    } else {
        Some([total[0] / count, total[1] / count, total[2] / count])
    }
}

fn max_magnitude_for(samples: &[MappingSample], prompt: MappingPrompt) -> Option<f32> {
    samples
        .iter()
        .filter(|sample| sample.prompt == prompt)
        .map(|sample| magnitude(sample.gyro))
        .max_by(|a, b| a.total_cmp(b))
}

fn opposing_prompt_pair_is_ambiguous(a: f32, b: f32) -> bool {
    a.abs() < MIN_PROMPT_MAGNITUDE || b.abs() < MIN_PROMPT_MAGNITUDE || a.signum() == b.signum()
}

fn has_inconsistent_repeated_prompts(samples: &[MappingSample]) -> bool {
    [
        MappingPrompt::MoveRight,
        MappingPrompt::MoveLeft,
        MappingPrompt::MoveUp,
        MappingPrompt::MoveDown,
    ]
    .into_iter()
    .any(|prompt| prompt_has_inconsistent_repeats(samples, prompt))
}

fn prompt_has_inconsistent_repeats(samples: &[MappingSample], prompt: MappingPrompt) -> bool {
    let mut total = [0.0; 3];
    let mut count = 0;
    for sample in samples
        .iter()
        .filter(|sample| sample.prompt == prompt && magnitude(sample.gyro) >= MIN_PROMPT_MAGNITUDE)
    {
        total[0] += sample.gyro[0];
        total[1] += sample.gyro[1];
        total[2] += sample.gyro[2];
        count += 1;
    }
    if count < 2 {
        return false;
    }

    let average = [
        total[0] / count as f32,
        total[1] / count as f32,
        total[2] / count as f32,
    ];
    samples
        .iter()
        .filter(|sample| sample.prompt == prompt && magnitude(sample.gyro) >= MIN_PROMPT_MAGNITUDE)
        .any(|sample| cosine_similarity(sample.gyro, average) < MIN_REPEAT_COSINE_SIMILARITY)
}

fn weak(config: ImuConfig) -> MappingRecommendation {
    recommendation(
        config,
        MappingQuality::WeakMovement,
        GyroAxis::Y,
        GyroAxis::Z,
        "movement too weak; try a larger wrist motion".into(),
    )
}

fn recommendation(
    config: ImuConfig,
    quality: MappingQuality,
    dominant_x_axis: GyroAxis,
    dominant_y_axis: GyroAxis,
    explanation: String,
) -> MappingRecommendation {
    MappingRecommendation {
        config,
        quality,
        explanation,
        dominant_x_axis,
        dominant_y_axis,
    }
}

fn subtract(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn magnitude(v: [f32; 3]) -> f32 {
    (v[0].powi(2) + v[1].powi(2) + v[2].powi(2)).sqrt()
}

fn vector_is_finite(v: [f32; 3]) -> bool {
    v.iter().all(|value| value.is_finite())
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cosine_similarity(a: [f32; 3], b: [f32; 3]) -> f32 {
    let denom = magnitude(a) * magnitude(b);
    if denom < 1.0 { 1.0 } else { dot(a, b) / denom }
}

fn dominant_axis(v: [f32; 3]) -> (GyroAxis, f32) {
    let candidates = [
        (GyroAxis::X, v[0].abs()),
        (GyroAxis::Y, v[1].abs()),
        (GyroAxis::Z, v[2].abs()),
    ];
    candidates
        .into_iter()
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap_or((GyroAxis::Y, 0.0))
}

fn component(v: [f32; 3], axis: GyroAxis) -> f32 {
    v[axis.index()]
}

fn signed_component(vector: [f32; 3], axis: GyroAxis, invert: bool) -> f32 {
    let value = component(vector, axis);
    if invert { -value } else { value }
}

fn safe_ratio(numerator: f32, denominator: f32) -> f32 {
    if denominator.abs() < 1.0 {
        0.0
    } else {
        numerator / denominator
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_config() -> ImuConfig {
        ImuConfig {
            pointing_mode: PointingMode::Gyro,
            gyro_x_axis: GyroAxis::Y,
            gyro_y_axis: GyroAxis::Z,
            gyro_invert_x: false,
            gyro_invert_y: false,
            gyro_gain_x: 1.0,
            gyro_gain_y: 1.0,
            gyro_skew_x_from_y: 0.0,
            gyro_skew_y_from_x: 0.0,
            roll_calibration_rad: 0.0,
            roll_calibration_valid: false,
            auto_level_alpha: 0.02,
            auto_level_gravity_tolerance: 0.18,
            deadzone_deg_s: 25.0,
            sensitivity: 0.18,
            curve_exponent: 1.4,
            ema_alpha: 0.3,
            one_euro_min_cutoff: 0.4,
            one_euro_beta: 0.10,
            max_delta: 80,
        }
    }

    #[test]
    fn recommends_axes_and_signs_from_cardinal_samples() {
        let samples = vec![
            MappingSample {
                prompt: MappingPrompt::MoveRight,
                gyro: [0.0, 42.0, 4.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveLeft,
                gyro: [0.0, -40.0, -3.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveUp,
                gyro: [0.0, 2.0, -35.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveDown,
                gyro: [0.0, -1.0, 37.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::HoldStill,
                gyro: [0.2, 0.1, 0.3],
                at_rest: true,
            },
        ];

        let rec = recommend_mapping(&samples, &base_config());

        assert_eq!(rec.quality, MappingQuality::Good);
        assert_eq!(rec.config.gyro_x_axis, GyroAxis::Y);
        assert_eq!(rec.config.gyro_y_axis, GyroAxis::Z);
        assert!(!rec.config.gyro_invert_x);
        assert!(!rec.config.gyro_invert_y);
        assert!(rec.explanation.contains("gyro y"));
    }

    #[test]
    fn recommendation_uses_manual_gyro_for_axis_mapping() {
        let samples = vec![
            MappingSample {
                prompt: MappingPrompt::MoveRight,
                gyro: [0.0, 42.0, 4.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveLeft,
                gyro: [0.0, -40.0, -3.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveUp,
                gyro: [0.0, 2.0, -35.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveDown,
                gyro: [0.0, -1.0, 37.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::HoldStill,
                gyro: [0.2, 0.1, 0.3],
                at_rest: true,
            },
        ];

        let rec = recommend_mapping_with_arm_signs(&samples, &base_config(), 1.0, 1.0);

        assert_eq!(rec.quality, MappingQuality::Good);
        assert_eq!(rec.config.pointing_mode, PointingMode::ManualGyro);
    }

    #[test]
    fn skew_recommendation_accounts_for_inversion_and_gain() {
        let samples = vec![
            MappingSample {
                prompt: MappingPrompt::MoveRight,
                gyro: [0.0, -80.0, 20.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveLeft,
                gyro: [0.0, 80.0, -20.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveUp,
                gyro: [0.0, 0.0, -40.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveDown,
                gyro: [0.0, 0.0, 40.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::HoldStill,
                gyro: [0.0, 0.0, 0.0],
                at_rest: true,
            },
        ];

        let rec = recommend_mapping(&samples, &base_config());

        assert_eq!(rec.quality, MappingQuality::Good);
        assert!(rec.config.gyro_invert_x);
        assert!(!rec.config.gyro_invert_y);
        assert!(
            rec.config.gyro_skew_y_from_x < 0.0,
            "positive Y leakage after inverted X should be corrected by negative skew, got {}",
            rec.config.gyro_skew_y_from_x
        );
    }

    #[test]
    fn recommendation_accounts_for_runtime_arm_signs() {
        let samples = vec![
            MappingSample {
                prompt: MappingPrompt::MoveRight,
                gyro: [0.0, 42.0, 4.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveLeft,
                gyro: [0.0, -40.0, -3.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveUp,
                gyro: [0.0, 2.0, -35.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveDown,
                gyro: [0.0, -1.0, 37.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::HoldStill,
                gyro: [0.2, 0.1, 0.3],
                at_rest: true,
            },
        ];

        let rec = recommend_mapping_with_arm_signs(&samples, &base_config(), -1.0, 1.0);

        assert_eq!(rec.quality, MappingQuality::Good);
        assert!(rec.config.gyro_invert_x);
        assert!(!rec.config.gyro_invert_y);

        let right_after_mapping = runtime_mapped_axes([0.0, 42.0, 4.0], &rec.config, -1.0, 1.0);
        let down_after_mapping = runtime_mapped_axes([0.0, -1.0, 37.0], &rec.config, -1.0, 1.0);
        assert!(
            right_after_mapping.0 > 0.0,
            "right vector should map positive X"
        );
        assert!(
            down_after_mapping.1 > 0.0,
            "down vector should map positive Y"
        );
    }

    fn runtime_mapped_axes(gyro: [f32; 3], cfg: &ImuConfig, sx: f32, sy: f32) -> (f32, f32) {
        let mut x = component(gyro, cfg.gyro_x_axis);
        let mut y = component(gyro, cfg.gyro_y_axis);
        if cfg.gyro_invert_x {
            x = -x;
        }
        if cfg.gyro_invert_y {
            y = -y;
        }
        x *= sx * cfg.gyro_gain_x;
        y *= sy * cfg.gyro_gain_y;
        (
            x + y * cfg.gyro_skew_x_from_y,
            y + x * cfg.gyro_skew_y_from_x,
        )
    }

    #[test]
    fn rejects_weak_movements() {
        let samples = vec![
            MappingSample {
                prompt: MappingPrompt::MoveRight,
                gyro: [0.0, 1.0, 0.5],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveLeft,
                gyro: [0.0, -1.0, -0.5],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveUp,
                gyro: [0.0, 0.5, -1.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveDown,
                gyro: [0.0, -0.5, 1.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::HoldStill,
                gyro: [0.0, 0.0, 0.0],
                at_rest: true,
            },
        ];

        let rec = recommend_mapping(&samples, &base_config());

        assert_eq!(rec.quality, MappingQuality::WeakMovement);
    }

    #[test]
    fn rejects_ambiguous_same_axis_mapping() {
        let samples = vec![
            MappingSample {
                prompt: MappingPrompt::MoveRight,
                gyro: [0.0, 40.0, 2.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveLeft,
                gyro: [0.0, -40.0, -2.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveUp,
                gyro: [0.0, -35.0, 1.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveDown,
                gyro: [0.0, 35.0, -1.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::HoldStill,
                gyro: [0.0, 0.0, 0.0],
                at_rest: true,
            },
        ];

        let rec = recommend_mapping(&samples, &base_config());

        assert_eq!(rec.quality, MappingQuality::AmbiguousDirection);
    }

    #[test]
    fn rejects_opposing_prompts_that_point_same_direction() {
        let samples = vec![
            MappingSample {
                prompt: MappingPrompt::MoveRight,
                gyro: [0.0, 42.0, 0.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveLeft,
                gyro: [0.0, 20.0, 0.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveUp,
                gyro: [0.0, 0.0, -40.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveDown,
                gyro: [0.0, 0.0, 40.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::HoldStill,
                gyro: [0.0, 0.0, 0.0],
                at_rest: true,
            },
        ];

        let rec = recommend_mapping(&samples, &base_config());

        assert_eq!(rec.quality, MappingQuality::AmbiguousDirection);
    }

    #[test]
    fn rejects_diagonal_leakage_that_exceeds_skew_range() {
        let samples = vec![
            MappingSample {
                prompt: MappingPrompt::MoveRight,
                gyro: [0.0, 40.0, 35.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveLeft,
                gyro: [0.0, -40.0, -35.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveUp,
                gyro: [0.0, 0.0, -40.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveDown,
                gyro: [0.0, 0.0, 40.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::HoldStill,
                gyro: [0.0, 0.0, 0.0],
                at_rest: true,
            },
        ];

        let rec = recommend_mapping(&samples, &base_config());

        assert_eq!(rec.quality, MappingQuality::AmbiguousDirection);
    }

    #[test]
    fn rejects_non_finite_gyro_samples() {
        let samples = vec![
            MappingSample {
                prompt: MappingPrompt::MoveRight,
                gyro: [0.0, f32::NAN, 0.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveLeft,
                gyro: [0.0, -40.0, 0.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveUp,
                gyro: [0.0, 0.0, -40.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveDown,
                gyro: [0.0, 0.0, 40.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::HoldStill,
                gyro: [0.0, 0.0, 0.0],
                at_rest: true,
            },
        ];

        let rec = recommend_mapping(&samples, &base_config());

        assert_eq!(rec.quality, MappingQuality::AmbiguousDirection);
        assert!(rec.config.gyro_gain_x.is_finite());
        assert!(rec.config.gyro_gain_y.is_finite());
        assert!(rec.config.gyro_skew_x_from_y.is_finite());
        assert!(rec.config.gyro_skew_y_from_x.is_finite());
    }

    #[test]
    fn rejects_extreme_finite_samples_that_overflow_derived_math() {
        let samples = vec![
            MappingSample {
                prompt: MappingPrompt::MoveRight,
                gyro: [0.0, f32::MAX, 0.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveLeft,
                gyro: [0.0, -f32::MAX, 0.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveUp,
                gyro: [0.0, 0.0, -40.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveDown,
                gyro: [0.0, 0.0, 40.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::HoldStill,
                gyro: [0.0, 0.0, 0.0],
                at_rest: true,
            },
        ];

        let rec = recommend_mapping(&samples, &base_config());

        assert_eq!(rec.quality, MappingQuality::AmbiguousDirection);
        assert!(rec.config.gyro_gain_x.is_finite());
        assert!(rec.config.gyro_gain_y.is_finite());
        assert!(rec.config.gyro_skew_x_from_y.is_finite());
        assert!(rec.config.gyro_skew_y_from_x.is_finite());
    }

    #[test]
    fn rejects_missing_hold_still_samples() {
        let samples = vec![
            MappingSample {
                prompt: MappingPrompt::MoveRight,
                gyro: [0.0, 42.0, 0.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveLeft,
                gyro: [0.0, -40.0, 0.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveUp,
                gyro: [0.0, 0.0, -40.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveDown,
                gyro: [0.0, 0.0, 40.0],
                at_rest: false,
            },
        ];

        let rec = recommend_mapping(&samples, &base_config());

        assert_eq!(rec.quality, MappingQuality::AmbiguousDirection);
    }

    #[test]
    fn rejects_inconsistent_repeated_prompt_samples() {
        let samples = vec![
            MappingSample {
                prompt: MappingPrompt::MoveRight,
                gyro: [0.0, 40.0, 0.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveRight,
                gyro: [0.0, -38.0, 0.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveLeft,
                gyro: [0.0, -40.0, 0.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveUp,
                gyro: [0.0, 0.0, -40.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveDown,
                gyro: [0.0, 0.0, 40.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::HoldStill,
                gyro: [0.0, 0.0, 0.0],
                at_rest: true,
            },
        ];

        let rec = recommend_mapping(&samples, &base_config());

        assert_eq!(rec.quality, MappingQuality::AmbiguousDirection);
    }

    #[test]
    fn rejects_orthogonal_repeated_prompt_samples() {
        let samples = vec![
            MappingSample {
                prompt: MappingPrompt::MoveRight,
                gyro: [0.0, 40.0, 0.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveRight,
                gyro: [0.0, 0.0, 40.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveLeft,
                gyro: [0.0, -40.0, 0.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveUp,
                gyro: [0.0, 0.0, -40.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveDown,
                gyro: [0.0, 0.0, 40.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::HoldStill,
                gyro: [0.0, 0.0, 0.0],
                at_rest: true,
            },
        ];

        let rec = recommend_mapping(&samples, &base_config());

        assert_eq!(rec.quality, MappingQuality::AmbiguousDirection);
    }

    #[test]
    fn rejects_hold_still_drift_that_cancels_in_average() {
        let samples = vec![
            MappingSample {
                prompt: MappingPrompt::MoveRight,
                gyro: [0.0, 42.0, 0.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveLeft,
                gyro: [0.0, -40.0, 0.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveUp,
                gyro: [0.0, 0.0, -40.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveDown,
                gyro: [0.0, 0.0, 40.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::HoldStill,
                gyro: [0.0, 20.0, 0.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::HoldStill,
                gyro: [0.0, -20.0, 0.0],
                at_rest: false,
            },
        ];

        let rec = recommend_mapping(&samples, &base_config());

        assert_eq!(rec.quality, MappingQuality::HighStillnessDrift);
    }

    #[test]
    fn rejects_hold_still_samples_that_are_not_at_rest() {
        let samples = vec![
            MappingSample {
                prompt: MappingPrompt::MoveRight,
                gyro: [0.0, 42.0, 0.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveLeft,
                gyro: [0.0, -40.0, 0.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveUp,
                gyro: [0.0, 0.0, -40.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveDown,
                gyro: [0.0, 0.0, 40.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::HoldStill,
                gyro: [0.0, 0.0, 0.0],
                at_rest: false,
            },
        ];

        let rec = recommend_mapping(&samples, &base_config());

        assert_eq!(rec.quality, MappingQuality::HighStillnessDrift);
    }

    #[test]
    fn failed_recommendation_preserves_base_pointing_mode() {
        let mut base = base_config();
        base.pointing_mode = PointingMode::Quaternion;
        let samples = vec![
            MappingSample {
                prompt: MappingPrompt::MoveRight,
                gyro: [0.0, 1.0, 0.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveLeft,
                gyro: [0.0, -1.0, 0.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveUp,
                gyro: [0.0, 0.0, -1.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveDown,
                gyro: [0.0, 0.0, 1.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::HoldStill,
                gyro: [0.0, 0.0, 0.0],
                at_rest: true,
            },
        ];

        let rec = recommend_mapping(&samples, &base);

        assert_eq!(rec.quality, MappingQuality::WeakMovement);
        assert_eq!(rec.config.pointing_mode, PointingMode::Quaternion);
    }

    #[test]
    fn rejects_high_stillness_drift() {
        let samples = vec![
            MappingSample {
                prompt: MappingPrompt::MoveRight,
                gyro: [0.0, 42.0, 4.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveLeft,
                gyro: [0.0, -40.0, -3.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveUp,
                gyro: [0.0, 2.0, -35.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveDown,
                gyro: [0.0, -1.0, 37.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::HoldStill,
                gyro: [0.0, 18.0, 0.0],
                at_rest: false,
            },
        ];

        let rec = recommend_mapping(&samples, &base_config());

        assert_eq!(rec.quality, MappingQuality::HighStillnessDrift);
    }
}
