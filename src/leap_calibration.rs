use crate::spatial::{
    LeapCalibrationStep, LeapFingerTarget, LeapTrackingState, LeapTrackingTelemetry,
};

const FOREGROUND_DELTA: u8 = 36;
const MIN_STEREO_SCORE: f32 = 0.60;
const REQUIRED_STABLE_FRAMES: usize = 3;
const TRACKING_LOST_GRACE_FRAMES: u8 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeapCalibrationCommand {
    Start,
    Cancel,
    CaptureStep,
    Reset,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct LeapFpsSnapshot {
    pub capture_fps: f32,
    pub tracking_fps: f32,
    pub preview_fps: f32,
}

#[derive(Debug)]
pub struct LeapCalibratedTracker {
    calibration_step: LeapCalibrationStep,
    capture_requested: bool,
    profile: Option<CalibrationProfile>,
    temporal_history: Vec<LeapTrackingState>,
    last_stable_state: Option<LeapTrackingState>,
    tracking_lost_frames_remaining: u8,
    false_positive_clean_frames: usize,
}

#[derive(Debug, Clone)]
struct CalibrationProfile {
    background: StereoBackground,
    palm: Option<ShapeProfile>,
    pointing: Option<PointingProfile>,
}

#[derive(Debug, Clone)]
struct StereoBackground {
    width: u32,
    height: u32,
    left: Vec<u8>,
    right: Vec<u8>,
}

#[derive(Debug, Clone)]
struct ShapeProfile {
    area: RangeProfile,
    width: RangeProfile,
    height: RangeProfile,
    aspect: RangeProfile,
}

#[derive(Debug, Clone)]
struct PointingProfile {
    shape: ShapeProfile,
    extension_ratio: RangeProfile,
}

#[derive(Debug, Clone)]
struct RangeProfile {
    min: f32,
    max: f32,
}

#[derive(Debug, Clone)]
struct EyeForeground {
    pixels: u32,
    min_x: u32,
    min_y: u32,
    max_x: u32,
    max_y: u32,
    centroid_x: f32,
    centroid_y: f32,
    top_contour_x: f32,
    top_contour_y: u32,
}

#[derive(Debug, Clone)]
struct ComponentStats {
    pixels: u32,
    min_x: u32,
    min_y: u32,
    max_x: u32,
    max_y: u32,
    sum_x: f32,
    sum_y: f32,
    top_contour_x_sum: f32,
    top_contour_pixels: u32,
    top_contour_y: u32,
}

#[derive(Debug, Clone)]
struct StereoForeground {
    left: EyeForeground,
    right: EyeForeground,
    stereo_score: f32,
}

#[derive(Debug, Clone)]
struct ShapeMetrics {
    area: f32,
    width: f32,
    height: f32,
    aspect: f32,
    extension_ratio: f32,
}

#[derive(Debug, Clone)]
struct FrameScore {
    candidate_state: LeapTrackingState,
    reason: String,
    shape_score: f32,
    stereo_score: f32,
    fingertip: Option<LeapFingerTarget>,
}

#[derive(Debug, Clone)]
struct TemporalState {
    state: LeapTrackingState,
    temporal_score: f32,
}

impl LeapCalibratedTracker {
    pub fn new() -> Self {
        Self {
            calibration_step: LeapCalibrationStep::Idle,
            capture_requested: false,
            profile: None,
            temporal_history: Vec::new(),
            last_stable_state: None,
            tracking_lost_frames_remaining: 0,
            false_positive_clean_frames: 0,
        }
    }

    pub fn handle_command(&mut self, command: LeapCalibrationCommand) {
        match command {
            LeapCalibrationCommand::Start => {
                self.calibration_step = LeapCalibrationStep::EmptyScene;
                self.capture_requested = false;
                self.profile = None;
                self.temporal_history.clear();
                self.last_stable_state = None;
                self.tracking_lost_frames_remaining = 0;
                self.false_positive_clean_frames = 0;
            }
            LeapCalibrationCommand::Cancel => {
                self.calibration_step = LeapCalibrationStep::Idle;
                self.capture_requested = false;
                self.profile = None;
                self.temporal_history.clear();
                self.last_stable_state = None;
                self.tracking_lost_frames_remaining = 0;
                self.false_positive_clean_frames = 0;
            }
            LeapCalibrationCommand::Reset => {
                self.calibration_step = LeapCalibrationStep::Idle;
                self.capture_requested = false;
                self.profile = None;
                self.temporal_history.clear();
                self.last_stable_state = None;
                self.tracking_lost_frames_remaining = 0;
                self.false_positive_clean_frames = 0;
            }
            LeapCalibrationCommand::CaptureStep => {
                if !matches!(
                    self.calibration_step,
                    LeapCalibrationStep::Idle | LeapCalibrationStep::Complete
                ) {
                    self.capture_requested = true;
                }
            }
        }
    }

    pub fn process_frame(
        &mut self,
        frame: u64,
        width: u32,
        height: u32,
        bytes: &[u8],
        fps: LeapFpsSnapshot,
    ) -> LeapTrackingTelemetry {
        let (left, right) = split_luma(width, height, bytes);
        let capture_requested = self.capture_requested;
        if capture_requested {
            self.capture_current_step(width, height, &left, &right);
            self.capture_requested = false;
        }

        if matches!(
            self.calibration_step,
            LeapCalibrationStep::VerifyNoFalsePositives
        ) && !capture_requested
        {
            self.validate_false_positive_frame(width, height, &left, &right);
        }

        let score = self.score_frame(width, height, &left, &right);
        let temporal = self.push_temporal_state(score.candidate_state);
        self.tracking_telemetry(frame, score, temporal, fps)
    }

    fn capture_current_step(&mut self, width: u32, height: u32, left: &[u8], right: &[u8]) {
        match self.calibration_step {
            LeapCalibrationStep::EmptyScene => {
                self.profile = Some(CalibrationProfile {
                    background: StereoBackground {
                        width,
                        height,
                        left: left.to_vec(),
                        right: right.to_vec(),
                    },
                    palm: None,
                    pointing: None,
                });
                self.calibration_step = LeapCalibrationStep::OpenPalm;
                self.temporal_history.clear();
                self.last_stable_state = None;
                self.tracking_lost_frames_remaining = 0;
                self.false_positive_clean_frames = 0;
            }
            LeapCalibrationStep::OpenPalm => {
                let Some(profile) = self.profile.as_mut() else {
                    return;
                };
                let Some(stereo) =
                    stereo_foreground(width, height, left, right, &profile.background)
                else {
                    return;
                };
                profile.palm = Some(ShapeProfile::from_metrics(&stereo.metrics(), 0.35));
                self.calibration_step = LeapCalibrationStep::PointFinger;
                self.temporal_history.clear();
                self.last_stable_state = None;
                self.tracking_lost_frames_remaining = 0;
                self.false_positive_clean_frames = 0;
            }
            LeapCalibrationStep::PointFinger => {
                let Some(profile) = self.profile.as_mut() else {
                    return;
                };
                let Some(stereo) =
                    stereo_foreground(width, height, left, right, &profile.background)
                else {
                    return;
                };
                let metrics = stereo.metrics();
                profile.pointing = Some(PointingProfile {
                    shape: ShapeProfile::from_metrics(&metrics, 0.35),
                    extension_ratio: RangeProfile::around(metrics.extension_ratio, 0.30, 0.20),
                });
                self.calibration_step = LeapCalibrationStep::VerifyNoFalsePositives;
                self.temporal_history.clear();
                self.last_stable_state = None;
                self.tracking_lost_frames_remaining = 0;
                self.false_positive_clean_frames = 0;
            }
            LeapCalibrationStep::VerifyNoFalsePositives => {
                let score = self.score_frame(width, height, left, right);
                if !matches!(
                    score.candidate_state,
                    LeapTrackingState::Palm | LeapTrackingState::Pointing
                ) {
                    self.calibration_step = LeapCalibrationStep::Complete;
                    self.temporal_history.clear();
                    self.last_stable_state = None;
                    self.tracking_lost_frames_remaining = 0;
                    self.false_positive_clean_frames = REQUIRED_STABLE_FRAMES;
                }
            }
            LeapCalibrationStep::Idle | LeapCalibrationStep::Complete => {}
        }
    }

    fn validate_false_positive_frame(
        &mut self,
        width: u32,
        height: u32,
        left: &[u8],
        right: &[u8],
    ) {
        let score = self.score_frame(width, height, left, right);
        if matches!(
            score.candidate_state,
            LeapTrackingState::Palm | LeapTrackingState::Pointing
        ) {
            self.false_positive_clean_frames = 0;
            return;
        }

        self.false_positive_clean_frames = self.false_positive_clean_frames.saturating_add(1);
        if self.false_positive_clean_frames >= REQUIRED_STABLE_FRAMES {
            self.calibration_step = LeapCalibrationStep::Complete;
            self.temporal_history.clear();
            self.last_stable_state = None;
            self.tracking_lost_frames_remaining = 0;
        }
    }

    fn score_frame(&self, width: u32, height: u32, left: &[u8], right: &[u8]) -> FrameScore {
        let Some(profile) = &self.profile else {
            return FrameScore::new(
                LeapTrackingState::NoHand,
                "Calibration required",
                0.0,
                0.0,
                None,
            );
        };

        if profile.background.width != width || profile.background.height != height {
            return FrameScore::new(
                LeapTrackingState::Uncertain,
                "Calibrated frame size mismatch",
                0.0,
                0.0,
                None,
            );
        }

        let left_foreground = foreground_candidate(width, height, left, &profile.background.left);
        let right_foreground =
            foreground_candidate(width, height, right, &profile.background.right);
        let stereo = match (left_foreground, right_foreground) {
            (None, None) => {
                return FrameScore::new(
                    LeapTrackingState::NoHand,
                    "No foreground above calibrated background",
                    0.0,
                    0.0,
                    None,
                );
            }
            (Some(foreground), None) | (None, Some(foreground)) => {
                let shape_score = profile
                    .palm
                    .as_ref()
                    .map(|palm| palm.score(&foreground.metrics()))
                    .unwrap_or(0.0);
                return FrameScore::new(
                    LeapTrackingState::Uncertain,
                    "Foreground missing in one eye",
                    shape_score,
                    0.0,
                    None,
                );
            }
            (Some(left), Some(right)) => StereoForeground::new(left, right, width, height),
        };

        if stereo.stereo_score < MIN_STEREO_SCORE {
            return FrameScore::new(
                LeapTrackingState::Uncertain,
                "Stereo foreground disagreement",
                0.0,
                stereo.stereo_score,
                None,
            );
        }

        let metrics = stereo.metrics();
        if let Some(pointing) = &profile.pointing {
            let pointing_score = pointing.score(&metrics);
            if pointing.matches(&metrics) && pointing_score >= MIN_STEREO_SCORE {
                return FrameScore::new(
                    LeapTrackingState::Pointing,
                    "Pointing candidate stable shape and stereo",
                    pointing_score,
                    stereo.stereo_score,
                    Some(stereo.fingertip(width, height)),
                );
            }
        }

        let Some(palm) = &profile.palm else {
            return FrameScore::new(
                LeapTrackingState::Uncertain,
                "Open-palm calibration required",
                0.0,
                stereo.stereo_score,
                None,
            );
        };

        let palm_score = palm.score(&metrics);
        if palm.matches(&metrics) && palm_score >= MIN_STEREO_SCORE {
            return FrameScore::new(
                LeapTrackingState::Palm,
                "Palm candidate stable shape and stereo",
                palm_score,
                stereo.stereo_score,
                None,
            );
        }

        FrameScore::new(
            LeapTrackingState::Uncertain,
            "Foreground outside calibrated palm range",
            palm_score,
            stereo.stereo_score,
            None,
        )
    }

    fn push_temporal_state(&mut self, candidate_state: LeapTrackingState) -> TemporalState {
        self.temporal_history.push(candidate_state);
        if self.temporal_history.len() > REQUIRED_STABLE_FRAMES {
            self.temporal_history.remove(0);
        }

        let matching = self
            .temporal_history
            .iter()
            .rev()
            .take(REQUIRED_STABLE_FRAMES)
            .filter(|&&state| state == candidate_state)
            .count();
        let temporal_score = matching as f32 / REQUIRED_STABLE_FRAMES as f32;

        if matches!(
            candidate_state,
            LeapTrackingState::Palm | LeapTrackingState::Pointing
        ) && matching >= REQUIRED_STABLE_FRAMES
        {
            self.last_stable_state = Some(candidate_state);
            self.tracking_lost_frames_remaining = TRACKING_LOST_GRACE_FRAMES;
            TemporalState {
                state: candidate_state,
                temporal_score,
            }
        } else if matches!(
            candidate_state,
            LeapTrackingState::NoHand | LeapTrackingState::Uncertain
        ) && self.last_stable_state.is_some()
            && self.tracking_lost_frames_remaining > 0
        {
            self.tracking_lost_frames_remaining =
                self.tracking_lost_frames_remaining.saturating_sub(1);
            if self.tracking_lost_frames_remaining == 0 {
                self.last_stable_state = None;
            }
            TemporalState {
                state: LeapTrackingState::TrackingLost,
                temporal_score,
            }
        } else if matches!(candidate_state, LeapTrackingState::NoHand) {
            self.last_stable_state = None;
            self.tracking_lost_frames_remaining = 0;
            TemporalState {
                state: LeapTrackingState::NoHand,
                temporal_score: 1.0,
            }
        } else {
            TemporalState {
                state: LeapTrackingState::Uncertain,
                temporal_score,
            }
        }
    }

    fn tracking_telemetry(
        &self,
        frame: u64,
        score: FrameScore,
        temporal: TemporalState,
        fps: LeapFpsSnapshot,
    ) -> LeapTrackingTelemetry {
        let confidence = match temporal.state {
            LeapTrackingState::NoHand => 0.0,
            LeapTrackingState::Uncertain => (score.shape_score * 0.45
                + score.stereo_score * 0.35
                + temporal.temporal_score * 0.20)
                .clamp(0.0, 1.0),
            LeapTrackingState::Palm | LeapTrackingState::Pointing => (score.shape_score * 0.40
                + score.stereo_score * 0.30
                + temporal.temporal_score * 0.30)
                .clamp(0.0, 1.0),
            LeapTrackingState::TrackingLost => 0.0,
        };

        let fingertip = if matches!(temporal.state, LeapTrackingState::Pointing) {
            score.fingertip
        } else {
            None
        };

        LeapTrackingTelemetry {
            frame,
            state: temporal.state,
            reason: score.reason,
            shape_score: score.shape_score,
            stereo_score: score.stereo_score,
            temporal_score: temporal.temporal_score,
            confidence,
            fingertip,
            calibration_step: self.calibration_step,
            calibration_progress: calibration_progress(self.calibration_step),
            mouse_locked: true,
            capture_fps: fps.capture_fps,
            tracking_fps: fps.tracking_fps,
            preview_fps: fps.preview_fps,
        }
    }
}

impl Default for LeapCalibratedTracker {
    fn default() -> Self {
        Self::new()
    }
}

fn split_luma(width: u32, height: u32, bytes: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let sample_count = width.saturating_mul(height) as usize;
    let mut left = vec![0; sample_count];
    let mut right = vec![0; sample_count];
    for idx in 0..sample_count {
        let base = idx.saturating_mul(2);
        if let Some(&value) = bytes.get(base) {
            left[idx] = value;
        }
        if let Some(&value) = bytes.get(base + 1) {
            right[idx] = value;
        }
    }
    (left, right)
}

fn foreground_candidate(
    width: u32,
    height: u32,
    luma: &[u8],
    background: &[u8],
) -> Option<EyeForeground> {
    let sample_count = width.saturating_mul(height) as usize;
    let checked_samples = sample_count.min(luma.len()).min(background.len());
    let mut foreground = vec![false; sample_count];
    for idx in 0..checked_samples {
        foreground[idx] = luma[idx].saturating_sub(background[idx]) >= FOREGROUND_DELTA;
    }

    let minimum_component_pixels = required_foreground_pixels(width, height);
    let mut visited = vec![false; sample_count];
    let mut foreground_stats = ComponentStats::new();
    for idx in 0..checked_samples {
        if visited[idx] || !foreground[idx] {
            continue;
        }

        let component = flood_component(idx, width, height, &foreground, &mut visited);
        if component.pixels >= minimum_component_pixels {
            foreground_stats.merge(&component);
        }
    }

    if foreground_stats.pixels < minimum_component_pixels {
        return None;
    }

    Some(EyeForeground {
        pixels: foreground_stats.pixels,
        min_x: foreground_stats.min_x,
        min_y: foreground_stats.min_y,
        max_x: foreground_stats.max_x,
        max_y: foreground_stats.max_y,
        centroid_x: foreground_stats.sum_x / foreground_stats.pixels as f32,
        centroid_y: foreground_stats.sum_y / foreground_stats.pixels as f32,
        top_contour_x: foreground_stats.top_contour_x_sum
            / foreground_stats.top_contour_pixels.max(1) as f32,
        top_contour_y: foreground_stats.top_contour_y,
    })
}

fn flood_component(
    start_idx: usize,
    width: u32,
    height: u32,
    foreground: &[bool],
    visited: &mut [bool],
) -> ComponentStats {
    let mut stack = vec![start_idx];
    let mut stats = ComponentStats::new();

    while let Some(idx) = stack.pop() {
        if idx >= foreground.len() || visited[idx] || !foreground[idx] {
            continue;
        }
        visited[idx] = true;

        let x = (idx as u32) % width;
        let y = (idx as u32) / width;
        stats.add(x, y);

        if x > 0 {
            stack.push(idx - 1);
        }
        if x + 1 < width {
            stack.push(idx + 1);
        }
        if y > 0 {
            stack.push(idx - width as usize);
        }
        if y + 1 < height {
            stack.push(idx + width as usize);
        }
    }

    stats
}

fn stereo_foreground(
    width: u32,
    height: u32,
    left: &[u8],
    right: &[u8],
    background: &StereoBackground,
) -> Option<StereoForeground> {
    if background.width != width || background.height != height {
        return None;
    }
    Some(StereoForeground::new(
        foreground_candidate(width, height, left, &background.left)?,
        foreground_candidate(width, height, right, &background.right)?,
        width,
        height,
    ))
}

fn required_foreground_pixels(width: u32, height: u32) -> u32 {
    (width.saturating_mul(height) / 300).clamp(4, 64)
}

fn calibration_progress(step: LeapCalibrationStep) -> f32 {
    match step {
        LeapCalibrationStep::Idle => 0.0,
        LeapCalibrationStep::EmptyScene => 0.10,
        LeapCalibrationStep::OpenPalm => 0.40,
        LeapCalibrationStep::PointFinger => 0.70,
        LeapCalibrationStep::VerifyNoFalsePositives => 0.90,
        LeapCalibrationStep::Complete => 1.0,
    }
}

impl ComponentStats {
    fn new() -> Self {
        Self {
            pixels: 0,
            min_x: u32::MAX,
            min_y: u32::MAX,
            max_x: 0,
            max_y: 0,
            sum_x: 0.0,
            sum_y: 0.0,
            top_contour_x_sum: 0.0,
            top_contour_pixels: 0,
            top_contour_y: u32::MAX,
        }
    }

    fn add(&mut self, x: u32, y: u32) {
        self.pixels = self.pixels.saturating_add(1);
        self.min_x = self.min_x.min(x);
        self.min_y = self.min_y.min(y);
        self.max_x = self.max_x.max(x);
        self.max_y = self.max_y.max(y);
        self.sum_x += x as f32;
        self.sum_y += y as f32;
        if y < self.top_contour_y {
            self.top_contour_y = y;
            self.top_contour_x_sum = x as f32;
            self.top_contour_pixels = 1;
        } else if y == self.top_contour_y {
            self.top_contour_x_sum += x as f32;
            self.top_contour_pixels = self.top_contour_pixels.saturating_add(1);
        }
    }

    fn merge(&mut self, other: &Self) {
        if other.pixels == 0 {
            return;
        }
        self.pixels = self.pixels.saturating_add(other.pixels);
        self.min_x = self.min_x.min(other.min_x);
        self.min_y = self.min_y.min(other.min_y);
        self.max_x = self.max_x.max(other.max_x);
        self.max_y = self.max_y.max(other.max_y);
        self.sum_x += other.sum_x;
        self.sum_y += other.sum_y;
        if other.top_contour_y < self.top_contour_y {
            self.top_contour_y = other.top_contour_y;
            self.top_contour_x_sum = other.top_contour_x_sum;
            self.top_contour_pixels = other.top_contour_pixels;
        } else if other.top_contour_y == self.top_contour_y {
            self.top_contour_x_sum += other.top_contour_x_sum;
            self.top_contour_pixels = self
                .top_contour_pixels
                .saturating_add(other.top_contour_pixels);
        }
    }
}

impl EyeForeground {
    fn width(&self) -> u32 {
        self.max_x.saturating_sub(self.min_x).saturating_add(1)
    }

    fn height(&self) -> u32 {
        self.max_y.saturating_sub(self.min_y).saturating_add(1)
    }

    fn metrics(&self) -> ShapeMetrics {
        let width = self.width().max(1) as f32;
        let height = self.height().max(1) as f32;
        ShapeMetrics {
            area: self.pixels as f32,
            width,
            height,
            aspect: width / height,
            extension_ratio: height / width,
        }
    }
}

impl StereoForeground {
    fn new(left: EyeForeground, right: EyeForeground, width: u32, height: u32) -> Self {
        let centroid_dx = normalized_abs_diff(left.centroid_x, right.centroid_x, width);
        let centroid_dy = normalized_abs_diff(left.centroid_y, right.centroid_y, height);
        let area_ratio = ratio_score(left.pixels as f32, right.pixels as f32);
        let box_ratio = ratio_score(left.width() as f32, right.width() as f32)
            .min(ratio_score(left.height() as f32, right.height() as f32));
        let alignment_score = (1.0 - (centroid_dx + centroid_dy) * 2.0).clamp(0.0, 1.0);
        let stereo_score =
            (alignment_score * 0.50 + area_ratio * 0.30 + box_ratio * 0.20).clamp(0.0, 1.0);
        Self {
            left,
            right,
            stereo_score,
        }
    }

    fn metrics(&self) -> ShapeMetrics {
        let left = self.left.metrics();
        let right = self.right.metrics();
        ShapeMetrics {
            area: (left.area + right.area) * 0.5,
            width: (left.width + right.width) * 0.5,
            height: (left.height + right.height) * 0.5,
            aspect: (left.aspect + right.aspect) * 0.5,
            extension_ratio: (left.extension_ratio + right.extension_ratio) * 0.5,
        }
    }

    fn fingertip(&self, width: u32, height: u32) -> LeapFingerTarget {
        let x = ((self.left.top_contour_x + self.right.top_contour_x) * 0.5).round();
        let y = self.left.top_contour_y.min(self.right.top_contour_y) as f32;
        LeapFingerTarget {
            x: normalize_coordinate(x, width),
            y: normalize_coordinate(y, height),
        }
    }
}

impl ShapeProfile {
    fn from_metrics(metrics: &ShapeMetrics, tolerance: f32) -> Self {
        Self {
            area: RangeProfile::around(metrics.area, tolerance, 4.0),
            width: RangeProfile::around(metrics.width, tolerance, 2.0),
            height: RangeProfile::around(metrics.height, tolerance, 2.0),
            aspect: RangeProfile::around(metrics.aspect, tolerance, 0.10),
        }
    }

    fn matches(&self, metrics: &ShapeMetrics) -> bool {
        self.area.contains(metrics.area)
            && self.width.contains(metrics.width)
            && self.height.contains(metrics.height)
            && self.aspect.contains(metrics.aspect)
    }

    fn score(&self, metrics: &ShapeMetrics) -> f32 {
        ((self.area.score(metrics.area)
            + self.width.score(metrics.width)
            + self.height.score(metrics.height)
            + self.aspect.score(metrics.aspect))
            / 4.0)
            .clamp(0.0, 1.0)
    }
}

impl PointingProfile {
    fn matches(&self, metrics: &ShapeMetrics) -> bool {
        self.shape.matches(metrics) && self.extension_ratio.contains(metrics.extension_ratio)
    }

    fn score(&self, metrics: &ShapeMetrics) -> f32 {
        (self.shape.score(metrics) * 0.70
            + self.extension_ratio.score(metrics.extension_ratio) * 0.30)
            .clamp(0.0, 1.0)
    }
}

impl RangeProfile {
    fn around(value: f32, tolerance: f32, floor: f32) -> Self {
        let delta = (value.abs() * tolerance).max(floor);
        Self {
            min: (value - delta).max(0.0),
            max: value + delta,
        }
    }

    fn contains(&self, value: f32) -> bool {
        value >= self.min && value <= self.max
    }

    fn score(&self, value: f32) -> f32 {
        if self.contains(value) {
            return 1.0;
        }
        let span = (self.max - self.min).max(1.0);
        let distance = if value < self.min {
            self.min - value
        } else {
            value - self.max
        };
        (1.0 - distance / span).clamp(0.0, 1.0)
    }
}

impl FrameScore {
    fn new(
        candidate_state: LeapTrackingState,
        reason: &str,
        shape_score: f32,
        stereo_score: f32,
        fingertip: Option<LeapFingerTarget>,
    ) -> Self {
        Self {
            candidate_state,
            reason: reason.into(),
            shape_score: shape_score.clamp(0.0, 1.0),
            stereo_score: stereo_score.clamp(0.0, 1.0),
            fingertip,
        }
    }
}

fn normalized_abs_diff(left: f32, right: f32, extent: u32) -> f32 {
    if extent <= 1 {
        0.0
    } else {
        ((left - right).abs() / (extent - 1) as f32).clamp(0.0, 1.0)
    }
}

fn ratio_score(left: f32, right: f32) -> f32 {
    if left <= 0.0 || right <= 0.0 {
        return 0.0;
    }
    (left.min(right) / left.max(right)).clamp(0.0, 1.0)
}

fn normalize_coordinate(value: f32, extent: u32) -> f32 {
    if extent <= 1 {
        0.0
    } else {
        (value / (extent - 1) as f32).clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    #![allow(unused_assignments)]

    use super::*;
    use crate::fusion::{FusionAction, FusionConfig, FusionState, MyoMotionSample};

    fn frame(
        width: u32,
        height: u32,
        left_lit: &[(u32, u32)],
        right_lit: &[(u32, u32)],
    ) -> Vec<u8> {
        let mut bytes = vec![12u8; width as usize * height as usize * 2];
        for &(x, y) in left_lit {
            let idx = (y * width + x) as usize * 2;
            bytes[idx] = 220;
        }
        for &(x, y) in right_lit {
            let idx = (y * width + x) as usize * 2 + 1;
            bytes[idx] = 220;
        }
        bytes
    }

    fn rect(x0: u32, y0: u32, x1: u32, y1: u32) -> Vec<(u32, u32)> {
        let mut pixels = Vec::new();
        for y in y0..=y1 {
            for x in x0..=x1 {
                pixels.push((x, y));
            }
        }
        pixels
    }

    fn pointing_shape(offset_x: u32) -> Vec<(u32, u32)> {
        let mut pixels = rect(offset_x + 7, 10, offset_x + 13, 17);
        pixels.extend(rect(offset_x + 10, 3, offset_x + 11, 10));
        pixels
    }

    fn offset_finger_pointing_shape(offset_x: u32) -> Vec<(u32, u32)> {
        let mut pixels = rect(offset_x + 10, 10, offset_x + 18, 17);
        pixels.extend(rect(offset_x + 5, 3, offset_x + 6, 10));
        pixels
    }

    fn palm_shape(offset_x: u32) -> Vec<(u32, u32)> {
        rect(offset_x + 6, 9, offset_x + 15, 18)
    }

    fn validating_tracker() -> LeapCalibratedTracker {
        let mut tracker = LeapCalibratedTracker::new();
        tracker.handle_command(LeapCalibrationCommand::Start);
        tracker.handle_command(LeapCalibrationCommand::CaptureStep);
        tracker.process_frame(
            1,
            32,
            24,
            &frame(32, 24, &[], &[]),
            LeapFpsSnapshot::default(),
        );
        tracker.handle_command(LeapCalibrationCommand::CaptureStep);
        tracker.process_frame(
            2,
            32,
            24,
            &frame(32, 24, &palm_shape(0), &palm_shape(1)),
            LeapFpsSnapshot::default(),
        );
        tracker.handle_command(LeapCalibrationCommand::CaptureStep);
        tracker.process_frame(
            3,
            32,
            24,
            &frame(32, 24, &pointing_shape(0), &pointing_shape(1)),
            LeapFpsSnapshot::default(),
        );
        tracker
    }

    fn calibrated_tracker() -> LeapCalibratedTracker {
        let mut tracker = validating_tracker();
        tracker.handle_command(LeapCalibrationCommand::CaptureStep);
        let tracking = tracker.process_frame(
            4,
            32,
            24,
            &frame(32, 24, &[], &[]),
            LeapFpsSnapshot::default(),
        );
        assert_eq!(tracking.calibration_step, LeapCalibrationStep::Complete);
        tracker
    }

    fn moving_finger(
        tracker: &mut LeapCalibratedTracker,
        frame_id: u64,
        x: u32,
    ) -> LeapTrackingTelemetry {
        let packet = frame(32, 24, &pointing_shape(x), &pointing_shape(x + 1));
        tracker.process_frame(frame_id, 32, 24, &packet, LeapFpsSnapshot::default())
    }

    fn myo_motion() -> MyoMotionSample {
        MyoMotionSample {
            dx: 7,
            dy: -3,
            mouse_active: true,
            engaged: true,
        }
    }

    #[test]
    fn pointing_during_validation_neither_moves_nor_suppresses_myo() {
        let mut tracker = validating_tracker();
        let mut fusion = FusionState::new(FusionConfig::default());
        for x in 0..5 {
            let sample = moving_finger(&mut tracker, u64::from(x) + 4, x);
            assert_eq!(
                sample.calibration_step,
                LeapCalibrationStep::VerifyNoFalsePositives
            );
            assert!(fusion.handle_leap_tracking(&sample).is_none());
        }

        let myo = fusion.handle_myo_motion(myo_motion());
        assert_eq!(myo.action, FusionAction::None);
        assert_eq!((myo.dx, myo.dy), (7, -3));
    }

    #[test]
    fn leap_owns_motion_between_frames_even_with_multiple_myo_samples() {
        let mut tracker = calibrated_tracker();
        let mut fusion = FusionState::new(FusionConfig::default());
        for x in 0..4 {
            let sample = moving_finger(&mut tracker, u64::from(x) + 5, x);
            assert!(fusion.handle_leap_tracking(&sample).is_none());
        }
        for x in 4..=5 {
            let sample = moving_finger(&mut tracker, u64::from(x) + 5, x);
            let leap = fusion.handle_leap_tracking(&sample).unwrap();
            assert_eq!(leap.action, FusionAction::LeapPointerMove);
            assert!(leap.dx > 0);
            for _ in 0..2 {
                let myo = fusion.handle_myo_motion(myo_motion());
                assert_eq!(myo.action, FusionAction::SuppressMyoMotion);
                assert_eq!((myo.dx, myo.dy), (0, 0));
            }
        }
    }

    #[test]
    fn empty_scene_calibration_reports_no_hand() {
        let mut tracker = LeapCalibratedTracker::new();
        tracker.handle_command(LeapCalibrationCommand::Start);
        tracker.handle_command(LeapCalibrationCommand::CaptureStep);
        let empty = frame(32, 24, &[], &[]);

        let tracking = tracker.process_frame(1, 32, 24, &empty, LeapFpsSnapshot::default());

        assert_eq!(tracking.calibration_step, LeapCalibrationStep::OpenPalm);
        assert_eq!(tracking.state, LeapTrackingState::NoHand);
        assert!(tracking.mouse_locked);
    }

    #[test]
    fn calibrated_static_keyboard_blob_is_rejected() {
        let mut tracker = LeapCalibratedTracker::new();
        let keyboard = rect(2, 18, 29, 21);
        let empty_with_keyboard = frame(32, 24, &keyboard, &keyboard);
        tracker.handle_command(LeapCalibrationCommand::Start);
        tracker.handle_command(LeapCalibrationCommand::CaptureStep);
        tracker.process_frame(1, 32, 24, &empty_with_keyboard, LeapFpsSnapshot::default());

        let tracking =
            tracker.process_frame(2, 32, 24, &empty_with_keyboard, LeapFpsSnapshot::default());

        assert!(matches!(
            tracking.state,
            LeapTrackingState::NoHand | LeapTrackingState::Uncertain
        ));
        assert_ne!(tracking.state, LeapTrackingState::Palm);
        assert_ne!(tracking.state, LeapTrackingState::Pointing);
    }

    #[test]
    fn stable_palm_requires_shape_and_stereo_agreement() {
        let mut tracker = LeapCalibratedTracker::new();
        tracker.handle_command(LeapCalibrationCommand::Start);
        tracker.handle_command(LeapCalibrationCommand::CaptureStep);
        tracker.process_frame(
            1,
            32,
            24,
            &frame(32, 24, &[], &[]),
            LeapFpsSnapshot::default(),
        );
        tracker.handle_command(LeapCalibrationCommand::CaptureStep);
        let left = palm_shape(0);
        let right = palm_shape(1);
        tracker.process_frame(
            2,
            32,
            24,
            &frame(32, 24, &left, &right),
            LeapFpsSnapshot::default(),
        );

        let mut latest = tracker.process_frame(
            3,
            32,
            24,
            &frame(32, 24, &left, &right),
            LeapFpsSnapshot::default(),
        );
        latest = tracker.process_frame(
            4,
            32,
            24,
            &frame(32, 24, &left, &right),
            LeapFpsSnapshot::default(),
        );
        latest = tracker.process_frame(
            5,
            32,
            24,
            &frame(32, 24, &left, &right),
            LeapFpsSnapshot::default(),
        );

        assert_eq!(latest.state, LeapTrackingState::Palm);
        assert!(
            latest.shape_score >= 0.60,
            "shape score was {}",
            latest.shape_score
        );
        assert!(
            latest.stereo_score >= 0.60,
            "stereo score was {}",
            latest.stereo_score
        );
    }

    #[test]
    fn pointing_requires_pointing_calibration_and_temporal_stability() {
        let mut tracker = LeapCalibratedTracker::new();
        tracker.handle_command(LeapCalibrationCommand::Start);
        tracker.handle_command(LeapCalibrationCommand::CaptureStep);
        tracker.process_frame(
            1,
            32,
            24,
            &frame(32, 24, &[], &[]),
            LeapFpsSnapshot::default(),
        );
        tracker.handle_command(LeapCalibrationCommand::CaptureStep);
        tracker.process_frame(
            2,
            32,
            24,
            &frame(32, 24, &palm_shape(0), &palm_shape(1)),
            LeapFpsSnapshot::default(),
        );
        tracker.handle_command(LeapCalibrationCommand::CaptureStep);
        tracker.process_frame(
            3,
            32,
            24,
            &frame(32, 24, &pointing_shape(0), &pointing_shape(1)),
            LeapFpsSnapshot::default(),
        );

        let mut latest = tracker.process_frame(
            4,
            32,
            24,
            &frame(32, 24, &pointing_shape(0), &pointing_shape(1)),
            LeapFpsSnapshot::default(),
        );
        latest = tracker.process_frame(
            5,
            32,
            24,
            &frame(32, 24, &pointing_shape(0), &pointing_shape(1)),
            LeapFpsSnapshot::default(),
        );
        latest = tracker.process_frame(
            6,
            32,
            24,
            &frame(32, 24, &pointing_shape(0), &pointing_shape(1)),
            LeapFpsSnapshot::default(),
        );

        assert_eq!(latest.state, LeapTrackingState::Pointing);
        assert!(matches!(latest.fingertip, Some(LeapFingerTarget { x, y }) if x > 0.0 && y > 0.0));
        assert!(latest.mouse_locked);
    }

    #[test]
    fn pointing_fingertip_uses_top_contour_not_hand_centroid() {
        let mut tracker = LeapCalibratedTracker::new();
        tracker.handle_command(LeapCalibrationCommand::Start);
        tracker.handle_command(LeapCalibrationCommand::CaptureStep);
        tracker.process_frame(
            1,
            32,
            24,
            &frame(32, 24, &[], &[]),
            LeapFpsSnapshot::default(),
        );
        tracker.handle_command(LeapCalibrationCommand::CaptureStep);
        tracker.process_frame(
            2,
            32,
            24,
            &frame(32, 24, &palm_shape(0), &palm_shape(1)),
            LeapFpsSnapshot::default(),
        );
        tracker.handle_command(LeapCalibrationCommand::CaptureStep);
        tracker.process_frame(
            3,
            32,
            24,
            &frame(
                32,
                24,
                &offset_finger_pointing_shape(0),
                &offset_finger_pointing_shape(1),
            ),
            LeapFpsSnapshot::default(),
        );

        let pointing = frame(
            32,
            24,
            &offset_finger_pointing_shape(0),
            &offset_finger_pointing_shape(1),
        );
        tracker.process_frame(4, 32, 24, &pointing, LeapFpsSnapshot::default());
        tracker.process_frame(5, 32, 24, &pointing, LeapFpsSnapshot::default());
        let latest = tracker.process_frame(6, 32, 24, &pointing, LeapFpsSnapshot::default());

        assert_eq!(latest.state, LeapTrackingState::Pointing);
        let fingertip = latest
            .fingertip
            .expect("stable pointing publishes fingertip");
        let expected_top_contour_x = 6.0 / 31.0;
        let hand_centroid_x = 12.0 / 31.0;
        assert!(
            (fingertip.x - expected_top_contour_x).abs() < 0.03,
            "fingertip x {} should track top contour near {}, not centroid {}",
            fingertip.x,
            expected_top_contour_x,
            hand_centroid_x
        );
        assert!(fingertip.y < 0.20, "fingertip y was {}", fingertip.y);
    }

    #[test]
    fn pointing_capture_requires_false_positive_verification_before_complete() {
        let mut tracker = LeapCalibratedTracker::new();
        tracker.handle_command(LeapCalibrationCommand::Start);
        tracker.handle_command(LeapCalibrationCommand::CaptureStep);
        tracker.process_frame(
            1,
            32,
            24,
            &frame(32, 24, &[], &[]),
            LeapFpsSnapshot::default(),
        );
        tracker.handle_command(LeapCalibrationCommand::CaptureStep);
        tracker.process_frame(
            2,
            32,
            24,
            &frame(32, 24, &palm_shape(0), &palm_shape(1)),
            LeapFpsSnapshot::default(),
        );
        tracker.handle_command(LeapCalibrationCommand::CaptureStep);

        let after_pointing_capture = tracker.process_frame(
            3,
            32,
            24,
            &frame(32, 24, &pointing_shape(0), &pointing_shape(1)),
            LeapFpsSnapshot::default(),
        );

        assert_eq!(
            after_pointing_capture.calibration_step,
            LeapCalibrationStep::VerifyNoFalsePositives
        );

        tracker.handle_command(LeapCalibrationCommand::CaptureStep);
        let blocked = tracker.process_frame(
            4,
            32,
            24,
            &frame(32, 24, &pointing_shape(0), &pointing_shape(1)),
            LeapFpsSnapshot::default(),
        );

        assert_eq!(
            blocked.calibration_step,
            LeapCalibrationStep::VerifyNoFalsePositives
        );

        tracker.handle_command(LeapCalibrationCommand::CaptureStep);
        let completed = tracker.process_frame(
            5,
            32,
            24,
            &frame(32, 24, &[], &[]),
            LeapFpsSnapshot::default(),
        );

        assert_eq!(completed.calibration_step, LeapCalibrationStep::Complete);
    }

    #[test]
    fn false_positive_verification_completes_after_consecutive_clean_live_frames() {
        let mut tracker = LeapCalibratedTracker::new();
        tracker.handle_command(LeapCalibrationCommand::Start);
        tracker.handle_command(LeapCalibrationCommand::CaptureStep);
        tracker.process_frame(
            1,
            32,
            24,
            &frame(32, 24, &[], &[]),
            LeapFpsSnapshot::default(),
        );
        tracker.handle_command(LeapCalibrationCommand::CaptureStep);
        tracker.process_frame(
            2,
            32,
            24,
            &frame(32, 24, &palm_shape(0), &palm_shape(1)),
            LeapFpsSnapshot::default(),
        );
        tracker.handle_command(LeapCalibrationCommand::CaptureStep);
        let after_pointing_capture = tracker.process_frame(
            3,
            32,
            24,
            &frame(32, 24, &pointing_shape(0), &pointing_shape(1)),
            LeapFpsSnapshot::default(),
        );
        assert_eq!(
            after_pointing_capture.calibration_step,
            LeapCalibrationStep::VerifyNoFalsePositives
        );

        let empty = frame(32, 24, &[], &[]);
        let first_clean = tracker.process_frame(4, 32, 24, &empty, LeapFpsSnapshot::default());
        assert_eq!(
            first_clean.calibration_step,
            LeapCalibrationStep::VerifyNoFalsePositives
        );
        let second_clean = tracker.process_frame(5, 32, 24, &empty, LeapFpsSnapshot::default());
        assert_eq!(
            second_clean.calibration_step,
            LeapCalibrationStep::VerifyNoFalsePositives
        );
        let completed = tracker.process_frame(6, 32, 24, &empty, LeapFpsSnapshot::default());

        assert_eq!(completed.calibration_step, LeapCalibrationStep::Complete);
    }

    #[test]
    fn unstable_pointing_does_not_publish_fingertip() {
        let mut tracker = calibrated_tracker();
        let pointing = frame(32, 24, &pointing_shape(0), &pointing_shape(1));

        let first = tracker.process_frame(10, 32, 24, &pointing, LeapFpsSnapshot::default());

        assert_eq!(first.state, LeapTrackingState::Uncertain);
        assert_eq!(first.fingertip, None);

        let second = tracker.process_frame(11, 32, 24, &pointing, LeapFpsSnapshot::default());

        assert_eq!(second.state, LeapTrackingState::Uncertain);
        assert_eq!(second.fingertip, None);

        let third = tracker.process_frame(12, 32, 24, &pointing, LeapFpsSnapshot::default());

        assert_eq!(third.state, LeapTrackingState::Pointing);
        assert!(third.fingertip.is_some());
    }

    #[test]
    fn cancel_clears_active_calibration_profile() {
        let mut tracker = calibrated_tracker();
        tracker.handle_command(LeapCalibrationCommand::Cancel);

        let tracking = tracker.process_frame(
            10,
            32,
            24,
            &frame(32, 24, &palm_shape(0), &palm_shape(1)),
            LeapFpsSnapshot::default(),
        );

        assert_eq!(tracking.calibration_step, LeapCalibrationStep::Idle);
        assert_eq!(tracking.state, LeapTrackingState::NoHand);
    }

    #[test]
    fn stable_hand_loss_reports_tracking_lost_briefly() {
        let mut tracker = calibrated_tracker();
        let palm = frame(32, 24, &palm_shape(0), &palm_shape(1));
        let empty = frame(32, 24, &[], &[]);

        tracker.process_frame(10, 32, 24, &palm, LeapFpsSnapshot::default());
        tracker.process_frame(11, 32, 24, &palm, LeapFpsSnapshot::default());
        let stable = tracker.process_frame(12, 32, 24, &palm, LeapFpsSnapshot::default());

        assert_eq!(stable.state, LeapTrackingState::Palm);

        let lost = tracker.process_frame(13, 32, 24, &empty, LeapFpsSnapshot::default());

        assert_eq!(lost.state, LeapTrackingState::TrackingLost);

        let mut settled = lost;
        for frame_id in 14..=17 {
            settled = tracker.process_frame(frame_id, 32, 24, &empty, LeapFpsSnapshot::default());
        }

        assert_eq!(settled.state, LeapTrackingState::NoHand);
    }

    #[test]
    fn one_noisy_frame_does_not_flip_to_palm() {
        let mut tracker = LeapCalibratedTracker::new();
        tracker.handle_command(LeapCalibrationCommand::Start);
        tracker.handle_command(LeapCalibrationCommand::CaptureStep);
        tracker.process_frame(
            1,
            32,
            24,
            &frame(32, 24, &[], &[]),
            LeapFpsSnapshot::default(),
        );
        tracker.handle_command(LeapCalibrationCommand::CaptureStep);
        tracker.process_frame(
            2,
            32,
            24,
            &frame(32, 24, &palm_shape(0), &palm_shape(1)),
            LeapFpsSnapshot::default(),
        );

        let noisy = tracker.process_frame(
            3,
            32,
            24,
            &frame(32, 24, &palm_shape(0), &palm_shape(1)),
            LeapFpsSnapshot::default(),
        );

        assert_ne!(noisy.state, LeapTrackingState::Palm);
        assert!(noisy.temporal_score < 1.0);
    }

    #[test]
    fn foreground_candidate_uses_primary_connected_component_not_isolated_speckles() {
        let width = 32;
        let height = 24;
        let background = vec![12u8; width as usize * height as usize];
        let mut luma = background.clone();

        for (x, y) in pointing_shape(0) {
            luma[(y * width + x) as usize] = 220;
        }

        // Real Leap frames often include small hot speckles away from the hand. They must not
        // expand the hand bounding box or steal the top-contour fingertip candidate.
        for (x, y) in [(0, 0), (31, 0), (0, 23), (31, 23)] {
            luma[(y * width + x) as usize] = 220;
        }

        let foreground = foreground_candidate(width, height, &luma, &background)
            .expect("connected pointing component should be detected");

        assert_eq!(foreground.min_x, 7);
        assert_eq!(foreground.max_x, 13);
        assert_eq!(foreground.top_contour_y, 3);
        assert!(
            (foreground.top_contour_x - 10.5).abs() < 0.01,
            "top contour x {} should come from the finger, not corner speckles",
            foreground.top_contour_x
        );
    }
}
