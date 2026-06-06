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
    if !tolerance.is_finite() {
        return None;
    }

    let tolerance = tolerance.max(1e-5);
    let error = (mag - 1.0).abs();
    if error > tolerance {
        return None;
    }

    let vector = [accel[0] / mag, accel[1] / mag, accel[2] / mag];
    let roll_rad = roll_from_gravity_vector(vector);
    let confidence = (1.0 - error / tolerance).clamp(0.0, 1.0);

    Some(GravityEstimate {
        vector,
        roll_rad,
        confidence,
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
    current + shortest_angle_delta(current, target) * alpha.clamp(0.0, 1.0)
}

fn shortest_angle_delta(current: f32, target: f32) -> f32 {
    let two_pi = std::f32::consts::TAU;
    (target - current + std::f32::consts::PI).rem_euclid(two_pi) - std::f32::consts::PI
}

fn magnitude(vector: [f32; 3]) -> f32 {
    (vector[0] * vector[0] + vector[1] * vector[1] + vector[2] * vector[2]).sqrt()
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
    fn gravity_estimate_rejects_non_finite_tolerance() {
        assert!(estimate_gravity([0.0, 0.0, 1.0], f32::INFINITY).is_none());
        assert!(estimate_gravity([0.0, 0.0, 1000.0], f32::INFINITY).is_none());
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

        assert!(
            blended.abs() > 3.0,
            "expected blend near pi boundary, got {blended}"
        );
    }
}
