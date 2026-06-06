use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// All tunables for handrail. Sane defaults mean the binary works out of the box.
/// Override via a TOML config file passed with `--config`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    /// Bluetooth address of your specific Myo (e.g. "C1:A1:02:...").
    /// If None, auto-connects to the first Myo found during scan.
    pub device_address: Option<String>,

    /// Initial operating mode the daemon starts in. Defaults to `Disabled` —
    /// you must explicitly switch to `Mouse` (via GUI/TUI) to start driving
    /// the cursor. Override to `Mouse` only if you want the daemon to be
    /// active immediately on startup (not recommended for headless boots).
    #[serde(default)]
    pub initial_mode: OperatingMode,

    #[serde(default = "defaults::scan_timeout_secs")]
    pub scan_timeout_secs: u64,

    /// Path to the IPC Unix socket the daemon exposes for the GUI to live-tune
    /// settings and stream telemetry. None disables IPC.
    #[serde(default = "defaults::ipc_socket_path")]
    pub ipc_socket: Option<PathBuf>,

    #[serde(default)]
    pub sources: SourceConfig,

    #[serde(default)]
    pub imu: ImuConfig,

    #[serde(default)]
    pub gestures: GestureConfig,
}

/// How to convert IMU samples into cursor deltas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PointingMode {
    /// Stable default: gyro relative motion corrected into a screen-canvas frame
    /// using a fixed roll reference captured from gravity.
    #[default]
    #[serde(alias = "gyro")]
    CanvasGyro,
    /// Experimental: same canvas-relative UX, but slowly adapts roll from live
    /// gravity estimates when confidence is high.
    CanvasGyroAutoLevel,
    /// Experimental: yaw/pitch deltas from Myo firmware orientation.
    #[serde(alias = "quaternion")]
    AirPointer,
    /// Raw/manual gyro mapping fallback. Existing axis/invert controls primarily
    /// belong to this mode.
    ManualGyro,
}

impl PointingMode {
    #[allow(non_upper_case_globals)]
    pub const Gyro: Self = Self::CanvasGyro;

    #[allow(non_upper_case_globals)]
    pub const Quaternion: Self = Self::AirPointer;

    pub fn as_str(&self) -> &'static str {
        match self {
            PointingMode::CanvasGyro => "canvas_gyro",
            PointingMode::CanvasGyroAutoLevel => "canvas_gyro_auto_level",
            PointingMode::AirPointer => "air_pointer",
            PointingMode::ManualGyro => "manual_gyro",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.to_lowercase().as_str() {
            "canvas_gyro" | "gyro" => Some(PointingMode::CanvasGyro),
            "canvas_gyro_auto_level" | "auto_level" | "autolevel" => {
                Some(PointingMode::CanvasGyroAutoLevel)
            }
            "air_pointer" | "quaternion" => Some(PointingMode::AirPointer),
            "manual_gyro" | "manual" => Some(PointingMode::ManualGyro),
            _ => None,
        }
    }
}

impl std::fmt::Display for PointingMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Top-level operating mode of the daemon.
///
/// `Disabled` is the default and means the daemon ignores Myo input entirely
/// — no cursor movement, no clicks, no scrolling. The user must explicitly
/// switch to `Mouse` (via the GUI, TUI, or, if `safety_double_tap_disable`
/// is on, the band's double-tap gesture) to start driving the cursor.
///
/// New modes can be added later (Scroll, Volume, Workspace) without breaking
/// the IPC schema — just extend this enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum OperatingMode {
    #[default]
    Disabled,
    Mouse,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SourceConfig {
    #[serde(default)]
    pub myo: MyoSourceConfig,
    #[serde(default)]
    pub leap: LeapSourceConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MyoSourceConfig {
    #[serde(default = "defaults::enabled")]
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LeapSourceConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "defaults::leap_device_path")]
    pub device_path: Option<String>,
    #[serde(default = "defaults::leap_width")]
    pub width: u32,
    #[serde(default = "defaults::leap_height")]
    pub height: u32,
}

impl Default for MyoSourceConfig {
    fn default() -> Self {
        Self { enabled: true }
    }
}

impl Default for LeapSourceConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            device_path: defaults::leap_device_path(),
            width: defaults::leap_width(),
            height: defaults::leap_height(),
        }
    }
}

impl OperatingMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            OperatingMode::Disabled => "disabled",
            OperatingMode::Mouse => "mouse",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.to_lowercase().as_str() {
            "disabled" | "off" => Some(OperatingMode::Disabled),
            "mouse" | "cursor" => Some(OperatingMode::Mouse),
            _ => None,
        }
    }
}

impl std::fmt::Display for OperatingMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OperatingMode::Disabled => f.write_str("disabled"),
            OperatingMode::Mouse => f.write_str("mouse"),
        }
    }
}

/// Which raw IMU axis drives a cursor axis. Used in `pointing_mode = "gyro"`.
/// Quaternion mode is canonical (yaw → X, pitch → Y) and ignores these.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum GyroAxis {
    X,
    #[default]
    Y,
    Z,
}

impl GyroAxis {
    pub fn index(&self) -> usize {
        match self {
            GyroAxis::X => 0,
            GyroAxis::Y => 1,
            GyroAxis::Z => 2,
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.to_lowercase().as_str() {
            "x" | "gx" => Some(GyroAxis::X),
            "y" | "gy" => Some(GyroAxis::Y),
            "z" | "gz" => Some(GyroAxis::Z),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            GyroAxis::X => "x",
            GyroAxis::Y => "y",
            GyroAxis::Z => "z",
        }
    }
}

impl std::fmt::Display for GyroAxis {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImuConfig {
    /// Pointing algorithm. "quaternion" (default) or "gyro".
    #[serde(default)]
    pub pointing_mode: PointingMode,

    /// In `gyro` mode: which raw gyroscope axis drives cursor X.
    /// Defaults to Y (wrist pronation) — overridable for unusual band wear
    /// or left-arm setups that the auto arm-aware mapping doesn't cover.
    #[serde(default = "defaults::gyro_x_axis")]
    pub gyro_x_axis: GyroAxis,

    /// In `gyro` mode: which raw gyroscope axis drives cursor Y.
    /// Defaults to Z (wrist flexion).
    #[serde(default = "defaults::gyro_y_axis")]
    pub gyro_y_axis: GyroAxis,

    /// Manual sign flip on cursor X. Useful when the auto arm/x_direction
    /// detection is wrong or the user just wants reverse mapping.
    #[serde(default)]
    pub gyro_invert_x: bool,

    /// Manual sign flip on cursor Y.
    #[serde(default)]
    pub gyro_invert_y: bool,

    /// Per-axis multiplier applied after gyro axis/sign selection and before
    /// deadzone/filtering. Used by the orientation mapping lab to balance X/Y.
    #[serde(default = "defaults::gyro_gain")]
    pub gyro_gain_x: f32,

    /// Per-axis multiplier applied after gyro axis/sign selection and before
    /// deadzone/filtering. Used by the orientation mapping lab to balance X/Y.
    #[serde(default = "defaults::gyro_gain")]
    pub gyro_gain_y: f32,

    /// Cross-axis correction: amount of mapped Y mixed into X before downstream
    /// filtering. Neutral default preserves existing behavior.
    #[serde(default)]
    pub gyro_skew_x_from_y: f32,

    /// Cross-axis correction: amount of mapped X mixed into Y before downstream
    /// filtering. Neutral default preserves existing behavior.
    #[serde(default)]
    pub gyro_skew_y_from_x: f32,

    /// Fixed roll correction captured from gravity. Radians in the Myo Y/Z plane.
    #[serde(default)]
    pub roll_calibration_rad: f32,

    /// True when `roll_calibration_rad` came from a trusted gravity estimate.
    #[serde(default)]
    pub roll_calibration_valid: bool,

    /// Live auto-level blend factor per trusted frame. 0 disables adaptation,
    /// 1 snaps immediately to the latest trusted roll estimate.
    #[serde(default = "defaults::auto_level_alpha")]
    pub auto_level_alpha: f32,

    /// Allowed distance from 1g before accelerometer gravity is considered
    /// untrusted for roll capture / auto-leveling.
    #[serde(default = "defaults::auto_level_gravity_tolerance")]
    pub auto_level_gravity_tolerance: f32,

    /// Deadzone in deg/s (or deg/s-equivalent for quaternion mode).
    /// Movements below this are ignored. Filters tremor.
    #[serde(default = "defaults::deadzone_deg_s")]
    pub deadzone_deg_s: f32,

    /// Sensitivity multiplier — higher = cursor moves further per unit of motion.
    #[serde(default = "defaults::sensitivity")]
    pub sensitivity: f32,

    /// Velocity-curve exponent. 1.0 = linear; 1.2–1.5 = accelerated.
    #[serde(default = "defaults::curve_exponent")]
    pub curve_exponent: f32,

    /// Legacy EMA alpha. Retained for backward-compat with existing config
    /// files but no longer used by the pipeline (1€ filter replaces it).
    #[serde(default = "defaults::ema_alpha")]
    pub ema_alpha: f32,

    /// 1€ filter minimum cutoff frequency in Hz. Lower = more smoothing at rest.
    /// Tune up if cursor feels mushy; tune down if you see jitter at rest.
    #[serde(default = "defaults::one_euro_min_cutoff")]
    pub one_euro_min_cutoff: f32,

    /// 1€ filter beta — how much the cutoff rises with speed. Higher = less
    /// lag during fast moves but more jitter mid-flick. 0.01–0.20 is sane.
    #[serde(default = "defaults::one_euro_beta")]
    pub one_euro_beta: f32,

    /// Maximum cursor delta per IMU frame (pixels).
    #[serde(default = "defaults::max_delta")]
    pub max_delta: i32,
}

impl Default for ImuConfig {
    fn default() -> Self {
        Self {
            pointing_mode: PointingMode::default(),
            gyro_x_axis: defaults::gyro_x_axis(),
            gyro_y_axis: defaults::gyro_y_axis(),
            gyro_invert_x: false,
            gyro_invert_y: false,
            gyro_gain_x: defaults::gyro_gain(),
            gyro_gain_y: defaults::gyro_gain(),
            gyro_skew_x_from_y: 0.0,
            gyro_skew_y_from_x: 0.0,
            roll_calibration_rad: 0.0,
            roll_calibration_valid: false,
            auto_level_alpha: defaults::auto_level_alpha(),
            auto_level_gravity_tolerance: defaults::auto_level_gravity_tolerance(),
            deadzone_deg_s: defaults::deadzone_deg_s(),
            sensitivity: defaults::sensitivity(),
            curve_exponent: defaults::curve_exponent(),
            ema_alpha: defaults::ema_alpha(),
            one_euro_min_cutoff: defaults::one_euro_min_cutoff(),
            one_euro_beta: defaults::one_euro_beta(),
            max_delta: defaults::max_delta(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GestureConfig {
    /// Minimum hold time in ms before a pose triggers its action.
    #[serde(default = "defaults::pose_hold_ms")]
    pub pose_hold_ms: u64,

    /// Legacy field, retained for config-file compatibility but no longer
    /// drives daemon behavior — `OperatingMode` is now the single source of
    /// truth for whether the cursor is active.
    #[serde(default = "defaults::require_unlock")]
    pub require_unlock: bool,

    /// Safety escape hatch: when true, a double-tap from the band switches
    /// the mode to `Disabled`. This lets the user kill the cursor from the
    /// armband itself even without reaching the GUI/TUI. Off by default so
    /// stray double-taps don't disable the cursor mid-task.
    #[serde(default = "defaults::safety_double_tap_disable")]
    pub safety_double_tap_disable: bool,

    /// When true (the default), cursor motion is suppressed unless a pose
    /// bound to `PoseAction::EngagePointer` is currently held. This is the
    /// "Myo on arm while typing" safety: typing-induced micro-motion never
    /// makes it to the cursor; the user has to consciously engage. Set to
    /// false for the classic free-running pointer.
    #[serde(default = "defaults::engagement_required")]
    pub engagement_required: bool,

    /// Pose → action mapping. Customizable so users can match their dominant
    /// gestures with the actions they use most.
    #[serde(default)]
    pub bindings: PoseBindings,
}

impl Default for GestureConfig {
    fn default() -> Self {
        Self {
            pose_hold_ms: defaults::pose_hold_ms(),
            require_unlock: defaults::require_unlock(),
            safety_double_tap_disable: defaults::safety_double_tap_disable(),
            engagement_required: defaults::engagement_required(),
            bindings: PoseBindings::default(),
        }
    }
}

/// What each Myo pose does. Default mapping is tuned for the tandem-input
/// model where touchpad taps drive L/R/M clicks — so poses are biased toward
/// scrolling and modal toggles, not clicks.
///
/// In addition to the named slots (`fist`, `fingers_spread`, `wave_in`,
/// `wave_out`), arbitrary firmware pose codes can be bound through `custom`.
/// Any raw u16 the band emits — including undocumented ones like 0x0400 —
/// can be assigned a name and an action.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PoseBindings {
    #[serde(default = "PoseBindings::default_fist")]
    pub fist: PoseAction,
    #[serde(default = "PoseBindings::default_fingers_spread")]
    pub fingers_spread: PoseAction,
    #[serde(default = "PoseBindings::default_wave_in")]
    pub wave_in: PoseAction,
    #[serde(default = "PoseBindings::default_wave_out")]
    pub wave_out: PoseAction,
    /// Custom pose bindings keyed by the raw u16 the firmware emits. Lets
    /// users assign a name + action to any pose code, including unknown ones.
    #[serde(default)]
    pub custom: Vec<CustomPoseBinding>,
}

/// A user-defined binding for a non-standard pose code.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomPoseBinding {
    /// Wire-format hex value reported by the Myo (e.g. 0x0400).
    pub raw_hex: u16,
    /// Friendly name shown in UIs / logs.
    pub name: String,
    /// What this pose triggers when held past `pose_hold_ms`.
    pub action: PoseAction,
}

impl Default for PoseBindings {
    fn default() -> Self {
        Self {
            fist: Self::default_fist(),
            fingers_spread: Self::default_fingers_spread(),
            wave_in: Self::default_wave_in(),
            wave_out: Self::default_wave_out(),
            custom: Vec::new(),
        }
    }
}

impl PoseBindings {
    fn default_fist() -> PoseAction {
        // Fist is a natural "grab" — drag works well as a held LMB.
        PoseAction::LeftButtonHold
    }
    fn default_fingers_spread() -> PoseAction {
        // Spread is held naturally and is anatomically distinct from the
        // resting-on-keyboard hand position, so it makes a good "engage"
        // gate. Pairs with `GestureConfig.engagement_required` (default on)
        // so the cursor doesn't drift while the user is typing.
        PoseAction::EngagePointer
    }
    fn default_wave_in() -> PoseAction {
        PoseAction::ScrollUp
    }
    fn default_wave_out() -> PoseAction {
        PoseAction::ScrollDown
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PoseAction {
    None,
    LeftClick,
    RightClick,
    MiddleClick,
    LeftButtonHold,
    ScrollUp,
    ScrollDown,
    Recenter,
    /// Held-pose pointer engagement: while this pose is held, the cursor
    /// follows arm motion. While released, motion is suppressed. Pairs with
    /// `GestureConfig.engagement_required` so users who type with the Myo on
    /// their arm aren't fighting the cursor on every keystroke.
    EngagePointer,
}

impl std::fmt::Display for PoseAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = match self {
            PoseAction::None => "none",
            PoseAction::LeftClick => "left click",
            PoseAction::RightClick => "right click",
            PoseAction::MiddleClick => "middle click",
            PoseAction::LeftButtonHold => "hold left button",
            PoseAction::ScrollUp => "scroll up",
            PoseAction::ScrollDown => "scroll down",
            PoseAction::Recenter => "recenter",
            PoseAction::EngagePointer => "engage pointer",
        };
        f.write_str(s)
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            device_address: None,
            initial_mode: OperatingMode::default(),
            scan_timeout_secs: defaults::scan_timeout_secs(),
            ipc_socket: defaults::ipc_socket_path(),
            sources: SourceConfig::default(),
            imu: ImuConfig::default(),
            gestures: GestureConfig::default(),
        }
    }
}

/// XDG-compliant default location for the persisted config.
/// $XDG_CONFIG_HOME/handrail/config.toml — falls back to
/// $HOME/.config/handrail/config.toml. Returns None only on truly
/// stripped-down environments with neither var set.
pub fn default_config_path() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .map(|d| d.join("handrail").join("config.toml"))
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        let content = std::fs::read_to_string(path)
            .with_context(|| format!("Failed to read config file: {}", path.display()))?;
        toml::from_str(&content)
            .with_context(|| format!("Failed to parse config file: {}", path.display()))
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let serialized = toml::to_string_pretty(self).context("Failed to serialize config")?;
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("Failed to create config dir: {}", parent.display()))?;
        }
        std::fs::write(path, serialized)
            .with_context(|| format!("Failed to write config file: {}", path.display()))?;
        Ok(())
    }
}

mod defaults {
    use std::path::PathBuf;

    pub fn scan_timeout_secs() -> u64 {
        15
    }
    pub fn ipc_socket_path() -> Option<PathBuf> {
        // $XDG_RUNTIME_DIR/handrail.sock on systemd-user systems; falls back
        // to /tmp.
        let dir = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/tmp"));
        Some(dir.join("handrail.sock"))
    }
    pub fn enabled() -> bool {
        true
    }
    pub fn leap_device_path() -> Option<String> {
        None
    }
    pub fn leap_width() -> u32 {
        640
    }
    pub fn leap_height() -> u32 {
        240
    }
    pub fn deadzone_deg_s() -> f32 {
        // Below this gyro magnitude, no cursor motion is emitted. Raised
        // from 20 → 25 to match the rest gate's enter-threshold and absorb
        // typing-induced micro-motion that otherwise nudged the cursor.
        25.0
    }
    pub fn sensitivity() -> f32 {
        // Scales filtered angular velocity (deg/s) to pixels per IMU frame.
        // Bumped from 0.06 → 0.18 to match a typical high-DPI laptop
        // (3840-wide). Users with smaller screens can tune down.
        0.18
    }
    pub fn gyro_gain() -> f32 {
        1.0
    }
    pub fn auto_level_alpha() -> f32 {
        0.02
    }
    pub fn auto_level_gravity_tolerance() -> f32 {
        0.18
    }
    pub fn curve_exponent() -> f32 {
        1.4
    }
    pub fn ema_alpha() -> f32 {
        0.3
    }
    pub fn one_euro_min_cutoff() -> f32 {
        // Lower than the previous 1.0 → more smoothing at low velocities.
        // The user reported "stutters" — this is the lever for that.
        0.4
    }
    pub fn one_euro_beta() -> f32 {
        // Higher than 0.05 → cutoff scales up faster with speed, so quick
        // moves still feel responsive even with the lower min_cutoff.
        0.10
    }
    pub fn max_delta() -> i32 {
        // Per-frame cap. Raised to 80 to match the higher sensitivity.
        80
    }
    pub fn pose_hold_ms() -> u64 {
        80
    }
    pub fn require_unlock() -> bool {
        false
    }
    pub fn safety_double_tap_disable() -> bool {
        false
    }
    pub fn engagement_required() -> bool {
        true
    }
    pub fn gyro_x_axis() -> super::GyroAxis {
        super::GyroAxis::Y
    }
    pub fn gyro_y_axis() -> super::GyroAxis {
        super::GyroAxis::Z
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_save_load_roundtrips_calibration_tweaks() {
        // Mimic the calibration flow: tweak invert flags + axis remap +
        // a custom binding, save to a temp path, reload, verify every
        // field survived. This is the regression guard for "config
        // persistence actually works".
        let mut cfg = Config::default();
        cfg.imu.gyro_invert_x = true;
        cfg.imu.gyro_invert_y = true;
        cfg.imu.gyro_x_axis = GyroAxis::Z;
        cfg.imu.gyro_y_axis = GyroAxis::X;
        cfg.imu.gyro_gain_x = 1.25;
        cfg.imu.gyro_gain_y = 0.85;
        cfg.imu.gyro_skew_x_from_y = -0.12;
        cfg.imu.gyro_skew_y_from_x = 0.18;
        cfg.imu.sensitivity = 0.42;
        cfg.gestures.engagement_required = true;
        cfg.gestures.bindings.custom.push(CustomPoseBinding {
            raw_hex: 0x0400,
            name: "thumb_pinch".into(),
            action: PoseAction::Recenter,
        });

        let dir = tempdir_for_test();
        let path = dir.join("config.toml");
        cfg.save(&path).expect("save should create file");
        assert!(path.exists(), "config file was not written");

        let loaded = Config::load(&path).expect("load should parse");
        assert!(loaded.imu.gyro_invert_x);
        assert!(loaded.imu.gyro_invert_y);
        assert_eq!(loaded.imu.gyro_x_axis, GyroAxis::Z);
        assert_eq!(loaded.imu.gyro_y_axis, GyroAxis::X);
        assert!((loaded.imu.gyro_gain_x - 1.25).abs() < 1e-5);
        assert!((loaded.imu.gyro_gain_y - 0.85).abs() < 1e-5);
        assert!((loaded.imu.gyro_skew_x_from_y + 0.12).abs() < 1e-5);
        assert!((loaded.imu.gyro_skew_y_from_x - 0.18).abs() < 1e-5);
        assert!((loaded.imu.sensitivity - 0.42).abs() < 1e-5);
        assert!(loaded.gestures.engagement_required);
        assert_eq!(loaded.gestures.bindings.custom.len(), 1);
        assert_eq!(loaded.gestures.bindings.custom[0].raw_hex, 0x0400);
        assert_eq!(loaded.gestures.bindings.custom[0].name, "thumb_pinch");
        assert!(matches!(
            loaded.gestures.bindings.custom[0].action,
            PoseAction::Recenter
        ));

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn old_config_without_mapping_transform_uses_neutral_defaults() {
        let cfg: Config = toml::from_str(
            r#"
        [imu]
        pointing_mode = "gyro"
        gyro_x_axis = "y"
        gyro_y_axis = "z"
        gyro_invert_x = false
        gyro_invert_y = true
        sensitivity = 0.21
        "#,
        )
        .expect("old config should parse");

        assert_eq!(cfg.imu.gyro_gain_x, 1.0);
        assert_eq!(cfg.imu.gyro_gain_y, 1.0);
        assert_eq!(cfg.imu.gyro_skew_x_from_y, 0.0);
        assert_eq!(cfg.imu.gyro_skew_y_from_x, 0.0);
    }

    #[test]
    fn old_pointing_mode_strings_load_as_new_safe_modes() {
        let gyro_cfg: Config = toml::from_str(
            r#"
        [imu]
        pointing_mode = "gyro"
        "#,
        )
        .expect("old gyro mode should load");

        let quat_cfg: Config = toml::from_str(
            r#"
        [imu]
        pointing_mode = "quaternion"
        "#,
        )
        .expect("old quaternion mode should load");

        assert_eq!(gyro_cfg.imu.pointing_mode, PointingMode::CanvasGyro);
        assert_eq!(quat_cfg.imu.pointing_mode, PointingMode::AirPointer);
    }

    #[test]
    fn imu_defaults_use_canvas_gyro_without_saved_roll() {
        let imu = ImuConfig::default();

        assert_eq!(imu.pointing_mode, PointingMode::CanvasGyro);
        assert!(!imu.roll_calibration_valid);
        assert_eq!(imu.roll_calibration_rad, 0.0);
        assert!(imu.auto_level_alpha > 0.0);
        assert!(imu.auto_level_gravity_tolerance > 0.0);
    }

    #[test]
    fn config_save_creates_parent_dir() {
        // The XDG default lives at $XDG_CONFIG_HOME/handrail/config.toml,
        // and that intermediate directory may not exist on first run.
        let root = tempdir_for_test();
        let nested = root.join("nested").join("dir").join("config.toml");
        Config::default()
            .save(&nested)
            .expect("save should mkdir -p");
        assert!(nested.exists());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn config_defaults_enable_myo_and_disable_leap() {
        let cfg = Config::default();
        assert!(cfg.sources.myo.enabled);
        assert!(!cfg.sources.leap.enabled);
        assert_eq!(cfg.sources.leap.device_path, None);
    }

    #[test]
    fn old_config_without_sources_still_loads() {
        let toml = r#"
scan_timeout_secs = 15

[imu]
pointing_mode = "gyro"
deadzone_deg_s = 25.0
sensitivity = 0.18
curve_exponent = 1.4
ema_alpha = 0.3
one_euro_min_cutoff = 0.4
one_euro_beta = 0.10
max_delta = 80

[gestures]
pose_hold_ms = 80
require_unlock = false
safety_double_tap_disable = false
engagement_required = true

[gestures.bindings]
fist = "left_button_hold"
fingers_spread = "engage_pointer"
wave_in = "scroll_up"
wave_out = "scroll_down"
custom = []
"#;
        let cfg: Config = toml::from_str(toml).expect("old config should parse");
        assert!(cfg.sources.myo.enabled);
        assert!(!cfg.sources.leap.enabled);
    }

    fn tempdir_for_test() -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "handrail-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&p).unwrap();
        p
    }
}
