//! Shared motion, clutch and button policy. All times use the capture clock.
use crate::{
    clutch::State,
    hand::{Hand, PartialHand, PartialView, Preview},
    motion::{Motion, palm as palm_points},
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
    // Presentation only. Never reuse an old identity to keep the cursor visible.
    park_cue_until: Option<u64>,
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
            park_cue_until: None,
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
        self.park_cue_until = None;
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
        self.expire_cue(now)
    }

    fn expire_cue(&mut self, now: u64) -> bool {
        if self.park_cue_until.is_some_and(|until| now > until) {
            self.park_cue_until = None;
            return true;
        }
        false
    }

    pub fn show_parked(&self) -> bool {
        self.park_cue_until.is_some()
    }

    fn pointer_step(&mut self, delta: [f32; 2]) -> [i32; 3] {
        let mut step = [0; 3];
        for i in 0..2 {
            self.fraction[i] += delta[i];
            step[i] = self.fraction[i].round() as i32;
            self.fraction[i] -= step[i] as f32;
        }
        step
    }

    pub fn observe_partial(&mut self, now: u64, sample: &PartialHand) -> (Option<bool>, [i32; 3]) {
        // A measured open palm contradicts a held pinch. Knuckles alone
        // carry no release evidence, so a held pinch follows normal recovery.
        let open = matches!(sample.view, PartialView::Palm { open: true, .. });
        let invalid = !self.preview.matches_partial(now, sample) || (self.down && open);
        if invalid
            || self.mode != State::Armed
            || self.down
            || !self.preview.can_move()
            || self.preview.closing()
            || !self.preview.fresh(now)
        {
            return self.observe(now, None, invalid);
        }
        let Some(delta) = self
            .motion
            .partial_step(sample.captured_ms, &sample.view, self.axes)
        else {
            return self.observe(now, None, false);
        };
        // This is a miss for every gesture timer. Keep the motion filter
        // only while both this measurement and the full hand are fresh.
        self.preview.update(now, None);
        self.tracked = false;
        let step = self.pointer_step(delta);
        self.board.apply(step, false, false);
        (None, step)
    }

    pub fn observe(
        &mut self,
        now: u64,
        sample: Option<&Hand>,
        invalid: bool,
    ) -> (Option<bool>, [i32; 3]) {
        let previous_cue = self.park_cue_until;
        let result = self.update(now, sample, invalid);
        // A curl may obscure fingers or briefly change the detected hand.
        // Keep the gold cursor still while a new curl is being confirmed.
        // Only a complete measured park can refresh this display timer.
        self.park_cue_until = if self.mode != State::Armed || self.preview.pointing() || self.down {
            None
        } else if self.tracked && self.preview.repositioning() {
            Some(now.saturating_add(200))
        } else {
            previous_cue.filter(|&until| now <= until)
        };
        result
    }

    fn update(
        &mut self,
        now: u64,
        sample: Option<&Hand>,
        invalid: bool,
    ) -> (Option<bool>, [i32; 3]) {
        // A capture gap can skip the explicit missing-hand notification.
        // Neither kind of interruption is a confirmed drop.
        let interrupted = self.preview.frozen()
            || (self.down && sample.is_some_and(|h| !self.preview.fresh(h.captured_ms())));
        let replaced = sample.is_some_and(|h| self.preview.replaced(h));
        if invalid || replaced {
            self.cancel();
        }
        let state = self.preview.update(now, sample);
        self.tracked = state.is_some();
        if self.preview.frozen()
            || (state.is_none()
                && self.mode == State::Armed
                && (self.preview.pointing() || self.preview.repositioning()))
        {
            self.rebase();
            return (None, [0; 3]);
        }
        let (Some(hand), Some(pinch)) = (sample, state) else {
            self.cancel();
            return (None, [0; 3]);
        };
        if interrupted && !pinch {
            // An unconfirmed return cancels the object, even over a target.
            self.board.grab = None;
        }
        let was_down = self.down;
        self.down = self.mode == State::Armed && pinch;
        let mut step = [0; 3];
        if was_down != self.down
            || self.preview.closing()
            || (self.down && self.preview.opening())
            || (!self.down && !self.preview.can_move())
            || (self.mode == State::Scroll && !self.preview.armed())
            || matches!(self.mode, State::Offline | State::Disarmed)
        {
            self.rebase();
        } else if self.mode == State::Scroll {
            let delta = self.motion.step(hand.captured_ms(), hand.joints_mm());
            self.scroll -= delta[1] * self.axes[1] / 48.;
            step[2] = self.scroll.trunc() as i32;
            self.scroll -= step[2] as f32;
        } else {
            let delta = self.motion.pointer_step(
                hand.captured_ms(),
                palm_points(hand.joints_mm()),
                self.axes,
            );
            step = self.pointer_step(delta);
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
    fn fingers_opening_cannot_pull_a_drag_off_the_drop_point() {
        // Partial separation and an initially foreshortened thumb both
        // precede clear openings in stereo captures.
        for opening in [
            [0.74, 0.74, 0.71, 1.76],
            [0.26, 0.34, 0.64, 1.75],
            [0.65, 0.69, 0.70, 1.86],
            [0.37, 0.82, 0.45, 1.66],
        ] {
            let mut c = dragging();
            for ms in [210, 245, 280] {
                c.observe(ms, Some(&pose(ms, true, 0., 0.)), false);
            }
            // Within the ring, near the rim. A few pixels cost the drop.
            c.board.cursor = [730, 300];
            c.board.puck = c.board.cursor;
            let opening = pose(315, true, -11., 6.).with_aperture(opening).unwrap();
            let (state, motion) = c.observe(315, Some(&opening), false);
            assert_eq!(state, Some(true));
            assert!(c.down);
            assert_eq!(motion, [0; 3]);
            assert_eq!(c.board.puck, [730, 300]);
            let (state, motion) = c.observe(350, Some(&pose(350, false, -15., 12.)), false);
            assert_eq!(state, Some(false));
            assert_eq!(motion, [0; 3]);
            assert!(!c.down);
            assert_eq!(c.board.cursor, [730, 300]);
            assert_eq!(c.board.score, 1);
        }
    }

    #[test]
    fn brief_opening_then_reclosing_does_not_drop_or_catch_up() {
        let mut c = dragging();
        c.observe(210, Some(&pose(210, true, 0., 0.)), false);
        let opening = pose(245, true, 15., 0.)
            .with_aperture([0.68, 0.82, 0.65, 1.5])
            .unwrap();
        assert_eq!(c.observe(245, Some(&opening), false).1, [0; 3]);
        assert_eq!(
            c.observe(280, Some(&pose(280, true, 19., 0.)), false).1,
            [0; 3]
        );
        assert!(c.down && c.board.grab.is_some());
        assert!(c.observe(315, Some(&pose(315, true, 28., 0.)), false).1[0] < 0);
    }

    #[test]
    fn a_capture_gap_followed_by_open_hand_cancels_instead_of_scoring() {
        let mut c = dragging();
        c.board.puck = c.board.target();
        c.board.cursor = c.board.target();
        assert_eq!(
            c.observe(310, Some(&pose(310, false, 0., 0.)), false).1,
            [0; 3]
        );
        assert!(!c.down && c.board.grab.is_none());
        assert_eq!(c.board.score, 0);
    }

    fn aiming() -> Control {
        let mut c = Control::new([0.7, 0.7]);
        for ms in [0, 35, 70, 105] {
            c.observe(ms, Some(&pose(ms, false, 0., 0.)), false);
        }
        assert!(c.preview.armed());
        c
    }

    fn relaxed(t: u64, x: f32, extension: f32) -> Hand {
        pose(t, false, x, 0.)
            .with_aperture([1., 1.1, 0.7, extension])
            .unwrap()
    }

    #[test]
    fn one_curl_or_miss_does_not_require_a_spread_to_keep_aiming() {
        for sample in [None, Some(relaxed(140, 15., 0.97))] {
            let mut c = aiming();
            assert_eq!(c.observe(140, sample.as_ref(), false).1, [0; 3]);
            assert!(!c.preview.repositioning());
            // A new origin after interruption. Ignore movement while uncertain.
            assert_eq!(
                c.observe(175, Some(&relaxed(175, 25., 1.20)), false).1,
                [0; 3]
            );
            assert!(c.observe(210, Some(&relaxed(210, 35., 1.25)), false).1[0] < 0);
            for t in [245, 280, 315] {
                assert_eq!(c.observe(t, Some(&pose(t, true, 45., 0.)), false).1, [0; 3]);
                assert!(!c.down && !c.preview.armed());
            }
            for t in [350, 385, 420, 455, 490, 525] {
                c.observe(t, Some(&pose(t, t >= 455, 45., 0.)), false);
            }
            assert!(c.down);
        }
    }

    #[test]
    fn parked_pointer_survives_a_miss_but_still_needs_a_fresh_spread() {
        let mut c = aiming();
        for t in [140, 175, 210] {
            c.observe(t, Some(&relaxed(t, 10., 0.92)), false);
        }
        assert!(c.preview.repositioning());
        for (t, sample) in [
            (245, Some(pose(245, false, 25., 0.))),
            (280, None),
            (315, Some(pose(315, false, 35., 0.))),
            (350, Some(pose(350, false, 45., 0.))),
        ] {
            assert_eq!(c.observe(t, sample.as_ref(), false).1, [0; 3]);
            assert!(c.preview.repositioning() && !c.preview.armed());
        }
        assert_eq!(
            c.observe(385, Some(&pose(385, false, 50., 0.)), false).1,
            [0; 3]
        );
        assert!(c.preview.armed());
        assert_eq!(c.board.cursor, START);
    }

    #[test]
    fn ambiguity_during_recenter_clears_control_before_the_visual_cue_fades() {
        let mut c = aiming();
        for t in [140, 175, 210] {
            c.observe(t, Some(&relaxed(t, 10., 0.6)), false);
        }
        c.observe(245, None, true);
        assert!(!c.preview.repositioning() && !c.tracked && !c.preview.armed());
        assert!(c.show_parked());
        for t in [280, 315, 350] {
            assert_eq!(c.observe(t, Some(&relaxed(t, 35., 0.6)), false).1, [0; 3]);
            assert!(c.show_parked());
        }
        assert!(c.preview.repositioning());
        c.observe(385, None, true);
        assert!(c.poll(551, State::Armed));
        assert!(!c.show_parked());
        assert_eq!(c.board.cursor, START);
        assert!(!c.down);
    }

    #[test]
    fn skipped_capture_can_resume_aim_but_ambiguity_expiry_or_replacement_cannot() {
        for cause in 0..6 {
            let mut c = aiming();
            let t = if matches!(cause, 2 | 5) { 280 } else { 230 };
            let mut next = relaxed(t, 25., 1.23);
            match cause {
                0 => (), // 125 ms gap with no explicit notification
                1 => {
                    c.observe(140, None, true);
                }
                2 => {
                    c.observe(140, None, false);
                    c.poll(256, State::Armed);
                }
                3 => {
                    c.poll(140, State::Disarmed);
                    c.poll(150, State::Armed);
                }
                4 => {
                    next = Hand::from_mm(2, t, *next.joints_mm())
                        .unwrap()
                        .with_aperture([1., 1.1, 0.7, 1.23])
                        .unwrap();
                }
                _ => {
                    c.observe(140, None, false);
                    c.observe(175, None, false);
                    c.observe(256, None, false);
                }
            }
            assert_eq!(c.observe(t, Some(&next), false).1, [0; 3]);
            let dx = c
                .observe(t + 35, Some(&relaxed(t + 35, 35., 1.23)), false)
                .1[0];
            assert_eq!(dx < 0, cause == 0, "cause {cause}");
            assert!(!c.preview.armed());
        }
    }

    fn palm(t: u64, x: f32) -> PartialHand {
        PartialHand {
            id: 1,
            captured_ms: t,
            view: PartialView::Palm {
                points: [[x, 0., 240.]; 5],
                open: true,
            },
        }
    }

    fn knuckles(t: u64, x: f32) -> PartialHand {
        PartialHand {
            id: 1,
            captured_ms: t,
            view: PartialView::Knuckles([[x, 0., 240.]; 4]),
        }
    }

    #[test]
    fn knuckles_use_the_middle_two_displacements_without_a_synthetic_wrist() {
        let mut c = aiming();
        let mut reference = aiming();
        let mut sample = knuckles(140, 0.);
        sample.view = PartialView::Knuckles([
            [4., -3., 250.],
            [8., 10., 250.],
            [16., 14., 250.],
            [19., 17., 250.],
        ]);
        let expected = reference
            .observe(140, Some(&pose(140, false, 12., 12.)), false)
            .1;
        assert!(expected[0] < 0 && expected[1] > 0);
        assert_eq!(c.observe_partial(140, &sample).1, expected);
    }

    #[test]
    fn knuckles_reject_unrelated_duplicates_future_and_outlier_measurements() {
        for (id, t, x) in [(2, 140, 12.), (1, 105, 12.), (1, 141, 12.), (1, 140, 96.)] {
            let mut c = aiming();
            assert_eq!(
                c.observe_partial(
                    140,
                    &PartialHand {
                        id,
                        ..knuckles(t, x)
                    }
                ),
                (None, [0; 3])
            );
            assert_eq!(c.observe_partial(175, &knuckles(175, 30.)).1, [0; 3]);
        }
    }

    #[test]
    fn knuckles_continue_hover_only_while_the_last_complete_hand_is_fresh() {
        let mut c = aiming();
        for (t, x) in [(140, 8.), (175, 16.), (205, 24.)] {
            let (state, [dx, dy, wheel]) = c.observe_partial(t, &knuckles(t, x));
            assert!(dx < 0, "no horizontal travel at {t}");
            assert_eq!((state, dy, wheel), (None, 0, 0));
            assert!(!c.down && !c.tracked && !c.preview.armed());
        }
        assert_eq!(c.observe_partial(206, &knuckles(206, 30.)).1, [0; 3]);
        assert!(!c.preview.fresh(206));
        assert!(c.poll(256, State::Armed));
        assert!(!c.preview.pointing());
    }

    #[test]
    fn knuckles_cannot_acquire_reacquire_unpark_or_move_a_closing_pinch() {
        for reason in 0..9 {
            let mut c = aiming();
            match reason {
                0 => c.reset(),
                1 => {
                    c.observe(115, None, false);
                }
                2 => {
                    c.observe(115, Some(&pose(115, true, 0., 0.)), false);
                }
                3 => {
                    c.observe(115, Some(&relaxed(115, 0., 0.9)), false);
                }
                4 => {
                    c.poll(115, State::Disarmed);
                }
                5 => {
                    c.poll(115, State::Scroll);
                }
                6 => {
                    c.observe(115, None, true);
                }
                7 => {
                    c.observe(115, None, false);
                    c.observe_partial(125, &palm(125, 5.));
                }
                _ => {
                    c.observe(115, Some(&relaxed(115, 0., 0.9)), false);
                    c.observe(175, Some(&relaxed(175, 0., 0.9)), false);
                }
            }
            for (t, x) in [(180, 10.), (195, 22.)] {
                assert_eq!(
                    c.observe_partial(t, &knuckles(t, x)),
                    (None, [0; 3]),
                    "reason {reason}, at {t}"
                );
                assert!(!c.down && !c.preview.armed());
            }
        }
    }

    #[test]
    fn knuckles_cannot_confirm_or_release_a_drag_or_extend_its_deadline() {
        let mut c = dragging();
        for t in [210, 245, 280, 315, 350, 375] {
            assert_eq!(c.observe_partial(t, &knuckles(t, 15.)), (None, [0; 3]));
            assert!(c.down && c.preview.frozen() && c.board.grab.is_some());
        }
        assert!(c.poll(376, State::Armed));
        assert!(!c.down && c.board.grab.is_none());
        assert_eq!(c.board.score, 0);
    }

    #[test]
    fn measured_palm_only_continues_recent_open_aim_and_never_arms() {
        let mut c = aiming();
        let (state, [dx, dy, wheel]) = c.observe_partial(140, &palm(140, 12.));
        assert!(dx < 0);
        assert_eq!((state, dy, wheel), (None, 0, 0));
        assert!(!c.preview.armed() && !c.down);
        // Palm evidence cannot move the deadline or renew the desktop guard.
        assert_eq!(c.observe_partial(210, &palm(210, 24.)).1, [0; 3]);
        assert!(c.poll(256, State::Armed));
        assert!(!c.preview.pointing());
        for t in [280, 315, 350] {
            c.observe(t, Some(&pose(t, true, 0., 0.)), false);
            assert!(!c.down);
        }
    }

    #[test]
    fn uncertain_or_unrelated_palms_never_move_click_scroll_or_resume_drags() {
        for cause in 0..6 {
            let mut c = aiming();
            let mut sample = palm(140, 15.);
            let PartialView::Palm { points, open } = &mut sample.view else {
                unreachable!()
            };
            match cause {
                0 => *open = false,
                1 => sample.id = 2,
                2 => sample.captured_ms = 105,
                3 => sample.captured_ms = 141,
                4 => {
                    c = Control::new([1., 1.]);
                }
                _ => {
                    c.mode = State::Scroll;
                    for p in points {
                        p[1] = 50.;
                    }
                }
            }
            assert_eq!(c.observe_partial(140, &sample), (None, [0; 3]));
            assert!(!c.down && !c.preview.armed());
            if matches!(cause, 1..=3) {
                assert!(!c.preview.pointing());
            }
        }
        let mut c = dragging();
        for t in [210, 245, 280, 315, 350] {
            let unknown = PartialHand {
                view: PartialView::Palm {
                    points: [[15., 0., 240.]; 5],
                    open: false,
                },
                ..palm(t, 15.)
            };
            assert_eq!(c.observe_partial(t, &unknown), (None, [0; 3]));
            assert!(c.down && c.preview.frozen());
        }
        assert!(c.poll(376, State::Armed));
        assert!(!c.down);
    }

    #[test]
    fn an_unmistakably_open_partial_cancels_a_drag_without_scoring_or_resuming() {
        let mut c = dragging();
        c.board.puck = c.board.target();
        c.observe(210, None, false);
        assert_eq!(c.observe_partial(245, &palm(245, 20.)), (None, [0; 3]));
        assert!(!c.down && !c.preview.frozen() && c.board.grab.is_none());
        for t in [280, 315, 350] {
            c.observe(t, Some(&pose(t, true, 0., 0.)), false);
            assert!(!c.down);
        }
        assert_eq!(c.board.score, 0);
    }

    #[test]
    fn relaxed_fingers_neither_park_a_moving_hand_nor_unpark_a_curled_one() {
        let mut c = aiming();
        for (t, x, extension) in [(140, 5., 1.13), (175, 10., 1.08), (210, 15., 1.03)] {
            assert!(c.observe(t, Some(&relaxed(t, x, extension)), false).1[0] < 0);
            assert!(!c.show_parked());
        }
        let start = c.board.cursor;
        for t in [245, 280, 315] {
            c.observe(t, Some(&relaxed(t, 20., 0.90)), false);
        }
        // The median tip can appear further from the wrist during recentering.
        for (i, extension) in [1.36, 1.39, 1.39, 1.31, 1.27, 1.33, 1.36]
            .into_iter()
            .enumerate()
        {
            let t = 350 + i as u64 * 35;
            let h = relaxed(t, 20. - i as f32 * 5., extension);
            assert_eq!(c.observe(t, Some(&h), false).1, [0; 3]);
            assert!(c.show_parked() && !c.preview.armed());
        }
        for t in [595, 630, 665] {
            c.observe(t, Some(&relaxed(t, -15., 1.70)), false);
        }
        assert!(c.preview.armed() && !c.show_parked());
        assert_eq!(c.board.cursor, start);
    }

    #[test]
    fn curl_and_spread_repositions_without_moving_or_clicking() {
        let mut c = Control::new([0.7, 0.7]);
        for ms in [0, 35, 70, 105, 140] {
            c.observe(ms, Some(&pose(ms, false, 0., 0.)), false);
        }
        assert!(c.preview.armed());
        for (ms, x) in [(175, 5.), (210, 18.), (245, 32.), (280, 45.)] {
            let folded = pose(ms, true, x, 0.)
                .with_aperture([0.23, 0.26, 0.41, 1.02])
                .unwrap();
            assert_eq!(c.observe(ms, Some(&folded), false).1, [0; 3]);
            assert!(!c.preview.armed() && !c.down);
            assert_eq!(c.preview.repositioning(), ms >= 245);
        }
        for ms in [315, 350, 385, 420] {
            assert_eq!(
                c.observe(ms, Some(&pose(ms, false, 50., 0.)), false).1,
                [0; 3]
            );
        }
        assert_eq!(c.board.cursor, START);
        assert!(c.preview.armed() && !c.preview.repositioning());
        assert!(c.observe(455, Some(&pose(455, false, 56., 0.)), false).1[0] < 0);
    }

    #[test]
    fn short_sweep_reaches_target_at_launcher_gain_but_small_moves_stay_precise() {
        let travel = |distance: f32, steps: u64, dt: u64| {
            let mut c = Control::new([0.7, 0.7]);
            for t in [0, 35, 70, 105] {
                c.observe(t, Some(&pose(t, false, 0., 0.)), false);
            }
            for i in 1..=steps + 10 {
                let t = 105 + dt * i;
                let x = -distance * i.min(steps) as f32 / steps as f32;
                let (_, [dx, dy, wheel]) = c.observe(t, Some(&pose(t, false, x, 0.)), false);
                assert_eq!([dy, wheel], [0, 0]);
                assert!((0..=100).contains(&dx));
            }
            c.board.cursor[0] - START[0]
        };
        for (steps, dt) in [(28, 10), (14, 20), (8, 35), (7, 40)] {
            let sweep = travel(50., steps, dt);
            assert!((300..=400).contains(&sweep), "{sweep} pixels at {dt} ms");
        }
        let slow = travel(10., 50, 40);
        assert!((31..=40).contains(&slow), "{slow} pixels");
    }

    #[test]
    fn a_short_drag_lands_without_a_final_nudge_or_a_second_drop() {
        let mut c = Control::new([0.7, 0.7]);
        for ms in [0, 35, 70, 105, 140, 175, 210] {
            c.observe(ms, Some(&pose(ms, ms >= 105, 0., 0.)), false);
        }
        assert!(c.down && c.board.grab.is_some());
        for i in 1..=8 {
            let ms = 210 + i * 35;
            c.observe(ms, Some(&pose(ms, true, -6.25 * i as f32, 0.)), false);
        }
        let aimed = c.board.cursor;
        assert!(close(aimed, c.board.target()), "{aimed:?}");
        let opening = pose(525, true, -64., 9.)
            .with_aperture([0.67, 0.69, 0.70, 1.86])
            .unwrap();
        c.observe(525, Some(&opening), false);
        assert!(c.down);
        for ms in [560, 595, 630] {
            c.observe(ms, Some(&pose(ms, false, -70., 15.)), false);
            assert_eq!(c.board.cursor, aimed);
            assert!(!c.down);
            assert_eq!(c.board.score, 1);
        }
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
    fn marginal_pinch_then_tracking_loss_keeps_drag_stationary_until_confirmed() {
        let mut c = dragging();
        c.observe(210, Some(&pose(210, true, 0., 0.)), false);
        let mut joints = *pose(245, true, -11., 6.).joints_mm();
        joints[8][0] = joints[4][0] + 74.;
        let marginal = Hand::from_mm(1, 245, joints)
            .unwrap()
            .with_aperture([0.628, 0.741, 0.424, 1.79])
            .unwrap();
        for (ms, hand, state) in [
            (245, Some(marginal), Some(true)),
            (280, None, None),
            (315, Some(pose(315, true, -18., 12.)), None),
            (350, Some(pose(350, true, -20., 12.)), Some(true)),
        ] {
            assert_eq!(c.observe(ms, hand.as_ref(), false), (state, [0; 3]));
            assert!(c.down && c.board.grab.is_some());
        }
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
