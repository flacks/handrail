//! Relative motion in a 1000 × 600 reference space. X and Y follow the
//! camera image. Control maps them to screen directions. Z does not steer.
use crate::hand::PartialView;
use handrail::filters::{OneEuroFilter, OneEuroParams};

type Palm = [[f32; 2]; 5];

pub fn palm(joints: &[[f32; 3]; 21]) -> [[f32; 3]; 5] {
    [0, 5, 9, 13, 17].map(|i| joints[i])
}

#[derive(Default)]
pub struct Motion {
    track: Option<Track>,
}

struct Track {
    at: u64,
    origin: Palm,
    last_full: Palm,
    full_offset: [f32; 2],
    raw: [f32; 2],
    velocity: [f32; 2],
    emitted: [f32; 2],
    filters: [OneEuroFilter; 2],
}

impl Track {
    fn new(at: u64, origin: Palm) -> Self {
        let mut filter = OneEuroFilter::new(OneEuroParams {
            min_cutoff: 0.9,
            beta: 0.045,
            d_cutoff: 1.5,
        });
        // The first palm defines zero on both axes.
        filter.filter(0., 0.02);
        Self {
            at,
            origin,
            last_full: origin,
            full_offset: [0.; 2],
            raw: [0.; 2],
            velocity: [0.; 2],
            emitted: [0.; 2],
            filters: [filter; 2],
        }
    }

    fn offset(&self, palm: &Palm) -> [f32; 2] {
        // Median displacement from a fixed reference avoids integrating
        // noisy frame-to-frame deltas and tolerates two bad landmarks.
        [0, 1].map(|axis| {
            let mut delta = [0, 1, 2, 3, 4].map(|i| palm[i][axis] - self.origin[i][axis]);
            delta.sort_unstable_by(f32::total_cmp);
            delta[2]
        })
    }

    fn knuckle_offset(&self, points: &[[f32; 3]; 4]) -> [f32; 2] {
        // Rotation since acquisition can separate the four- and five-point
        // medians. Keep the last full offset and measure only the subsequent
        // knuckle travel. Partial frames never advance this reference.
        [0, 1].map(|axis| {
            let mut delta = [0, 1, 2, 3].map(|i| points[i][axis] - self.last_full[i + 1][axis]);
            delta.sort_unstable_by(f32::total_cmp);
            self.full_offset[axis] + (delta[1] + delta[2]) * 0.5
        })
    }

    fn advance(
        &mut self,
        ms: u64,
        offset: [f32; 2],
        pointer_axes: Option<[f32; 2]>,
    ) -> Option<[f32; 2]> {
        const DEADBAND_MM: f32 = 1.2;
        let elapsed = ms.saturating_sub(self.at);
        let step = (offset[0] - self.raw[0]).hypot(offset[1] - self.raw[1]);
        // Allow 1 m/s plus measurement noise. A rejected step needs a new
        // full-hand reference so the return stroke cannot move the pointer.
        if !(1..=100).contains(&elapsed)
            || !step.is_finite()
            || step > (elapsed as f32 + 6.).min(45.)
        {
            return None;
        }
        let dt = elapsed as f32 / 1000.;
        self.at = ms;
        let raw_step = [0, 1].map(|i| offset[i] - self.raw[i]);
        self.raw = offset;
        let [x, y] = [0, 1].map(|i| self.filters[i].filter(offset[i], dt) - self.emitted[i]);
        let distance = x.hypot(y);
        if distance <= DEADBAND_MM {
            self.velocity = [0.; 2];
            return Some([0.; 2]);
        }
        // Only consume travel outside the deadband. A slow movement of
        // many sub-millimetre steps can still cross it.
        let gain = 1. - DEADBAND_MM / distance;
        let [mx, my] = [x * gain, y * gain];
        self.emitted[0] += mx;
        self.emitted[1] += my;

        // Only sustained motion in the same direction gets extra reach.
        // A single jump, a reversal, and precise corrections stay linear.
        let [sx, sy] = match pointer_axes {
            None => [1., 1.], // scrolling
            Some(axes) => {
                // The filter can keep moving after the palm stops.
                let along = |[vx, vy]: [f32; 2]| (vx * x + vy * y) / distance;
                let previous = along(self.velocity);
                let current = along(raw_step).clamp(0., distance - DEADBAND_MM) / dt;
                self.velocity = [x, y].map(|component| component / distance * current);
                let speed = previous.min(current);
                let t = ((speed - 125.) / 100.).clamp(0., 1.);
                let boost = 1. + 1.2 * t * t * (3. - 2. * t);
                axes.map(|axis| axis * boost)
            }
        };
        let dx = mx * (1000. / 160.) * sx;
        let dy = my * (600. / 110.) * sy;
        // Discard excess travel instead of queuing a jump after the hand stops.
        let limit = (3500. * dt).min(100.);
        let scale = (limit / dx.hypot(dy)).min(1.);
        Some([dx * scale, dy * scale])
    }
}

impl Motion {
    /// Call on every loss, ownership change, or transition into a new mode.
    pub fn reset(&mut self) {
        self.track = None;
    }

    /// Linear motion for the scroll wheel, independent of pointer acceleration.
    pub fn step(&mut self, ms: u64, joints: &[[f32; 3]; 21]) -> [f32; 2] {
        self.translate(ms, palm(joints), None)
    }

    pub fn pointer_step(&mut self, ms: u64, points: [[f32; 3]; 5], axes: [f32; 2]) -> [f32; 2] {
        self.translate(ms, points, Some(axes))
    }

    /// Partial measurements may only continue an existing reference. None
    /// tells the controller to discard the reference and fractional travel.
    pub fn partial_step(
        &mut self,
        ms: u64,
        view: &PartialView,
        axes: [f32; 2],
    ) -> Option<[f32; 2]> {
        let track = self.track.as_mut()?;
        let offset = match view {
            PartialView::Palm { points, open: true } => {
                track.offset(&points.map(|[x, y, _]| [x, y]))
            }
            PartialView::Knuckles(points) => track.knuckle_offset(points),
            PartialView::Palm { open: false, .. } => return None,
        };
        track.advance(ms, offset, Some(axes))
    }

    /// Supply only verified joints in millimetres with their capture time.
    fn translate(
        &mut self,
        ms: u64,
        points: [[f32; 3]; 5],
        pointer_axes: Option<[f32; 2]>,
    ) -> [f32; 2] {
        let palm = points.map(|[x, y, _]| [x, y]);
        if !palm.iter().flatten().all(|x| x.is_finite()) {
            self.reset();
            return [0.; 2];
        }
        let Some(track) = &mut self.track else {
            self.track = Some(Track::new(ms, palm));
            return [0.; 2];
        };
        if ms <= track.at {
            return [0.; 2];
        }
        let elapsed = ms - track.at;
        if elapsed > 100 {
            *track = Track::new(ms, palm);
            return [0.; 2];
        }
        let offset = track.offset(&palm);
        let Some(delta) = track.advance(ms, offset, pointer_axes) else {
            self.reset();
            return [0.; 2];
        };
        track.last_full = palm;
        track.full_offset = offset;
        delta
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hand(x: f32, y: f32) -> [[f32; 3]; 21] {
        let mut joints = [[x, y, 240.]; 21];
        joints[0][1] += 48.;
        for (i, dx, dy) in [
            (5, -29., -16.),
            (9, -8., -25.),
            (13, 9., -20.),
            (17, 28., -10.),
        ] {
            joints[i] = [x + dx, y + dy, 240.];
        }
        joints
    }

    #[test]
    fn losing_the_wrist_after_a_rotation_does_not_move_a_stationary_pointer() {
        let mut motion = Motion::default();
        let axes = [-0.7, 0.7];
        let initial = [
            [0., 60., 240.],
            [-30., 0., 240.],
            [-10., 0., 240.],
            [10., 0., 240.],
            [30., 0., 240.],
        ];
        motion.pointer_step(0, initial, axes);
        // Rotation shifts the five-point median by -5 mm on Y, while the
        // four knuckles remain centred. Let the filter settle before loss.
        let (s, c) = 30_f32.to_radians().sin_cos();
        let rotated = initial.map(|[x, y, z]| [c * x - s * y, s * x + c * y, z]);
        for i in 1..=100 {
            motion.pointer_step(i * 40, rotated, axes);
        }
        let view = PartialView::Knuckles([1, 2, 3, 4].map(|i| rotated[i]));
        for t in [4040, 4080] {
            let [dx, dy] = motion.partial_step(t, &view, axes).unwrap();
            assert!(dx.hypot(dy) < 0.001, "drift at {t} ms: {dx}, {dy}");
        }
        let [dx, dy] = motion.pointer_step(4120, rotated, axes);
        assert!(dx.hypot(dy) < 0.001, "drift on return: {dx}, {dy}");
    }

    #[test]
    fn missing_wrist_preserves_knuckle_correspondence_and_filter_history() {
        let mut reference = Motion::default();
        let mut subject = Motion::default();
        let axes = [-0.7, 0.7];
        for ms in [0, 35, 70, 105, 140] {
            let sample = hand(ms as f32 * 0.15, ms as f32 * -0.08);
            let expected = reference.pointer_step(ms, palm(&sample), axes);
            let actual = if matches!(ms, 70 | 105) {
                let points = [5, 9, 13, 17].map(|i| sample[i]);
                subject
                    .partial_step(ms, &PartialView::Knuckles(points), axes)
                    .unwrap()
            } else {
                subject.pointer_step(ms, palm(&sample), axes)
            };
            for i in 0..2 {
                assert!(
                    (actual[i] - expected[i]).abs() < 0.001,
                    "axis {i} at {ms} ms"
                );
            }
        }
    }

    #[test]
    fn boost_needs_two_aligned_steps_and_stops_at_a_reversal_or_reset() {
        let mut pointer = Motion::default();
        let mut linear = Motion::default();
        for (ms, x, boosted) in [
            (0, 0., false),
            (35, 12., false),
            (70, 24., true),
            (105, 10., false),
            (140, -2., false), // filtered speed is still low after the reversal
            (175, -14., true),
            (210, -26., false),
            (245, -38., false),
        ] {
            if ms == 210 {
                pointer.reset();
                linear.reset();
            }
            let plain = linear.step(ms, &hand(x, 0.));
            let actual = pointer.pointer_step(ms, palm(&hand(x, 0.)), [1., 1.]);
            if boosted {
                assert!(actual[0].abs() > plain[0].abs(), "at {ms}");
            } else {
                assert_eq!(actual, plain, "at {ms}");
            }
        }
    }

    #[test]
    fn a_stop_cannot_prime_acceleration_for_the_next_correction() {
        let mut pointer = Motion::default();
        let mut linear = Motion::default();
        for (ms, x) in [(0, 0.), (20, 20.), (40, 20.), (60, 24.)] {
            assert_eq!(
                pointer.pointer_step(ms, palm(&hand(x, 0.)), [1., 1.]),
                linear.step(ms, &hand(x, 0.)),
                "at {ms}"
            );
        }
    }

    #[test]
    fn even_maximum_gain_respects_limits_and_does_not_coast() {
        let mut pointer = Motion::default();
        let mut linear = Motion::default();
        let mut residual = 0.;
        for i in 0..=100 {
            let ms = i * 20;
            let x = i.min(10) as f32 * 10.;
            let [dx, dy] = pointer.pointer_step(ms, palm(&hand(x, x)), [-2., 2.]);
            assert!(dx.hypot(dy) <= 70.01);
            let [lx, ly] = linear.step(ms, &hand(x, x));
            if i > 10 {
                // Smoothing can settle, but must not get a speed boost.
                assert_eq!([dx, dy], [-2. * lx, 2. * ly]);
            }
            if i > 15 {
                residual += dx.hypot(dy);
            }
        }
        assert!(residual < 0.25, "{residual} px after 100 ms at rest");
    }

    #[test]
    fn a_pinch_bad_wrist_and_one_bad_knuckle_do_not_steer() {
        let mut motion = Motion::default();
        motion.step(0, &hand(10., 8.));
        let mut pinch = hand(10., 8.);
        pinch[4] = [52., -59., 203.];
        pinch[8] = [52., -59., 209.];
        pinch[0] = [67., 19., 331.];
        pinch[9] = [-28., -62., 199.];
        for i in 1..=15 {
            assert_eq!(motion.step(i * 36, &pinch), [0.; 2]);
        }
    }

    #[test]
    fn noisy_stationary_palm_has_no_sustained_drift() {
        let mut motion = Motion::default();
        motion.step(0, &hand(0., 0.));
        let jitter = [[1.8, -1.2], [-2., 1.3], [1.1, 1.], [-0.9, -1.1]];
        let mut path = 0.;
        for (i, [x, y]) in jitter.into_iter().cycle().take(240).enumerate() {
            let [dx, dy] = motion.step((i as u64 + 1) * 37, &hand(x, y));
            path += dx.hypot(dy);
        }
        assert!(path < 3., "path {path} px");
    }

    #[test]
    fn slow_micro_adjustments_accumulate_at_both_frame_rates() {
        let travel = |dt: u64| {
            let mut motion = Motion::default();
            (0..=2000 / dt)
                .map(|i| motion.step(i * dt, &hand((i * dt) as f32 * 0.005, 0.))[0])
                .sum::<f32>()
        };
        let (fast, slow) = (travel(10), travel(40));
        assert!((45.0..=62.5).contains(&fast), "{fast} px");
        assert!((fast - slow).abs() < 3., "{fast} vs {slow} px");
    }

    #[test]
    fn sweep_covers_the_canvas_with_little_lag() {
        let mut motion = Motion::default();
        let mut pos = [0.; 2];
        for i in 0..=40 {
            let t = i as f32 / 40.;
            let [dx, dy] = motion.step(i * 20, &hand(160. * t - 80., 55. - 110. * t));
            pos[0] += dx;
            pos[1] += dy;
        }
        assert!((950.0..=1000.).contains(&pos[0]), "{pos:?}");
        assert!((-600.0..=-565.).contains(&pos[1]), "{pos:?}");
    }

    #[test]
    fn bound_fast_motion_and_ignore_an_impossible_jump_in_both_directions() {
        let mut motion = Motion::default();
        motion.step(0, &hand(0., 0.));
        let [dx, dy] = motion.step(37, &hand(23., 20.));
        assert!((30.0..=100.01).contains(&dx.hypot(dy)));
        assert_eq!(motion.step(57, &hand(-74., 0.)), [0.; 2]);
        assert_eq!(motion.step(117, &hand(23., 20.)), [0.; 2]);
        assert_eq!(motion.step(157, &hand(23., 20.)), [0.; 2]);
    }

    #[test]
    fn duplicates_gaps_bad_data_and_clutch_resets_never_replay_motion() {
        let mut motion = Motion::default();
        assert_eq!(motion.step(0, &hand(0., 0.)), [0.; 2]);
        assert!(motion.step(20, &hand(9., 0.))[0] > 0.);
        assert_eq!(motion.step(20, &hand(20., 0.)), [0.; 2]);
        assert_eq!(motion.step(121, &hand(-16., 9.)), [0.; 2]);
        assert_eq!(motion.step(110, &hand(-16., 6.)), [0.; 2]);
        assert_eq!(motion.step(150, &hand(f32::NAN, 4.)), [0.; 2]);
        assert_eq!(motion.step(180, &hand(6., 4.)), [0.; 2]);
        motion.reset();
        assert_eq!(motion.step(210, &hand(20., 4.)), [0.; 2]);
        assert_eq!(motion.step(250, &hand(20., 4.)), [0.; 2]);
    }
}
