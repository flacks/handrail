use crate::config::{GyroAxis, ImuConfig, PointingMode};
use crate::ipc::ImuTelemetry;
use crate::myo_mapping::{
    MappingPrompt, MappingQuality, MappingRecommendation, MappingSample,
    recommend_mapping_with_arm_signs,
};

pub const REST_FRAMES: u32 = 50;
pub const ENGAGE_FRAMES: u32 = 75;
pub const MIN_MAPPING_CAPTURE_MAGNITUDE: f32 = 8.0;

pub const MAPPING_PROMPTS: [MappingPrompt; 5] = [
    MappingPrompt::MoveRight,
    MappingPrompt::MoveLeft,
    MappingPrompt::MoveUp,
    MappingPrompt::MoveDown,
    MappingPrompt::HoldStill,
];

#[derive(Debug, Clone)]
pub enum CalibrationStage {
    Rest { frames: u32 },
    Engage { frames: u32 },
    MappingLab { lab: MappingLabState },
    Done,
}

impl CalibrationStage {
    pub fn label(&self) -> &'static str {
        match self {
            CalibrationStage::Rest { .. } => "Rest Calibration",
            CalibrationStage::Engage { .. } => "Engagement Calibration",
            CalibrationStage::MappingLab { .. } => "Mapping Lab",
            CalibrationStage::Done => "Calibration Complete",
        }
    }

    pub fn progress(&self) -> f32 {
        match self {
            CalibrationStage::Rest { frames } => (*frames as f32 / REST_FRAMES as f32).min(1.0),
            CalibrationStage::Engage { frames } => (*frames as f32 / ENGAGE_FRAMES as f32).min(1.0),
            CalibrationStage::MappingLab { lab } => lab.progress(),
            CalibrationStage::Done => 1.0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct MappingLabState {
    pub prompt_index: usize,
    pub samples: Vec<MappingSample>,
    pub recommendation: Option<MappingRecommendation>,
    pub arm_sign_x: f32,
    pub arm_sign_y: f32,
}

impl MappingLabState {
    pub fn new() -> Self {
        Self {
            prompt_index: 0,
            samples: Vec::new(),
            recommendation: None,
            arm_sign_x: 1.0,
            arm_sign_y: 1.0,
        }
    }

    pub fn current_prompt(&self) -> MappingPrompt {
        MAPPING_PROMPTS[self.prompt_index.min(MAPPING_PROMPTS.len() - 1)]
    }

    pub fn can_continue(&self) -> bool {
        self.recommendation.is_some() || self.has_current_prompt_sample()
    }

    pub fn can_apply(&self) -> bool {
        matches!(
            self.recommendation.as_ref(),
            Some(recommendation) if recommendation.quality == MappingQuality::Good
        )
    }

    pub fn can_keep_current(&self) -> bool {
        self.recommendation.is_some()
    }

    pub fn progress(&self) -> f32 {
        let captured = MAPPING_PROMPTS
            .iter()
            .filter(|prompt| self.samples.iter().any(|sample| sample.prompt == **prompt))
            .count();
        (captured as f32 / MAPPING_PROMPTS.len() as f32).min(1.0)
    }

    pub fn record(&mut self, imu: &ImuTelemetry) {
        if self.recommendation.is_some() {
            return;
        }

        let gyro = bias_corrected_gyro(imu);
        if self.current_prompt() != MappingPrompt::HoldStill
            && (!imu.engaged || imu.at_rest || gyro_magnitude(gyro) < MIN_MAPPING_CAPTURE_MAGNITUDE)
        {
            return;
        }

        self.arm_sign_x = imu.arm_sign_x;
        self.arm_sign_y = imu.arm_sign_y;
        let prompt = self.current_prompt();
        self.samples.retain(|sample| sample.prompt != prompt);
        self.samples.push(MappingSample {
            prompt,
            gyro,
            at_rest: imu.at_rest,
        });
        self.recommendation = None;
    }

    pub fn advance_prompt(&mut self, base: &ImuConfig) {
        if self.prompt_index + 1 < MAPPING_PROMPTS.len() {
            self.prompt_index += 1;
            return;
        }

        self.recommendation = Some(recommend_mapping_with_arm_signs(
            &self.samples,
            base,
            self.arm_sign_x,
            self.arm_sign_y,
        ));
    }

    pub fn retake_prompt(&mut self) {
        let prompt = self.current_prompt();
        self.samples.retain(|sample| sample.prompt != prompt);
        self.recommendation = None;
    }

    fn has_current_prompt_sample(&self) -> bool {
        let prompt = self.current_prompt();
        self.samples.iter().any(|sample| sample.prompt == prompt)
    }
}

impl Default for MappingLabState {
    fn default() -> Self {
        Self::new()
    }
}

pub fn advance_calibration(stage: CalibrationStage, imu: &ImuTelemetry) -> CalibrationStage {
    match stage {
        CalibrationStage::Rest { frames } => {
            if imu.at_rest {
                let frames = frames + 1;
                if frames >= REST_FRAMES {
                    CalibrationStage::Engage { frames: 0 }
                } else {
                    CalibrationStage::Rest { frames }
                }
            } else {
                CalibrationStage::Rest { frames: 0 }
            }
        }
        CalibrationStage::Engage { frames } => {
            if imu.engaged {
                let frames = frames + 1;
                if frames >= ENGAGE_FRAMES {
                    CalibrationStage::MappingLab {
                        lab: MappingLabState::new(),
                    }
                } else {
                    CalibrationStage::Engage { frames }
                }
            } else {
                CalibrationStage::Engage { frames: 0 }
            }
        }
        CalibrationStage::MappingLab { mut lab } => {
            lab.record(imu);
            CalibrationStage::MappingLab { lab }
        }
        CalibrationStage::Done => CalibrationStage::Done,
    }
}

pub fn calibration_wait_reason(stage: Option<&CalibrationStage>) -> String {
    match stage {
        Some(CalibrationStage::Rest { .. }) => {
            "Hold the band still until the rest baseline completes.".into()
        }
        Some(CalibrationStage::Engage { .. }) => {
            "Use the pointer engagement pose and keep it active.".into()
        }
        Some(CalibrationStage::MappingLab { lab }) if lab.recommendation.is_some() => {
            "Review the recommendation before applying it to the daemon config.".into()
        }
        Some(CalibrationStage::MappingLab { lab }) if lab.can_continue() => {
            "Movement captured. Continue to the next prompt or retake it.".into()
        }
        Some(CalibrationStage::MappingLab { lab }) => {
            format!("Waiting for: {}", prompt_instruction(lab.current_prompt()))
        }
        Some(CalibrationStage::Done) => "Calibration complete.".into(),
        None => "Start calibration when the daemon is connected and streaming IMU data.".into(),
    }
}

pub fn prompt_title(prompt: MappingPrompt) -> &'static str {
    match prompt {
        MappingPrompt::MoveRight => "Move Right",
        MappingPrompt::MoveLeft => "Move Left",
        MappingPrompt::MoveUp => "Move Up",
        MappingPrompt::MoveDown => "Move Down",
        MappingPrompt::HoldStill => "Hold Still",
    }
}

pub fn prompt_instruction(prompt: MappingPrompt) -> &'static str {
    match prompt {
        MappingPrompt::MoveRight => "Flick the cursor right with a clear wrist motion.",
        MappingPrompt::MoveLeft => "Flick the cursor left with the same range of motion.",
        MappingPrompt::MoveUp => "Move upward with the wrist motion you expect to drive cursor up.",
        MappingPrompt::MoveDown => {
            "Move downward with the wrist motion you expect to drive cursor down."
        }
        MappingPrompt::HoldStill => "Hold the band still so drift can be rejected.",
    }
}

pub fn quality_label(quality: MappingQuality) -> &'static str {
    match quality {
        MappingQuality::Good => "Good",
        MappingQuality::WeakMovement => "Weak Movement",
        MappingQuality::AmbiguousDirection => "Ambiguous Direction",
        MappingQuality::HighStillnessDrift => "High Stillness Drift",
    }
}

pub fn mapping_baseline_text(config: &ImuConfig) -> String {
    format!(
        "Cursor X Uses Gyro {}\nCursor Y Uses Gyro {}\n{} X\n{} Y\n{}\n{}",
        title_axis(config.gyro_x_axis),
        title_axis(config.gyro_y_axis),
        gain_text(config.gyro_gain_x),
        gain_text(config.gyro_gain_y),
        skew_text(config.gyro_skew_y_from_x, "Y From X"),
        skew_text(config.gyro_skew_x_from_y, "X From Y"),
    )
}

pub fn recommendation_review_text(recommendation: Option<&MappingRecommendation>) -> String {
    let Some(recommendation) = recommendation else {
        return "Complete every movement prompt to generate a recommendation.".into();
    };

    format!(
        "Quality: {}\n{}\nCursor X Uses Gyro {}{}\nCursor Y Uses Gyro {}{}\nGain X {:.2}, Gain Y {:.2}\nSkew Y From X {:.2}, X From Y {:.2}",
        quality_label(recommendation.quality),
        recommendation.explanation,
        title_axis(recommendation.config.gyro_x_axis),
        invert_text(recommendation.config.gyro_invert_x),
        title_axis(recommendation.config.gyro_y_axis),
        invert_text(recommendation.config.gyro_invert_y),
        recommendation.config.gyro_gain_x,
        recommendation.config.gyro_gain_y,
        recommendation.config.gyro_skew_y_from_x,
        recommendation.config.gyro_skew_x_from_y,
    )
}

pub fn title_axis(axis: GyroAxis) -> &'static str {
    match axis {
        GyroAxis::X => "X",
        GyroAxis::Y => "Y",
        GyroAxis::Z => "Z",
    }
}

pub fn gyro_magnitude(gyro: [f32; 3]) -> f32 {
    (gyro[0].powi(2) + gyro[1].powi(2) + gyro[2].powi(2)).sqrt()
}

fn bias_corrected_gyro(imu: &ImuTelemetry) -> [f32; 3] {
    [
        imu.gyroscope[0] - imu.bias_gyro[0],
        imu.gyroscope[1] - imu.bias_gyro[1],
        imu.gyroscope[2] - imu.bias_gyro[2],
    ]
}

fn gain_text(gain: f32) -> String {
    if (gain - 1.0).abs() < 0.01 {
        "Neutral Gain".into()
    } else {
        format!("Gain {:.2}", gain)
    }
}

fn skew_text(skew: f32, label: &str) -> String {
    if skew.abs() < 0.01 {
        "No Skew".into()
    } else {
        format!("Skew {label} {skew:.2}")
    }
}

fn invert_text(inverted: bool) -> &'static str {
    if inverted { " Inverted" } else { "" }
}

#[allow(dead_code)]
fn baseline_mode_text(config: &ImuConfig) -> &'static str {
    match config.pointing_mode {
        PointingMode::CanvasGyro => "Canvas Gyro",
        PointingMode::CanvasGyroAutoLevel => "Canvas Gyro Auto Level",
        PointingMode::AirPointer => "Air Pointer",
        PointingMode::ManualGyro => "Manual Gyro",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ImuConfig;
    use crate::ipc::ImuTelemetry;

    fn test_imu() -> ImuTelemetry {
        ImuTelemetry {
            frame: 1,
            orientation: [1.0, 0.0, 0.0, 0.0],
            gyroscope: [10.0, 25.0, -5.0],
            accelerometer: [0.0, 0.0, 1.0],
            dx: 0,
            dy: 0,
            mouse_active: false,
            pointer_active: false,
            engaged: true,
            bias_gyro: [1.0, 2.0, 3.0],
            at_rest: false,
            arm_sign_x: 1.0,
            arm_sign_y: 1.0,
            gravity: [0.0, 0.0, 0.0],
            roll_rad: 0.0,
            roll_confidence: 0.0,
            pre_filter_x: 0.0,
            pre_filter_y: 0.0,
            roll_calibrated: false,
        }
    }

    #[test]
    fn mapping_lab_records_bias_corrected_gyro_samples() {
        let mut lab = MappingLabState::new();

        lab.record(&test_imu());

        assert_eq!(lab.samples.len(), 1);
        assert_eq!(lab.samples[0].gyro, [9.0, 23.0, -8.0]);
    }

    #[test]
    fn movement_prompt_ignores_at_rest_frames() {
        let mut lab = MappingLabState::new();
        let imu = ImuTelemetry {
            at_rest: true,
            ..test_imu()
        };

        lab.record(&imu);

        assert!(lab.samples.is_empty());
    }

    #[test]
    fn movement_prompt_ignores_non_engaged_frames() {
        let mut lab = MappingLabState::new();
        let imu = ImuTelemetry {
            engaged: false,
            ..test_imu()
        };

        lab.record(&imu);

        assert!(lab.samples.is_empty());
    }

    #[test]
    fn mapping_lab_stops_recording_after_recommendation_exists() {
        let mut lab = MappingLabState::new();
        let config = ImuConfig {
            gyro_gain_x: 1.25,
            ..ImuConfig::default()
        };
        lab.recommendation = Some(MappingRecommendation {
            config,
            quality: MappingQuality::Good,
            explanation: "ready".into(),
            dominant_x_axis: GyroAxis::Y,
            dominant_y_axis: GyroAxis::Z,
        });

        lab.record(&test_imu());

        assert!(lab.samples.is_empty());
        assert!(lab.recommendation.is_some());
    }

    #[test]
    fn mapping_baseline_text_mentions_canvas_baseline() {
        let text = mapping_baseline_text(&ImuConfig::default());

        assert!(text.contains("Cursor X Uses Gyro Y"));
        assert!(text.contains("Cursor Y Uses Gyro Z"));
        assert!(text.contains("Neutral Gain"));
        assert!(text.contains("No Skew"));
    }
}
