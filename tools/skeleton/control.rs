//! Shared motion, clutch and button policy. All times use the capture clock.
use crate::{
    clutch::State,
    hand::{Hand, Preview},
    motion::Motion,
};

const START: [i32; 2] = [325, 300];
const GOALS: [[i32; 2]; 4] = [[675, 300], [360, 170], [640, 430], START];
const RADIUS: i32 = 58;

fn close(a: [i32; 2], b: [i32; 2]) -> bool {
    (a[0] - b[0]).pow(2) + (a[1] - b[1]).pow(2) <= RADIUS * RADIUS
}

pub struct Board {
    pub cursor: [i32; 2],
    pub puck: [i32; 2],
    pub grab: Option<[i32; 2]>,
    pub score: usize,
    pub scroll: i32,
}
impl Default for Board {
    fn default() -> Self {
        Self {
            cursor: START,
            puck: START,
            grab: None,
            score: 0,
            scroll: 0,
        }
    }
}

impl Board {
    pub fn target(&self) -> [i32; 2] {
        GOALS[self.score % GOALS.len()]
    }

    fn apply(&mut self, [dx, dy, wheel]: [i32; 3], was_down: bool, down: bool) {
        self.scroll += wheel;
        let [x, y] = self.cursor;
        self.cursor = [(x + dx).clamp(0, 1000), (y + dy).clamp(0, 600)];
        let [x, y] = self.cursor;
        if down && !was_down && close(self.cursor, self.puck) {
            self.grab = Some([self.puck[0] - x, self.puck[1] - y]);
        }
        if let Some([ox, oy]) = self.grab {
            self.puck = [(x + ox).clamp(58, 942), (y + oy).clamp(58, 542)];
            if !down {
                self.grab = None;
                if close(self.puck, self.target()) {
                    self.puck = self.target();
                    self.score += 1;
                }
            }
        }
    }
}

pub struct Control {
    pub board: Board,
    pub preview: Preview,
    pub mode: State,
    pub down: bool,
    pub tracked: bool,
    motion: Motion,
    axes: [f32; 2],
    fraction: [f32; 2],
    scroll: f32,
}

impl Control {
    pub fn new([gain_x, gain_y]: [f32; 2]) -> Self {
        Self {
            board: Board::default(),
            preview: Preview::default(),
            mode: State::Armed,
            down: false,
            tracked: false,
            motion: Motion::default(),
            // Desk-mounted Leap X runs opposite screen X. Keep the camera
            // coordinates intact for tracking and mirror only pointer travel.
            axes: [-gain_x, gain_y],
            fraction: [0.; 2],
            scroll: 0.,
        }
    }

    fn rebase(&mut self) {
        self.motion.reset();
        self.fraction = [0.; 2];
        self.scroll = 0.;
    }

    pub fn cancel(&mut self) {
        self.rebase();
        self.down = false;
        self.tracked = false;
        self.board.grab = None;
        self.preview = Preview::default();
    }

    pub fn reset(&mut self) {
        self.cancel();
        self.board = Board::default();
    }

    /// Called even when capture or inference stops delivering results.
    pub fn poll(&mut self, now: u64, mode: State) -> bool {
        if mode != self.mode || self.preview.expired(now) {
            self.cancel();
            self.mode = mode;
            return true;
        }
        false
    }

    pub fn observe(
        &mut self,
        now: u64,
        sample: Option<&Hand>,
        invalid: bool,
    ) -> (Option<bool>, [i32; 3]) {
        let was_frozen = self.preview.frozen();
        let replaced = sample.is_some_and(|h| self.preview.replaced(h));
        if invalid || replaced {
            self.cancel();
        }
        let state = self.preview.update(now, sample);
        self.tracked = state.is_some();
        if self.preview.frozen() {
            self.rebase();
            return (None, [0; 3]);
        }
        let (Some(hand), Some(pinch)) = (sample, state) else {
            self.cancel();
            return (None, [0; 3]);
        };
        if was_frozen && !pinch {
            // An unconfirmed return cancels the object, even over a target.
            self.board.grab = None;
        }
        let was_down = self.down;
        self.down = self.mode == State::Armed && pinch;
        let mut step = [0; 3];
        if was_down != self.down
            || self.preview.closing()
            || (!self.down && !self.preview.armed())
            || matches!(self.mode, State::Offline | State::Disarmed)
        {
            self.rebase();
        } else {
            let delta = self.motion.step(hand.captured_ms(), hand.joints_mm());
            if self.mode == State::Scroll {
                self.scroll -= delta[1] * self.axes[1] / 48.;
                step[2] = self.scroll.trunc() as i32;
                self.scroll -= step[2] as f32;
            } else {
                for i in 0..2 {
                    self.fraction[i] += delta[i] * self.axes[i];
                    step[i] = self.fraction[i].round() as i32;
                    self.fraction[i] -= step[i] as f32;
                }
            }
        }
        self.board.apply(step, was_down, self.down);
        (state, step)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pose(t: u64, pinch: bool, x: f32, y: f32) -> Hand {
        let mut joints = [[x, y, 240.]; 21];
        joints[8][0] += if pinch { 22. } else { 105. };
        Hand::from_mm(1, t, joints)
            .unwrap()
            .with_aperture(if pinch {
                [0.3, 0.4, 0.4, 1.6]
            } else {
                [1., 1.1, 0.7, 1.6]
            })
            .unwrap()
    }

    fn dragging() -> Control {
        let mut c = Control::new([1., 1.]);
        for t in [0, 35, 70, 105, 140, 175] {
            c.observe(t, Some(&pose(t, t >= 105, 0., 0.)), false);
        }
        assert!(c.down && c.board.grab.is_some());
        c
    }

    #[test]
    fn desk_motion_matches_sandbox_and_mouse_on_both_axes() {
        let travel = |axes, x, y| {
            let mut c = Control::new(axes);
            for ms in [0, 35, 70, 105] {
                c.observe(ms, Some(&pose(ms, false, 0., 0.)), false);
            }
            let (_, [dx, dy, wheel]) = c.observe(140, Some(&pose(140, false, x, y)), false);
            assert_eq!(wheel, 0);
            assert_eq!(c.board.cursor, [START[0] + dx, START[1] + dy]);
            [dx, dy]
        };
        // Moving right and down over a desk-mounted Leap decreases camera X.
        let [dx, dy] = travel([0.7, 0.7], -12., 8.);
        assert!(dx > 0 && dy > 0, "right/down produced {dx}, {dy}");
        assert_eq!(travel([0.7, 0.7], 12., -8.), [-dx, -dy]);
        assert_eq!(travel([-0.7, 0.7], -12., 8.), [-dx, dy]);
        assert_eq!(travel([0.7, -0.7], -12., 8.), [dx, -dy]);
    }

    #[test]
    fn freeze_rebases_drag_then_release_scores_exactly_once() {
        let mut c = dragging();
        c.observe(211, None, false);
        assert!(c.down && c.preview.frozen());
        c.observe(248, Some(&pose(248, true, -20., 0.)), false);
        let (_, step) = c.observe(285, Some(&pose(285, true, -21., 0.)), false);
        assert_eq!(step, [0, 0, 0]);
        assert!(c.down && c.board.grab.is_some());
        for i in 1..=18 {
            let ms = 285 + i * 35;
            c.observe(
                ms,
                Some(&pose(ms, true, -21. - (i.min(14) as f32) * 4., 0.)),
                false,
            );
        }
        for ms in [950, 985, 1020] {
            c.observe(ms, Some(&pose(ms, false, -77., 0.)), false);
        }
        assert!(!c.down);
        assert_eq!(c.board.score, 1, "{:?}", c.board.puck);
    }

    #[test]
    fn stall_competition_and_disarm_cancel_without_scoring_or_repress() {
        for cause in 0..4 {
            let mut c = dragging();
            c.board.puck = c.board.target();
            match cause {
                0 => {
                    c.poll(376, State::Armed);
                }
                1 => {
                    c.observe(205, None, true);
                }
                2 => {
                    c.poll(206, State::Disarmed);
                    c.poll(207, State::Armed);
                }
                _ => {
                    c.poll(206, State::Offline);
                    c.poll(207, State::Armed);
                }
            }
            assert!(!c.down && c.board.grab.is_none());
            assert_eq!(c.board.score, 0);
            for ms in [400, 435, 470] {
                c.observe(ms, Some(&pose(ms, true, 0., 0.)), false);
                assert!(!c.down);
            }
        }
    }

    #[test]
    fn scroll_is_clutched_and_has_no_pointer_or_press() {
        let mut c = dragging();
        c.poll(185, State::Scroll);
        let mut wheel = 0;
        for i in 0..12 {
            let ms = 200 + i * 35;
            let (_, [x, y, w]) = c.observe(ms, Some(&pose(ms, false, 0., i as f32 * -5.)), false);
            assert_eq!([x, y], [0, 0]);
            assert!(!c.down);
            wheel += w;
        }
        assert!(wheel > 0);
        c.poll(640, State::Armed);
        assert_eq!(
            c.observe(660, Some(&pose(660, false, 0., 0.)), false).1,
            [0; 3]
        );
    }

    #[test]
    fn processing_delay_does_not_reset_consecutive_fresh_captures() {
        let mut c = Control::new([1., 1.]);
        for ms in [0, 55, 110, 165, 220] {
            c.poll(ms + 55, State::Armed);
            c.observe(ms + 55, Some(&pose(ms, ms >= 165, 0., 0.)), false);
        }
        assert!(c.down);
    }

    #[test]
    fn closing_and_opening_do_not_shift_the_press_or_drop_point() {
        let mut c = Control::new([1., 1.]);
        for ms in [0, 35, 70, 105, 140, 175] {
            c.observe(ms, Some(&pose(ms, false, 0., 0.)), false);
        }
        for ms in [210, 245, 280, 315] {
            let (_, delta) = c.observe(ms, Some(&pose(ms, true, 10., 8.)), false);
            assert_eq!(delta, [0; 3]);
        }
        assert!(c.down && c.board.grab.is_some());
        c.observe(350, Some(&pose(350, false, -6., 0.)), false);
        assert!(!c.down);
        assert_eq!(c.board.cursor, START);
    }
}
