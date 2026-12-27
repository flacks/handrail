//! Relative motion in a 1000 × 600 reference space. X and Y follow the
//! camera image. Control maps them to screen directions. Z does not steer.
use handrail::filters::{OneEuroFilter, OneEuroParams};

type Palm = [[f32; 2]; 5];

#[derive(Default)]
pub struct Motion {
    track: Option<Track>,
}

struct Track {
    at: u64,
    origin: Palm,
    raw: [f32; 2],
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
            raw: [0.; 2],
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

    fn advance(&mut self, ms: u64, offset: [f32; 2]) -> [f32; 2] {
        const DEADBAND_MM: f32 = 1.2;
        let dt = (ms - self.at) as f32 / 1000.;
        self.at = ms;
        self.raw = offset;
        let [x, y] = [0, 1].map(|i| self.filters[i].filter(offset[i], dt) - self.emitted[i]);
        let distance = x.hypot(y);
        if distance <= DEADBAND_MM {
            return [0.; 2];
        }
        // Only consume travel outside the deadband. A slow movement of
        // many sub-millimetre steps can still cross it.
        let gain = 1. - DEADBAND_MM / distance;
        self.emitted[0] += x * gain;
        self.emitted[1] += y * gain;
        let dx = x * gain * (1000. / 160.);
        let dy = y * gain * (600. / 110.);
        // Discard excess travel instead of queuing a jump after the hand stops.
        let limit = (3500. * dt).min(100.);
        let scale = (limit / dx.hypot(dy)).min(1.);
        [dx * scale, dy * scale]
    }
}

impl Motion {
    /// Call on every loss, ownership change, or transition into a new mode.
    pub fn reset(&mut self) {
        self.track = None;
    }

    /// Supply only verified joints in millimetres with their capture time.
    pub fn step(&mut self, ms: u64, joints: &[[f32; 3]; 21]) -> [f32; 2] {
        let palm = [0, 5, 9, 13, 17].map(|i| [joints[i][0], joints[i][1]]);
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
        let step = (offset[0] - track.raw[0]).hypot(offset[1] - track.raw[1]);
        // Allow 1 m/s plus a little measurement noise. Drop both the
        // outlier and its return stroke by waiting for a new reference.
        if step > (elapsed as f32 + 6.).min(45.) {
            self.reset();
            return [0.; 2];
        }
        track.advance(ms, offset)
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
