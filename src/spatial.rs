use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    Myo,
    Leap,
}

impl DeviceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            DeviceKind::Myo => "myo",
            DeviceKind::Leap => "leap",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "myo" => Some(DeviceKind::Myo),
            "leap" => Some(DeviceKind::Leap),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceTarget {
    Enabled,
    Disabled,
}

impl SourceTarget {
    pub fn as_str(self) -> &'static str {
        match self {
            SourceTarget::Enabled => "enabled",
            SourceTarget::Disabled => "disabled",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "enabled" | "enable" | "on" | "resume" => Some(SourceTarget::Enabled),
            "disabled" | "disable" | "off" | "pause" => Some(SourceTarget::Disabled),
            _ => None,
        }
    }

    pub fn enabled(self) -> bool {
        matches!(self, SourceTarget::Enabled)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceState {
    Disabled,
    Disconnected,
    Connecting,
    Hunting,
    Connected,
    Streaming,
    Paused,
    Error,
}

impl DeviceState {
    pub fn as_str(self) -> &'static str {
        match self {
            DeviceState::Disabled => "disabled",
            DeviceState::Disconnected => "disconnected",
            DeviceState::Connecting => "connecting",
            DeviceState::Hunting => "hunting",
            DeviceState::Connected => "connected",
            DeviceState::Streaming => "streaming",
            DeviceState::Paused => "paused",
            DeviceState::Error => "error",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "disabled" => Some(DeviceState::Disabled),
            "disconnected" => Some(DeviceState::Disconnected),
            "connecting" => Some(DeviceState::Connecting),
            "hunting" => Some(DeviceState::Hunting),
            "connected" => Some(DeviceState::Connected),
            "streaming" => Some(DeviceState::Streaming),
            "paused" => Some(DeviceState::Paused),
            "error" => Some(DeviceState::Error),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoordinateSpace {
    Device,
    Normalized,
    Desktop,
    Spatial,
}

impl CoordinateSpace {
    pub fn as_str(self) -> &'static str {
        match self {
            CoordinateSpace::Device => "device",
            CoordinateSpace::Normalized => "normalized",
            CoordinateSpace::Desktop => "desktop",
            CoordinateSpace::Spatial => "spatial",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "device" => Some(CoordinateSpace::Device),
            "normalized" => Some(CoordinateSpace::Normalized),
            "desktop" => Some(CoordinateSpace::Desktop),
            "spatial" => Some(CoordinateSpace::Spatial),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceStatus {
    pub kind: DeviceKind,
    pub state: DeviceState,
    pub label: String,
    pub message: String,
    pub battery: Option<u8>,
    pub quality: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonStatus {
    pub mode: String,
    pub devices: Vec<DeviceStatus>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InteractionEvent {
    pub kind: InteractionKind,
    pub source: DeviceKind,
    pub coordinate_space: CoordinateSpace,
    pub confidence: f32,
    pub label: String,
    pub dx: i32,
    pub dy: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InteractionKind {
    Presence,
    Pose,
    Gesture,
    Motion,
    Control,
    Intent,
}

impl InteractionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            InteractionKind::Presence => "presence",
            InteractionKind::Pose => "pose",
            InteractionKind::Gesture => "gesture",
            InteractionKind::Motion => "motion",
            InteractionKind::Control => "control",
            InteractionKind::Intent => "intent",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "presence" => Some(InteractionKind::Presence),
            "pose" => Some(InteractionKind::Pose),
            "gesture" => Some(InteractionKind::Gesture),
            "motion" => Some(InteractionKind::Motion),
            "control" => Some(InteractionKind::Control),
            "intent" => Some(InteractionKind::Intent),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum RawTelemetry {
    Myo { label: String },
    LeapFrame(LeapFrameTelemetry),
    LeapPrimitives(LeapPrimitiveTelemetry),
    LeapPreview(LeapPreviewTelemetry),
    LeapTracking(LeapTrackingTelemetry),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LeapFrameTelemetry {
    pub frame: u64,
    pub width: u32,
    pub height: u32,
    pub bytes_used: usize,
    pub mean_luma: f32,
    pub max_luma: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LeapPreviewTelemetry {
    pub frame: u64,
    pub source_width: u32,
    pub source_height: u32,
    pub preview_width: u32,
    pub preview_height: u32,
    pub left_rgba: Vec<u8>,
    pub right_rgba: Vec<u8>,
    pub threshold: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LeapAbsentReason {
    LowContrast,
    TooFewSignalPixels,
    FrameTooDark,
    FrameSaturated,
}

impl LeapAbsentReason {
    pub fn as_str(self) -> &'static str {
        match self {
            LeapAbsentReason::LowContrast => "low_contrast",
            LeapAbsentReason::TooFewSignalPixels => "too_few_signal_pixels",
            LeapAbsentReason::FrameTooDark => "frame_too_dark",
            LeapAbsentReason::FrameSaturated => "frame_saturated",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "low_contrast" => Some(LeapAbsentReason::LowContrast),
            "too_few_signal_pixels" => Some(LeapAbsentReason::TooFewSignalPixels),
            "frame_too_dark" => Some(LeapAbsentReason::FrameTooDark),
            "frame_saturated" => Some(LeapAbsentReason::FrameSaturated),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeapTrackingState {
    NoHand,
    Uncertain,
    Palm,
    Pointing,
    TrackingLost,
}

impl LeapTrackingState {
    pub fn as_str(self) -> &'static str {
        match self {
            LeapTrackingState::NoHand => "no_hand",
            LeapTrackingState::Uncertain => "uncertain",
            LeapTrackingState::Palm => "palm",
            LeapTrackingState::Pointing => "pointing",
            LeapTrackingState::TrackingLost => "tracking_lost",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            LeapTrackingState::NoHand => "No Hand",
            LeapTrackingState::Uncertain => "Uncertain",
            LeapTrackingState::Palm => "Palm",
            LeapTrackingState::Pointing => "Pointing",
            LeapTrackingState::TrackingLost => "Tracking Lost",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "no_hand" => Some(LeapTrackingState::NoHand),
            "uncertain" => Some(LeapTrackingState::Uncertain),
            "palm" => Some(LeapTrackingState::Palm),
            "pointing" => Some(LeapTrackingState::Pointing),
            "tracking_lost" => Some(LeapTrackingState::TrackingLost),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeapCalibrationStep {
    Idle,
    EmptyScene,
    OpenPalm,
    PointFinger,
    VerifyNoFalsePositives,
    Complete,
}

impl LeapCalibrationStep {
    pub fn as_str(self) -> &'static str {
        match self {
            LeapCalibrationStep::Idle => "idle",
            LeapCalibrationStep::EmptyScene => "empty_scene",
            LeapCalibrationStep::OpenPalm => "open_palm",
            LeapCalibrationStep::PointFinger => "point_finger",
            LeapCalibrationStep::VerifyNoFalsePositives => "verify_no_false_positives",
            LeapCalibrationStep::Complete => "complete",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            LeapCalibrationStep::Idle => "Idle",
            LeapCalibrationStep::EmptyScene => "Empty Scene",
            LeapCalibrationStep::OpenPalm => "Open Palm",
            LeapCalibrationStep::PointFinger => "Point Finger",
            LeapCalibrationStep::VerifyNoFalsePositives => "Verify No False Positives",
            LeapCalibrationStep::Complete => "Complete",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "idle" => Some(LeapCalibrationStep::Idle),
            "empty_scene" => Some(LeapCalibrationStep::EmptyScene),
            "open_palm" => Some(LeapCalibrationStep::OpenPalm),
            "point_finger" => Some(LeapCalibrationStep::PointFinger),
            "verify_no_false_positives" => Some(LeapCalibrationStep::VerifyNoFalsePositives),
            "complete" => Some(LeapCalibrationStep::Complete),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LeapFingerTarget {
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LeapTrackingTelemetry {
    pub frame: u64,
    pub state: LeapTrackingState,
    pub reason: String,
    pub shape_score: f32,
    pub stereo_score: f32,
    pub temporal_score: f32,
    pub confidence: f32,
    pub fingertip: Option<LeapFingerTarget>,
    pub calibration_step: LeapCalibrationStep,
    pub calibration_progress: f32,
    pub mouse_locked: bool,
    pub capture_fps: f32,
    pub tracking_fps: f32,
    pub preview_fps: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeapBoundingBox {
    pub min_x: u32,
    pub min_y: u32,
    pub max_x: u32,
    pub max_y: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LeapPrimitiveTelemetry {
    pub frame: u64,
    pub width: u32,
    pub height: u32,
    pub mean_luma: f32,
    pub max_luma: u8,
    pub threshold: u8,
    pub signal_pixels: u32,
    pub coverage: f32,
    pub presence: bool,
    /// Normalized 0.0..=1.0 centroid X when presence is true; -1.0 otherwise.
    pub centroid_x: f32,
    /// Normalized 0.0..=1.0 centroid Y when presence is true; -1.0 otherwise.
    pub centroid_y: f32,
    pub bounding_box: Option<LeapBoundingBox>,
    pub confidence: f32,
    pub absent_reason: Option<LeapAbsentReason>,
}

pub fn myo_motion_event(dx: i32, dy: i32, active: bool, engaged: bool) -> InteractionEvent {
    InteractionEvent {
        kind: InteractionKind::Motion,
        source: DeviceKind::Myo,
        coordinate_space: CoordinateSpace::Desktop,
        confidence: if active && engaged { 1.0 } else { 0.5 },
        label: if engaged {
            "myo_pointer_engaged"
        } else {
            "myo_pointer_idle"
        }
        .into(),
        dx,
        dy,
    }
}

pub fn myo_pose_event(label: String, active: bool) -> InteractionEvent {
    InteractionEvent {
        kind: InteractionKind::Pose,
        source: DeviceKind::Myo,
        coordinate_space: CoordinateSpace::Device,
        confidence: if active { 1.0 } else { 0.8 },
        label,
        dx: 0,
        dy: 0,
    }
}

pub fn leap_presence_event(primitive: &LeapPrimitiveTelemetry) -> InteractionEvent {
    InteractionEvent {
        kind: InteractionKind::Presence,
        source: DeviceKind::Leap,
        coordinate_space: CoordinateSpace::Normalized,
        confidence: primitive.confidence,
        label: if primitive.presence {
            "leap_hand_present"
        } else {
            "leap_hand_absent"
        }
        .into(),
        dx: if primitive.presence {
            (primitive.centroid_x * 1000.0).round() as i32
        } else {
            -1
        },
        dy: if primitive.presence {
            (primitive.centroid_y * 1000.0).round() as i32
        } else {
            -1
        },
    }
}

pub fn leap_tracking_event(tracking: &LeapTrackingTelemetry) -> InteractionEvent {
    InteractionEvent {
        kind: InteractionKind::Presence,
        source: DeviceKind::Leap,
        coordinate_space: CoordinateSpace::Normalized,
        confidence: tracking.confidence,
        label: format!("leap_{}", tracking.state.as_str()),
        dx: tracking
            .fingertip
            .map(|target| (target.x * 1000.0).round() as i32)
            .unwrap_or(-1),
        dy: tracking
            .fingertip
            .map(|target| (target.y * 1000.0).round() as i32)
            .unwrap_or(-1),
    }
}

pub fn fusion_pointer_event(
    dx: i32,
    dy: i32,
    confidence: f32,
    label: impl Into<String>,
) -> InteractionEvent {
    InteractionEvent {
        kind: InteractionKind::Motion,
        source: DeviceKind::Leap,
        coordinate_space: CoordinateSpace::Desktop,
        confidence,
        label: label.into(),
        dx,
        dy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enum_string_round_trips() {
        assert_eq!(
            DeviceKind::parse(DeviceKind::Myo.as_str()),
            Some(DeviceKind::Myo)
        );
        assert_eq!(
            DeviceState::parse(DeviceState::Streaming.as_str()),
            Some(DeviceState::Streaming)
        );
        assert_eq!(
            SourceTarget::parse(SourceTarget::Disabled.as_str()),
            Some(SourceTarget::Disabled)
        );
        assert_eq!(
            CoordinateSpace::parse(CoordinateSpace::Desktop.as_str()),
            Some(CoordinateSpace::Desktop)
        );
        assert_eq!(
            InteractionKind::parse(InteractionKind::Motion.as_str()),
            Some(InteractionKind::Motion)
        );
    }

    #[test]
    fn leap_tracking_state_strings_are_stable() {
        #[derive(Debug, serde::Deserialize, serde::Serialize)]
        struct StateProbe {
            state: LeapTrackingState,
        }

        assert_eq!(LeapTrackingState::NoHand.as_str(), "no_hand");
        assert_eq!(LeapTrackingState::Uncertain.as_str(), "uncertain");
        assert_eq!(LeapTrackingState::Palm.as_str(), "palm");
        assert_eq!(LeapTrackingState::Pointing.as_str(), "pointing");
        assert_eq!(LeapTrackingState::TrackingLost.as_str(), "tracking_lost");
        assert_eq!(
            LeapTrackingState::parse("pointing"),
            Some(LeapTrackingState::Pointing)
        );
        assert_eq!(LeapTrackingState::Pointing.label(), "Pointing");
        assert_eq!(LeapTrackingState::NoHand.label(), "No Hand");

        let encoded = toml::to_string(&StateProbe {
            state: LeapTrackingState::TrackingLost,
        })
        .expect("state should serialize");
        assert_eq!(encoded.trim(), r#"state = "tracking_lost""#);

        let decoded: StateProbe = toml::from_str(r#"state = "no_hand""#)
            .expect("state should deserialize from stable snake_case");
        assert_eq!(decoded.state, LeapTrackingState::NoHand);
    }

    #[test]
    fn leap_calibration_step_strings_are_stable() {
        #[derive(Debug, serde::Deserialize, serde::Serialize)]
        struct StepProbe {
            step: LeapCalibrationStep,
        }

        assert_eq!(LeapCalibrationStep::Idle.as_str(), "idle");
        assert_eq!(LeapCalibrationStep::EmptyScene.as_str(), "empty_scene");
        assert_eq!(LeapCalibrationStep::OpenPalm.as_str(), "open_palm");
        assert_eq!(LeapCalibrationStep::PointFinger.as_str(), "point_finger");
        assert_eq!(
            LeapCalibrationStep::VerifyNoFalsePositives.as_str(),
            "verify_no_false_positives"
        );
        assert_eq!(LeapCalibrationStep::Complete.as_str(), "complete");
        assert_eq!(
            LeapCalibrationStep::parse("open_palm"),
            Some(LeapCalibrationStep::OpenPalm)
        );
        assert_eq!(
            LeapCalibrationStep::VerifyNoFalsePositives.label(),
            "Verify No False Positives"
        );

        let encoded = toml::to_string(&StepProbe {
            step: LeapCalibrationStep::VerifyNoFalsePositives,
        })
        .expect("step should serialize");
        assert_eq!(encoded.trim(), r#"step = "verify_no_false_positives""#);

        let decoded: StepProbe = toml::from_str(r#"step = "open_palm""#)
            .expect("step should deserialize from stable snake_case");
        assert_eq!(decoded.step, LeapCalibrationStep::OpenPalm);
    }

    #[test]
    fn myo_motion_event_marks_engagement() {
        let event = myo_motion_event(3, -4, true, true);
        assert_eq!(event.kind, InteractionKind::Motion);
        assert_eq!(event.source, DeviceKind::Myo);
        assert_eq!(event.coordinate_space, CoordinateSpace::Desktop);
        assert_eq!(event.dx, 3);
        assert_eq!(event.dy, -4);
        assert_eq!(event.label, "myo_pointer_engaged");
        assert!((event.confidence - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn myo_pose_event_is_device_space() {
        let event = myo_pose_event("Fist".into(), false);
        assert_eq!(event.kind, InteractionKind::Pose);
        assert_eq!(event.coordinate_space, CoordinateSpace::Device);
        assert_eq!(event.label, "Fist");
        assert_eq!(event.dx, 0);
        assert_eq!(event.dy, 0);
    }

    #[test]
    fn fusion_pointer_event_reports_leap_desktop_motion() {
        let event = fusion_pointer_event(12, -8, 0.91, "leap_pointer_move");

        assert_eq!(event.kind, InteractionKind::Motion);
        assert_eq!(event.source, DeviceKind::Leap);
        assert_eq!(event.coordinate_space, CoordinateSpace::Desktop);
        assert_eq!(event.dx, 12);
        assert_eq!(event.dy, -8);
        assert_eq!(event.label, "leap_pointer_move");
        assert!((event.confidence - 0.91).abs() < f32::EPSILON);
    }

    #[test]
    fn leap_presence_event_reports_confidence_and_centroid() {
        let primitive = LeapPrimitiveTelemetry {
            frame: 42,
            width: 640,
            height: 240,
            mean_luma: 12.0,
            max_luma: 240,
            threshold: 36,
            signal_pixels: 128,
            coverage: 0.1,
            presence: true,
            centroid_x: 0.25,
            centroid_y: 0.75,
            bounding_box: Some(LeapBoundingBox {
                min_x: 10,
                min_y: 20,
                max_x: 30,
                max_y: 40,
            }),
            confidence: 0.8,
            absent_reason: None,
        };

        let event = leap_presence_event(&primitive);

        assert_eq!(event.kind, InteractionKind::Presence);
        assert_eq!(event.source, DeviceKind::Leap);
        assert_eq!(event.coordinate_space, CoordinateSpace::Normalized);
        assert_eq!(event.label, "leap_hand_present");
        assert_eq!(event.dx, 250);
        assert_eq!(event.dy, 750);
        assert!((event.confidence - 0.8).abs() < f32::EPSILON);
    }

    #[test]
    fn leap_presence_event_marks_absent_hand() {
        let primitive = LeapPrimitiveTelemetry {
            frame: 7,
            width: 640,
            height: 240,
            mean_luma: 4.0,
            max_luma: 6,
            threshold: 6,
            signal_pixels: 0,
            coverage: 0.0,
            presence: false,
            centroid_x: -1.0,
            centroid_y: -1.0,
            bounding_box: None,
            confidence: 0.0,
            absent_reason: Some(LeapAbsentReason::LowContrast),
        };

        let event = leap_presence_event(&primitive);

        assert_eq!(event.kind, InteractionKind::Presence);
        assert_eq!(event.source, DeviceKind::Leap);
        assert_eq!(event.label, "leap_hand_absent");
        assert_eq!(event.dx, -1);
        assert_eq!(event.dy, -1);
        assert_eq!(event.confidence, 0.0);
    }

    #[test]
    fn leap_tracking_event_reports_state_and_fingertip() {
        let tracking = LeapTrackingTelemetry {
            frame: 9,
            state: LeapTrackingState::Pointing,
            reason: "stable pointing".into(),
            shape_score: 0.82,
            stereo_score: 0.76,
            temporal_score: 0.90,
            confidence: 0.83,
            fingertip: Some(LeapFingerTarget { x: 0.25, y: 0.75 }),
            calibration_step: LeapCalibrationStep::Complete,
            calibration_progress: 1.0,
            mouse_locked: true,
            capture_fps: 0.0,
            tracking_fps: 0.0,
            preview_fps: 0.0,
        };

        let event = leap_tracking_event(&tracking);

        assert_eq!(event.label, "leap_pointing");
        assert_eq!(event.dx, 250);
        assert_eq!(event.dy, 750);
        assert!((event.confidence - 0.83).abs() < f32::EPSILON);
    }

    #[test]
    fn leap_tracking_event_marks_missing_fingertip() {
        let tracking = LeapTrackingTelemetry {
            frame: 10,
            state: LeapTrackingState::NoHand,
            reason: "no fingertip".into(),
            shape_score: 0.0,
            stereo_score: 0.0,
            temporal_score: 0.0,
            confidence: 0.1,
            fingertip: None,
            calibration_step: LeapCalibrationStep::EmptyScene,
            calibration_progress: 0.25,
            mouse_locked: false,
            capture_fps: 0.0,
            tracking_fps: 0.0,
            preview_fps: 0.0,
        };

        let event = leap_tracking_event(&tracking);

        assert_eq!(event.dx, -1);
        assert_eq!(event.dy, -1);
    }
}
