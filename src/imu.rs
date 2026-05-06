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
use crate::protocol::{Arm, XDirection};

const SETTLE_FRAMES: u32 = 25;
const SPIKE_THRESHOLD: f32 = 600.0;
/// IMU rate is nominally 50 Hz; we use this for the 1€ filter dt fallback.
const NOMINAL_DT: f32 = 1.0 / 50.0;
/// Number of consecutive low-motion frames required to consider the arm
/// "at rest" for recenter purposes. ~600 ms.
const REST_FRAMES_FOR_RECENTER: u32 = 30;
/// Max |gyro| (deg/s) considered "still" for recenter.
const REST_GYRO_THRESHOLD: f32 = 12.0;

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

pub struct ImuProcessor {
    cfg: ImuConfig,
    arm: ArmOrientation,
    settle_counter: u32,

    // Gyro-mode state -------------------------------------------------------
    /// Slow-drifting bias estimate (deg/s) on the two relevant gyro axes.
    bias_x: f32,
    bias_y: f32,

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
        Self {
            cfg,
            arm: ArmOrientation::default(),
            settle_counter: SETTLE_FRAMES,
            bias_x: 0.0,
            bias_y: 0.0,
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
    }

    pub fn set_arm(&mut self, arm: ArmOrientation) {
        self.arm = arm;
    }

    /// Last cursor delta in pixels (for UI telemetry).
    pub fn last_delta(&self) -> (i32, i32) {
        (self.last_dx_pixels, self.last_dy_pixels)
    }

    /// Process one IMU frame. Returns (dx, dy) pixel deltas.
    pub fn process(&mut self, orientation: [f32; 4], gyroscope: [f32; 3]) -> (i32, i32) {
        let xi = self.cfg.gyro_x_axis.index();
        let yi = self.cfg.gyro_y_axis.index();

        if self.settle_counter > 0 {
            self.settle_counter -= 1;
            self.update_bias(gyroscope[xi], gyroscope[yi]);
            self.last_dx_pixels = 0;
            self.last_dy_pixels = 0;
            return (0, 0);
        }

        // Spike rejection — same magnitude guard for both modes.
        let mag = (gyroscope[0].powi(2) + gyroscope[1].powi(2) + gyroscope[2].powi(2)).sqrt();
        if mag > SPIKE_THRESHOLD {
            tracing::debug!("Spike rejected: |gyro|={mag:.0} deg/s");
            self.last_dx_pixels = 0;
            self.last_dy_pixels = 0;
            return (0, 0);
        }

        // Rest detection — when the arm is genuinely still, output zero and
        // re-anchor the quaternion reference. Without this gate the firmware's
        // Madgwick fusion (especially when imu_calibrated:0) leaks slow yaw
        // drift into the cursor as a stream of small non-zero deltas.
        let is_resting = mag < REST_GYRO_THRESHOLD;
        if is_resting {
            self.rest_counter = self.rest_counter.saturating_add(1);
            if self.rest_counter == REST_FRAMES_FOR_RECENTER {
                tracing::debug!("Auto-recenter: arm at rest");
                self.last_yaw = None;
                self.last_pitch = None;
            }
            self.update_bias(gyroscope[xi], gyroscope[yi]);
            // Hard zero the cursor at rest — silently update the quaternion
            // reference so we don't emit a jump when motion resumes.
            if let PointingMode::Quaternion = self.cfg.pointing_mode {
                let (yaw, pitch) = quat_to_yaw_pitch(orientation);
                self.last_yaw = Some(yaw);
                self.last_pitch = Some(pitch);
            }
            self.last_dx_pixels = 0;
            self.last_dy_pixels = 0;
            return (0, 0);
        } else {
            self.rest_counter = 0;
        }

        // Compute the canonical-frame raw axis values.
        let (raw_x, raw_y) = match self.cfg.pointing_mode {
            PointingMode::Quaternion => self.quaternion_axes(orientation),
            PointingMode::Gyro => self.gyro_axes(gyroscope),
        };

        // Apply arm-aware sign flips.
        let (sx, sy) = self.arm.axis_signs();
        let raw_x = raw_x * sx;
        let raw_y = raw_y * sy;

        // Deadzone in the same units as the input. Quaternion mode is in
        // deg-equivalent units (we converted yaw/pitch deltas back to a
        // "synthetic deg/s" scale) so the same deadzone config works.
        let dz_x = apply_deadzone(raw_x, self.cfg.deadzone_deg_s);
        let dz_y = apply_deadzone(raw_y, self.cfg.deadzone_deg_s);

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

    /// Gyro-mode: pull configurable axes out of the raw gyro vector with
    /// bias removal and optional manual sign flips. Defaults of (Y, Z) match
    /// the canonical right-arm-USB-toward-wrist mapping but the user can
    /// remap any axis to either cursor direction via config / GUI / TUI.
    fn gyro_axes(&mut self, gyro: [f32; 3]) -> (f32, f32) {
        let xi = self.cfg.gyro_x_axis.index();
        let yi = self.cfg.gyro_y_axis.index();
        let mut x = gyro[xi] - self.bias_x;
        let mut y = gyro[yi] - self.bias_y;
        // Run bias-tracking off the raw axes to keep behaviour identical
        // to the previous (gy, gz)-only implementation when defaults are used.
        if x.abs() < self.cfg.deadzone_deg_s * 2.0 && y.abs() < self.cfg.deadzone_deg_s * 2.0 {
            self.update_bias(gyro[xi], gyro[yi]);
        }
        if self.cfg.gyro_invert_x {
            x = -x;
        }
        if self.cfg.gyro_invert_y {
            y = -y;
        }
        (x, y)
    }

    /// Reset on connect/sync. Restarts settling, clears smoothing state, and
    /// invalidates the quaternion reference so the next frame becomes the new
    /// anchor (no jolt).
    pub fn reset(&mut self) {
        self.settle_counter = SETTLE_FRAMES;
        self.last_yaw = None;
        self.last_pitch = None;
        self.rest_counter = 0;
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
    }

    fn update_bias(&mut self, gy: f32, gz: f32) {
        const BIAS_ALPHA: f32 = 0.02;
        self.bias_x = BIAS_ALPHA * gy + (1.0 - BIAS_ALPHA) * self.bias_x;
        self.bias_y = BIAS_ALPHA * gz + (1.0 - BIAS_ALPHA) * self.bias_y;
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
            pointing_mode: PointingMode::Gyro,
            gyro_x_axis: crate::config::GyroAxis::Y,
            gyro_y_axis: crate::config::GyroAxis::Z,
            gyro_invert_x: false,
            gyro_invert_y: false,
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
        let (dx, dy) = p.process(identity_quat(), [0.0, 200.0, 200.0]);
        assert_eq!((dx, dy), (0, 0));
    }

    #[test]
    fn spike_rejected() {
        let mut p = settled_proc();
        let (dx, dy) = p.process(identity_quat(), [0.0, 1000.0, 0.0]);
        assert_eq!((dx, dy), (0, 0));
    }

    #[test]
    fn no_movement_no_output() {
        let mut p = settled_proc();
        let (dx, dy) = p.process(identity_quat(), [0.0, 0.0, 0.0]);
        assert_eq!((dx, dy), (0, 0));
    }

    #[test]
    fn rest_gate_zeroes_quaternion_drift() {
        // Reproduces the user's diagnostic: gyro is below rest threshold
        // (typing-with-Myo-on-arm) but the quaternion fusion is slowly
        // drifting. Without the rest gate this leaks small non-zero deltas
        // into the cursor; with it, the cursor stays put.
        let mut cfg = test_cfg();
        cfg.pointing_mode = PointingMode::Quaternion;
        let mut p = ImuProcessor::new(cfg);
        p.settle_counter = 0;
        // Drifting quaternion: tiny yaw rotations frame-over-frame.
        for i in 0..50 {
            let theta = (i as f32) * 0.001; // 0.06°/frame yaw drift
            let s = (theta * 0.5).sin();
            let c = (theta * 0.5).cos();
            let q = [c, 0.0, 0.0, s];
            // Gyro reads ~zero (band is being held still; firmware drift).
            let (dx, dy) = p.process(q, [0.0, 0.5, 0.5]);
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
        cfg.pointing_mode = PointingMode::Quaternion;
        let mut p = ImuProcessor::new(cfg);
        p.settle_counter = 0;
        // Drift through rest for 30 frames.
        for i in 0..30 {
            let theta = (i as f32) * 0.01;
            let s = (theta * 0.5).sin();
            let c = (theta * 0.5).cos();
            p.process([c, 0.0, 0.0, s], [0.0, 0.5, 0.5]);
        }
        // Now move actively — should produce only the *new* delta, not
        // the accumulated drift.
        let theta_active = 0.30_f32; // ~17°
        let s = (theta_active * 0.5).sin();
        let c = (theta_active * 0.5).cos();
        let (dx, _) = p.process([c, 0.0, 0.0, s], [0.0, 50.0, 0.0]);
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
        p.process(identity_quat(), [0.0, 50.0, 0.0]);
        p.reset();
        assert_eq!(p.settle_counter, SETTLE_FRAMES);
        assert!(p.last_yaw.is_none());
    }

    #[test]
    fn recenter_clears_quaternion_reference() {
        let mut p = settled_proc();
        let mut cfg = test_cfg();
        cfg.pointing_mode = PointingMode::Quaternion;
        p.set_config(cfg);
        p.process(identity_quat(), [0.0, 0.0, 0.0]);
        assert!(p.last_yaw.is_some());
        p.recenter();
        assert!(p.last_yaw.is_none());
    }
}
