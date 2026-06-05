# Myo Orientation Mapping Lab Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the confusing Myo quadrant calibration step with a suggest-only guided vector-fit lab that recommends axis, invert, gain, and skew mapping for gyro-mode pointing.

**Architecture:** Add persistent gyro gain/skew fields to config and IPC, apply the transform in the IMU gyro pipeline before deadzone/filtering, add a pure mapping-analysis module, then rework the GUI calibration motion stage into directed movement capture and review. The lab assumes top-of-forearm, band face up, and never applies a recommendation without an explicit user action.

**Tech Stack:** Rust 2024, serde/TOML config, Cap'n Proto IPC, Iced 0.14 GUI widgets, existing Nix dev shell verification using `rtk nix develop -c <command>`.

---

## File Structure

- Modify `proto/handrail.capnp`: append gain/skew fields to `ImuConfig` so GUI commands can carry the new transform.
- Modify `src/config.rs`: add persistent `ImuConfig` fields, defaults, and config round-trip coverage.
- Modify `src/ipc.rs`: encode/decode gain/skew fields and extend IPC round-trip tests.
- Modify `src/imu.rs`: apply gain/skew in gyro mode before deadzone, curve, and 1 Euro filtering.
- Create `src/myo_mapping.rs`: pure directed-movement analysis and recommendation logic. This module must not depend on Iced.
- Modify `src/lib.rs`: export `myo_mapping` for GUI use.
- Modify `src/bin/gui.rs`: replace the `Motion { quadrants }` calibration stage with directed capture/review state and render the new lab.

No Leap, fusion, NixOS, or Mission Control layout files are part of this slice unless verification exposes a direct integration failure.

## Task 1: Persist Gyro Gain And Skew Through Config And IPC

**Files:**

- Modify: `proto/handrail.capnp`
- Modify: `src/config.rs`
- Modify: `src/ipc.rs`

- [ ] **Step 1: Write failing config tests**

Add these tests inside `#[cfg(test)] mod tests` in `src/config.rs`:

```rust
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
```

Extend `config_save_load_roundtrips_calibration_tweaks` by setting and asserting the new fields:

```rust
cfg.imu.gyro_gain_x = 1.25;
cfg.imu.gyro_gain_y = 0.85;
cfg.imu.gyro_skew_x_from_y = -0.12;
cfg.imu.gyro_skew_y_from_x = 0.18;
```

Add these assertions after the existing IMU assertions:

```rust
assert!((loaded.imu.gyro_gain_x - 1.25).abs() < 1e-5);
assert!((loaded.imu.gyro_gain_y - 0.85).abs() < 1e-5);
assert!((loaded.imu.gyro_skew_x_from_y + 0.12).abs() < 1e-5);
assert!((loaded.imu.gyro_skew_y_from_x - 0.18).abs() < 1e-5);
```

- [ ] **Step 2: Verify config RED**

Run:

```bash
rtk nix develop -c cargo test --lib old_config_without_mapping_transform_uses_neutral_defaults
```

Expected: compile failure because `gyro_gain_x`, `gyro_gain_y`, `gyro_skew_x_from_y`, and `gyro_skew_y_from_x` do not exist.

- [ ] **Step 3: Add config fields and defaults**

In `src/config.rs`, add fields to `ImuConfig` after the invert flags:

```rust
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
```

In `impl Default for ImuConfig`, add:

```rust
gyro_gain_x: defaults::gyro_gain(),
gyro_gain_y: defaults::gyro_gain(),
gyro_skew_x_from_y: 0.0,
gyro_skew_y_from_x: 0.0,
```

In `mod defaults`, add:

```rust
pub fn gyro_gain() -> f32 {
    1.0
}
```

- [ ] **Step 4: Add IPC schema fields**

In `proto/handrail.capnp`, append fields to `struct ImuConfig` after `gyroInvertY @10`:

```capnp
  gyroGainX       @11 :Float32 = 1.0;
  gyroGainY       @12 :Float32 = 1.0;
  gyroSkewXFromY  @13 :Float32;
  gyroSkewYFromX  @14 :Float32;
```

Do not renumber existing fields. The gain defaults must be `1.0` so older IPC peers that do not transmit these fields decode to neutral gain instead of zero gain.

- [ ] **Step 5: Extend IPC round-trip test**

In `src/ipc.rs`, update `imu_config_round_trips` by adding these fields to the `ImuConfig` literal:

```rust
gyro_gain_x: 1.4,
gyro_gain_y: 0.75,
gyro_skew_x_from_y: -0.22,
gyro_skew_y_from_x: 0.31,
```

Add these assertions in the `Command::SetImuConfig(c)` branch:

```rust
assert!((c.gyro_gain_x - 1.4).abs() < 1e-5);
assert!((c.gyro_gain_y - 0.75).abs() < 1e-5);
assert!((c.gyro_skew_x_from_y + 0.22).abs() < 1e-5);
assert!((c.gyro_skew_y_from_x - 0.31).abs() < 1e-5);
```

- [ ] **Step 6: Encode/decode IPC fields**

In `fill_imu_config`, after invert fields, add:

```rust
b.set_gyro_gain_x(c.gyro_gain_x);
b.set_gyro_gain_y(c.gyro_gain_y);
b.set_gyro_skew_x_from_y(c.gyro_skew_x_from_y);
b.set_gyro_skew_y_from_x(c.gyro_skew_y_from_x);
```

In `read_imu_config`, add the new fields to the returned `ImuConfig`:

```rust
gyro_gain_x: b.get_gyro_gain_x(),
gyro_gain_y: b.get_gyro_gain_y(),
gyro_skew_x_from_y: b.get_gyro_skew_x_from_y(),
gyro_skew_y_from_x: b.get_gyro_skew_y_from_x(),
```

- [ ] **Step 7: Verify GREEN**

Run:

```bash
rtk nix develop -c cargo test --lib old_config_without_mapping_transform_uses_neutral_defaults
rtk nix develop -c cargo test --lib config_save_load_roundtrips_calibration_tweaks
rtk nix develop -c cargo test --lib imu_config_round_trips
```

Expected: all three tests pass.

- [ ] **Step 8: Commit**

```bash
rtk git add proto/handrail.capnp src/config.rs src/ipc.rs
rtk git commit -m "ipc: add gyro mapping transform fields"
```

## Task 2: Apply Gyro Gain And Skew In The IMU Pipeline

**Files:**

- Modify: `src/imu.rs`

- [ ] **Step 1: Write failing transform tests**

Add these tests inside `#[cfg(test)] mod tests` in `src/imu.rs`:

```rust
#[test]
fn mapping_transform_applies_gain_and_skew() {
    let mut cfg = test_cfg();
    cfg.gyro_gain_x = 2.0;
    cfg.gyro_gain_y = 0.5;
    cfg.gyro_skew_x_from_y = -0.25;
    cfg.gyro_skew_y_from_x = 0.10;

    let (x, y) = apply_mapping_transform(10.0, 20.0, &cfg);

    assert!((x - 15.0).abs() < 1e-5);
    assert!((y - 11.0).abs() < 1e-5);
}

#[test]
fn gyro_pipeline_applies_mapping_transform_before_deadzone() {
    let mut cfg = test_cfg();
    cfg.deadzone_deg_s = 8.0;
    cfg.sensitivity = 8.0;
    cfg.curve_exponent = 1.0;
    cfg.one_euro_min_cutoff = 30.0;
    cfg.one_euro_beta = 0.0;
    cfg.gyro_skew_y_from_x = 1.0;

    let mut p = ImuProcessor::new(cfg);
    p.settle_counter = 0;
    let (_dx, dy) = p.process(identity_quat(), [0.0, 20.0, 0.0]);

    assert!(dy > 0, "skewed Y should survive deadzone when transform runs first, got {dy}");
}
```

Update `test_cfg()` in the same module to populate the new config fields:

```rust
gyro_gain_x: 1.0,
gyro_gain_y: 1.0,
gyro_skew_x_from_y: 0.0,
gyro_skew_y_from_x: 0.0,
```

- [ ] **Step 2: Verify RED**

Run:

```bash
rtk nix develop -c cargo test --lib mapping_transform_applies_gain_and_skew
```

Expected: compile failure because `apply_mapping_transform` does not exist.

- [ ] **Step 3: Add transform helper**

In `src/imu.rs`, near `apply_deadzone`, add:

```rust
fn apply_mapping_transform(x: f32, y: f32, cfg: &ImuConfig) -> (f32, f32) {
    let gained_x = x * cfg.gyro_gain_x;
    let gained_y = y * cfg.gyro_gain_y;
    (
        gained_x + gained_y * cfg.gyro_skew_x_from_y,
        gained_y + gained_x * cfg.gyro_skew_y_from_x,
    )
}
```

- [ ] **Step 4: Wire transform into `process`**

In `ImuProcessor::process`, replace the deadzone inputs:

```rust
let dz_x = apply_deadzone(raw_x, self.cfg.deadzone_deg_s);
let dz_y = apply_deadzone(raw_y, self.cfg.deadzone_deg_s);
```

with:

```rust
let (mapped_x, mapped_y) = match self.cfg.pointing_mode {
    PointingMode::Gyro => apply_mapping_transform(raw_x, raw_y, &self.cfg),
    PointingMode::Quaternion => (raw_x, raw_y),
};

let dz_x = apply_deadzone(mapped_x, self.cfg.deadzone_deg_s);
let dz_y = apply_deadzone(mapped_y, self.cfg.deadzone_deg_s);
```

This keeps quaternion mode outside the new transform scope.

- [ ] **Step 5: Verify GREEN**

Run:

```bash
rtk nix develop -c cargo test --lib mapping_transform_applies_gain_and_skew
rtk nix develop -c cargo test --lib gyro_pipeline_applies_mapping_transform_before_deadzone
rtk nix develop -c cargo test --lib imu::tests
```

Expected: all IMU tests pass.

- [ ] **Step 6: Commit**

```bash
rtk git add src/imu.rs
rtk git commit -m "imu: apply gyro mapping transform"
```

## Task 3: Add Pure Myo Mapping Recommendation Logic

**Files:**

- Create: `src/myo_mapping.rs`
- Modify: `src/lib.rs`

- [ ] **Step 1: Write the fitting module with tests first and export it**

In `src/lib.rs`, add:

```rust
pub mod myo_mapping;
```

Create `src/myo_mapping.rs` with this initial test module and public type skeleton:

```rust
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
            MappingSample { prompt: MappingPrompt::MoveRight, gyro: [0.0, 42.0, 4.0], at_rest: false },
            MappingSample { prompt: MappingPrompt::MoveLeft, gyro: [0.0, -40.0, -3.0], at_rest: false },
            MappingSample { prompt: MappingPrompt::MoveUp, gyro: [0.0, 2.0, -35.0], at_rest: false },
            MappingSample { prompt: MappingPrompt::MoveDown, gyro: [0.0, -1.0, 37.0], at_rest: false },
            MappingSample { prompt: MappingPrompt::HoldStill, gyro: [0.2, 0.1, 0.3], at_rest: true },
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
    fn rejects_weak_movements() {
        let samples = vec![
            MappingSample { prompt: MappingPrompt::MoveRight, gyro: [0.0, 1.0, 0.5], at_rest: false },
            MappingSample { prompt: MappingPrompt::MoveLeft, gyro: [0.0, -1.0, -0.5], at_rest: false },
            MappingSample { prompt: MappingPrompt::MoveUp, gyro: [0.0, 0.5, -1.0], at_rest: false },
            MappingSample { prompt: MappingPrompt::MoveDown, gyro: [0.0, -0.5, 1.0], at_rest: false },
            MappingSample { prompt: MappingPrompt::HoldStill, gyro: [0.0, 0.0, 0.0], at_rest: true },
        ];

        let rec = recommend_mapping(&samples, &base_config());

        assert_eq!(rec.quality, MappingQuality::WeakMovement);
    }

    #[test]
    fn rejects_high_stillness_drift() {
        let samples = vec![
            MappingSample { prompt: MappingPrompt::MoveRight, gyro: [0.0, 42.0, 4.0], at_rest: false },
            MappingSample { prompt: MappingPrompt::MoveLeft, gyro: [0.0, -40.0, -3.0], at_rest: false },
            MappingSample { prompt: MappingPrompt::MoveUp, gyro: [0.0, 2.0, -35.0], at_rest: false },
            MappingSample { prompt: MappingPrompt::MoveDown, gyro: [0.0, -1.0, 37.0], at_rest: false },
            MappingSample { prompt: MappingPrompt::HoldStill, gyro: [0.0, 18.0, 0.0], at_rest: false },
        ];

        let rec = recommend_mapping(&samples, &base_config());

        assert_eq!(rec.quality, MappingQuality::HighStillnessDrift);
    }
}
```

- [ ] **Step 2: Verify RED**

Run:

```bash
rtk nix develop -c cargo test --lib myo_mapping
```

Expected: compile failure because `recommend_mapping` does not exist.

- [ ] **Step 3: Implement deterministic recommendation logic**

Add this implementation below the public types in `src/myo_mapping.rs`:

```rust
const MIN_PROMPT_MAGNITUDE: f32 = 8.0;
const MAX_STILLNESS_MAGNITUDE: f32 = 8.0;

pub fn recommend_mapping(samples: &[MappingSample], base: &ImuConfig) -> MappingRecommendation {
    let mut config = base.clone();
    config.pointing_mode = PointingMode::Gyro;

    let stillness = average_for(samples, MappingPrompt::HoldStill).unwrap_or([0.0; 3]);
    if magnitude(stillness) > MAX_STILLNESS_MAGNITUDE {
        return recommendation(config, MappingQuality::HighStillnessDrift, GyroAxis::Y, GyroAxis::Z, "hold-still drift is high; redo rest calibration".into());
    }

    let right = average_for(samples, MappingPrompt::MoveRight);
    let left = average_for(samples, MappingPrompt::MoveLeft);
    let up = average_for(samples, MappingPrompt::MoveUp);
    let down = average_for(samples, MappingPrompt::MoveDown);
    let Some(right) = right else { return weak(config); };
    let Some(left) = left else { return weak(config); };
    let Some(up) = up else { return weak(config); };
    let Some(down) = down else { return weak(config); };

    if [right, left, up, down].iter().any(|gyro| magnitude(*gyro) < MIN_PROMPT_MAGNITUDE) {
        return weak(config);
    }

    let x_vector = subtract(right, left);
    let y_vector = subtract(down, up);
    let (x_axis, x_score) = dominant_axis(x_vector);
    let (y_axis, y_score) = dominant_axis(y_vector);

    if x_axis == y_axis || x_score < MIN_PROMPT_MAGNITUDE || y_score < MIN_PROMPT_MAGNITUDE {
        return recommendation(config, MappingQuality::AmbiguousDirection, x_axis, y_axis, "movement directions are ambiguous; retake the prompts".into());
    }

    config.gyro_x_axis = x_axis;
    config.gyro_y_axis = y_axis;
    config.gyro_invert_x = component(x_vector, x_axis) < 0.0;
    config.gyro_invert_y = component(y_vector, y_axis) < 0.0;

    let x_mag = component(x_vector, x_axis).abs().max(1.0);
    let y_mag = component(y_vector, y_axis).abs().max(1.0);
    let target = ((x_mag + y_mag) * 0.5).max(1.0);
    config.gyro_gain_x = (target / x_mag).clamp(0.25, 4.0);
    config.gyro_gain_y = (target / y_mag).clamp(0.25, 4.0);

    config.gyro_skew_y_from_x = leakage(x_vector, y_axis, x_axis).clamp(-0.75, 0.75);
    config.gyro_skew_x_from_y = leakage(y_vector, x_axis, y_axis).clamp(-0.75, 0.75);

    let explanation = format!(
        "cursor X uses gyro {}, cursor Y uses gyro {}; apply only if this matches the live cursor feel",
        x_axis.as_str(),
        y_axis.as_str()
    );
    recommendation(config, MappingQuality::Good, x_axis, y_axis, explanation)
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

fn weak(config: ImuConfig) -> MappingRecommendation {
    recommendation(config, MappingQuality::WeakMovement, GyroAxis::Y, GyroAxis::Z, "movement too weak; try a larger wrist motion".into())
}

fn recommendation(config: ImuConfig, quality: MappingQuality, dominant_x_axis: GyroAxis, dominant_y_axis: GyroAxis, explanation: String) -> MappingRecommendation {
    MappingRecommendation { config, quality, explanation, dominant_x_axis, dominant_y_axis }
}

fn subtract(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn magnitude(v: [f32; 3]) -> f32 {
    (v[0].powi(2) + v[1].powi(2) + v[2].powi(2)).sqrt()
}

fn dominant_axis(v: [f32; 3]) -> (GyroAxis, f32) {
    let candidates = [(GyroAxis::X, v[0].abs()), (GyroAxis::Y, v[1].abs()), (GyroAxis::Z, v[2].abs())];
    candidates.into_iter().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or((GyroAxis::Y, 0.0))
}

fn component(v: [f32; 3], axis: GyroAxis) -> f32 {
    v[axis.index()]
}

fn leakage(vector: [f32; 3], leaked_axis: GyroAxis, intended_axis: GyroAxis) -> f32 {
    let intended = component(vector, intended_axis);
    if intended.abs() < 1.0 {
        0.0
    } else {
        -component(vector, leaked_axis) / intended
    }
}
```

- [ ] **Step 4: Verify GREEN**

Run:

```bash
rtk nix develop -c cargo test --lib myo_mapping
```

Expected: the three mapping tests pass.

- [ ] **Step 5: Commit**

```bash
rtk git add src/lib.rs src/myo_mapping.rs
rtk git commit -m "calibration: recommend myo gyro mappings"
```

## Task 4: Replace Quadrant State With Directed Mapping Capture State

**Files:**

- Modify: `src/bin/gui.rs`

- [ ] **Step 1: Write failing GUI state tests**

Add these tests inside `#[cfg(test)] mod tests` in `src/bin/gui.rs`:

```rust
#[test]
fn calibration_motion_stage_uses_directed_mapping_prompts() {
    let source = include_str!("gui.rs");
    let old_quadrant_copy = ["Move your arm slowly through", "all four quadrants"].concat();

    assert!(source.contains("MappingLab"));
    assert!(source.contains("MoveRight"));
    assert!(!source.contains(&old_quadrant_copy));
}

#[test]
fn mapping_lab_records_bias_corrected_gyro_samples() {
    let mut lab = MappingLabState::new();
    let imu = ImuTelemetry {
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
    };

    lab.record(&imu);

    assert_eq!(lab.samples.len(), 1);
    assert_eq!(lab.samples[0].gyro, [9.0, 23.0, -8.0]);
}
```

- [ ] **Step 2: Verify RED**

Run:

```bash
rtk nix develop -c cargo test --features gui --bin handrail-gui mapping_lab_records_bias_corrected_gyro_samples
```

Expected: compile failure because `MappingLabState` does not exist.

- [ ] **Step 3: Import mapping types and add lab state**

At the top of `src/bin/gui.rs`, add:

```rust
use handrail::myo_mapping::{MappingPrompt, MappingQuality, MappingRecommendation, MappingSample, recommend_mapping};
```

Replace `Motion { quadrants: [bool; 4] }` in `CalibrationStage` with:

```rust
MappingLab { lab: MappingLabState },
```

Add these types near `CalibrationStage`:

```rust
#[derive(Debug, Clone)]
struct MappingLabState {
    prompt_index: usize,
    samples: Vec<MappingSample>,
    recommendation: Option<MappingRecommendation>,
}

const MAPPING_PROMPTS: [MappingPrompt; 5] = [
    MappingPrompt::MoveRight,
    MappingPrompt::MoveLeft,
    MappingPrompt::MoveUp,
    MappingPrompt::MoveDown,
    MappingPrompt::HoldStill,
];

impl MappingLabState {
    fn new() -> Self {
        Self { prompt_index: 0, samples: Vec::new(), recommendation: None }
    }

    fn current_prompt(&self) -> MappingPrompt {
        MAPPING_PROMPTS[self.prompt_index.min(MAPPING_PROMPTS.len() - 1)]
    }

    fn record(&mut self, imu: &ImuTelemetry) {
        let gyro = [
            imu.gyroscope[0] - imu.bias_gyro[0],
            imu.gyroscope[1] - imu.bias_gyro[1],
            imu.gyroscope[2] - imu.bias_gyro[2],
        ];
        self.samples.push(MappingSample { prompt: self.current_prompt(), gyro, at_rest: imu.at_rest });
    }

    fn retake_current(&mut self) {
        let prompt = self.current_prompt();
        self.samples.retain(|sample| sample.prompt != prompt);
        self.recommendation = None;
    }

    fn advance_prompt(&mut self, base: &ImuConfig) {
        if self.prompt_index + 1 < MAPPING_PROMPTS.len() {
            self.prompt_index += 1;
            self.recommendation = None;
        } else {
            self.recommendation = Some(recommend_mapping(&self.samples, base));
        }
    }
}
```

- [ ] **Step 4: Update labels and progress**

Change `CalibrationStage::label()` mapping to:

```rust
CalibrationStage::MappingLab { .. } => "3 / 4  ·  mapping lab",
```

Change `CalibrationStage::progress()` mapping to:

```rust
CalibrationStage::MappingLab { lab } => {
    (lab.prompt_index as f32 / MAPPING_PROMPTS.len() as f32).clamp(0.0, 1.0)
}
```

- [ ] **Step 5: Update calibration advancement**

In `advance_calibration`, replace the `CalibrationStage::Motion { quadrants }` branch with:

```rust
CalibrationStage::MappingLab { lab } => {
    lab.record(imu);
}
```

Update the `Message::AdvanceCalibration` transition from Engage to mapping lab:

```rust
Some(CalibrationStage::Engage { .. }) => Some(CalibrationStage::MappingLab {
    lab: MappingLabState::new(),
}),
```

Update the transition from mapping lab to Done:

```rust
Some(CalibrationStage::MappingLab { .. }) => {
    let save = self.send(Command::SaveConfig { path: None });
    let next = Some(CalibrationStage::Done);
    self.calibration = next;
    return save;
}
```

- [ ] **Step 6: Replace obsolete messages**

Replace `ResetMotionQuadrants` with these message variants:

```rust
RetakeMappingPrompt,
AdvanceMappingPrompt,
ApplyMappingRecommendation,
GyroGainX(f32),
GyroGainY(f32),
GyroSkewXFromY(f32),
GyroSkewYFromX(f32),
```

Add update arms:

```rust
Message::RetakeMappingPrompt => {
    if let Some(CalibrationStage::MappingLab { lab }) = self.calibration.as_mut() {
        lab.retake_current();
    }
    self.motion_trail.clear();
    Task::none()
}
Message::AdvanceMappingPrompt => {
    if let Some(CalibrationStage::MappingLab { lab }) = self.calibration.as_mut() {
        lab.advance_prompt(&self.imu);
    }
    Task::none()
}
Message::ApplyMappingRecommendation => {
    let recommendation = match self.calibration.as_ref() {
        Some(CalibrationStage::MappingLab { lab }) => lab.recommendation.clone(),
        _ => None,
    };
    if let Some(recommendation) = recommendation {
        self.imu = recommendation.config;
        self.push_imu_config()
    } else {
        Task::none()
    }
}
Message::GyroGainX(v) => {
    self.imu.gyro_gain_x = v;
    self.push_imu_config()
}
Message::GyroGainY(v) => {
    self.imu.gyro_gain_y = v;
    self.push_imu_config()
}
Message::GyroSkewXFromY(v) => {
    self.imu.gyro_skew_x_from_y = v;
    self.push_imu_config()
}
Message::GyroSkewYFromX(v) => {
    self.imu.gyro_skew_y_from_x = v;
    self.push_imu_config()
}
```

- [ ] **Step 7: Verify GREEN**

Run:

```bash
rtk nix develop -c cargo test --features gui --bin handrail-gui calibration_motion_stage_uses_directed_mapping_prompts
rtk nix develop -c cargo test --features gui --bin handrail-gui mapping_lab_records_bias_corrected_gyro_samples
rtk nix develop -c cargo check --features gui --bin handrail-gui
```

Expected: tests and GUI check pass.

- [ ] **Step 8: Commit**

```bash
rtk git add src/bin/gui.rs
rtk git commit -m "gui: capture directed myo mapping prompts"
```

## Task 5: Render The Guided Mapping Lab And Manual Review Controls

**Files:**

- Modify: `src/bin/gui.rs`

- [ ] **Step 1: Write failing render guard tests**

Add these tests inside `#[cfg(test)] mod tests` in `src/bin/gui.rs`:

```rust
#[test]
fn mapping_lab_view_contains_directed_prompt_copy() {
    let source = include_str!("gui.rs");

    assert!(source.contains("move cursor right"));
    assert!(source.contains("Apply recommended mapping"));
    assert!(source.contains("Retake movement"));
    assert!(source.contains("signal strength"));
    assert!(source.contains("cross-axis leakage"));
}

#[test]
fn calibration_view_no_longer_mentions_quadrants_or_trace_circle() {
    let source = include_str!("gui.rs");
    let trace_circle = ["Trace a", "circle"].concat();
    let quadrants_reached = ["quadrants", "reached"].concat();

    assert!(!source.contains(&trace_circle));
    assert!(!source.contains(&quadrants_reached));
}
```

- [ ] **Step 2: Verify RED**

Run:

```bash
rtk nix develop -c cargo test --features gui --bin handrail-gui mapping_lab_view_contains_directed_prompt_copy
```

Expected: fail because the directed prompt copy is not present.

- [ ] **Step 3: Add slider import**

In the `iced::widget` import list near the top of `src/bin/gui.rs`, add `slider`:

```rust
Space, button, canvas, checkbox, column, container, pick_list, progress_bar, row, slider, text,
```

- [ ] **Step 4: Add prompt display helpers**

Add these helpers near the calibration section:

```rust
fn prompt_title(prompt: MappingPrompt) -> &'static str {
    match prompt {
        MappingPrompt::MoveRight => "move cursor right",
        MappingPrompt::MoveLeft => "move cursor left",
        MappingPrompt::MoveUp => "move cursor up",
        MappingPrompt::MoveDown => "move cursor down",
        MappingPrompt::HoldStill => "hold still",
    }
}

fn prompt_instruction(prompt: MappingPrompt) -> &'static str {
    match prompt {
        MappingPrompt::MoveRight => "Engage, then move as if you want the cursor to travel right.",
        MappingPrompt::MoveLeft => "Engage, then move as if you want the cursor to travel left.",
        MappingPrompt::MoveUp => "Engage, then move as if you want the cursor to travel up.",
        MappingPrompt::MoveDown => "Engage, then move as if you want the cursor to travel down.",
        MappingPrompt::HoldStill => "Relax and hold still so the lab can measure drift.",
    }
}

fn quality_label(quality: MappingQuality) -> &'static str {
    match quality {
        MappingQuality::Good => "good",
        MappingQuality::WeakMovement => "movement too weak",
        MappingQuality::AmbiguousDirection => "ambiguous direction",
        MappingQuality::HighStillnessDrift => "stillness drift high",
    }
}
```

- [ ] **Step 5: Replace the old Motion view**

In `calibration_view`, replace the old `CalibrationStage::Motion { quadrants } =>` match branch with:

```rust
CalibrationStage::MappingLab { lab } => {
    let prompt = lab.current_prompt();
    let recommendation = lab.recommendation.as_ref();
    let quality = recommendation
        .map(|recommendation| quality_label(recommendation.quality))
        .unwrap_or("collecting samples");
    let explanation = recommendation
        .map(|recommendation| recommendation.explanation.clone())
        .unwrap_or_else(|| "Complete each directed movement to build a recommendation.".into());
    let axes = vec![GyroAxis::X, GyroAxis::Y, GyroAxis::Z];

    let manual_controls = column![
        text("manual mapping controls").size(14),
        row![
            text("cursor X <-").width(Length::Fixed(110.0)),
            pick_list(axes.clone(), Some(imu_cfg.gyro_x_axis), Message::GyroXAxis),
            checkbox(imu_cfg.gyro_invert_x).label("invert X").on_toggle(Message::ToggleInvertX),
        ]
        .spacing(8)
        .align_y(iced::Alignment::Center),
        row![
            text("cursor Y <-").width(Length::Fixed(110.0)),
            pick_list(axes, Some(imu_cfg.gyro_y_axis), Message::GyroYAxis),
            checkbox(imu_cfg.gyro_invert_y).label("invert Y").on_toggle(Message::ToggleInvertY),
        ]
        .spacing(8)
        .align_y(iced::Alignment::Center),
        row![text("gain X").width(Length::Fixed(110.0)), slider(0.25..=4.0, imu_cfg.gyro_gain_x, Message::GyroGainX), text(format!("{:.2}", imu_cfg.gyro_gain_x)).width(Length::Fixed(54.0))].spacing(8),
        row![text("gain Y").width(Length::Fixed(110.0)), slider(0.25..=4.0, imu_cfg.gyro_gain_y, Message::GyroGainY), text(format!("{:.2}", imu_cfg.gyro_gain_y)).width(Length::Fixed(54.0))].spacing(8),
        row![text("skew X from Y").width(Length::Fixed(110.0)), slider(-0.75..=0.75, imu_cfg.gyro_skew_x_from_y, Message::GyroSkewXFromY), text(format!("{:.2}", imu_cfg.gyro_skew_x_from_y)).width(Length::Fixed(54.0))].spacing(8),
        row![text("skew Y from X").width(Length::Fixed(110.0)), slider(-0.75..=0.75, imu_cfg.gyro_skew_y_from_x, Message::GyroSkewYFromX), text(format!("{:.2}", imu_cfg.gyro_skew_y_from_x)).width(Length::Fixed(54.0))].spacing(8),
    ]
    .spacing(6);

    let review_buttons = row![
        button(text("Retake movement")).on_press(Message::RetakeMappingPrompt),
        button(text("Next prompt")).on_press(Message::AdvanceMappingPrompt),
        button(text("Apply recommended mapping")).on_press(Message::ApplyMappingRecommendation),
        button(text("continue ->")).on_press(Message::AdvanceCalibration),
    ]
    .spacing(8);

    column![
        text(prompt_title(prompt)).size(20),
        text(prompt_instruction(prompt)).size(13),
        Space::new().height(Length::Fixed(8.0)),
        text(format!("samples captured: {}", lab.samples.len())).size(12),
        text(format!("recommendation quality: {quality}")).size(14),
        text(explanation).size(12),
        Space::new().height(Length::Fixed(8.0)),
        row![
            metric_text("signal strength", recommendation.map(|r| quality_label(r.quality)).unwrap_or("pending")),
            metric_text("direction match", quality),
            metric_text("cross-axis leakage", "shown as skew sliders"),
        ]
        .spacing(8),
        Space::new().height(Length::Fixed(8.0)),
        container(manual_controls).padding(8),
        Space::new().height(Length::Fixed(4.0)),
        review_buttons,
    ]
    .spacing(6)
    .into()
}
```

Add this small helper near `metric` or the calibration helpers:

```rust
fn metric_text<'a>(label: &'a str, value: &'a str) -> Element<'a, Message> {
    container(column![text(label).size(11), text(value).size(13)].spacing(2))
        .padding(8)
        .width(Length::Fill)
        .into()
}
```

- [ ] **Step 6: Update Done copy**

In `CalibrationStage::Done`, replace:

```rust
text("motion responded in all four quadrants ✓").size(14),
```

with:

```rust
text("mapping recommendation reviewed ✓").size(14),
```

- [ ] **Step 7: Add right-side padding to cancel row**

Replace the final `cancel_row` expression with a padded container so the button is not flush to the right edge:

```rust
let cancel_row = container(
    row![
        Space::new().width(Length::Fill),
        button(text("x cancel calibration")).on_press(Message::CancelCalibration),
    ]
    .spacing(8),
)
.padding([0, 16]);
```

Keep the surrounding `column![header, container(body).padding(16), cancel_row,]` structure.

- [ ] **Step 8: Verify GREEN**

Run:

```bash
rtk nix develop -c cargo test --features gui --bin handrail-gui mapping_lab_view_contains_directed_prompt_copy
rtk nix develop -c cargo test --features gui --bin handrail-gui calibration_view_no_longer_mentions_quadrants_or_trace_circle
rtk nix develop -c cargo test --features gui --bin handrail-gui calibration
rtk nix develop -c cargo check --features gui --bin handrail-gui
```

Expected: tests and GUI check pass.

- [ ] **Step 9: Commit**

```bash
rtk git add src/bin/gui.rs
rtk git commit -m "gui: render myo mapping lab"
```

## Task 6: Full Verification And Runtime Review Deployment

**Files:**

- Modify only if verification finds issues.

- [ ] **Step 1: Run full local verification**

Run:

```bash
rtk nix develop -c cargo fmt -- --check
rtk nix develop -c cargo test --lib
rtk nix develop -c cargo test --bin handrail
rtk nix develop -c cargo test --features gui --bin handrail-gui
rtk nix develop -c cargo check --features gui --bin handrail-gui
rtk nix develop -c cargo check --features tui --bin handrail-tui
```

Expected:

- formatting check passes
- library tests pass
- daemon tests pass
- GUI tests pass
- GUI check passes
- TUI check passes

- [ ] **Step 2: Inspect diff before deployment**

Run:

```bash
rtk git status --short
rtk git log --oneline -10
```

Expected: worktree is clean after the task commits.

- [ ] **Step 3: Deploy non-persistent test generation to `ruin`**

From `/home/jean/Sources/nixos`, run:

```bash
rtk nixos-rebuild test --flake .#ruin --target-host ruin --sudo --override-input handrail path:/home/jean/Projects/handrail/.worktrees/device-lifecycle-controls
```

Expected: rebuild succeeds and user `handrail.service` restarts.

- [ ] **Step 4: Check remote service state**

From `/home/jean/Sources/nixos`, run:

```bash
rtk ssh ruin systemctl --user show handrail.service --property=ActiveState,SubState,NRestarts,ExecMainStatus
```

Expected:

```text
ActiveState=active
SubState=running
NRestarts=0
ExecMainStatus=0
```

- [ ] **Step 5: Ask for runtime review**

Ask the user to verify:

- Calibration no longer asks for quadrants or tracing a circle.
- Rest and engagement stages still work.
- Directed movement prompts advance through right, left, up, down, and hold still.
- The lab suggests a mapping but does not auto-apply it.
- `Apply recommended mapping` updates the daemon config only when clicked.
- Applying and saving makes gyro-mode cursor motion feel less skewed.
