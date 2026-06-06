#[derive(Debug, Clone)]
pub struct NumericControl {
    pub label: &'static str,
    pub value: f32,
    pub min: f32,
    pub max: f32,
    pub step: f32,
}

impl NumericControl {
    pub fn new(label: &'static str, value: f32, min: f32, max: f32, step: f32) -> Self {
        Self {
            label,
            value,
            min,
            max,
            step,
        }
    }

    pub fn press_without_drag(&self) -> f32 {
        self.value.clamp(self.min, self.max)
    }

    pub fn clamped_drag(&self, value: f32) -> f32 {
        value.clamp(self.min, self.max)
    }

    pub fn step_down(&self, value: f32) -> f32 {
        snap_to_step(value - self.step, self.min, self.max, self.step)
    }

    pub fn step_up(&self, value: f32) -> f32 {
        snap_to_step(value + self.step, self.min, self.max, self.step)
    }
}

pub fn snap_to_step(value: f32, min: f32, max: f32, step: f32) -> f32 {
    if step <= 0.0 {
        return value.clamp(min, max);
    }
    let snapped = ((value - min) / step).round() * step + min;
    let precision = step_precision(step);
    round_to_precision(snapped.clamp(min, max), precision)
}

fn step_precision(step: f32) -> i32 {
    let mut precision = 0;
    let mut scaled = step.abs();
    while precision < 6 && (scaled - scaled.round()).abs() > f32::EPSILON {
        scaled *= 10.0;
        precision += 1;
    }
    precision
}

fn round_to_precision(value: f32, precision: i32) -> f32 {
    let scale = 10_f32.powi(precision);
    (value * scale).round() / scale
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slider_press_keeps_existing_value_inside_range() {
        let control = NumericControl::new("Speed", 0.18, 0.02, 0.60, 0.01);
        assert_eq!(control.press_without_drag(), 0.18);
    }

    #[test]
    fn slider_drag_clamps_without_snapping_to_zero() {
        let control = NumericControl::new("Deadzone", 25.0, 0.0, 80.0, 0.5);
        assert_eq!(control.clamped_drag(-100.0), 0.0);
        assert_eq!(control.clamped_drag(31.25), 31.25);
        assert_eq!(control.clamped_drag(100.0), 80.0);
    }

    #[test]
    fn fine_step_uses_declared_increment_and_bounds() {
        let control = NumericControl::new("Smoothness", 0.4, 0.05, 3.0, 0.05);
        assert_eq!(control.step_down(0.06), 0.05);
        assert_eq!(control.step_up(2.98), 3.0);
        assert_eq!(control.step_up(0.40), 0.45);
    }
}
