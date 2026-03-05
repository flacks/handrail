/// IMU data processing: gyroscope → cursor delta with smoothing.
///
/// The Myo reports a unit quaternion + raw gyroscope at 50 Hz.
/// We use the gyroscope directly (angular velocity in deg/s) rather than
/// differencing quaternions — it's simpler and works well for mouse control.
///
/// Pipeline per frame:
///   1. Extract gy (→ cursor X) and gz (→ cursor Y) from gyroscope
///   2. Apply deadzone (zero out small movements from arm tremor)
///   3. Apply velocity curve (slight acceleration for fast movements)
///   4. Apply EMA smoothing (reduce jitter from rough movement)
///   5. Scale to pixel delta and clamp
use crate::config::ImuConfig;

/// Processes raw gyroscope data into cursor pixel deltas.
pub struct ImuProcessor {
    cfg: ImuConfig,
    /// EMA state for X axis (wrist left/right = gyro Y)
    ema_x: f32,
    /// EMA state for Y axis (wrist up/down = gyro Z)
    ema_y: f32,
    /// Whether we have a valid EMA seed (false until first frame)
    initialized: bool,
}

impl ImuProcessor {
    pub fn new(cfg: ImuConfig) -> Self {
        Self {
            cfg,
            ema_x: 0.0,
            ema_y: 0.0,
            initialized: false,
        }
    }

    /// Update config at runtime (e.g. after config file reload).
    pub fn set_config(&mut self, cfg: ImuConfig) {
        self.cfg = cfg;
    }

    /// Process one IMU frame. Returns (dx, dy) pixel deltas for the cursor.
    ///
    /// `gyroscope` is [gx, gy, gz] in deg/s from `ImuData::gyroscope`.
    ///
    /// Gyro axis mapping:
    ///   gy → cursor X (wrist pronation/supination = left/right)
    ///   gz → cursor Y (wrist flexion/extension = up/down)
    ///   gx → unused (forearm rotation around its own axis = roll)
    pub fn process(&mut self, gyroscope: [f32; 3]) -> (i32, i32) {
        let gy = gyroscope[1]; // horizontal wrist motion → cursor X
        let gz = gyroscope[2]; // vertical wrist motion → cursor Y

        // 1. Apply deadzone
        let raw_x = apply_deadzone(gy, self.cfg.deadzone_deg_s);
        let raw_y = apply_deadzone(gz, self.cfg.deadzone_deg_s);

        // 2. Apply velocity curve
        let curved_x = apply_curve(raw_x, self.cfg.curve_exponent);
        let curved_y = apply_curve(raw_y, self.cfg.curve_exponent);

        // 3. EMA smoothing
        let alpha = self.cfg.ema_alpha;
        if self.initialized {
            self.ema_x = alpha * curved_x + (1.0 - alpha) * self.ema_x;
            self.ema_y = alpha * curved_y + (1.0 - alpha) * self.ema_y;
        } else {
            // Seed the EMA with the first frame to avoid startup lag
            self.ema_x = curved_x;
            self.ema_y = curved_y;
            self.initialized = true;
        }

        // 4. Scale to pixel delta and clamp
        let dx = scale_and_clamp(self.ema_x, self.cfg.sensitivity, self.cfg.max_delta);
        let dy = scale_and_clamp(self.ema_y, self.cfg.sensitivity, self.cfg.max_delta);

        (dx, dy)
    }

    /// Reset the EMA state (e.g. when entering mouse mode after a pause).
    pub fn reset(&mut self) {
        self.ema_x = 0.0;
        self.ema_y = 0.0;
        self.initialized = false;
    }
}

/// Apply a symmetric deadzone. Values within [-deadzone, +deadzone] are zeroed.
/// Values outside are shifted toward zero by the deadzone amount.
fn apply_deadzone(value: f32, deadzone: f32) -> f32 {
    if value.abs() < deadzone {
        0.0
    } else {
        value.signum() * (value.abs() - deadzone)
    }
}

/// Apply a power-law velocity curve.
/// exponent = 1.0 → linear (no acceleration)
/// exponent > 1.0 → small moves stay small, fast moves get amplified
fn apply_curve(value: f32, exponent: f32) -> f32 {
    if value == 0.0 {
        return 0.0;
    }
    // f(x) = sign(x) * |x|^exponent
    // To keep the output in a reasonable range, we normalize by a reference speed.
    // Reference: 100 deg/s (a brisk wrist movement) → gives nice round numbers.
    const REFERENCE_SPEED: f32 = 100.0;
    let normalized = value / REFERENCE_SPEED;
    value.signum() * normalized.abs().powf(exponent) * REFERENCE_SPEED
}

/// Scale the smoothed value to pixels and clamp to max_delta.
fn scale_and_clamp(value: f32, sensitivity: f32, max_delta: i32) -> i32 {
    let pixels = value * sensitivity;
    pixels.round().clamp(-(max_delta as f32), max_delta as f32) as i32
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ImuConfig;

    fn default_config() -> ImuConfig {
        ImuConfig::default()
    }

    #[test]
    fn test_deadzone_zero() {
        // Values inside deadzone → zero
        assert_eq!(apply_deadzone(5.0, 8.0), 0.0);
        assert_eq!(apply_deadzone(-5.0, 8.0), 0.0);
        assert_eq!(apply_deadzone(0.0, 8.0), 0.0);
    }

    #[test]
    fn test_deadzone_outside() {
        // Values outside deadzone → shifted
        let result = apply_deadzone(10.0, 8.0);
        assert!((result - 2.0).abs() < 0.001);
        let result = apply_deadzone(-10.0, 8.0);
        assert!((result + 2.0).abs() < 0.001);
    }

    #[test]
    fn test_curve_linear() {
        // exponent = 1.0 → linear, no change
        let result = apply_curve(50.0, 1.0);
        assert!((result - 50.0).abs() < 0.001);
    }

    #[test]
    fn test_curve_signs_preserved() {
        // Positive and negative inputs → same-sign outputs
        let pos = apply_curve(30.0, 1.2);
        let neg = apply_curve(-30.0, 1.2);
        assert!(pos > 0.0);
        assert!(neg < 0.0);
        assert!((pos + neg).abs() < 0.001); // symmetric
    }

    #[test]
    fn test_no_movement_no_output() {
        let mut proc = ImuProcessor::new(default_config());
        // All zeros → no cursor movement
        let (dx, dy) = proc.process([0.0, 0.0, 0.0]);
        assert_eq!(dx, 0);
        assert_eq!(dy, 0);
    }

    #[test]
    fn test_within_deadzone_no_output() {
        let mut proc = ImuProcessor::new(default_config());
        // Default deadzone is 8.0 deg/s; 5 deg/s should produce no output
        let (dx, dy) = proc.process([0.0, 5.0, 5.0]);
        assert_eq!(dx, 0);
        assert_eq!(dy, 0);
    }

    #[test]
    fn test_large_movement_clamped() {
        let cfg = ImuConfig {
            sensitivity: 1.0,
            deadzone_deg_s: 0.0,
            curve_exponent: 1.0,
            ema_alpha: 1.0,
            max_delta: 10,
        };
        let mut proc = ImuProcessor::new(cfg);
        // 1000 deg/s * 1.0 sensitivity = 1000 pixels → clamped to max_delta=10
        let (dx, _) = proc.process([0.0, 1000.0, 0.0]);
        assert_eq!(dx, 10);
    }

    #[test]
    fn test_reset_clears_ema() {
        let mut proc = ImuProcessor::new(default_config());
        // Seed with some motion
        proc.process([0.0, 100.0, 100.0]);
        proc.reset();
        // After reset, initialized=false; first frame sets EMA to current value
        assert!(!proc.initialized);
    }
}
