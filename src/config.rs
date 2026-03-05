use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// All tunables for myo-mouse. Sane defaults mean the binary works out of the box.
/// Override via a TOML config file passed with `--config`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    /// Bluetooth address of your specific Myo (e.g. "C1:A1:02:...").
    /// If None, auto-connects to the first Myo found during scan.
    pub device_address: Option<String>,

    /// How long to scan for the Myo on startup, in seconds.
    #[serde(default = "defaults::scan_timeout_secs")]
    pub scan_timeout_secs: u64,

    /// IMU processing settings
    #[serde(default)]
    pub imu: ImuConfig,

    /// Gesture action settings
    #[serde(default)]
    pub gestures: GestureConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImuConfig {
    /// Gyroscope deadzone in degrees/second.
    /// Movements below this threshold are ignored (filters arm tremor).
    /// Raise if cursor drifts when arm is still; lower for finer control.
    #[serde(default = "defaults::deadzone_deg_s")]
    pub deadzone_deg_s: f32,

    /// Sensitivity multiplier applied after deadzone removal.
    /// Higher = cursor moves further per unit of wrist movement.
    #[serde(default = "defaults::sensitivity")]
    pub sensitivity: f32,

    /// Velocity curve exponent (applied to the post-deadzone speed).
    /// 1.0 = linear. >1.0 = acceleration (small moves stay small, fast moves go far).
    /// 1.2 is a good starting point.
    #[serde(default = "defaults::curve_exponent")]
    pub curve_exponent: f32,

    /// Exponential moving average alpha (0.0–1.0).
    /// Higher = more responsive but jittery. Lower = smoother but laggy.
    /// At 50 Hz IMU rate, 0.5–0.7 is a good range.
    #[serde(default = "defaults::ema_alpha")]
    pub ema_alpha: f32,

    /// Maximum cursor delta per frame (pixels). Clamps runaway movement.
    #[serde(default = "defaults::max_delta")]
    pub max_delta: i32,
}

impl Default for ImuConfig {
    fn default() -> Self {
        Self {
            deadzone_deg_s: defaults::deadzone_deg_s(),
            sensitivity: defaults::sensitivity(),
            curve_exponent: defaults::curve_exponent(),
            ema_alpha: defaults::ema_alpha(),
            max_delta: defaults::max_delta(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GestureConfig {
    /// How long a pose must be held before it's registered, in milliseconds.
    /// Prevents accidental triggers during transitions.
    #[serde(default = "defaults::pose_hold_ms")]
    pub pose_hold_ms: u64,

    /// Whether to require double-tap lock/unlock before mouse mode is active.
    /// When false, mouse is always active when arm is synced.
    #[serde(default = "defaults::require_unlock")]
    pub require_unlock: bool,
}

impl Default for GestureConfig {
    fn default() -> Self {
        Self {
            pose_hold_ms: defaults::pose_hold_ms(),
            require_unlock: defaults::require_unlock(),
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            device_address: None,
            scan_timeout_secs: defaults::scan_timeout_secs(),
            imu: ImuConfig::default(),
            gestures: GestureConfig::default(),
        }
    }
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        let content = std::fs::read_to_string(path)
            .with_context(|| format!("Failed to read config file: {}", path.display()))?;
        toml::from_str(&content)
            .with_context(|| format!("Failed to parse config file: {}", path.display()))
    }
}

mod defaults {
    pub fn scan_timeout_secs() -> u64 {
        15
    }
    pub fn deadzone_deg_s() -> f32 {
        8.0
    }
    pub fn sensitivity() -> f32 {
        0.08
    }
    pub fn curve_exponent() -> f32 {
        1.2
    }
    pub fn ema_alpha() -> f32 {
        0.6
    }
    pub fn max_delta() -> i32 {
        80
    }
    pub fn pose_hold_ms() -> u64 {
        80
    }
    pub fn require_unlock() -> bool {
        true
    }
}
