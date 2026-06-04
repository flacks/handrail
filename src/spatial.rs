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
        match s {
            "myo" => Some(DeviceKind::Myo),
            "leap" => Some(DeviceKind::Leap),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceState {
    Disabled,
    Disconnected,
    Connecting,
    Connected,
    Streaming,
    Error,
}

impl DeviceState {
    pub fn as_str(self) -> &'static str {
        match self {
            DeviceState::Disabled => "disabled",
            DeviceState::Disconnected => "disconnected",
            DeviceState::Connecting => "connecting",
            DeviceState::Connected => "connected",
            DeviceState::Streaming => "streaming",
            DeviceState::Error => "error",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "disabled" => Some(DeviceState::Disabled),
            "disconnected" => Some(DeviceState::Disconnected),
            "connecting" => Some(DeviceState::Connecting),
            "connected" => Some(DeviceState::Connected),
            "streaming" => Some(DeviceState::Streaming),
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
            CoordinateSpace::parse(CoordinateSpace::Desktop.as_str()),
            Some(CoordinateSpace::Desktop)
        );
        assert_eq!(
            InteractionKind::parse(InteractionKind::Motion.as_str()),
            Some(InteractionKind::Motion)
        );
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
}
