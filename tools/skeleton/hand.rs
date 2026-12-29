//! Standalone skeleton lab. All timing uses one monotonic clock in milliseconds.
//! This module only computes distances and a preview state.

pub type Point = [f32; 3];

/// Partial measurements can only continue motion from a full-hand origin.
/// A wristless fit is never evidence of a gesture, including release.
pub struct PartialHand {
    pub id: u64,
    pub captured_ms: u64,
    pub view: PartialView,
}

pub enum PartialView {
    Palm { points: [Point; 5], open: bool },
    Knuckles([Point; 4]),
}

pub struct Hand {
    id: u64,
    captured_ms: u64,
    joints: [Point; 21],
    aperture: Option<Aperture>,
}

#[derive(Clone, Copy)]
struct Aperture {
    smaller: f32,
    larger: f32,
    thumb_to_knuckle: f32,
    extension: f32,
}

impl Hand {
    /// Wrist, then thumb through pinky, each with four positions from base to tip.
    pub fn from_mm(id: u64, captured_ms: u64, joints: [Point; 21]) -> Option<Self> {
        if !joints.iter().flatten().all(|v| v.is_finite()) || joints == [joints[0]; 21] {
            return None;
        }
        let hand = Self {
            id,
            captured_ms,
            joints,
            aperture: None,
        };
        hand.thumb_distances_mm()
            .into_iter()
            .all(f32::is_finite)
            .then_some(hand)
    }

    /// Stereo evidence in multiples of the projected palm length. A generic
    /// metric skeleton (e.g. an OpenXR source) has no image-plane evidence.
    pub fn with_aperture(mut self, ratios: [f32; 4]) -> Option<Self> {
        let [smaller, larger, thumb_to_knuckle, extension] = ratios;
        if !ratios.iter().all(|v| v.is_finite() && *v >= 0.) || smaller > larger {
            return None;
        }
        self.aperture = Some(Aperture {
            smaller,
            larger,
            thumb_to_knuckle,
            extension,
        });
        Some(self)
    }

    pub fn relative_gap(&self) -> Option<f32> {
        self.aperture.map(|a| a.larger)
    }

    /// XrHandJointEXT order. Pass None for every position without POSITION_VALID.
    /// The caller supplies an identity that changes on hand replacement.
    pub fn from_openxr(
        id: u64,
        captured_ms: u64,
        positions_m: [Option<Point>; 26],
    ) -> Option<Self> {
        // Skip the palm and non-thumb metacarpals. Preserve the source coordinate axes.
        let indices = [
            1, 2, 3, 4, 5, 7, 8, 9, 10, 12, 13, 14, 15, 17, 18, 19, 20, 22, 23, 24, 25,
        ];
        let mut joints = [[0.; 3]; 21];
        for (point, i) in joints.iter_mut().zip(indices) {
            *point = positions_m[i]?.map(|m| m * 1000.);
        }
        Self::from_mm(id, captured_ms, joints)
    }

    pub fn captured_ms(&self) -> u64 {
        self.captured_ms
    }

    pub fn joints_mm(&self) -> &[Point; 21] {
        &self.joints
    }

    fn tip_gap(&self, tip: usize) -> f32 {
        let [x, y, z] = self.joints[4];
        let [a, b, c] = self.joints[tip];
        (a - x).hypot(b - y).hypot(c - z)
    }

    /// Straight-line fingertip gaps from thumb to index, middle, ring and pinky.
    pub fn thumb_distances_mm(&self) -> [f32; 4] {
        [8, 12, 16, 20].map(|tip| self.tip_gap(tip))
    }

    pub fn pinch_gap_mm(&self) -> f32 {
        self.tip_gap(8)
    }
}

const MAX_AGE_MS: u64 = 100;
const RECOVERY_MS: u64 = 200;
const AIM_GRACE_MS: u64 = 150;
const CURL_MS: u64 = 55;

#[derive(Default)]
enum Recovery {
    #[default]
    Idle,
    Waiting,
    Confirming(u64),
}

impl Aperture {
    fn depth_conflict(self, gap_mm: f32) -> bool {
        gap_mm > 95.
            && self.larger <= 0.50
            && self.thumb_to_knuckle <= 0.55
            && self.extension >= 1.30
    }

    fn separating(self) -> bool {
        self.larger >= 0.80 || self.extension < 1.15
    }

    fn partial_open(self) -> bool {
        self.smaller > 0.70 || (self.thumb_to_knuckle > 0.60 && self.smaller > 0.50)
    }

    // The palm fit can shift as the thumb peels away, one frame before
    // the tips visibly separate. This cue alone must never release a button.
    fn thumb_retreat(self, previous: Option<f32>) -> bool {
        self.thumb_to_knuckle > 0.50
            && previous.is_some_and(|prev| self.thumb_to_knuckle - prev >= 0.10)
    }

    fn still_closed(self, gap_mm: f32) -> bool {
        // A rotated thumb can sit further from the knuckle. In that case
        // require a tighter pinch in both projections and in depth.
        self.extension >= 1.30
            && ((self.larger <= 0.70 && self.thumb_to_knuckle <= 0.60 && gap_mm <= 95.)
                || (self.larger <= 0.45 && self.thumb_to_knuckle <= 0.75 && gap_mm <= 50.))
    }

    // One projection has just left the hold range. Require a tucked thumb,
    // a tighter second view and plausible depth before tolerating the frame.
    fn marginal_closure(self, gap_mm: f32) -> bool {
        self.larger > 0.70
            && self.larger <= 0.75
            && self.smaller <= 0.65
            && self.thumb_to_knuckle <= 0.50
            && self.extension >= 1.30
            && gap_mm <= 80.
    }
}

// Keep depth disagreement separate from visible opening. A momentary
// separation following noisy depth must get its own confirmation interval.
#[derive(Default)]
struct Release {
    separating: Option<u64>,
    partial: Option<u64>,
    depth: Option<u64>,
}

impl Release {
    fn update(&mut self, t: u64, view: Aperture, gap: f32) -> bool {
        let sustained = |since: &mut Option<u64>, evidence, hold| {
            if evidence {
                t - *since.get_or_insert(t) >= hold
            } else {
                *since = None;
                false
            }
        };
        let opening = view.separating() || view.partial_open();
        let separated = sustained(&mut self.separating, view.separating(), 50);
        let partial = sustained(&mut self.partial, opening, 120);
        let depth = sustained(&mut self.depth, gap > 95., 180);
        separated || partial || depth
    }
}

// Movement and click permission are independent. A brief interruption can
// preserve the former, but always clears an unconfirmed gesture.
#[derive(Clone, Copy, Default, PartialEq)]
enum Pointer {
    #[default]
    Idle,
    Moving,
    Paused,
    Parked,
}

#[derive(Default)]
pub struct Preview {
    last: Option<(u64, u64)>,
    open_since: Option<u64>,
    armed: bool,
    close_since: Option<u64>,
    release: Release,
    last_thumb: Option<f32>,
    opening: bool,
    pointer: Pointer,
    curl_since: Option<u64>,
    missed: bool,
    pinched: bool,
    recovery: Recovery,
    last_closed_ms: Option<u64>,
}

impl Preview {
    pub fn fresh(&self, now_ms: u64) -> bool {
        self.last
            .is_some_and(|(_, t)| now_ms >= t && now_ms - t <= MAX_AGE_MS)
    }

    pub fn closing(&self) -> bool {
        !self.pinched && self.close_since.is_some()
    }

    pub fn opening(&self) -> bool {
        self.pinched && self.opening
    }

    pub fn repositioning(&self) -> bool {
        self.pointer == Pointer::Parked
    }

    pub fn pointing(&self) -> bool {
        matches!(self.pointer, Pointer::Moving | Pointer::Paused)
    }

    pub fn can_move(&self) -> bool {
        self.pointer == Pointer::Moving
    }

    // Missing measurements never renew the deadline, arm a click, count
    // toward a curl or unpark a pointer. Keep only the last identity and mode.
    fn interrupt_pointer(&mut self, now: u64) {
        let within_grace = self
            .last
            .is_some_and(|(_, t)| now >= t && now - t <= AIM_GRACE_MS);
        if self.pointer != Pointer::Idle && within_grace {
            *self = Self {
                pointer: self.pointer,
                last: self.last,
                missed: true,
                ..Self::default()
            };
        } else {
            *self = Self::default();
        }
    }

    pub fn expired(&self, now_ms: u64) -> bool {
        let (anchor, limit) = match (self.last_closed_ms, self.last) {
            (Some(t), _) => (t, RECOVERY_MS),
            (_, Some((_, t))) if self.missed => (t, AIM_GRACE_MS),
            // A fresh sample may still be in flight. update() enforces
            // separate 100 ms bounds for capture gap and delivery age.
            (_, Some((_, t))) => (t, 2 * MAX_AGE_MS),
            _ => return false,
        };
        now_ms.saturating_sub(anchor) > limit
    }

    pub fn matches_partial(&self, now: u64, hand: &PartialHand) -> bool {
        self.last
            .is_some_and(|(id, t)| id == hand.id && t < hand.captured_ms)
            && hand.captured_ms <= now
            && now - hand.captured_ms <= MAX_AGE_MS
    }

    pub fn replaced(&self, hand: &Hand) -> bool {
        self.last.is_some_and(|(id, _)| id != hand.id)
    }

    pub fn armed(&self) -> bool {
        self.armed
    }

    /// While frozen, no hand position is usable and no new pinch can start.
    pub fn frozen(&self) -> bool {
        matches!(self.recovery, Recovery::Waiting | Recovery::Confirming(_))
    }

    fn confirm_return(&mut self, t: u64) -> bool {
        if let Recovery::Confirming(first) = self.recovery {
            if t < first {
                *self = Self::default();
                return false;
            }
            if t == first {
                return false;
            }
            if t - first <= MAX_AGE_MS {
                self.recovery = Recovery::Idle;
                return true;
            }
        }
        self.recovery = Recovery::Confirming(t);
        false
    }

    /// Feed each frame, including None on tracking loss. None means no usable hand.
    /// Only the optical worker can provide a spatially verified returning identity.
    pub fn update(&mut self, now_ms: u64, hand: Option<&Hand>) -> Option<bool> {
        // Neither an uncertain depth estimate nor a single promising
        // return can prolong the deadline.
        let can_recover = self
            .last_closed_ms
            .is_some_and(|last| now_ms >= last && now_ms - last <= RECOVERY_MS);
        let Some(h) = hand else {
            if can_recover {
                self.last_thumb = None;
                self.recovery = Recovery::Waiting;
            } else {
                self.interrupt_pointer(now_ms);
            }
            return None;
        };
        let t = h.captured_ms;
        if t > now_ms || now_ms - t > MAX_AGE_MS {
            *self = Self::default();
            return None;
        }
        let gap = h.pinch_gap_mm();
        let closed = h.aperture.is_some_and(|view| view.still_closed(gap));
        if let Some((id, last)) = self.last {
            if t < last {
                *self = Self::default();
                return None;
            }
            if id != h.id {
                *self = Self::default();
            } else if self.pointer != Pointer::Idle && (self.missed || t - last > MAX_AGE_MS) {
                self.interrupt_pointer(now_ms);
                if t == last {
                    return None;
                }
            } else if self.frozen() || t - last > MAX_AGE_MS {
                self.last_thumb = None;
                if !can_recover || !closed {
                    *self = Self::default();
                } else if t == last || !self.confirm_return(t) {
                    return None;
                }
            } else if t == last {
                return Some(self.pinched);
            }
        }
        let previous_closed = self
            .last
            .is_some_and(|(_, ms)| self.last_closed_ms == Some(ms));
        self.last = Some((h.id, t));
        self.missed = false;
        self.observe_pose(h, gap);
        let marginal = h.aperture.is_some_and(|view| view.marginal_closure(gap));
        self.last_closed_ms = match h.aperture {
            _ if !self.pinched || self.opening => None,
            Some(_) if closed => Some(t),
            // Only an isolated marginal view immediately after reliable
            // closure can borrow the existing deadline. It cannot renew it.
            Some(view) if view.depth_conflict(gap) || (marginal && previous_closed) => {
                self.last_closed_ms
            }
            _ => None,
        };
        // Suppress palm motion without starting the opening timers.
        self.opening |= self.pinched && marginal;
        Some(self.pinched)
    }

    fn observe_pose(&mut self, h: &Hand, gap: f32) {
        const HOLD_MS: u64 = 40;
        const CLOSE_MM: f32 = 24.;
        const RELEASE_MM: f32 = 36.;
        let t = h.captured_ms;
        let (close, release) = if let Some(view) = h.aperture {
            // Start from a visible open hand. Require agreement in both eyes,
            // thumb adduction and at least two other fingers extended. Stereo
            // depth is noisy on an occluded fingertip but rules out gross
            // separation. This is a gesture candidate, not physical contact.
            self.opening = self.pinched
                && (view.separating()
                    || view.partial_open()
                    || view.thumb_retreat(self.last_thumb));
            self.last_thumb = Some(view.thumb_to_knuckle);
            // Stop immediately, but only commit to parking after a sustained
            // curl. Brief threshold crossings may resume aim on a relaxed hand.
            // Below one palm length the tips have folded back past the
            // knuckles. With a tucked thumb, stop sooner to protect against
            // accidental motion while the pose resembles a fist.
            let curled = view.extension < 1.0 || (view.extension < 1.15 && view.smaller < 0.70);
            if !self.pinched && curled {
                self.armed = false;
                let since = *self.curl_since.get_or_insert(t);
                if t - since >= CURL_MS {
                    self.pointer = Pointer::Parked;
                } else if self.pointing() {
                    self.pointer = Pointer::Paused;
                }
            } else {
                self.curl_since = None;
                if self.pointing() {
                    self.pointer = if self.armed || view.smaller >= 0.70 {
                        Pointer::Moving
                    } else {
                        Pointer::Paused
                    };
                }
            }
            // Repositioning can briefly stretch the estimated fingers.
            // Require a clearer spread to unpark than to start a normal pinch.
            let extension = if self.repositioning() { 1.50 } else { 1.30 };
            let open = view.smaller >= 0.85 && view.extension >= extension;
            if open {
                let start = *self.open_since.get_or_insert(t);
                self.armed |= t - start >= 60;
                if self.armed {
                    self.pointer = Pointer::Moving;
                }
            } else {
                self.open_since = None;
            }
            // A rotated thumb can touch the index farther from the
            // knuckle. Require tight agreement in both images and depth.
            let close = self.armed
                && view.extension >= 1.30
                && ((view.larger <= 0.62 && view.thumb_to_knuckle <= 0.55 && gap <= 65.)
                    || (view.larger <= 0.25 && view.thumb_to_knuckle <= 0.70 && gap <= CLOSE_MM));
            // Both images showing a clear opening ends the pinch immediately.
            // Only tolerate contradictory observations on an established
            // pinch while both eyes still see a hand.
            let release = open || (self.pinched && self.release.update(t, view, gap));
            if release {
                self.release = Release::default();
            }
            (close, release)
        } else {
            (gap <= CLOSE_MM, gap >= RELEASE_MM)
        };
        if release {
            self.pinched = false;
        }
        if close && !self.pinched {
            let start = *self.close_since.get_or_insert(t);
            if t - start >= HOLD_MS {
                self.pinched = true;
                self.pointer = Pointer::Idle;
                self.armed = false;
            }
        } else {
            self.close_since = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hand(id: u64, ms: u64, gap: f32) -> Hand {
        let mut points = std::array::from_fn(|i| [i as f32, 0., 0.]);
        points[8] = [4., 0., gap];
        Hand::from_mm(id, ms, points).unwrap()
    }

    #[test]
    fn measures_thumb_to_each_tip_in_three_dimensions() {
        let mut p = *hand(1, 0, 0.).joints_mm();
        p[8] = [6., 3., 6.];
        let h = Hand::from_mm(1, 0, p).unwrap();
        assert_eq!(h.thumb_distances_mm(), [7., 8., 12., 16.]);
        assert_eq!(h.pinch_gap_mm(), 7.);
    }

    #[test]
    fn maps_openxr_metres_and_requires_only_selected_positions() {
        let mut xr = std::array::from_fn(|i| Some([i as f32 / 1000., 0., -0.125]));
        for skipped in [0, 6, 11, 16, 21] {
            xr[skipped] = None;
        }
        let h = Hand::from_openxr(1, 0, xr).unwrap();
        let selected = (1..26).filter(|i| xr[*i].is_some());
        for (point, expected) in h.joints_mm().iter().zip(selected) {
            assert!((point[0] - expected as f32).abs() < 0.001);
            assert_eq!(point[2], -125.);
        }
        xr[10] = None;
        assert!(Hand::from_openxr(1, 0, xr).is_none());
    }

    #[test]
    fn rejects_missing_geometry_and_nonfinite_coordinates() {
        assert!(Hand::from_mm(1, 0, [[0.; 3]; 21]).is_none());
        assert!(Hand::from_openxr(1, 0, [Some([f32::MAX; 3]); 26]).is_none());
        let mut p = *hand(1, 0, 10.).joints_mm();
        p[14][1] = f32::NAN;
        assert!(Hand::from_mm(1, 0, p).is_none());
        p[14][1] = 0.;
        p[4][0] = -f32::MAX;
        p[8][0] = f32::MAX;
        assert!(Hand::from_mm(1, 0, p).is_none());
    }

    #[test]
    fn requires_sustained_index_pinch_then_uses_a_wider_release_gap() {
        let mut p = Preview::default();
        for (ms, gap, active) in [
            (0, 10., false),
            (20, 30., false),
            (40, 24., false),
            (79, 24., false),
            (80, 24., true),
            (90, 35., true),
            (95, 36., false),
        ] {
            assert_eq!(p.update(ms, Some(&hand(1, ms, gap))), Some(active));
        }
    }

    #[test]
    fn changing_hand_losing_tracking_or_skipping_frames_clears_the_latch() {
        let mut p = Preview::default();
        let h = |id, ms| hand(id, ms, 10.);
        assert_eq!(p.update(0, Some(&h(1, 0))), Some(false));
        assert_eq!(p.update(40, Some(&h(1, 40))), Some(true));
        assert_eq!(p.update(41, Some(&h(2, 41))), Some(false));
        assert_eq!(p.update(81, Some(&h(2, 81))), Some(true));
        assert_eq!(p.update(82, None), None);
        assert_eq!(p.update(83, Some(&h(2, 83))), Some(false));
        assert_eq!(p.update(200, Some(&h(2, 200))), Some(false));
    }

    #[test]
    fn duplicate_future_stale_and_out_of_order_frames_cannot_advance_hold() {
        let mut p = Preview::default();
        let h = |ms| hand(1, ms, 10.);
        assert_eq!(p.update(0, Some(&h(0))), Some(false));
        assert_eq!(p.update(50, Some(&h(0))), Some(false));
        assert_eq!(p.update(51, Some(&h(52))), None);
        assert_eq!(p.update(52, Some(&h(52))), Some(false));
        assert_eq!(p.update(53, Some(&h(51))), None);
        assert_eq!(p.update(100, Some(&h(100))), Some(false));
        assert_eq!(p.update(300, Some(&h(150))), None);
        assert_eq!(p.update(301, Some(&h(301))), Some(false));
    }
    fn stereo(ms: u64, gap: f32, ratios: [f32; 4]) -> Hand {
        hand(1, ms, gap).with_aperture(ratios).unwrap()
    }

    #[test]
    fn separated_then_pinched_in_both_views_despite_noisy_depth() {
        let mut p = Preview::default();
        let open = [1.08, 1.25, 0.85, 1.7];
        let close = [0.48, 0.57, 0.41, 1.64];
        for (ms, gap, pose, active) in [
            (0, 44., close, false),
            (55, 40., close, false),
            (110, 110., open, false),
            (180, 112., open, false),
            (210, 42., close, false),
            (246, 45., close, false),
            (282, 51., close, true),
            (320, 71., close, true),
            (360, 105., open, false),
            (425, 101., open, false),
            (465, 53., close, false),
            (505, 45., close, true),
        ] {
            assert_eq!(
                p.update(ms, Some(&stereo(ms, gap, pose))),
                Some(active),
                "at {ms}"
            );
        }
        assert_eq!(p.update(506, None), None);
        assert!(p.frozen());
        assert_eq!(p.update(706, None), None);
        assert!(!p.frozen());
        for ms in [720, 770, 810] {
            assert_eq!(p.update(ms, Some(&stereo(ms, 44., close))), Some(false));
        }
    }

    #[test]
    fn a_rotated_thumb_needs_close_tips_in_both_views_and_in_depth() {
        for (gap, ratios, expect) in [
            (14., [0.14, 0.21, 0.56, 1.71], true),
            (10., [0.10, 0.15, 0.66, 1.65], true),
            (25., [0.10, 0.15, 0.66, 1.65], false),
            (10., [0.10, 0.28, 0.66, 1.65], false),
            (10., [0.10, 0.15, 0.74, 1.65], false),
            (10., [0.10, 0.15, 0.66, 1.20], false),
        ] {
            let mut p = Preview::default();
            for t in [0, 50] {
                assert_eq!(p.update(t, Some(&stereo(t, gap, ratios))), Some(false));
            }
            for t in [100, 160] {
                p.update(t, Some(&stereo(t, 110., [1.05, 1.20, 0.8, 1.70])));
            }
            for t in [200, 236] {
                assert_eq!(p.update(t, Some(&stereo(t, gap, ratios))), Some(false));
            }
            assert_eq!(p.update(272, Some(&stereo(272, gap, ratios))), Some(expect));
        }
    }

    #[test]
    fn apparent_overlap_fist_and_weak_geometry_do_not_arm_a_pinch() {
        for (gap, ratios) in [
            (20., [0.12, 0.92, 0.42, 1.6]),
            (30., [0.42, 0.56, 0.40, 1.1]),
            (85., [0.10, 0.28, 0.41, 1.6]),
            (22., [0.51, 0.58, 0.81, 1.7]),
        ] {
            let mut p = Preview::default();
            for ms in [0, 60] {
                p.update(ms, Some(&stereo(ms, 101., [1., 1.1, 0.85, 1.68])));
            }
            for ms in [110, 160, 220] {
                assert_eq!(p.update(ms, Some(&stereo(ms, gap, ratios))), Some(false));
            }
        }
        assert!(
            hand(1, 0, 40.)
                .with_aperture([0.4, f32::NAN, 0.2, 1.7])
                .is_none()
        );
    }

    fn holding() -> Preview {
        let mut p = Preview::default();
        for ms in [0, 60] {
            p.update(ms, Some(&stereo(ms, 110., [1.05, 1.2, 0.8, 1.7])));
        }
        for ms in [90, 130] {
            p.update(ms, Some(&stereo(ms, 52., [0.41, 0.52, 0.38, 1.68])));
        }
        assert!(p.pinched);
        p
    }

    #[test]
    fn a_partial_opening_freezes_then_releases_but_a_thumb_twitch_does_not() {
        for view in [[0.74, 0.76, 0.58, 1.56], [0.56, 0.63, 0.73, 1.55]] {
            let mut p = holding();
            for t in [165, 200, 235] {
                assert_eq!(p.update(t, Some(&stereo(t, 68., view))), Some(true));
                assert!(p.opening());
            }
            assert_eq!(p.update(285, Some(&stereo(285, 68., view))), Some(false));
        }
        let mut p = holding();
        for t in (165..500).step_by(35) {
            assert_eq!(
                p.update(t, Some(&stereo(t, 35., [0.23, 0.32, 0.65, 1.6]))),
                Some(true)
            );
            assert_eq!(p.opening(), t == 165);
        }
    }

    #[test]
    fn conflicting_depth_cannot_shorten_a_later_opening() {
        let mut p = holding();
        for t in [160, 195, 230] {
            assert_eq!(
                p.update(t, Some(&stereo(t, 110., [0.20, 0.35, 0.41, 1.5]))),
                Some(true)
            );
        }
        assert_eq!(
            p.update(265, Some(&stereo(265, 67., [0.48, 0.85, 0.54, 1.6]))),
            Some(true)
        );
        assert_eq!(p.update(300, Some(&closed(300))), Some(true));
    }

    #[test]
    fn movement_can_corrupt_depth_without_opening_the_fingers() {
        let mut p = holding();
        for (ms, gap, pose) in [
            (167, 98., [0.56, 0.61, 0.34, 1.66]),
            (204, 120., [0.51, 0.57, 0.35, 1.72]),
            (241, 105., [0.48, 0.56, 0.37, 1.65]),
            (278, 80., [0.58, 0.68, 0.38, 1.63]),
            (315, 100., [0.32, 0.91, 0.4, 1.67]),
            (352, 42., [0.22, 0.52, 0.3, 1.76]),
        ] {
            assert_eq!(
                p.update(ms, Some(&stereo(ms, gap, pose))),
                Some(true),
                "at {ms}"
            );
            assert!(!p.armed());
        }
        assert_eq!(
            p.update(389, Some(&stereo(389, 113., [1.03, 1.19, 0.78, 1.6]))),
            Some(false)
        );
        assert!(!p.armed());
    }

    #[test]
    fn persistent_disagreement_expires_and_a_loss_during_it_resets_immediately() {
        for (gap, pose) in [
            (135., [0.3, 0.52, 0.38, 1.6]),
            (54., [0.4, 0.91, 0.72, 1.58]),
            (40., [0.38, 0.51, 0.42, 1.0]),
        ] {
            let mut p = holding();
            for ms in (150..=450).step_by(25) {
                p.update(ms, Some(&stereo(ms, gap, pose)));
            }
            assert!(!p.pinched);
            assert!(!p.armed());
        }
        let mut p = holding();
        p.update(150, Some(&stereo(150, 110., [0.34, 0.62, 0.37, 1.74])));
        assert_eq!(p.update(175, None), None);
        assert_eq!(
            p.update(200, Some(&stereo(200, 44., [0.4, 0.49, 0.38, 1.74]))),
            Some(false)
        );
    }

    fn closed(ms: u64) -> Hand {
        stereo(ms, 52., [0.41, 0.52, 0.38, 1.68])
    }

    fn marginal(ms: u64) -> Hand {
        stereo(ms, 74., [0.628, 0.741, 0.424, 1.79])
    }

    #[test]
    fn isolated_marginal_view_keeps_only_the_last_reliable_deadline() {
        for (arrival, recovered) in [(330, true), (331, false)] {
            let mut p = holding();
            assert_eq!(p.update(165, Some(&marginal(165))), Some(true));
            assert_eq!(p.update(200, None), None);
            assert!(p.frozen());
            assert_eq!(p.update(235, Some(&closed(235))), None);
            assert_eq!(p.update(240, Some(&closed(235))), None);
            assert_eq!(p.update(250, None), None);
            assert_eq!(p.update(275, Some(&closed(275))), None);
            assert!(p.frozen());
            assert_eq!(p.expired(arrival), !recovered);
            assert_eq!(p.update(arrival, Some(&closed(310))), Some(recovered));
        }
    }

    #[test]
    fn repeated_marginal_views_or_opening_cues_prevent_recovery() {
        for h in [
            marginal(200),
            stereo(200, 74., [0.74, 0.76, 0.58, 1.56]),
            stereo(200, 35., [0.23, 0.32, 0.65, 1.6]),
            stereo(200, 110., [1., 1.2, 0.81, 1.6]),
        ] {
            let mut p = holding();
            p.update(165, Some(&marginal(165)));
            p.update(200, Some(&h));
            p.update(235, None);
            assert!(!p.frozen());
            for ms in [270, 305] {
                assert_eq!(p.update(ms, Some(&closed(ms))), Some(false));
            }
        }
    }

    #[test]
    fn a_marginal_view_or_replacement_cannot_confirm_a_return() {
        let mut replacement = closed(270);
        replacement.id += 1;
        for h in [marginal(270), replacement] {
            let mut p = holding();
            p.update(165, Some(&marginal(165)));
            p.update(200, None);
            assert_eq!(p.update(235, Some(&closed(235))), None);
            assert_eq!(p.update(270, Some(&h)), Some(false));
            assert!(!p.frozen());
        }
    }

    #[test]
    fn missing_data_freezes_only_a_confirmed_optical_hold() {
        let mut p = holding();
        assert_eq!(p.update(167, None), None);
        assert!(p.frozen());
        assert_eq!(p.update(204, None), None);
        let h = stereo(241, 75., [0.58, 0.63, 0.38, 1.7]);
        assert_eq!(p.update(241, Some(&h)), None);
        assert!(p.frozen());
        assert_eq!(p.update(278, Some(&closed(278))), Some(true));
        assert!(!p.frozen());
        assert!(!p.armed());
        let open = stereo(315, 113., [1.03, 1.19, 0.78, 1.6]);
        assert_eq!(p.update(315, Some(&open)), Some(false));
    }

    #[test]
    fn a_skip_needs_two_independent_fresh_returns_within_one_deadline() {
        let mut p = holding();
        assert_eq!(p.update(241, Some(&closed(241))), None);
        assert!(p.frozen());
        assert_eq!(p.update(250, Some(&closed(241))), None);
        assert!(p.frozen());
        assert_eq!(p.update(270, None), None);
        assert_eq!(p.update(310, Some(&closed(310))), None);
        assert_eq!(p.update(331, Some(&closed(330))), Some(false));
        assert!(!p.frozen());
        for ms in [370, 410, 450] {
            assert_eq!(p.update(ms, Some(&closed(ms))), Some(false));
        }
    }

    #[test]
    fn no_resume_on_open_replacement_stale_or_backwards_data() {
        let mut replacement = closed(205);
        replacement.id += 1;
        for h in [
            replacement,
            stereo(205, 110., [1., 1.2, 0.81, 1.6]),
            stereo(205, 50., [0.42, 0.93, 0.5, 1.6]),
            stereo(205, 50., [0.4, 0.5, 0.42, 1.0]),
            closed(99),
            closed(300),
        ] {
            let mut p = holding();
            p.update(165, None);
            assert!(p.frozen());
            assert_ne!(p.update(205, Some(&h)), Some(true));
            assert!(!p.frozen());
            assert_eq!(p.update(241, Some(&closed(241))), Some(false));
        }
    }

    #[test]
    fn no_recovery_during_entry_or_weak_projected_closure() {
        let mut p = Preview::default();
        for ms in [0, 60] {
            p.update(ms, Some(&stereo(ms, 110., [1.05, 1.2, 0.8, 1.7])));
        }
        p.update(90, Some(&closed(90)));
        p.update(120, None);
        assert!(!p.frozen());
        for ms in [140, 180, 220] {
            assert_eq!(p.update(ms, Some(&closed(ms))), Some(false));
        }
        let mut p = holding();
        p.update(165, Some(&stereo(165, 110., [0.38, 0.55, 0.38, 1.7])));
        p.update(200, None);
        assert!(!p.frozen());
    }

    #[test]
    fn narrow_pinch_with_rotated_thumb_still_needs_agreement_in_depth() {
        for (gap, recovered) in [(40., true), (76., false)] {
            let mut p = holding();
            p.update(165, None);
            for ms in [205, 241] {
                let h = stereo(ms, gap, [0.34, 0.38, 0.72, 1.70]);
                p.update(ms, Some(&h));
            }
            assert_eq!(p.pinched, recovered);
        }
    }

    #[test]
    fn one_depth_outlier_does_not_move_the_last_reliable_deadline() {
        for (arrival, recovered) in [(330, true), (331, false)] {
            let mut p = holding();
            p.update(165, Some(&stereo(165, 103., [0.23, 0.39, 0.4, 1.7])));
            p.update(201, None);
            assert!(p.frozen());
            p.update(275, Some(&closed(275)));
            assert_eq!(p.update(arrival, Some(&closed(310))), Some(recovered));
        }
    }
}
