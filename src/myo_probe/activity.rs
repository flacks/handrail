use std::time::Duration;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Change {
    Ready,
    Onset,
    Release,
    Reset,
}

/// One 16-byte packet contains two signed, eight-channel samples. Keep only
/// aggregate noise statistics and dwell state. This detects effort, never a pose.
#[derive(Default)]
pub(super) struct Activity {
    last: [Option<Duration>; 4],
    since: Option<Duration>,
    samples: usize,
    mean: f32,
    deviation: f32,
    ready: bool,
    active: bool,
    streak: u8,
}

impl Activity {
    /// Called for each EMG notification, or with None by a watchdog even when
    /// all notifications stop. Each characteristic normally arrives every 40 ms.
    pub(super) fn step(&mut self, now: Duration, packet: Option<(usize, &[u8])>) -> Option<Change> {
        let fresh = |time: &Option<Duration>| {
            time.is_some_and(|last| now.saturating_sub(last) < Duration::from_millis(160))
        };
        if self.since.is_some() && !self.last.iter().all(fresh) {
            return self.reset();
        }
        let (index, data) = packet?;
        if data.len() != 16 {
            return self.reset();
        }
        self.last[index] = Some(now);
        if !self.last.iter().all(fresh) {
            return None;
        }
        let magnitude = data.iter().map(|&x| f32::from(x as i8).abs()).sum::<f32>() / 16.0;
        let delta = magnitude - self.mean;
        let release = (2.0 * self.deviation).max(1.5);
        let onset = 2.0 * release;
        if !self.ready {
            self.samples += 1;
            self.adapt(delta, 1.0 / self.samples as f32);
            let start = *self.since.get_or_insert(now);
            if now - start < Duration::from_secs(2) {
                return None;
            }
            // Reject a sparse baseline (normally 200 notifications in 2 s).
            if self.samples < 160 {
                return self.reset();
            }
            self.ready = true;
            return Some(Change::Ready);
        }

        // Slowly follow changes at rest. Freeze the estimate during activity.
        if !self.active && delta <= release {
            self.adapt(delta, 0.005);
        }
        let crossing = if self.active {
            delta < release
        } else {
            delta > onset
        };
        self.streak = if crossing { self.streak + 1 } else { 0 };
        // About 50 ms to engage and 80 ms to release at nominal packet rate.
        let dwell = if self.active { 8 } else { 5 };
        if self.streak < dwell {
            return None;
        }
        self.active = !self.active;
        self.streak = 0;
        Some(if self.active {
            Change::Onset
        } else {
            Change::Release
        })
    }

    fn adapt(&mut self, delta: f32, weight: f32) {
        self.mean += weight * delta;
        self.deviation += weight * (delta.abs() - self.deviation);
    }

    fn reset(&mut self) -> Option<Change> {
        *self = Self::default();
        Some(Change::Reset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(detector: &mut Activity, tick: usize, level: i8) -> Option<Change> {
        detector.step(
            Duration::from_millis(tick as u64 * 10),
            Some((tick % 4, &[level as u8; 16])),
        )
    }

    fn quiet(level: i8) -> Activity {
        let mut detector = Activity::default();
        for t in 0..203 {
            assert_eq!(feed(&mut detector, t, level), None);
        }
        assert_eq!(feed(&mut detector, 203, level), Some(Change::Ready));
        detector
    }

    #[test]
    fn personal_baseline_and_hysteresis_gate_activity_in_both_polarities() {
        for baseline in [1, 9] {
            let mut detector = quiet(baseline);
            for t in 204..224 {
                assert_eq!(feed(&mut detector, t, baseline + 2), None);
            }
            for t in 224..228 {
                assert_eq!(feed(&mut detector, t, -25), None);
            }
            assert_eq!(feed(&mut detector, 228, -25), Some(Change::Onset));
            for t in 229..250 {
                assert_eq!(feed(&mut detector, t, baseline + 2), None);
            }
            for t in 250..257 {
                assert_eq!(feed(&mut detector, t, baseline), None);
            }
            assert_eq!(feed(&mut detector, 257, baseline), Some(Change::Release));
        }
    }

    #[test]
    fn isolated_spikes_and_quiet_drift_do_not_trigger_activity() {
        let mut detector = quiet(2);
        for t in 204..1800 {
            let level = if t % 50 == 0 {
                i8::MIN
            } else {
                2 + ((t - 204) / 400) as i8
            };
            assert_eq!(feed(&mut detector, t, level), None);
        }
    }

    #[test]
    fn gaps_and_malformed_emg_clear_activity_and_require_recalibration() {
        for packet in [None, Some((1, [1u8; 15].as_slice()))] {
            let mut detector = quiet(1);
            for t in 204..208 {
                feed(&mut detector, t, 22);
            }
            assert_eq!(feed(&mut detector, 208, 22), Some(Change::Onset));
            let when = if packet.is_none() { 2300 } else { 2090 };
            assert_eq!(
                detector.step(Duration::from_millis(when), packet),
                Some(Change::Reset)
            );
            for t in 231..300 {
                assert_eq!(feed(&mut detector, t, 23), None);
            }
            assert_eq!(
                detector.step(Duration::from_millis(3200), None),
                Some(Change::Reset)
            );
        }
    }

    #[test]
    fn a_missing_emg_characteristic_prevents_calibration() {
        let mut detector = Activity::default();
        for t in (0..300).filter(|t| t % 4 != 0) {
            assert_eq!(feed(&mut detector, t, 2), None);
        }
        let mut detector = quiet(2);
        let events: Vec<_> = (204..250)
            .filter(|t| t % 4 != 1)
            .filter_map(|t| feed(&mut detector, t, 2))
            .collect();
        assert_eq!(events, [Change::Reset]);
    }
}
