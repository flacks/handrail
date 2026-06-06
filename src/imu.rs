/// IMU → cursor delta pipeline.
///
/// Two pointing modes:
///
/// * **Quaternion (laser-pointer)** — `PointingMode::Quaternion`. Uses the
///   Madgwick-fused orientation quaternion that the Myo firmware already
///   computes. We rotate a forearm "forward" unit vector by the quaternion
///   and take frame-to-frame yaw / pitch deltas. This survives gyro bias
///   drift much better than integrating angular velocity.
///
/// * **Gyroscope (relative)** — `PointingMode::Gyro`. Older path that maps
///   raw gyro angular velocity directly. Kept as a fallback for users who
///   prefer it or whose orientation quaternion is uncalibrated (myo.json's
///   `imu_calibrated: 0`).
///
/// Both modes share:
///   1. Spike rejection (drops sync-gesture jolts and BLE glitches).
///   2. Deadzone (filters tremor/drift).
///   3. Power-law velocity curve (precision at low speeds, speed at high).
///   4. **1€ filter** smoothing — adaptive cutoff balances jitter and lag
///      far better than the EMA we used to use.
///   5. Auto-recenter when the arm rests, eliminating accumulated drift.
///   6. Arm + x_direction aware sign flips (the band can face either way on
///      either arm and the cursor still tracks correctly).
use crate::config::{ImuConfig, PointingMode};
use crate::filters::{OneEuroFilter, OneEuroParams};
use crate::myo_orientation::{blend_angle, compensate_canvas_axes, estimate_gravity};
use crate::protocol::{Arm, XDirection};

const SETTLE_FRAMES: u32 = 25;
const SPIKE_THRESHOLD: f32 = 600.0;
/// IMU rate is nominally 50 Hz; we use this for the 1€ filter dt fallback.
const NOMINAL_DT: f32 = 1.0 / 50.0;
/// Number of consecutive low-motion frames required to consider the arm
/// "at rest" for recenter purposes. ~600 ms.
const REST_FRAMES_FOR_RECENTER: u32 = 30;
/// |gyro| below this (deg/s) is treated as "still" — output is gated to zero,
/// quaternion reference re-anchored, and gyro bias is updated aggressively.
/// Raised from 12 → 25 to absorb typing-induced micro-motion and slow drift
/// from the firmware's uncalibrated Madgwick fusion.
const REST_ENTER_THRESHOLD: f32 = 25.0;
/// Hysteresis: once at rest, require >35 deg/s to leave. Prevents the gate
/// from "flapping" at the boundary — without hysteresis a barely-moving arm
/// would flicker between rest and active, producing visible cursor stutter.
const REST_EXIT_THRESHOLD: f32 = 35.0;
/// |gyro| below this is "almost still" — bias is tracked here too, but the
/// rest gate doesn't trigger. This catches the slow-typing case where motion
/// is too high for full-rest gating but bias should still stabilize.
const BIAS_TRACK_THRESHOLD: f32 = 50.0;
/// Bias-tracking convergence rate when actively tracking. The previous 0.02
/// converged in ~50 frames (1s); 0.05 converges in ~20 frames (0.4s) for a
/// faster auto-recalibration on warm-up.
const BIAS_ALPHA_REST: f32 = 0.05;
/// Slower rate for "almost still" tracking — we still want bias to converge
/// during slow typing motion, but more conservatively to avoid pulling
/// in real motion.
const BIAS_ALPHA_LOW_MOTION: f32 = 0.005;

/// What the Myo armband orientation tells us about how the band is worn.
/// This is communicated via the ArmSynced classifier event.
#[derive(Debug, Clone, Copy)]
pub struct ArmOrientation {
    pub arm: Arm,
    pub x_direction: XDirection,
}

impl Default for ArmOrientation {
    fn default() -> Self {
        Self {
            arm: Arm::Right,
            x_direction: XDirection::TowardWrist,
        }
    }
}

impl ArmOrientation {
    /// Produces the (sign_x, sign_y) multipliers that map raw axis output
    /// (computed in the canonical "right arm, USB toward wrist" frame) to the
    /// user's actual frame. This way left/right wrist motion always maps to
    /// left/right cursor motion regardless of how the band is worn.
    fn axis_signs(&self) -> (f32, f32) {
        let arm_sign = match self.arm {
            Arm::Right | Arm::Unknown => 1.0,
            Arm::Left => -1.0,
        };
        let x_sign = match self.x_direction {
            XDirection::TowardWrist | XDirection::Unknown => 1.0,
            XDirection::TowardElbow => -1.0,
        };
        // Pronation flips with arm; band orientation flips with x_direction.
        (arm_sign * x_sign, x_sign)
    }
}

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

pub struct ImuProcessor {
    cfg: ImuConfig,
    arm: ArmOrientation,
    diagnostics: ImuDiagnostics,
    settle_counter: u32,

    // Gyro-mode state -------------------------------------------------------
    /// Slow-drifting bias estimate (deg/s) on all three gyro axes. Tracking
    /// all three keeps the estimate valid across runtime axis remaps and
    /// during arm orientations that put the "primary" pointing axes near
    /// gravity (which biases differently from the resting band frame).
    bias: [f32; 3],
    /// Hysteresis state for the rest gate. True when the arm is currently
    /// classified as still; flips false only once |gyro| exceeds the higher
    /// EXIT threshold.
    at_rest: bool,

    // Quaternion-mode state -------------------------------------------------
    /// Last frame's yaw/pitch (radians) — used to compute deltas. `None`
    /// means "no reference yet" (after reset / sync).
    last_yaw: Option<f32>,
    last_pitch: Option<f32>,

    // Recenter detection ----------------------------------------------------
    rest_counter: u32,

    // Smoothing -------------------------------------------------------------
    filter_x: OneEuroFilter,
    filter_y: OneEuroFilter,

    // Diagnostics for the GUI -----------------------------------------------
    last_dx_pixels: i32,
    last_dy_pixels: i32,
}

impl ImuProcessor {
    pub fn new(cfg: ImuConfig) -> Self {
        let one_euro = cfg.one_euro_params();
        let roll_rad = cfg.roll_calibration_rad;
        let roll_calibrated = cfg.roll_calibration_valid;
        Self {
            cfg,
            arm: ArmOrientation::default(),
            diagnostics: ImuDiagnostics {
                roll_rad,
                roll_calibrated,
                ..ImuDiagnostics::default()
            },
            settle_counter: SETTLE_FRAMES,
            bias: [0.0; 3],
            at_rest: false,
            last_yaw: None,
            last_pitch: None,
            rest_counter: 0,
            filter_x: OneEuroFilter::new(one_euro),
            filter_y: OneEuroFilter::new(one_euro),
            last_dx_pixels: 0,
            last_dy_pixels: 0,
        }
    }

    pub fn set_config(&mut self, cfg: ImuConfig) {
        let one_euro = cfg.one_euro_params();
        self.filter_x.set_params(one_euro);
        self.filter_y.set_params(one_euro);
        self.cfg = cfg;
        self.diagnostics.roll_rad = self.cfg.roll_calibration_rad;
        self.diagnostics.roll_calibrated = self.cfg.roll_calibration_valid;
    }

    pub fn set_arm(&mut self, arm: ArmOrientation) {
        self.arm = arm;
    }

    /// Last cursor delta in pixels (for UI telemetry).
    pub fn last_delta(&self) -> (i32, i32) {
        (self.last_dx_pixels, self.last_dy_pixels)
    }

    pub fn diagnostics(&self) -> ImuDiagnostics {
        self.diagnostics
    }

    pub fn config(&self) -> ImuConfig {
        self.cfg.clone()
    }

    /// Current gyro-bias estimate (deg/s) on each axis. Surfaced through
    /// telemetry so the calibration UI can show convergence visually.
    pub fn bias(&self) -> [f32; 3] {
        self.bias
    }

    /// True while the rest gate is engaged. Surfaced through telemetry so
    /// the calibration UI can show "AT REST" without guessing.
    pub fn is_at_rest(&self) -> bool {
        self.at_rest
    }

    pub fn arm_axis_signs(&self) -> (f32, f32) {
        self.arm.axis_signs()
    }

    /// Process one IMU frame. Returns (dx, dy) pixel deltas.
    pub fn process(
        &mut self,
        orientation: [f32; 4],
        gyroscope: [f32; 3],
        accelerometer: [f32; 3],
    ) -> (i32, i32) {
        // Bias-correct first; rest detection and downstream output all use
        // the corrected magnitude so a stuck-on bias can't masquerade as
        // motion forever.
        let corrected = [
            gyroscope[0] - self.bias[0],
            gyroscope[1] - self.bias[1],
            gyroscope[2] - self.bias[2],
        ];

        if self.settle_counter > 0 {
            self.settle_counter -= 1;
            self.track_bias_aggressive(gyroscope);
            return self.zero_output();
        }

        // Spike rejection on the *raw* magnitude — bias correction can't
        // remove a transient like a sync gesture or BLE retransmit.
        let raw_mag = (gyroscope[0].powi(2) + gyroscope[1].powi(2) + gyroscope[2].powi(2)).sqrt();
        if raw_mag > SPIKE_THRESHOLD {
            tracing::debug!("Spike rejected: |gyro|={raw_mag:.0} deg/s");
            return self.zero_output();
        }

        let mag = (corrected[0].powi(2) + corrected[1].powi(2) + corrected[2].powi(2)).sqrt();

        // Rest detection with hysteresis. Once the band is at rest, only a
        // sustained motion >EXIT threshold pulls us out — without this the
        // gate flapped at the boundary and the user saw stutter.
        let was_at_rest = self.at_rest;
        self.at_rest = if was_at_rest {
            mag < REST_EXIT_THRESHOLD
        } else {
            mag < REST_ENTER_THRESHOLD
        };

        // Continuous bias tracking. Aggressive (BIAS_ALPHA_REST) when at
        // full rest; slow (BIAS_ALPHA_LOW_MOTION) during light motion that
        // looks mostly like noise. This is the "auto-recalibrate" loop —
        // wear the band, wait a few seconds, drift goes away.
        if self.at_rest {
            self.track_bias_aggressive(gyroscope);
        } else if mag < BIAS_TRACK_THRESHOLD {
            self.track_bias_slow(gyroscope);
        }

        self.update_gravity_diagnostics(accelerometer);

        if self.at_rest {
            self.rest_counter = self.rest_counter.saturating_add(1);
            if self.rest_counter == REST_FRAMES_FOR_RECENTER {
                tracing::debug!("Auto-recenter: arm at rest, |gyro_corrected|={mag:.1}");
                self.last_yaw = None;
                self.last_pitch = None;
            }
            // Hard zero the cursor at rest — silently update the quaternion
            // reference so we don't emit a jump when motion resumes.
            if let PointingMode::AirPointer = self.cfg.pointing_mode {
                let (yaw, pitch) = quat_to_yaw_pitch(orientation);
                self.last_yaw = Some(yaw);
                self.last_pitch = Some(pitch);
            }
            return self.zero_output();
        } else {
            self.rest_counter = 0;
        }

        // Compute the canonical-frame raw axis values.
        let (raw_x, raw_y) = match self.cfg.pointing_mode {
            PointingMode::CanvasGyro | PointingMode::CanvasGyroAutoLevel => {
                self.canvas_gyro_axes(corrected)
            }
            PointingMode::AirPointer => self.quaternion_axes(orientation),
            PointingMode::ManualGyro => self.manual_gyro_axes(corrected),
        };

        // Apply arm-aware sign flips.
        let (sx, sy) = self.arm.axis_signs();
        let raw_x = raw_x * sx;
        let raw_y = raw_y * sy;

        let (mapped_x, mapped_y) = match self.cfg.pointing_mode {
            PointingMode::CanvasGyro
            | PointingMode::CanvasGyroAutoLevel
            | PointingMode::ManualGyro => apply_mapping_transform(raw_x, raw_y, &self.cfg),
            PointingMode::AirPointer => (raw_x, raw_y),
        };
        self.diagnostics.pre_filter_x = mapped_x;
        self.diagnostics.pre_filter_y = mapped_y;

        // Deadzone in the same units as the input. Quaternion mode is in
        // deg-equivalent units (we converted yaw/pitch deltas back to a
        // "synthetic deg/s" scale) so the same deadzone config works.
        let dz_x = apply_deadzone(mapped_x, self.cfg.deadzone_deg_s);
        let dz_y = apply_deadzone(mapped_y, self.cfg.deadzone_deg_s);

        // Power-law curve (precision at low speeds, range at high speeds).
        let curved_x = apply_curve(dz_x, self.cfg.curve_exponent);
        let curved_y = apply_curve(dz_y, self.cfg.curve_exponent);

        // 1€ filter — replaces the old EMA.
        let filt_x = self.filter_x.filter(curved_x, NOMINAL_DT);
        let filt_y = self.filter_y.filter(curved_y, NOMINAL_DT);

        let dx = scale_and_clamp(filt_x, self.cfg.sensitivity, self.cfg.max_delta);
        let dy = scale_and_clamp(filt_y, self.cfg.sensitivity, self.cfg.max_delta);

        self.last_dx_pixels = dx;
        self.last_dy_pixels = dy;
        (dx, dy)
    }

    /// Quaternion-mode: extract yaw/pitch from the orientation, take deltas
    /// vs. last frame, and convert back to a "deg/s-equivalent" scale that
    /// shares the deadzone/sensitivity tuning with gyro mode.
    fn quaternion_axes(&mut self, q: [f32; 4]) -> (f32, f32) {
        // Myo packs orientation as [w, x, y, z]; treat as a unit quaternion
        // representing the rotation from the world frame to the band frame.
        let (yaw, pitch) = quat_to_yaw_pitch(q);
        let dy_yaw = self.last_yaw.map(|p| wrap_pi(yaw - p)).unwrap_or(0.0);
        let dy_pitch = self.last_pitch.map(|p| wrap_pi(pitch - p)).unwrap_or(0.0);
        self.last_yaw = Some(yaw);
        self.last_pitch = Some(pitch);

        // Per-frame angular delta (rad) → deg/s by multiplying by 50 (frame rate).
        // Negate yaw so positive yaw → cursor right (matches gyro convention
        // when the band is on the right arm with USB toward the wrist).
        let to_deg_per_s = (180.0 / std::f32::consts::PI) * 50.0;
        let x = -dy_yaw * to_deg_per_s;
        let y = -dy_pitch * to_deg_per_s;
        (x, y)
    }

    /// Gyro-mode: pull configurable axes out of the bias-corrected gyro
    /// vector with optional manual sign flips. Bias tracking is centralized
    /// in `process()` so all three axes always have a current estimate,
    /// regardless of which two the user has remapped to cursor X/Y.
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

    fn canvas_gyro_axes(&mut self, corrected: [f32; 3]) -> (f32, f32) {
        let roll_rad = if self.diagnostics.roll_calibrated {
            self.diagnostics.roll_rad
        } else {
            0.0
        };
        let (mut x, mut y) = compensate_canvas_axes(
            corrected[crate::config::GyroAxis::Y.index()],
            corrected[crate::config::GyroAxis::Z.index()],
            roll_rad,
        );
        if self.cfg.gyro_invert_x {
            x = -x;
        }
        if self.cfg.gyro_invert_y {
            y = -y;
        }
        (x, y)
    }

    fn zero_output(&mut self) -> (i32, i32) {
        self.last_dx_pixels = 0;
        self.last_dy_pixels = 0;
        self.diagnostics.pre_filter_x = 0.0;
        self.diagnostics.pre_filter_y = 0.0;
        (0, 0)
    }

    /// Reset on connect/sync. Restarts settling, clears smoothing state, and
    /// invalidates the quaternion reference so the next frame becomes the new
    /// anchor (no jolt).
    pub fn reset(&mut self) {
        self.settle_counter = SETTLE_FRAMES;
        self.last_yaw = None;
        self.last_pitch = None;
        self.rest_counter = 0;
        self.at_rest = false;
        // Wipe bias on reset/sync — re-warm-up cleanly with fresh data
        // rather than carrying old, possibly stale, estimates across a
        // re-don of the band.
        self.bias = [0.0; 3];
        self.filter_x.reset();
        self.filter_y.reset();
        self.last_dx_pixels = 0;
        self.last_dy_pixels = 0;
    }

    /// Force-recenter: invalidate the quaternion reference and clear filters.
    /// Exposed via IPC so the GUI can offer a "Recenter" button.
    pub fn recenter(&mut self) {
        self.last_yaw = None;
        self.last_pitch = None;
        self.filter_x.reset();
        self.filter_y.reset();
        self.rest_counter = 0;
        if matches!(
            self.cfg.pointing_mode,
            PointingMode::CanvasGyro | PointingMode::CanvasGyroAutoLevel
        ) {
            self.diagnostics.roll_calibrated = false;
            self.cfg.roll_calibration_valid = false;
        }
    }

    pub fn recenter_with_accel(&mut self, accelerometer: [f32; 3]) {
        self.recenter();
        if let Some(gravity) =
            estimate_gravity(accelerometer, self.cfg.auto_level_gravity_tolerance)
        {
            self.diagnostics.gravity = gravity.vector;
            self.diagnostics.roll_rad = gravity.roll_rad;
            self.diagnostics.roll_confidence = gravity.confidence;
            self.diagnostics.roll_calibrated = true;
            self.cfg.roll_calibration_rad = gravity.roll_rad;
            self.cfg.roll_calibration_valid = true;
        }
    }

    fn update_gravity_diagnostics(&mut self, accelerometer: [f32; 3]) {
        if let Some(gravity) =
            estimate_gravity(accelerometer, self.cfg.auto_level_gravity_tolerance)
        {
            self.diagnostics.gravity = gravity.vector;
            self.diagnostics.roll_confidence = gravity.confidence;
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
            if matches!(self.cfg.pointing_mode, PointingMode::CanvasGyro)
                && !self.diagnostics.roll_calibrated
                && self.at_rest
            {
                self.diagnostics.roll_rad = gravity.roll_rad;
                self.diagnostics.roll_calibrated = true;
                self.cfg.roll_calibration_rad = gravity.roll_rad;
                self.cfg.roll_calibration_valid = true;
            }
        } else {
            self.diagnostics.roll_confidence = 0.0;
        }
    }

    /// Pull gyro-bias estimate hard toward the current sample on all three
    /// axes. Used during settle and when the rest gate is engaged.
    fn track_bias_aggressive(&mut self, gyro: [f32; 3]) {
        for (b, &g) in self.bias.iter_mut().zip(gyro.iter()) {
            *b = BIAS_ALPHA_REST * g + (1.0 - BIAS_ALPHA_REST) * *b;
        }
    }

    /// Slow bias tracking — used when motion is light but not full rest.
    fn track_bias_slow(&mut self, gyro: [f32; 3]) {
        for (b, &g) in self.bias.iter_mut().zip(gyro.iter()) {
            *b = BIAS_ALPHA_LOW_MOTION * g + (1.0 - BIAS_ALPHA_LOW_MOTION) * *b;
        }
    }
}

/// Extract yaw (around world Z) and pitch (around world Y) from a unit
/// quaternion in [w, x, y, z] order. We deliberately avoid full Euler
/// conversion (no roll) — the Myo on the forearm only needs two DOF for a
/// 2D cursor, and this avoids gimbal lock at extreme pitches.
fn quat_to_yaw_pitch(q: [f32; 4]) -> (f32, f32) {
    let (w, x, y, z) = (q[0], q[1], q[2], q[3]);
    // Rotate the forearm "forward" unit vector (1, 0, 0 in band frame) into
    // the world frame: v = q * x̂ * q*.
    let fx = 1.0 - 2.0 * (y * y + z * z);
    let fy = 2.0 * (x * y + w * z);
    let fz = 2.0 * (x * z - w * y);

    // Yaw = angle of (fx, fy) in the horizontal plane.
    let yaw = fy.atan2(fx);
    // Pitch = elevation of the forward vector. Clamp the input to asin's domain.
    let pitch = fz.clamp(-1.0, 1.0).asin();
    (yaw, pitch)
}

/// Wrap a radian delta into (-π, π] so a yaw rollover doesn't emit a huge
/// cursor jump.
fn wrap_pi(d: f32) -> f32 {
    let pi = std::f32::consts::PI;
    let mut x = d;
    while x > pi {
        x -= 2.0 * pi;
    }
    while x <= -pi {
        x += 2.0 * pi;
    }
    x
}

fn apply_deadzone(value: f32, deadzone: f32) -> f32 {
    if value.abs() < deadzone {
        0.0
    } else {
        value.signum() * (value.abs() - deadzone)
    }
}

fn apply_mapping_transform(x: f32, y: f32, cfg: &ImuConfig) -> (f32, f32) {
    let gained_x = x * cfg.gyro_gain_x;
    let gained_y = y * cfg.gyro_gain_y;
    (
        gained_x + gained_y * cfg.gyro_skew_x_from_y,
        gained_y + gained_x * cfg.gyro_skew_y_from_x,
    )
}

fn apply_curve(value: f32, exponent: f32) -> f32 {
    if value == 0.0 {
        return 0.0;
    }
    const REFERENCE_SPEED: f32 = 100.0;
    let normalized = value / REFERENCE_SPEED;
    value.signum() * normalized.abs().powf(exponent) * REFERENCE_SPEED
}

fn scale_and_clamp(value: f32, sensitivity: f32, max_delta: i32) -> i32 {
    let pixels = value * sensitivity;
    pixels.round().clamp(-(max_delta as f32), max_delta as f32) as i32
}

impl ImuConfig {
    fn one_euro_params(&self) -> OneEuroParams {
        OneEuroParams {
            min_cutoff: self.one_euro_min_cutoff,
            beta: self.one_euro_beta,
            d_cutoff: 1.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ImuConfig;

    fn test_cfg() -> ImuConfig {
        ImuConfig {
            deadzone_deg_s: 8.0,
            sensitivity: 0.08,
            curve_exponent: 1.2,
            ema_alpha: 0.6,
            max_delta: 80,
            pointing_mode: PointingMode::CanvasGyro,
            gyro_x_axis: crate::config::GyroAxis::Y,
            gyro_y_axis: crate::config::GyroAxis::Z,
            gyro_invert_x: false,
            gyro_invert_y: false,
            gyro_gain_x: 1.0,
            gyro_gain_y: 1.0,
            gyro_skew_x_from_y: 0.0,
            gyro_skew_y_from_x: 0.0,
            roll_calibration_rad: 0.0,
            roll_calibration_valid: true,
            auto_level_alpha: 0.02,
            auto_level_gravity_tolerance: 0.18,
            one_euro_min_cutoff: 1.0,
            one_euro_beta: 0.05,
        }
    }

    fn settled_proc() -> ImuProcessor {
        let mut p = ImuProcessor::new(test_cfg());
        p.settle_counter = 0;
        p
    }

    fn identity_quat() -> [f32; 4] {
        [1.0, 0.0, 0.0, 0.0]
    }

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
        let (rolled_dx, rolled_dy) =
            rolled.process(identity_quat(), [0.0, 12.0, 40.0], [0.0, 1.0, 0.0]);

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

    #[test]
    fn canvas_gyro_recenter_uses_neutral_roll_until_recaptured() {
        let mut cfg = test_cfg();
        cfg.pointing_mode = PointingMode::CanvasGyro;
        cfg.deadzone_deg_s = 0.0;
        cfg.curve_exponent = 1.0;
        cfg.sensitivity = 1.0;
        cfg.one_euro_min_cutoff = 30.0;
        cfg.one_euro_beta = 0.0;
        cfg.roll_calibration_valid = true;
        cfg.roll_calibration_rad = std::f32::consts::FRAC_PI_2;

        let mut recentered = ImuProcessor::new(cfg.clone());
        recentered.settle_counter = 0;
        recentered.recenter();
        let recentered_delta =
            recentered.process(identity_quat(), [0.0, 12.0, 40.0], [0.0, 2.0, 0.0]);

        cfg.roll_calibration_valid = true;
        cfg.roll_calibration_rad = 0.0;
        let mut neutral = ImuProcessor::new(cfg);
        neutral.settle_counter = 0;
        let neutral_delta = neutral.process(identity_quat(), [0.0, 12.0, 40.0], [0.0, 2.0, 0.0]);

        assert_eq!(recentered_delta, neutral_delta);
    }

    #[test]
    fn pre_filter_diagnostics_clear_on_zero_output() {
        let mut cfg = test_cfg();
        cfg.pointing_mode = PointingMode::CanvasGyro;
        cfg.deadzone_deg_s = 0.0;
        cfg.curve_exponent = 1.0;
        cfg.sensitivity = 1.0;
        cfg.one_euro_min_cutoff = 30.0;
        cfg.one_euro_beta = 0.0;
        let mut p = ImuProcessor::new(cfg);
        p.settle_counter = 0;

        p.process(identity_quat(), [0.0, 50.0, 0.0], [0.0, 0.0, 1.0]);
        assert_ne!(p.diagnostics().pre_filter_x, 0.0);

        let (dx, dy) = p.process(identity_quat(), [0.0, 1000.0, 0.0], [0.0, 0.0, 1.0]);

        let diag = p.diagnostics();
        assert_eq!((dx, dy), (0, 0));
        assert_eq!(diag.pre_filter_x, 0.0);
        assert_eq!(diag.pre_filter_y, 0.0);
    }

    #[test]
    fn mapping_transform_applies_gain_and_skew() {
        let mut cfg = test_cfg();
        cfg.gyro_gain_x = 2.0;
        cfg.gyro_gain_y = 0.5;
        cfg.gyro_skew_x_from_y = -0.25;
        cfg.gyro_skew_y_from_x = 0.10;

        let (x, y) = apply_mapping_transform(10.0, 20.0, &cfg);

        assert!((x - 17.5).abs() < 1e-5);
        assert!((y - 12.0).abs() < 1e-5);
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
        cfg.pointing_mode = PointingMode::ManualGyro;

        let mut p = ImuProcessor::new(cfg);
        p.settle_counter = 0;
        let (_dx, dy) = p.process(identity_quat(), [0.0, 40.0, 0.0], [0.0, 0.0, 1.0]);

        assert!(
            dy > 0,
            "skewed Y should survive deadzone when transform runs first, got {dy}"
        );
    }

    #[test]
    fn deadzone_zero() {
        assert_eq!(apply_deadzone(5.0, 8.0), 0.0);
        assert_eq!(apply_deadzone(-5.0, 8.0), 0.0);
    }

    #[test]
    fn deadzone_outside_subtracts() {
        let r = apply_deadzone(10.0, 8.0);
        assert!((r - 2.0).abs() < 1e-4);
    }

    #[test]
    fn curve_linear_passthrough() {
        let r = apply_curve(50.0, 1.0);
        assert!((r - 50.0).abs() < 1e-3);
    }

    #[test]
    fn settling_outputs_zero() {
        let mut p = ImuProcessor::new(test_cfg());
        let (dx, dy) = p.process(identity_quat(), [0.0, 200.0, 200.0], [0.0, 0.0, 1.0]);
        assert_eq!((dx, dy), (0, 0));
    }

    #[test]
    fn spike_rejected() {
        let mut p = settled_proc();
        let (dx, dy) = p.process(identity_quat(), [0.0, 1000.0, 0.0], [0.0, 0.0, 1.0]);
        assert_eq!((dx, dy), (0, 0));
    }

    #[test]
    fn no_movement_no_output() {
        let mut p = settled_proc();
        let (dx, dy) = p.process(identity_quat(), [0.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        assert_eq!((dx, dy), (0, 0));
    }

    #[test]
    fn auto_bias_kills_constant_offset_within_two_seconds() {
        // The user's diagnostic was "non-zero gyro offset at rest". This
        // tests the auto-recalibrate loop: feed a constant +5 deg/s offset
        // on the cursor-X axis (gy at default mapping) and verify the
        // cursor stops drifting within ~2 seconds (100 frames @ 50Hz).
        let mut p = settled_proc();
        let bias_offset = 5.0;
        // Settle the bias for 100 frames of "still" with a constant offset.
        for _ in 0..100 {
            p.process(
                identity_quat(),
                [0.0, bias_offset, bias_offset],
                [0.0, 0.0, 1.0],
            );
        }
        // After convergence the bias estimate should be ~the offset.
        assert!(
            (p.bias[1] - bias_offset).abs() < 0.5,
            "bias[1] did not converge: {}",
            p.bias[1]
        );
        assert!(
            (p.bias[2] - bias_offset).abs() < 0.5,
            "bias[2] did not converge: {}",
            p.bias[2]
        );
        // And the cursor stays put under the residual.
        let (dx, dy) = p.process(
            identity_quat(),
            [0.0, bias_offset, bias_offset],
            [0.0, 0.0, 1.0],
        );
        assert_eq!((dx, dy), (0, 0));
    }

    #[test]
    fn rest_hysteresis_no_flapping_at_threshold() {
        // Once at rest, mild jitter that crosses the ENTER threshold but
        // not the EXIT threshold must not pull the cursor out of rest.
        // Without hysteresis this caused visible stutter.
        let mut p = settled_proc();
        // Park at rest with a tiny offset.
        for _ in 0..30 {
            p.process(identity_quat(), [0.0, 1.0, 1.0], [0.0, 0.0, 1.0]);
        }
        assert!(p.at_rest);
        // |gyro_corrected| = 30, which sits between ENTER (25) and EXIT
        // (35). The hysteresis must keep us at rest.
        for _ in 0..10 {
            let (dx, dy) = p.process(identity_quat(), [0.0, 30.0, 0.0], [0.0, 0.0, 1.0]);
            assert_eq!((dx, dy), (0, 0), "cursor moved during hysteresis dead-band");
        }
        assert!(p.at_rest, "lost rest state inside hysteresis band");
    }

    #[test]
    fn rest_gate_zeroes_quaternion_drift() {
        // Reproduces the user's diagnostic: gyro is below rest threshold
        // (typing-with-Myo-on-arm) but the quaternion fusion is slowly
        // drifting. Without the rest gate this leaks small non-zero deltas
        // into the cursor; with it, the cursor stays put.
        let mut cfg = test_cfg();
        cfg.pointing_mode = PointingMode::AirPointer;
        let mut p = ImuProcessor::new(cfg);
        p.settle_counter = 0;
        // Drifting quaternion: tiny yaw rotations frame-over-frame.
        for i in 0..50 {
            let theta = (i as f32) * 0.001; // 0.06°/frame yaw drift
            let s = (theta * 0.5).sin();
            let c = (theta * 0.5).cos();
            let q = [c, 0.0, 0.0, s];
            // Gyro reads ~zero (band is being held still; firmware drift).
            let (dx, dy) = p.process(q, [0.0, 0.5, 0.5], [0.0, 0.0, 1.0]);
            assert_eq!(
                (dx, dy),
                (0, 0),
                "rest gate failed at frame {i}: dx={dx} dy={dy}"
            );
        }
    }

    #[test]
    fn motion_after_rest_does_not_jump() {
        // After a rest period, the next active frame should produce a small
        // delta tied to the *new* motion only — not a saturated jump.
        let mut cfg = test_cfg();
        cfg.pointing_mode = PointingMode::AirPointer;
        let mut p = ImuProcessor::new(cfg);
        p.settle_counter = 0;
        // Drift through rest for 30 frames.
        for i in 0..30 {
            let theta = (i as f32) * 0.01;
            let s = (theta * 0.5).sin();
            let c = (theta * 0.5).cos();
            p.process([c, 0.0, 0.0, s], [0.0, 0.5, 0.5], [0.0, 0.0, 1.0]);
        }
        // Now move actively — should produce only the *new* delta, not
        // the accumulated drift.
        let theta_active = 0.30_f32; // ~17°
        let s = (theta_active * 0.5).sin();
        let c = (theta_active * 0.5).cos();
        let (dx, _) = p.process([c, 0.0, 0.0, s], [0.0, 50.0, 0.0], [0.0, 0.0, 1.0]);
        // Without the silent reference update the dx would correspond to
        // ~17° in one frame (saturating to max_delta=80). With it, dx
        // corresponds to (0.30 - 0.29) rad = 0.01 rad ≈ 0.57°/frame,
        // tiny number of pixels at sensitivity=0.08.
        assert!(
            dx.abs() < 20,
            "expected small dx after rest-resume, got {dx}"
        );
    }

    #[test]
    fn quat_to_yaw_pitch_identity() {
        let (y, p) = quat_to_yaw_pitch([1.0, 0.0, 0.0, 0.0]);
        assert!(y.abs() < 1e-5);
        assert!(p.abs() < 1e-5);
    }

    #[test]
    fn quat_yaw_90_around_z() {
        // 90° rotation around Z: w=cos(45°), z=sin(45°)
        let s = (45.0_f32.to_radians()).sin();
        let c = (45.0_f32.to_radians()).cos();
        let (yaw, pitch) = quat_to_yaw_pitch([c, 0.0, 0.0, s]);
        assert!((yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-4);
        assert!(pitch.abs() < 1e-4);
    }

    #[test]
    fn wrap_pi_handles_rollover() {
        let pi = std::f32::consts::PI;
        assert!((wrap_pi(pi + 0.1) - (-pi + 0.1)).abs() < 1e-5);
        assert!((wrap_pi(-pi - 0.1) - (pi - 0.1)).abs() < 1e-5);
        assert!(wrap_pi(0.0).abs() < 1e-5);
    }

    #[test]
    fn arm_axis_signs_right_wrist() {
        let a = ArmOrientation {
            arm: Arm::Right,
            x_direction: XDirection::TowardWrist,
        };
        assert_eq!(a.axis_signs(), (1.0, 1.0));
    }

    #[test]
    fn arm_axis_signs_left_wrist() {
        let a = ArmOrientation {
            arm: Arm::Left,
            x_direction: XDirection::TowardWrist,
        };
        assert_eq!(a.axis_signs(), (-1.0, 1.0));
    }

    #[test]
    fn arm_axis_signs_right_elbow() {
        let a = ArmOrientation {
            arm: Arm::Right,
            x_direction: XDirection::TowardElbow,
        };
        assert_eq!(a.axis_signs(), (-1.0, -1.0));
    }

    #[test]
    fn reset_invalidates_state() {
        let mut p = settled_proc();
        p.process(identity_quat(), [0.0, 50.0, 0.0], [0.0, 0.0, 1.0]);
        p.reset();
        assert_eq!(p.settle_counter, SETTLE_FRAMES);
        assert!(p.last_yaw.is_none());
    }

    #[test]
    fn recenter_clears_quaternion_reference() {
        let mut p = settled_proc();
        let mut cfg = test_cfg();
        cfg.pointing_mode = PointingMode::AirPointer;
        p.set_config(cfg);
        p.process(identity_quat(), [0.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        assert!(p.last_yaw.is_some());
        p.recenter();
        assert!(p.last_yaw.is_none());
    }
}
