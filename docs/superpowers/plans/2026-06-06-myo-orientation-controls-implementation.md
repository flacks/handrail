# Myo Orientation Controls Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make Myo cursor movement configurable between stable canvas-relative motion, experimental live auto-leveling, air-pointer motion, and manual gyro fallback while exposing practical speed/smoothing controls and diagnostics.

**Architecture:** Add explicit pointing-mode and roll-calibration state to config and IPC, then isolate gravity/roll math in a pure Myo orientation module. Integrate that module into the IMU processor before the existing deadzone/curve/1€ filter pipeline, and surface controls plus diagnostics through the existing Mission Control autosave path.

**Tech Stack:** Rust 2024, serde/TOML config, Cap'n Proto IPC, Iced 0.14 GUI, existing Nix dev shell verification with `rtk nix develop -c <command>`.

---

## File Structure

- Modify `src/config.rs`: expand `PointingMode`, add roll-calibration and auto-level config fields, keep old config strings loading safely.
- Modify `proto/handrail.capnp`: append IMU config and telemetry fields for roll/gravity diagnostics.
- Modify `src/ipc.rs`: encode/decode new config and telemetry fields.
- Create `src/myo_orientation.rs`: pure gravity confidence, roll estimation, and canvas-axis rotation helpers.
- Modify `src/lib.rs`: export `myo_orientation` for library tests and GUI/TUI users.
- Modify `src/main.rs`: include `myo_orientation` in the daemon binary module set, pass accelerometer into `ImuProcessor`, and forward diagnostics through telemetry.
- Modify `src/imu.rs`: integrate Canvas Gyro, Canvas Gyro Auto-Level, Air Pointer, and Manual Gyro routing.
- Modify `src/bin/gui.rs`: hydrate new IPC fields, cycle new pointing modes, retain autosave ordering for tuning controls.
- Modify `src/bin/gui/mission_control.rs`: render pointer-feel controls and advanced Myo diagnostics inside the scroll shell.
- Modify `src/bin/tui.rs` only if exhaustive config display or mode cycling needs the new mode names.
- Modify `docs/superpowers/README.md`: link this plan.

Keep this Myo-first. Leap and fusion instrumentation should be shaped by the diagnostics model, but this plan must not make Leap a primary pointer source.

## Task 1: Add Pointing Mode, Roll Config, And IPC Fields

**Files:**

- Modify: `src/config.rs`
- Modify: `proto/handrail.capnp`
- Modify: `src/ipc.rs`

- [ ] **Step 1: Write failing config compatibility tests**

Add these tests to the `#[cfg(test)]` module in `src/config.rs`:

```rust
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
```

- [ ] **Step 2: Run config tests to verify failure**

Run:

```bash
rtk nix develop -c cargo test --lib old_pointing_mode_strings_load_as_new_safe_modes
```

Expected: FAIL to compile because `PointingMode::CanvasGyro`, `PointingMode::AirPointer`, and the roll config fields do not exist.

- [ ] **Step 3: Replace the pointing-mode enum and add config fields**

In `src/config.rs`, replace the existing `PointingMode` enum with:

```rust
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
```

Add these fields to `ImuConfig` after `gyro_skew_y_from_x`:

```rust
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
```

Update `ImuConfig::default()` with:

```rust
roll_calibration_rad: 0.0,
roll_calibration_valid: false,
auto_level_alpha: defaults::auto_level_alpha(),
auto_level_gravity_tolerance: defaults::auto_level_gravity_tolerance(),
```

Add defaults in `defaults`:

```rust
pub fn auto_level_alpha() -> f32 {
    0.02
}

pub fn auto_level_gravity_tolerance() -> f32 {
    0.18
}
```

- [ ] **Step 4: Append IPC schema fields**

In `proto/handrail.capnp`, update the `ImuFrame` comment and append fields after `armSignY @12`:

```capnp
  gravity             @13 :List(Float32);   # [gx, gy, gz] normalized estimate, or zeros
  rollRad             @14 :Float32;
  rollConfidence      @15 :Float32;
  preFilterX          @16 :Float32;
  preFilterY          @17 :Float32;
  rollCalibrated      @18 :Bool;
```

Append fields after `gyroSkewYFromX @14` in `ImuConfig`:

```capnp
  rollCalibrationRad           @15 :Float32;
  rollCalibrationValid         @16 :Bool;
  autoLevelAlpha               @17 :Float32 = 0.02;
  autoLevelGravityTolerance    @18 :Float32 = 0.18;
```

Update the `pointingMode` comment to:

```capnp
  pointingMode     @0 :Text;          # "canvas_gyro" | "canvas_gyro_auto_level" | "air_pointer" | "manual_gyro"; old "gyro"/"quaternion" still parse
```

- [ ] **Step 5: Write failing IPC round-trip tests**

In `src/ipc.rs`, extend `config_snapshot_telemetry_round_trips_runtime_config` by setting and asserting:

```rust
imu.pointing_mode = PointingMode::CanvasGyroAutoLevel;
imu.roll_calibration_rad = 0.75;
imu.roll_calibration_valid = true;
imu.auto_level_alpha = 0.04;
imu.auto_level_gravity_tolerance = 0.22;
```

Inside the `Telemetry::ConfigSnapshot(snapshot)` assertion block, add:

```rust
assert_eq!(snapshot.imu.pointing_mode, PointingMode::CanvasGyroAutoLevel);
assert!((snapshot.imu.roll_calibration_rad - 0.75).abs() < 1e-5);
assert!(snapshot.imu.roll_calibration_valid);
assert!((snapshot.imu.auto_level_alpha - 0.04).abs() < 1e-5);
assert!((snapshot.imu.auto_level_gravity_tolerance - 0.22).abs() < 1e-5);
```

Add this test in `src/ipc.rs`:

```rust
#[tokio::test]
async fn imu_telemetry_round_trips_roll_diagnostics() {
    let original = Telemetry::Imu(ImuTelemetry {
        frame: 7,
        orientation: [1.0, 0.0, 0.0, 0.0],
        gyroscope: [1.0, 2.0, 3.0],
        accelerometer: [0.0, 0.0, 1.0],
        dx: 4,
        dy: -5,
        mouse_active: true,
        pointer_active: true,
        engaged: true,
        bias_gyro: [0.1, 0.2, 0.3],
        at_rest: false,
        arm_sign_x: 1.0,
        arm_sign_y: -1.0,
        gravity: [0.0, 0.0, 1.0],
        roll_rad: 0.75,
        roll_confidence: 0.92,
        pre_filter_x: 12.5,
        pre_filter_y: -3.25,
        roll_calibrated: true,
    });

    let mut buf: Vec<u8> = Vec::new();
    let mut cursor = Cursor::new(&mut buf);
    write_message(&mut cursor, build_telemetry(&original))
        .await
        .expect("write should succeed");

    let mut read_cursor = Cursor::new(buf.as_slice());
    match read_telemetry(&mut read_cursor).await.expect("read should succeed") {
        Telemetry::Imu(imu) => {
            assert_eq!(imu.gravity, [0.0, 0.0, 1.0]);
            assert!((imu.roll_rad - 0.75).abs() < 1e-5);
            assert!((imu.roll_confidence - 0.92).abs() < 1e-5);
            assert!((imu.pre_filter_x - 12.5).abs() < 1e-5);
            assert!((imu.pre_filter_y + 3.25).abs() < 1e-5);
            assert!(imu.roll_calibrated);
        }
        other => panic!("expected imu telemetry, got {other:?}"),
    }
}
```

- [ ] **Step 6: Run IPC tests to verify failure**

Run:

```bash
rtk nix develop -c cargo test --lib imu_telemetry_round_trips_roll_diagnostics
```

Expected: FAIL to compile because `ImuTelemetry` lacks roll diagnostic fields and IPC encode/decode does not handle them.

- [ ] **Step 7: Implement IPC encode/decode**

In `src/ipc.rs`, add fields to `ImuTelemetry`:

```rust
pub gravity: [f32; 3],
pub roll_rad: f32,
pub roll_confidence: f32,
pub pre_filter_x: f32,
pub pre_filter_y: f32,
pub roll_calibrated: bool,
```

In `build_telemetry`, inside the `Telemetry::Imu(i)` branch, append:

```rust
set_f32_list(b.reborrow().init_gravity(3), &i.gravity);
b.set_roll_rad(i.roll_rad);
b.set_roll_confidence(i.roll_confidence);
b.set_pre_filter_x(i.pre_filter_x);
b.set_pre_filter_y(i.pre_filter_y);
b.set_roll_calibrated(i.roll_calibrated);
```

In `decode_telemetry`, inside the `Which::Imu(b)` branch before constructing `ImuTelemetry`, add:

```rust
let gravity = b
    .get_gravity()
    .ok()
    .and_then(|l| read_f32_array_3(l).ok())
    .unwrap_or([0.0, 0.0, 0.0]);
```

Then fill the new `ImuTelemetry` fields:

```rust
gravity,
roll_rad: b.get_roll_rad(),
roll_confidence: b.get_roll_confidence(),
pre_filter_x: b.get_pre_filter_x(),
pre_filter_y: b.get_pre_filter_y(),
roll_calibrated: b.get_roll_calibrated(),
```

In `fill_imu_config`, replace the pointing-mode match with:

```rust
b.set_pointing_mode(c.pointing_mode.as_str());
```

Then append:

```rust
b.set_roll_calibration_rad(c.roll_calibration_rad);
b.set_roll_calibration_valid(c.roll_calibration_valid);
b.set_auto_level_alpha(c.auto_level_alpha);
b.set_auto_level_gravity_tolerance(c.auto_level_gravity_tolerance);
```

In `read_imu_config`, replace the pointing-mode parsing with:

```rust
let pointing_mode = PointingMode::parse(pm).unwrap_or(PointingMode::CanvasGyro);
```

Then fill the new fields in `ImuConfig`:

```rust
roll_calibration_rad: b.get_roll_calibration_rad(),
roll_calibration_valid: b.get_roll_calibration_valid(),
auto_level_alpha: b.get_auto_level_alpha(),
auto_level_gravity_tolerance: b.get_auto_level_gravity_tolerance(),
```

- [ ] **Step 8: Run tests**

Run:

```bash
rtk nix develop -c cargo test --lib old_pointing_mode_strings_load_as_new_safe_modes
rtk nix develop -c cargo test --lib imu_telemetry_round_trips_roll_diagnostics
rtk nix develop -c cargo test --lib config_snapshot_telemetry_round_trips_runtime_config
```

Expected: PASS.

- [ ] **Step 9: Commit**

Run:

```bash
rtk git add src/config.rs proto/handrail.capnp src/ipc.rs
rtk git commit -m "ipc: add myo orientation controls"
```

## Task 2: Add Pure Myo Orientation Math

**Files:**

- Create: `src/myo_orientation.rs`
- Modify: `src/lib.rs`
- Modify: `src/main.rs`

- [ ] **Step 1: Write the new pure math module with tests**

Create `src/myo_orientation.rs` with this content:

```rust
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GravityEstimate {
    pub vector: [f32; 3],
    pub roll_rad: f32,
    pub confidence: f32,
}

pub fn estimate_gravity(accel: [f32; 3], tolerance: f32) -> Option<GravityEstimate> {
    let mag = magnitude(accel);
    if !mag.is_finite() || mag <= 1e-5 {
        return None;
    }
    let tolerance = tolerance.max(1e-5);
    let error = (mag - 1.0).abs();
    if error > tolerance {
        return None;
    }
    let vector = [accel[0] / mag, accel[1] / mag, accel[2] / mag];
    Some(GravityEstimate {
        vector,
        roll_rad: roll_from_gravity_vector(vector),
        confidence: (1.0 - error / tolerance).clamp(0.0, 1.0),
    })
}

pub fn roll_from_gravity_vector(gravity: [f32; 3]) -> f32 {
    gravity[1].atan2(gravity[2])
}

pub fn rotate_canvas_axes(x: f32, y: f32, roll_rad: f32) -> (f32, f32) {
    let (sin, cos) = roll_rad.sin_cos();
    (x * cos - y * sin, x * sin + y * cos)
}

pub fn compensate_canvas_axes(x: f32, y: f32, roll_rad: f32) -> (f32, f32) {
    rotate_canvas_axes(x, y, -roll_rad)
}

pub fn blend_angle(current: f32, target: f32, alpha: f32) -> f32 {
    let alpha = alpha.clamp(0.0, 1.0);
    current + shortest_angle_delta(current, target) * alpha
}

fn shortest_angle_delta(from: f32, to: f32) -> f32 {
    let mut delta = to - from;
    while delta > std::f32::consts::PI {
        delta -= std::f32::consts::TAU;
    }
    while delta <= -std::f32::consts::PI {
        delta += std::f32::consts::TAU;
    }
    delta
}

fn magnitude(v: [f32; 3]) -> f32 {
    (v[0].powi(2) + v[1].powi(2) + v[2].powi(2)).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gravity_estimate_accepts_near_one_g_and_reports_confidence() {
        let estimate = estimate_gravity([0.0, 0.0, 1.0], 0.20).expect("gravity should be trusted");

        assert_eq!(estimate.vector, [0.0, 0.0, 1.0]);
        assert!(estimate.roll_rad.abs() < 1e-5);
        assert!((estimate.confidence - 1.0).abs() < 1e-5);
    }

    #[test]
    fn gravity_estimate_rejects_acceleration_far_from_one_g() {
        assert!(estimate_gravity([0.0, 0.0, 1.45], 0.20).is_none());
    }

    #[test]
    fn roll_compensation_recovers_same_canvas_axes_after_band_roll() {
        let physical = (40.0, -12.0);
        let band_roll = std::f32::consts::FRAC_PI_2;
        let raw = rotate_canvas_axes(physical.0, physical.1, band_roll);

        let corrected = compensate_canvas_axes(raw.0, raw.1, band_roll);

        assert!((corrected.0 - physical.0).abs() < 1e-4);
        assert!((corrected.1 - physical.1).abs() < 1e-4);
    }

    #[test]
    fn blend_angle_crosses_pi_boundary_short_way() {
        let current = 179.0_f32.to_radians();
        let target = -179.0_f32.to_radians();

        let blended = blend_angle(current, target, 0.5);

        assert!(blended.abs() > 3.0, "expected blend near pi boundary, got {blended}");
    }
}
```

- [ ] **Step 2: Export the module**

Add this line to `src/lib.rs`:

```rust
pub mod myo_orientation;
```

Add this module to the daemon binary module list in `src/main.rs` near `mod imu;`:

```rust
#[allow(dead_code)]
mod myo_orientation;
```

- [ ] **Step 3: Run module tests**

Run:

```bash
rtk nix develop -c cargo test --lib myo_orientation
```

Expected: PASS.

- [ ] **Step 4: Commit**

Run:

```bash
rtk git add src/myo_orientation.rs src/lib.rs src/main.rs
rtk git commit -m "imu: add myo orientation math"
```

## Task 3: Integrate Fixed Canvas Gyro Roll Compensation

**Files:**

- Modify: `src/imu.rs`
- Modify: `src/main.rs`
- Modify: `src/ipc.rs` test constructors if compilation requires new `ImuTelemetry` fields
- Modify: `src/bin/gui.rs` test constructors if compilation requires new `ImuTelemetry` fields

- [ ] **Step 1: Write failing fixed-roll tests**

Add these tests to the `#[cfg(test)]` module in `src/imu.rs`:

```rust
#[test]
fn canvas_gyro_roll_compensation_preserves_direction_under_band_roll() {
    let mut cfg = test_cfg();
    cfg.pointing_mode = PointingMode::CanvasGyro;
    cfg.deadzone_deg_s = 0.0;
    cfg.curve_exponent = 1.0;
    cfg.sensitivity = 1.0;
    cfg.one_euro_min_cutoff = 30.0;
    cfg.one_euro_beta = 0.0;
    cfg.roll_calibration_valid = true;

    let mut flat = ImuProcessor::new(cfg.clone());
    flat.settle_counter = 0;
    let (flat_dx, flat_dy) = flat.process(identity_quat(), [0.0, 40.0, -12.0], [0.0, 0.0, 1.0]);

    cfg.roll_calibration_rad = std::f32::consts::FRAC_PI_2;
    let mut rolled = ImuProcessor::new(cfg);
    rolled.settle_counter = 0;
    let (rolled_dx, rolled_dy) = rolled.process(identity_quat(), [0.0, 12.0, 40.0], [0.0, 1.0, 0.0]);

    assert_eq!((rolled_dx, rolled_dy), (flat_dx, flat_dy));
}

#[test]
fn recenter_captures_canvas_roll_when_gravity_is_trusted() {
    let mut cfg = test_cfg();
    cfg.pointing_mode = PointingMode::CanvasGyro;
    cfg.auto_level_gravity_tolerance = 0.20;
    let mut p = ImuProcessor::new(cfg);
    p.settle_counter = 0;

    p.recenter_with_accel([0.0, 1.0, 0.0]);

    let diag = p.diagnostics();
    assert!(diag.roll_calibrated);
    assert!((diag.roll_rad - std::f32::consts::FRAC_PI_2).abs() < 1e-4);
    assert!(diag.roll_confidence > 0.9);
}

#[test]
fn fixed_canvas_roll_ignores_untrusted_acceleration() {
    let mut cfg = test_cfg();
    cfg.pointing_mode = PointingMode::CanvasGyro;
    cfg.roll_calibration_valid = true;
    cfg.roll_calibration_rad = 0.25;
    cfg.auto_level_gravity_tolerance = 0.20;
    let mut p = ImuProcessor::new(cfg);
    p.settle_counter = 0;

    p.process(identity_quat(), [0.0, 1.0, 1.0], [0.0, 2.0, 0.0]);

    let diag = p.diagnostics();
    assert!((diag.roll_rad - 0.25).abs() < 1e-5);
    assert!(diag.roll_calibrated);
}

#[test]
fn recenter_marks_canvas_roll_for_refresh() {
    let mut cfg = test_cfg();
    cfg.pointing_mode = PointingMode::CanvasGyro;
    cfg.roll_calibration_valid = true;
    cfg.roll_calibration_rad = 0.25;
    let mut p = ImuProcessor::new(cfg);
    p.settle_counter = 0;

    p.recenter();

    assert!(!p.diagnostics().roll_calibrated);
    assert!(!p.config().roll_calibration_valid);
}
```

- [ ] **Step 2: Run fixed-roll tests to verify failure**

Run:

```bash
rtk nix develop -c cargo test --bin handrail canvas_gyro_roll_compensation_preserves_direction_under_band_roll
```

Expected: FAIL to compile because `process` still takes two arguments, `recenter_with_accel` does not exist, and diagnostics do not exist.

- [ ] **Step 3: Add IMU diagnostics state**

In `src/imu.rs`, add this struct near `ArmOrientation`:

```rust
#[derive(Debug, Clone, Copy)]
pub struct ImuDiagnostics {
    pub gravity: [f32; 3],
    pub roll_rad: f32,
    pub roll_confidence: f32,
    pub pre_filter_x: f32,
    pub pre_filter_y: f32,
    pub roll_calibrated: bool,
}

impl Default for ImuDiagnostics {
    fn default() -> Self {
        Self {
            gravity: [0.0, 0.0, 0.0],
            roll_rad: 0.0,
            roll_confidence: 0.0,
            pre_filter_x: 0.0,
            pre_filter_y: 0.0,
            roll_calibrated: false,
        }
    }
}
```

Add this field to `ImuProcessor`:

```rust
diagnostics: ImuDiagnostics,
```

Before the `Self { ... }` literal in `ImuProcessor::new`, capture the persisted roll state so `cfg` can still be moved into the struct:

```rust
let roll_rad = cfg.roll_calibration_rad;
let roll_calibrated = cfg.roll_calibration_valid;
```

Initialize diagnostics in `ImuProcessor::new`:

```rust
diagnostics: ImuDiagnostics {
    roll_rad,
    roll_calibrated,
    ..ImuDiagnostics::default()
},
```

Add these methods to `impl ImuProcessor`:

```rust
pub fn diagnostics(&self) -> ImuDiagnostics {
    self.diagnostics
}

pub fn config(&self) -> ImuConfig {
    self.cfg.clone()
}
```

In `set_config`, after `self.cfg = cfg;`, mirror persisted roll into diagnostics:

```rust
self.diagnostics.roll_rad = self.cfg.roll_calibration_rad;
self.diagnostics.roll_calibrated = self.cfg.roll_calibration_valid;
```

- [ ] **Step 4: Change the process API and route modes**

In `src/imu.rs`, update imports:

```rust
use crate::myo_orientation::{compensate_canvas_axes, estimate_gravity, blend_angle};
```

Change the process signature to:

```rust
pub fn process(
    &mut self,
    orientation: [f32; 4],
    gyroscope: [f32; 3],
    accelerometer: [f32; 3],
) -> (i32, i32) {
```

After rest hysteresis and bias tracking, but before the `if self.at_rest { ... return (0, 0); }` early return, add:

```rust
self.update_gravity_diagnostics(accelerometer);
```

This placement is required so a still arm can capture roll before rest gating exits the frame.

Replace the raw-axis match with:

```rust
let (raw_x, raw_y) = match self.cfg.pointing_mode {
    PointingMode::CanvasGyro | PointingMode::CanvasGyroAutoLevel => self.canvas_gyro_axes(corrected),
    PointingMode::AirPointer => self.quaternion_axes(orientation),
    PointingMode::ManualGyro => self.manual_gyro_axes(corrected),
};
```

Replace the mapping-transform match with:

```rust
let (mapped_x, mapped_y) = match self.cfg.pointing_mode {
    PointingMode::CanvasGyro | PointingMode::CanvasGyroAutoLevel | PointingMode::ManualGyro => {
        apply_mapping_transform(raw_x, raw_y, &self.cfg)
    }
    PointingMode::AirPointer => (raw_x, raw_y),
};
self.diagnostics.pre_filter_x = mapped_x;
self.diagnostics.pre_filter_y = mapped_y;
```

Rename `gyro_axes` to `manual_gyro_axes` and remove the bias subtraction inside it because the caller now passes `corrected`:

```rust
fn manual_gyro_axes(&mut self, corrected: [f32; 3]) -> (f32, f32) {
    let xi = self.cfg.gyro_x_axis.index();
    let yi = self.cfg.gyro_y_axis.index();
    let mut x = corrected[xi];
    let mut y = corrected[yi];
    if self.cfg.gyro_invert_x {
        x = -x;
    }
    if self.cfg.gyro_invert_y {
        y = -y;
    }
    (x, y)
}
```

Add `canvas_gyro_axes`:

```rust
fn canvas_gyro_axes(&mut self, corrected: [f32; 3]) -> (f32, f32) {
    let (mut x, mut y) = compensate_canvas_axes(
        corrected[crate::config::GyroAxis::Y.index()],
        corrected[crate::config::GyroAxis::Z.index()],
        self.diagnostics.roll_rad,
    );
    if self.cfg.gyro_invert_x {
        x = -x;
    }
    if self.cfg.gyro_invert_y {
        y = -y;
    }
    (x, y)
}
```

- [ ] **Step 5: Add roll capture helpers**

Add these methods to `impl ImuProcessor`:

```rust
pub fn recenter_with_accel(&mut self, accelerometer: [f32; 3]) {
    self.recenter();
    if let Some(gravity) = estimate_gravity(accelerometer, self.cfg.auto_level_gravity_tolerance) {
        self.diagnostics.gravity = gravity.vector;
        self.diagnostics.roll_rad = gravity.roll_rad;
        self.diagnostics.roll_confidence = gravity.confidence;
        self.diagnostics.roll_calibrated = true;
        self.cfg.roll_calibration_rad = gravity.roll_rad;
        self.cfg.roll_calibration_valid = true;
    }
}

fn update_gravity_diagnostics(&mut self, accelerometer: [f32; 3]) {
    if let Some(gravity) = estimate_gravity(accelerometer, self.cfg.auto_level_gravity_tolerance) {
        self.diagnostics.gravity = gravity.vector;
        self.diagnostics.roll_confidence = gravity.confidence;
        if matches!(self.cfg.pointing_mode, PointingMode::CanvasGyro) && !self.diagnostics.roll_calibrated && self.at_rest {
            self.diagnostics.roll_rad = gravity.roll_rad;
            self.diagnostics.roll_calibrated = true;
            self.cfg.roll_calibration_rad = gravity.roll_rad;
            self.cfg.roll_calibration_valid = true;
        }
    } else {
        self.diagnostics.roll_confidence = 0.0;
    }
}
```

Update `recenter()` so Canvas modes request a fresh trusted roll capture on the next frame:

```rust
if matches!(
    self.cfg.pointing_mode,
    PointingMode::CanvasGyro | PointingMode::CanvasGyroAutoLevel
) {
    self.diagnostics.roll_calibrated = false;
    self.cfg.roll_calibration_valid = false;
}
```

The `blend_angle` import is used in Task 4. If Rust reports it unused in this task, omit it here and add it in Task 4.

- [ ] **Step 6: Update daemon process calls**

In `src/main.rs`, replace:

```rust
let (dx, dy) = ip.process(imu.orientation, imu.gyroscope);
```

with:

```rust
let (dx, dy) = ip.process(imu.orientation, imu.gyroscope, imu.accelerometer);
```

- [ ] **Step 7: Update tests and constructors for new process signature**

In `src/imu.rs` tests, replace every call shaped like:

```rust
p.process(identity_quat(), [0.0, 50.0, 0.0])
```

with:

```rust
p.process(identity_quat(), [0.0, 50.0, 0.0], [0.0, 0.0, 1.0])
```

For tests that already use non-identity quaternions, keep their quaternion and append `[0.0, 0.0, 1.0]` as accelerometer input unless the test explicitly needs a different gravity vector.

Update `test_cfg()` to use:

```rust
pointing_mode: PointingMode::CanvasGyro,
roll_calibration_rad: 0.0,
roll_calibration_valid: true,
auto_level_alpha: 0.02,
auto_level_gravity_tolerance: 0.18,
```

Where existing tests specifically verify manual axis remapping, set:

```rust
cfg.pointing_mode = PointingMode::ManualGyro;
```

- [ ] **Step 8: Run fixed Canvas Gyro tests**

Run:

```bash
rtk nix develop -c cargo test --bin handrail canvas_gyro_roll_compensation_preserves_direction_under_band_roll
rtk nix develop -c cargo test --bin handrail recenter_captures_canvas_roll_when_gravity_is_trusted
rtk nix develop -c cargo test --bin handrail fixed_canvas_roll_ignores_untrusted_acceleration
rtk nix develop -c cargo test --bin handrail recenter_marks_canvas_roll_for_refresh
rtk nix develop -c cargo test --bin handrail gyro_pipeline_applies_mapping_transform_before_deadzone
```

Expected: PASS.

- [ ] **Step 9: Commit**

Run:

```bash
rtk git add src/imu.rs src/main.rs src/ipc.rs src/bin/gui.rs
rtk git commit -m "imu: compensate myo canvas roll"
```

## Task 4: Add Experimental Canvas Gyro Auto-Level

**Files:**

- Modify: `src/imu.rs`

- [ ] **Step 1: Write failing auto-level tests**

Add these tests to `src/imu.rs`:

```rust
#[test]
fn auto_level_updates_roll_when_gravity_is_trusted() {
    let mut cfg = test_cfg();
    cfg.pointing_mode = PointingMode::CanvasGyroAutoLevel;
    cfg.roll_calibration_valid = true;
    cfg.roll_calibration_rad = 0.0;
    cfg.auto_level_alpha = 1.0;
    let mut p = ImuProcessor::new(cfg);
    p.settle_counter = 0;

    p.process(identity_quat(), [0.0, 1.0, 1.0], [0.0, 1.0, 0.0]);

    let diag = p.diagnostics();
    assert!((diag.roll_rad - std::f32::consts::FRAC_PI_2).abs() < 1e-4);
    assert!(diag.roll_calibrated);
}

#[test]
fn auto_level_freezes_roll_when_gravity_is_untrusted() {
    let mut cfg = test_cfg();
    cfg.pointing_mode = PointingMode::CanvasGyroAutoLevel;
    cfg.roll_calibration_valid = true;
    cfg.roll_calibration_rad = 0.33;
    cfg.auto_level_alpha = 1.0;
    cfg.auto_level_gravity_tolerance = 0.20;
    let mut p = ImuProcessor::new(cfg);
    p.settle_counter = 0;

    p.process(identity_quat(), [0.0, 1.0, 1.0], [0.0, 2.0, 0.0]);

    let diag = p.diagnostics();
    assert!((diag.roll_rad - 0.33).abs() < 1e-5);
    assert_eq!(diag.roll_confidence, 0.0);
}
```

- [ ] **Step 2: Run auto-level test to verify failure**

Run:

```bash
rtk nix develop -c cargo test --bin handrail auto_level_updates_roll_when_gravity_is_trusted
```

Expected: FAIL because `CanvasGyroAutoLevel` does not update roll continuously yet.

- [ ] **Step 3: Implement auto-level blending**

In `src/imu.rs`, import `blend_angle`:

```rust
use crate::myo_orientation::{blend_angle, compensate_canvas_axes, estimate_gravity};
```

In `update_gravity_diagnostics`, after setting `gravity` and `roll_confidence`, add this branch before the fixed Canvas Gyro branch:

```rust
if matches!(self.cfg.pointing_mode, PointingMode::CanvasGyroAutoLevel) {
    let alpha = self.cfg.auto_level_alpha;
    self.diagnostics.roll_rad = if self.diagnostics.roll_calibrated {
        blend_angle(self.diagnostics.roll_rad, gravity.roll_rad, alpha)
    } else {
        gravity.roll_rad
    };
    self.diagnostics.roll_calibrated = true;
    self.cfg.roll_calibration_rad = self.diagnostics.roll_rad;
    self.cfg.roll_calibration_valid = true;
    return;
}
```

- [ ] **Step 4: Run auto-level tests**

Run:

```bash
rtk nix develop -c cargo test --bin handrail auto_level_updates_roll_when_gravity_is_trusted
rtk nix develop -c cargo test --bin handrail auto_level_freezes_roll_when_gravity_is_untrusted
rtk nix develop -c cargo test --bin handrail canvas_gyro_roll_compensation_preserves_direction_under_band_roll
```

Expected: PASS.

- [ ] **Step 5: Commit**

Run:

```bash
rtk git add src/imu.rs
rtk git commit -m "imu: add myo canvas auto-level"
```

## Task 5: Wire Diagnostics Through Daemon And IPC Telemetry

**Files:**

- Modify: `src/main.rs`
- Modify: `src/ipc.rs`
- Modify: `src/bin/gui.rs`
- Modify: `src/bin/tui.rs` if `ImuTelemetry` constructors require fields in tests

- [ ] **Step 1: Write failing daemon telemetry test**

Add this unit test in `src/main.rs` tests if a helper already constructs `ImuTelemetry`; otherwise add it in `src/ipc.rs` as an IPC-level test:

```rust
#[tokio::test]
async fn imu_roll_diagnostics_survive_ipc_round_trip() {
    let original = Telemetry::Imu(ImuTelemetry {
        frame: 1,
        orientation: [1.0, 0.0, 0.0, 0.0],
        gyroscope: [0.0, 40.0, -12.0],
        accelerometer: [0.0, 0.0, 1.0],
        dx: 3,
        dy: -2,
        mouse_active: false,
        pointer_active: false,
        engaged: false,
        bias_gyro: [0.0, 0.0, 0.0],
        at_rest: false,
        arm_sign_x: 1.0,
        arm_sign_y: 1.0,
        gravity: [0.0, 0.0, 1.0],
        roll_rad: 0.0,
        roll_confidence: 1.0,
        pre_filter_x: 40.0,
        pre_filter_y: -12.0,
        roll_calibrated: true,
    });

    let mut buf = Vec::new();
    let mut cursor = Cursor::new(&mut buf);
    write_message(&mut cursor, build_telemetry(&original)).await.unwrap();
    let mut read_cursor = Cursor::new(buf.as_slice());

    match read_telemetry(&mut read_cursor).await.unwrap() {
        Telemetry::Imu(imu) => {
            assert_eq!(imu.gravity, [0.0, 0.0, 1.0]);
            assert_eq!(imu.pre_filter_x, 40.0);
            assert_eq!(imu.pre_filter_y, -12.0);
            assert!(imu.roll_calibrated);
        }
        other => panic!("expected imu telemetry, got {other:?}"),
    }
}
```

If Task 1 already added equivalent coverage, keep that test and proceed to Step 3.

- [ ] **Step 2: Run telemetry test**

Run:

```bash
rtk nix develop -c cargo test --lib imu_roll_diagnostics_survive_ipc_round_trip
```

Expected: PASS if Task 1 already completed IPC fields, otherwise FAIL until Step 3.

- [ ] **Step 3: Forward processor diagnostics from the daemon**

In `src/main.rs`, replace the tuple in the IMU frame branch:

```rust
let (dx, dy, bias_gyro, at_rest, arm_sign_x, arm_sign_y) = {
```

with:

```rust
let (dx, dy, bias_gyro, at_rest, arm_sign_x, arm_sign_y, imu_diag) = {
```

Inside that block after reading arm signs, add:

```rust
let imu_diag = ip.diagnostics();
```

Return it from the tuple:

```rust
(dx, dy, bias, at_rest, arm_sign_x, arm_sign_y, imu_diag)
```

When constructing `Telemetry::Imu`, add:

```rust
gravity: imu_diag.gravity,
roll_rad: imu_diag.roll_rad,
roll_confidence: imu_diag.roll_confidence,
pre_filter_x: imu_diag.pre_filter_x,
pre_filter_y: imu_diag.pre_filter_y,
roll_calibrated: imu_diag.roll_calibrated,
```

- [ ] **Step 4: Save and snapshot processor-owned roll config**

In `src/main.rs`, update `ControlMsg::SaveConfig(path)` so it saves the latest processor-owned roll calibration state instead of only the stale `live_config.imu` copy:

```rust
let mut cfg = live_config.lock().await.clone();
cfg.imu = imu_proc.lock().await.config();
match cfg.save(&target) {
    Ok(()) => info!("Saved config to {}", target.display()),
    Err(e) => error!("Failed to save config to {}: {e:#}", target.display()),
}
```

In `ControlMsg::SendSnapshot`, replace:

```rust
let cfg = live_config.lock().await.clone();
let _ = telemetry_tx.send(Telemetry::ConfigSnapshot(ConfigSnapshotTelemetry {
    imu: cfg.imu,
    gestures: cfg.gestures,
}));
```

with:

```rust
let cfg = live_config.lock().await.clone();
let imu = imu_proc.lock().await.config();
let _ = telemetry_tx.send(Telemetry::ConfigSnapshot(ConfigSnapshotTelemetry {
    imu,
    gestures: cfg.gestures,
}));
```

- [ ] **Step 5: Update GUI/TUI test constructors**

Where tests construct `ImuTelemetry`, add these fields:

```rust
gravity: [0.0, 0.0, 1.0],
roll_rad: 0.0,
roll_confidence: 1.0,
pre_filter_x: 0.0,
pre_filter_y: 0.0,
roll_calibrated: true,
```

- [ ] **Step 6: Run daemon and GUI tests**

Run:

```bash
rtk nix develop -c cargo test --bin handrail
rtk nix develop -c cargo test --features gui --bin handrail-gui
```

Expected: PASS.

- [ ] **Step 7: Commit**

Run:

```bash
rtk git add src/main.rs src/ipc.rs src/bin/gui.rs src/bin/tui.rs
rtk git commit -m "daemon: publish myo orientation diagnostics"
```

## Task 6: Restore Pointer Feel Controls In Mission Control

**Files:**

- Modify: `src/bin/gui.rs`
- Modify: `src/bin/gui/mission_control.rs`

- [ ] **Step 1: Write failing source tests for controls**

Add this test in `src/bin/gui/mission_control.rs`:

```rust
#[test]
fn mission_control_renders_pointer_feel_controls() {
    let source = include_str!("mission_control.rs");
    let start = source.find("fn pointer_feel_card").expect("pointer feel card should exist");
    let end = source[start..]
        .find("fn gesture_settings_card")
        .map(|offset| start + offset)
        .expect("gesture settings should follow pointer feel card");
    let slice = &source[start..end];

    for expected in [
        "Pointer Feel",
        "Pointing Mode",
        "Canvas Gyro",
        "Auto-Level",
        "Air Pointer",
        "Manual Gyro",
        "Speed",
        "Deadzone",
        "Sharpness",
        "Smoothness",
        "Fast-Move Responsiveness",
        "Max Step",
        "Recenter / Capture Roll",
    ] {
        assert!(slice.contains(expected), "missing {expected}");
    }
}
```

Update the existing `scroll_content_includes_controls_deck_and_scenarios` test to also assert `pointer_feel_card(app)` appears after `deck` and before `gesture_settings_card(app)`.

- [ ] **Step 2: Run the source test to verify failure**

Run:

```bash
rtk nix develop -c cargo test --features gui --bin handrail-gui mission_control_renders_pointer_feel_controls
```

Expected: FAIL because `pointer_feel_card` does not exist.

- [ ] **Step 3: Add mode label helpers**

In `src/bin/gui/mission_control.rs`, update imports:

```rust
use handrail::config::{OperatingMode, PointingMode, PoseAction};
```

Add these helpers before `gesture_settings_card`:

```rust
fn pointing_mode_options() -> Vec<PointingMode> {
    vec![
        PointingMode::CanvasGyro,
        PointingMode::CanvasGyroAutoLevel,
        PointingMode::AirPointer,
        PointingMode::ManualGyro,
    ]
}

fn pointing_mode_label(mode: PointingMode) -> &'static str {
    match mode {
        PointingMode::CanvasGyro => "Canvas Gyro",
        PointingMode::CanvasGyroAutoLevel => "Canvas Gyro Auto-Level",
        PointingMode::AirPointer => "Air Pointer",
        PointingMode::ManualGyro => "Manual Gyro",
    }
}
```

- [ ] **Step 4: Add pointer-feel card**

Add this helper before `gesture_settings_card`:

```rust
fn tuning_slider<'a>(
    label: &'static str,
    value: f32,
    range: std::ops::RangeInclusive<f32>,
    on_change: fn(f32) -> Message,
    display: String,
) -> Element<'a, Message> {
    column![
        row![text(label).width(Length::Fill), text(display).width(Length::Fixed(96.0))]
            .spacing(8),
        slider(range, value, on_change),
    ]
    .spacing(4)
    .width(Length::Fill)
    .into()
}

fn pointer_feel_card(app: &App) -> Element<'_, Message> {
    let mode_pick = pick_list(
        pointing_mode_options(),
        Some(app.imu.pointing_mode),
        Message::PointingMode,
    )
    .placeholder("Pointing Mode")
    .width(Length::Fill);

    let advanced = if app.show_advanced {
        column![
            tuning_slider(
                "Deadzone",
                app.imu.deadzone_deg_s,
                0.0..=80.0,
                Message::Deadzone,
                format!("{:.1} deg/s", app.imu.deadzone_deg_s),
            ),
            tuning_slider(
                "Fast-Move Responsiveness",
                app.imu.one_euro_beta,
                0.0..=0.40,
                Message::OneEuroBeta,
                format!("{:.2}", app.imu.one_euro_beta),
            ),
            tuning_slider(
                "Max Step",
                app.imu.max_delta as f32,
                10.0..=180.0,
                Message::MaxDelta,
                format!("{} px", app.imu.max_delta),
            ),
        ]
        .spacing(10)
    } else {
        column![text("Advanced pointer controls hidden. Press Ctrl+A to show diagnostics and fine tuning.").size(12)]
            .spacing(10)
    };

    container(
        column![
            section_label("Pointer Feel"),
            text("Myo Cursor Controls")
                .size(22)
                .color(Color::from_rgb(0.88, 0.96, 0.94)),
            row![text("Pointing Mode").width(Length::Fixed(156.0)), mode_pick]
                .spacing(8)
                .align_y(iced::Alignment::Center),
            text(format!("Active: {}", pointing_mode_label(app.imu.pointing_mode))).size(12),
            tuning_slider(
                "Speed",
                app.imu.sensitivity,
                0.02..=0.60,
                Message::Sensitivity,
                format!("{:.2}", app.imu.sensitivity),
            ),
            tuning_slider(
                "Sharpness",
                app.imu.curve_exponent,
                1.0..=2.2,
                Message::CurveExponent,
                format!("{:.2}", app.imu.curve_exponent),
            ),
            tuning_slider(
                "Smoothness",
                app.imu.one_euro_min_cutoff,
                0.05..=3.0,
                Message::OneEuroMinCutoff,
                format!("{:.2} Hz", app.imu.one_euro_min_cutoff),
            ),
            advanced,
            button(text("Recenter / Capture Roll")).on_press(Message::Recenter),
        ]
        .spacing(10),
    )
    .padding(PANEL_PAD)
    .width(Length::Fill)
    .into()
}
```

- [ ] **Step 5: Insert pointer controls in scroll content**

Update `scroll_content` in `instrument_deck`:

```rust
let scroll_content = column![
    control_band(app, control_layout),
    deck,
    pointer_feel_card(app),
    gesture_settings_card(app),
    scenario_strip(app),
]
```

- [ ] **Step 6: Update `CyclePointingMode`**

In `src/bin/gui.rs`, replace the `Message::CyclePointingMode` match with:

```rust
self.imu.pointing_mode = match self.imu.pointing_mode {
    PointingMode::CanvasGyro => PointingMode::CanvasGyroAutoLevel,
    PointingMode::CanvasGyroAutoLevel => PointingMode::AirPointer,
    PointingMode::AirPointer => PointingMode::ManualGyro,
    PointingMode::ManualGyro => PointingMode::CanvasGyro,
};
```

- [ ] **Step 7: Run GUI tests**

Run:

```bash
rtk nix develop -c cargo test --features gui --bin handrail-gui mission_control_renders_pointer_feel_controls
rtk nix develop -c cargo test --features gui --bin handrail-gui scroll_content_includes_controls_deck_and_scenarios
rtk nix develop -c cargo test --features gui --bin handrail-gui
```

Expected: PASS.

- [ ] **Step 8: Commit**

Run:

```bash
rtk git add src/bin/gui.rs src/bin/gui/mission_control.rs
rtk git commit -m "gui: expose myo pointer controls"
```

## Task 7: Render Advanced Myo Orientation Diagnostics

**Files:**

- Modify: `src/bin/gui/mission_control.rs`

- [ ] **Step 1: Write failing diagnostics source test**

Add this test in `src/bin/gui/mission_control.rs`:

```rust
#[test]
fn myo_output_card_renders_orientation_diagnostics() {
    let source = include_str!("mission_control.rs");
    let start = source.find("fn myo_output_card").expect("myo output card should exist");
    let end = source[start..]
        .find("fn pose_action_options")
        .map(|offset| start + offset)
        .expect("pose options should follow myo card");
    let slice = &source[start..end];

    for expected in [
        "Gravity",
        "Roll",
        "Roll Confidence",
        "Pre-Filter",
        "Roll Captured",
    ] {
        assert!(slice.contains(expected), "missing {expected}");
    }
}
```

- [ ] **Step 2: Run diagnostics source test to verify failure**

Run:

```bash
rtk nix develop -c cargo test --features gui --bin handrail-gui myo_output_card_renders_orientation_diagnostics
```

Expected: FAIL because the Myo output card does not render roll/gravity diagnostics.

- [ ] **Step 3: Update Myo output card diagnostics**

In `myo_output_card`, add these local strings after `aim_trace`:

```rust
let gravity = app
    .last_imu
    .as_ref()
    .map(|i| format!("[{:.2}, {:.2}, {:.2}]", i.gravity[0], i.gravity[1], i.gravity[2]))
    .unwrap_or_else(|| "[--, --, --]".into());
let roll = app
    .last_imu
    .as_ref()
    .map(|i| format!("{:.1} deg", i.roll_rad.to_degrees()))
    .unwrap_or_else(|| "--.- deg".into());
let roll_confidence = app
    .last_imu
    .as_ref()
    .map(|i| fixed_percent(Some(i.roll_confidence)))
    .unwrap_or_else(|| " ---%".into());
let pre_filter = app
    .last_imu
    .as_ref()
    .map(|i| format!("{:.1}, {:.1}", i.pre_filter_x, i.pre_filter_y))
    .unwrap_or_else(|| "--.-, --.-".into());
let roll_captured = app
    .last_imu
    .as_ref()
    .map(|i| if i.roll_calibrated { "yes" } else { "no" })
    .unwrap_or("no");
```

Inside the existing `row!` metrics in `myo_output_card`, keep Sensitivity/Deadzone/Max delta. After it, add:

```rust
row![
    metric("Gravity", gravity),
    metric("Roll", roll),
    metric("Roll Confidence", roll_confidence),
]
.spacing(8),
row![
    metric("Pre-Filter", pre_filter),
    metric("Roll Captured", roll_captured.into()),
]
.spacing(8),
```

- [ ] **Step 4: Run diagnostics tests**

Run:

```bash
rtk nix develop -c cargo test --features gui --bin handrail-gui myo_output_card_renders_orientation_diagnostics
rtk nix develop -c cargo test --features gui --bin handrail-gui
```

Expected: PASS.

- [ ] **Step 5: Commit**

Run:

```bash
rtk git add src/bin/gui/mission_control.rs
rtk git commit -m "gui: show myo orientation diagnostics"
```

## Task 8: Update Calibration Copy For Roll Capture

**Files:**

- Modify: `src/bin/gui.rs`

- [ ] **Step 1: Write failing calibration copy test**

Add this test in `src/bin/gui.rs` tests:

```rust
#[test]
fn calibration_copy_mentions_roll_capture_and_canvas_frame() {
    let source = include_str!("gui.rs");

    for expected in [
        "Logo Roll Captured",
        "Gravity Stable",
        "Canvas Frame Ready",
        "Auto-Level Confidence",
    ] {
        assert!(source.contains(expected), "missing {expected}");
    }
}
```

- [ ] **Step 2: Run calibration copy test to verify failure**

Run:

```bash
rtk nix develop -c cargo test --features gui --bin handrail-gui calibration_copy_mentions_roll_capture_and_canvas_frame
```

Expected: FAIL because the rest stage does not mention roll capture or canvas frame readiness.

- [ ] **Step 3: Update rest-stage copy**

In `calibration_view`, inside `CalibrationStage::Rest`, replace:

```rust
text("Wear the band and hold your arm completely still.").size(20),
text(
    "The driver is estimating gyro bias. We auto-advance once it detects ~2s of rest."
)
.size(13),
```

with:

```rust
text("Wear the band and hold your arm completely still.").size(20),
text(
    "The driver is estimating gyro bias, gravity, and logo roll so Canvas Gyro can use a stable 2D frame."
)
.size(13),
text("Logo Roll Captured · Gravity Stable · Canvas Frame Ready · Auto-Level Confidence").size(13),
```

- [ ] **Step 4: Run calibration copy tests**

Run:

```bash
rtk nix develop -c cargo test --features gui --bin handrail-gui calibration_copy_mentions_roll_capture_and_canvas_frame
rtk nix develop -c cargo test --features gui --bin handrail-gui calibration_copy_uses_title_case_and_symbol_requirements
```

Expected: PASS.

- [ ] **Step 5: Commit**

Run:

```bash
rtk git add src/bin/gui.rs
rtk git commit -m "gui: explain myo roll capture"
```

## Task 9: Full Verification And Runtime Deployment

**Files:**

- No source edits unless verification finds a failure.

- [ ] **Step 1: Run formatting and Rust tests**

Run:

```bash
rtk nix develop -c cargo fmt -- --check
rtk nix develop -c cargo test --lib
rtk nix develop -c cargo test --bin handrail
rtk nix develop -c cargo test --features gui --bin handrail-gui
rtk nix develop -c cargo check --features gui --bin handrail-gui
rtk nix develop -c cargo check --features tui --bin handrail-tui
```

Expected: all commands PASS.

- [ ] **Step 2: Run the Nix module check**

Run:

```bash
rtk nix build .#checks.x86_64-linux.nixosModule
```

Expected: PASS. Existing Nix evaluation warnings are acceptable if the derivation builds.

- [ ] **Step 3: Deploy non-persistent test generation to ruin**

From `/home/jean/Sources/nixos`, run:

```bash
rtk nixos-rebuild test --flake .#ruin --target-host ruin --sudo --override-input handrail path:/home/jean/Projects/handrail
```

Expected: deployment succeeds and restarts `handrail.service` if the unit or package changed.

- [ ] **Step 4: Verify service state**

Run:

```bash
rtk ssh ruin "systemctl --user show handrail.service -p ActiveState -p SubState -p NRestarts -p ReadWritePaths -p ProtectHome"
```

Expected:

```text
ActiveState=active
SubState=running
NRestarts=0
ReadWritePaths=/run/user/1000 /home/jean/.config
ProtectHome=read-only
```

- [ ] **Step 5: Runtime review checklist**

Ask Jean to review these flows on `ruin`:

- Wear the Myo logo-up, capture roll, move the cursor, then rotate the band logo-sideways and capture roll again; Canvas Gyro should preserve cursor direction.
- Switch to Canvas Gyro Auto-Level and confirm it is marked experimental and does not destabilize the default path.
- Switch to Air Pointer and confirm it feels like a different aiming mode.
- Change Speed, Smoothness, and Sharpness in Mission Control and confirm the settings autosave.
- Confirm the advanced Myo diagnostics show gravity, roll, confidence, pre-filter deltas, and roll captured state.

- [ ] **Step 6: Commit verification-only fixes separately**

If verification exposes a concrete bug, fix it with a failing test first and commit it with a focused message. Do not bundle unrelated cleanup into this task.

## Self-Review Notes

- Spec coverage: configurable relative and air-pointer modes, fixed-roll default, live auto-level experiment, pointer-feel controls, diagnostics, config persistence, and runtime Myo checks are all covered.
- Scope check: Leap and fusion are intentionally limited to reusable instrumentation shape; no Leap primary-pointer work is included.
- Type consistency: mode names are `CanvasGyro`, `CanvasGyroAutoLevel`, `AirPointer`, and `ManualGyro`; wire strings are `canvas_gyro`, `canvas_gyro_auto_level`, `air_pointer`, and `manual_gyro`; old wire/config strings `gyro` and `quaternion` still parse.
- Risk handling: live auto-level is advanced/experimental; fixed roll capture is the stable default.
