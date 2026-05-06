/// Casiez "1€ filter" — adaptive low-pass for pointing input.
///
/// Reference: Casiez, Roussel, Vogel — CHI 2012. https://gery.casiez.net/1euro/
///
/// Cutoff frequency adapts to signal speed: jitter is killed when the signal
/// is slow (cursor at rest), and lag is minimized when it moves fast. Two
/// tunables — `min_cutoff` (Hz, the cutoff applied at rest) and `beta` (how
/// aggressively cutoff rises with speed). The d_cutoff filter on the
/// derivative defaults to 1 Hz; we expose it for completeness.
use std::f32::consts::PI;

#[derive(Debug, Clone, Copy)]
pub struct OneEuroParams {
    pub min_cutoff: f32,
    pub beta: f32,
    pub d_cutoff: f32,
}

impl Default for OneEuroParams {
    fn default() -> Self {
        // Tuned for 50 Hz Myo IMU + cursor pointing. Bias toward low jitter at
        // rest; beta lifts the cutoff sharply once the wrist is actually moving.
        Self {
            min_cutoff: 1.0,
            beta: 0.05,
            d_cutoff: 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct OneEuroFilter {
    params: OneEuroParams,
    /// Sample rate in Hz. The classic 1€ formulation uses dt directly; we
    /// store the inverse so callers can reuse the same filter for variable-
    /// rate streams (the IMU is nominally 50 Hz but BLE jitter is real).
    last_x: Option<f32>,
    last_dx: f32,
}

impl OneEuroFilter {
    pub fn new(params: OneEuroParams) -> Self {
        Self {
            params,
            last_x: None,
            last_dx: 0.0,
        }
    }

    pub fn set_params(&mut self, params: OneEuroParams) {
        self.params = params;
    }

    pub fn reset(&mut self) {
        self.last_x = None;
        self.last_dx = 0.0;
    }

    /// Filter one sample. `dt` is the time since the last sample, in seconds.
    pub fn filter(&mut self, x: f32, dt: f32) -> f32 {
        let dt = dt.max(1e-6);
        let prev_x = match self.last_x {
            Some(v) => v,
            None => {
                self.last_x = Some(x);
                return x;
            }
        };

        // Estimate derivative and low-pass it at d_cutoff to get a clean speed.
        let dx = (x - prev_x) / dt;
        let a_d = smoothing_alpha(self.params.d_cutoff, dt);
        let dx_hat = a_d * dx + (1.0 - a_d) * self.last_dx;
        self.last_dx = dx_hat;

        // Adaptive cutoff = min_cutoff + beta * |dx_hat|. Faster movement →
        // higher cutoff → less smoothing → less lag.
        let cutoff = self.params.min_cutoff + self.params.beta * dx_hat.abs();
        let a = smoothing_alpha(cutoff, dt);

        let x_hat = a * x + (1.0 - a) * prev_x;
        self.last_x = Some(x_hat);
        x_hat
    }
}

/// Convert a cutoff frequency (Hz) and a sample interval (s) into the
/// exponential smoothing factor for a first-order low-pass filter.
fn smoothing_alpha(cutoff: f32, dt: f32) -> f32 {
    let tau = 1.0 / (2.0 * PI * cutoff);
    1.0 / (1.0 + tau / dt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_sample_passes_through() {
        let mut f = OneEuroFilter::new(OneEuroParams::default());
        assert_eq!(f.filter(42.0, 0.02), 42.0);
    }

    #[test]
    fn steady_signal_converges() {
        let mut f = OneEuroFilter::new(OneEuroParams::default());
        for _ in 0..200 {
            f.filter(10.0, 0.02);
        }
        let out = f.filter(10.0, 0.02);
        assert!((out - 10.0).abs() < 0.01);
    }

    #[test]
    fn jitter_at_rest_is_attenuated() {
        // 25 Hz alternating noise (mean 0) at 50 Hz sample rate. After the
        // pass-through first sample warms up, the steady-state output should
        // be heavily attenuated.
        let mut f = OneEuroFilter::new(OneEuroParams::default());
        for i in 0..20 {
            let noise = if i % 2 == 0 { 1.0 } else { -1.0 };
            f.filter(noise, 0.02);
        }
        let mut peak = 0.0f32;
        for i in 0..200 {
            let noise = if i % 2 == 0 { 1.0 } else { -1.0 };
            let y = f.filter(noise, 0.02);
            peak = peak.max(y.abs());
        }
        assert!(peak < 0.4, "peak {peak} not attenuated enough");
    }

    #[test]
    fn fast_ramp_tracks_with_low_lag() {
        // Linear ramp at 100 units/s → adaptive cutoff should rise and the
        // filter should track within a small lag.
        let mut f = OneEuroFilter::new(OneEuroParams::default());
        let mut x = 0.0;
        let mut last_out = 0.0;
        for _ in 0..50 {
            x += 2.0; // 100 units/s at 50 Hz
            last_out = f.filter(x, 0.02);
        }
        // After 1s, the input is at 100. Output should be within 5 units.
        assert!(
            (last_out - 100.0).abs() < 5.0,
            "lag too high: out={last_out}"
        );
    }

    #[test]
    fn reset_clears_state() {
        let mut f = OneEuroFilter::new(OneEuroParams::default());
        for _ in 0..50 {
            f.filter(10.0, 0.02);
        }
        f.reset();
        // After reset, the next sample should pass through verbatim.
        assert_eq!(f.filter(99.0, 0.02), 99.0);
    }
}
