# Leap Guided Calibration Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build a conservative guided Leap calibration workflow that reports truthful `No Hand`, `Uncertain`, `Palm`, and `Pointing` states before any mouse output is enabled.

**Architecture:** Add a dependency-free Rust calibrated CV layer around the existing Leap primitive detector, keep the daemon as source of truth, extend the current Cap'n Proto raw telemetry channel, and surface calibration controls/diagnostics in QML. Preview FPS is instrumented separately from tracking confidence so capture, processing, IPC, and GUI bottlenecks can be isolated.

**Tech Stack:** Rust 2024, Tokio, Cap'n Proto, v4l, Qt 6 QML, CXX-Qt 0.8, NixOS deployment to `ruin`.

---

## Scope Check

This spec touches tracking, IPC, daemon state, QML, and visual polish. Keep it as one implementation plan because these changes form one UAT slice: guided Leap calibration must produce reliable daemon telemetry and a trustworthy GUI surface. Do not add machine learning, OpenCV, imageproc, proprietary Ultraleap runtime, or mouse movement output in this plan.

---

## File Structure

### New files

- `src/leap_calibration.rs` — dependency-free calibrated CV state machine, synthetic frame helpers, calibration profile, temporal smoothing, and tracking telemetry generation.

### Modified files

- `src/lib.rs` — export `leap_calibration` for library tests and GUI builds.
- `src/main.rs` — include `leap_calibration`, add Leap calibration commands, pass a control channel into the blocking Leap capture task, publish calibrated tracking telemetry, and instrument capture/tracking/preview FPS.
- `src/spatial.rs` — add calibrated Leap state/step enums, tracking telemetry struct, optional fingertip target, and calibrated presence interaction labels.
- `proto/handrail.capnp` — append calibration command and calibrated tracking fields to the existing schema.
- `src/ipc.rs` — encode/decode new calibration commands and `RawTelemetry::LeapTracking` using existing `RawTelemetryUpdate` transport.
- `src/gui/state.rs` — store calibrated tracking telemetry, produce Leap calibration commands, format diagnostics, and add QML regression tests.
- `src/gui/qobjects.rs` — expose calibrated Leap properties/invokables to QML and sync them from `GuiState`.
- `qml/Handrail/components/LeapPreview.qml` — show calibrated state, tracking scores, FPS, fingertip, and mouse lock alongside existing stereo preview.
- `qml/Handrail/pages/CalibrationPage.qml` — add Leap calibration stepper and capture/reset controls while preserving existing Myo mapping controls.
- `qml/Handrail/pages/MissionControlPage.qml` — pass calibrated Leap tracking properties into `LeapPreview`.
- `qml/Handrail/pages/ScenarioLabPage.qml` — increase separator clearance from cards and pills.
- `qml/Handrail/components/ScenarioCard.qml` — shrink and constrain percentage text so it fits the score bubble.

---

### Task 1: Calibrated Tracking Data Model

**Files:**

- Modify: `src/spatial.rs`
- Test: `src/spatial.rs`

- [ ] **Step 1: Write failing enum and formatting tests**

Add to `src/spatial.rs` in the `tests` module:

```rust
#[test]
fn leap_tracking_state_strings_are_stable() {
    assert_eq!(LeapTrackingState::NoHand.as_str(), "no_hand");
    assert_eq!(LeapTrackingState::Uncertain.as_str(), "uncertain");
    assert_eq!(LeapTrackingState::Palm.as_str(), "palm");
    assert_eq!(LeapTrackingState::Pointing.as_str(), "pointing");
    assert_eq!(LeapTrackingState::TrackingLost.as_str(), "tracking_lost");
    assert_eq!(LeapTrackingState::parse("pointing"), Some(LeapTrackingState::Pointing));
    assert_eq!(LeapTrackingState::Pointing.label(), "Pointing");
    assert_eq!(LeapTrackingState::NoHand.label(), "No Hand");
}

#[test]
fn leap_calibration_step_strings_are_stable() {
    assert_eq!(LeapCalibrationStep::Idle.as_str(), "idle");
    assert_eq!(LeapCalibrationStep::EmptyScene.as_str(), "empty_scene");
    assert_eq!(LeapCalibrationStep::OpenPalm.as_str(), "open_palm");
    assert_eq!(LeapCalibrationStep::PointFinger.as_str(), "point_finger");
    assert_eq!(LeapCalibrationStep::VerifyNoFalsePositives.as_str(), "verify_no_false_positives");
    assert_eq!(LeapCalibrationStep::Complete.as_str(), "complete");
    assert_eq!(LeapCalibrationStep::parse("open_palm"), Some(LeapCalibrationStep::OpenPalm));
    assert_eq!(LeapCalibrationStep::VerifyNoFalsePositives.label(), "Verify No False Positives");
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `rtk nix develop -c cargo test --features gui leap_tracking_state_strings_are_stable`

Expected: FAIL with missing `LeapTrackingState`.

Run: `rtk nix develop -c cargo test --features gui leap_calibration_step_strings_are_stable`

Expected: FAIL with missing `LeapCalibrationStep`.

- [ ] **Step 3: Add calibrated Leap types**

Add these definitions to `src/spatial.rs` after `LeapAbsentReason`:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LeapTrackingState {
    NoHand,
    Uncertain,
    Palm,
    Pointing,
    TrackingLost,
}

impl LeapTrackingState {
    pub fn as_str(self) -> &'static str {
        match self {
            LeapTrackingState::NoHand => "no_hand",
            LeapTrackingState::Uncertain => "uncertain",
            LeapTrackingState::Palm => "palm",
            LeapTrackingState::Pointing => "pointing",
            LeapTrackingState::TrackingLost => "tracking_lost",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            LeapTrackingState::NoHand => "No Hand",
            LeapTrackingState::Uncertain => "Uncertain",
            LeapTrackingState::Palm => "Palm",
            LeapTrackingState::Pointing => "Pointing",
            LeapTrackingState::TrackingLost => "Tracking Lost",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "no_hand" => Some(LeapTrackingState::NoHand),
            "uncertain" => Some(LeapTrackingState::Uncertain),
            "palm" => Some(LeapTrackingState::Palm),
            "pointing" => Some(LeapTrackingState::Pointing),
            "tracking_lost" => Some(LeapTrackingState::TrackingLost),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LeapCalibrationStep {
    Idle,
    EmptyScene,
    OpenPalm,
    PointFinger,
    VerifyNoFalsePositives,
    Complete,
}

impl LeapCalibrationStep {
    pub fn as_str(self) -> &'static str {
        match self {
            LeapCalibrationStep::Idle => "idle",
            LeapCalibrationStep::EmptyScene => "empty_scene",
            LeapCalibrationStep::OpenPalm => "open_palm",
            LeapCalibrationStep::PointFinger => "point_finger",
            LeapCalibrationStep::VerifyNoFalsePositives => "verify_no_false_positives",
            LeapCalibrationStep::Complete => "complete",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            LeapCalibrationStep::Idle => "Idle",
            LeapCalibrationStep::EmptyScene => "Empty Scene",
            LeapCalibrationStep::OpenPalm => "Open Palm",
            LeapCalibrationStep::PointFinger => "Point Finger",
            LeapCalibrationStep::VerifyNoFalsePositives => "Verify No False Positives",
            LeapCalibrationStep::Complete => "Complete",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "idle" => Some(LeapCalibrationStep::Idle),
            "empty_scene" => Some(LeapCalibrationStep::EmptyScene),
            "open_palm" => Some(LeapCalibrationStep::OpenPalm),
            "point_finger" => Some(LeapCalibrationStep::PointFinger),
            "verify_no_false_positives" => Some(LeapCalibrationStep::VerifyNoFalsePositives),
            "complete" => Some(LeapCalibrationStep::Complete),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LeapFingerTarget {
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LeapTrackingTelemetry {
    pub frame: u64,
    pub state: LeapTrackingState,
    pub reason: String,
    pub shape_score: f32,
    pub stereo_score: f32,
    pub temporal_score: f32,
    pub confidence: f32,
    pub fingertip: Option<LeapFingerTarget>,
    pub calibration_step: LeapCalibrationStep,
    pub calibration_progress: f32,
    pub mouse_locked: bool,
    pub capture_fps: f32,
    pub tracking_fps: f32,
    pub preview_fps: f32,
}
```

Extend `RawTelemetry`:

```rust
pub enum RawTelemetry {
    Myo { label: String },
    LeapFrame(LeapFrameTelemetry),
    LeapPrimitives(LeapPrimitiveTelemetry),
    LeapPreview(LeapPreviewTelemetry),
    LeapTracking(LeapTrackingTelemetry),
}
```

- [ ] **Step 4: Update presence interaction labels**

Add this function near `leap_presence_event`:

```rust
pub fn leap_tracking_event(tracking: &LeapTrackingTelemetry) -> InteractionEvent {
    InteractionEvent {
        kind: InteractionKind::Presence,
        source: DeviceKind::Leap,
        coordinate_space: CoordinateSpace::Normalized,
        confidence: tracking.confidence,
        label: format!("leap_{}", tracking.state.as_str()),
        dx: tracking
            .fingertip
            .map(|target| (target.x * 1000.0).round() as i32)
            .unwrap_or(-1),
        dy: tracking
            .fingertip
            .map(|target| (target.y * 1000.0).round() as i32)
            .unwrap_or(-1),
    }
}
```

Add this test:

```rust
#[test]
fn leap_tracking_event_reports_state_and_fingertip() {
    let tracking = LeapTrackingTelemetry {
        frame: 9,
        state: LeapTrackingState::Pointing,
        reason: "stable pointing".into(),
        shape_score: 0.82,
        stereo_score: 0.76,
        temporal_score: 0.90,
        confidence: 0.83,
        fingertip: Some(LeapFingerTarget { x: 0.25, y: 0.75 }),
        calibration_step: LeapCalibrationStep::Complete,
        calibration_progress: 1.0,
        mouse_locked: true,
        capture_fps: 0.0,
        tracking_fps: 0.0,
        preview_fps: 0.0,
    };

    let event = leap_tracking_event(&tracking);

    assert_eq!(event.label, "leap_pointing");
    assert_eq!(event.dx, 250);
    assert_eq!(event.dy, 750);
    assert!((event.confidence - 0.83).abs() < f32::EPSILON);
}
```

- [ ] **Step 5: Run tests to verify they pass**

Run: `rtk nix develop -c cargo test --features gui leap_tracking_state_strings_are_stable`

Expected: PASS

Run: `rtk nix develop -c cargo test --features gui leap_calibration_step_strings_are_stable`

Expected: PASS

Run: `rtk nix develop -c cargo test --features gui leap_tracking_event_reports_state_and_fingertip`

Expected: PASS

- [ ] **Step 6: Commit**

```bash
rtk git add src/spatial.rs
rtk git commit -m "feat: add calibrated Leap tracking model"
```

---

### Task 2: Dependency-Free Calibrated CV Core

**Files:**

- Create: `src/leap_calibration.rs`
- Modify: `src/lib.rs`
- Modify: `src/main.rs`
- Test: `src/leap_calibration.rs`

- [ ] **Step 1: Create module with failing tests first**

Create `src/leap_calibration.rs` with the test module below and empty public type stubs that compile far enough for the intended failures:

```rust
use crate::spatial::{
    LeapCalibrationStep, LeapFingerTarget, LeapTrackingState, LeapTrackingTelemetry,
};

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

#[derive(Debug, Default)]
pub struct LeapCalibratedTracker;

impl LeapCalibratedTracker {
    pub fn new() -> Self { Self }
    pub fn handle_command(&mut self, _command: LeapCalibrationCommand) {}
    pub fn process_frame(
        &mut self,
        frame: u64,
        _width: u32,
        _height: u32,
        _bytes: &[u8],
        _fps: LeapFpsSnapshot,
    ) -> LeapTrackingTelemetry {
        LeapTrackingTelemetry {
            frame,
            state: LeapTrackingState::NoHand,
            reason: "tracker not implemented".into(),
            shape_score: 0.0,
            stereo_score: 0.0,
            temporal_score: 0.0,
            confidence: 0.0,
            fingertip: None,
            calibration_step: LeapCalibrationStep::Idle,
            calibration_progress: 0.0,
            mouse_locked: true,
            capture_fps: 0.0,
            tracking_fps: 0.0,
            preview_fps: 0.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(width: u32, height: u32, left_lit: &[(u32, u32)], right_lit: &[(u32, u32)]) -> Vec<u8> {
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

    fn palm_shape(offset_x: u32) -> Vec<(u32, u32)> {
        rect(offset_x + 6, 9, offset_x + 15, 18)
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

        let tracking = tracker.process_frame(2, 32, 24, &empty_with_keyboard, LeapFpsSnapshot::default());

        assert!(matches!(tracking.state, LeapTrackingState::NoHand | LeapTrackingState::Uncertain));
        assert_ne!(tracking.state, LeapTrackingState::Palm);
        assert_ne!(tracking.state, LeapTrackingState::Pointing);
    }

    #[test]
    fn stable_palm_requires_shape_and_stereo_agreement() {
        let mut tracker = LeapCalibratedTracker::new();
        tracker.handle_command(LeapCalibrationCommand::Start);
        tracker.handle_command(LeapCalibrationCommand::CaptureStep);
        tracker.process_frame(1, 32, 24, &frame(32, 24, &[], &[]), LeapFpsSnapshot::default());
        tracker.handle_command(LeapCalibrationCommand::CaptureStep);
        let left = palm_shape(0);
        let right = palm_shape(1);
        tracker.process_frame(2, 32, 24, &frame(32, 24, &left, &right), LeapFpsSnapshot::default());

        let mut latest = tracker.process_frame(3, 32, 24, &frame(32, 24, &left, &right), LeapFpsSnapshot::default());
        latest = tracker.process_frame(4, 32, 24, &frame(32, 24, &left, &right), LeapFpsSnapshot::default());
        latest = tracker.process_frame(5, 32, 24, &frame(32, 24, &left, &right), LeapFpsSnapshot::default());

        assert_eq!(latest.state, LeapTrackingState::Palm);
        assert!(latest.shape_score >= 0.60, "shape score was {}", latest.shape_score);
        assert!(latest.stereo_score >= 0.60, "stereo score was {}", latest.stereo_score);
    }

    #[test]
    fn pointing_requires_pointing_calibration_and_temporal_stability() {
        let mut tracker = LeapCalibratedTracker::new();
        tracker.handle_command(LeapCalibrationCommand::Start);
        tracker.handle_command(LeapCalibrationCommand::CaptureStep);
        tracker.process_frame(1, 32, 24, &frame(32, 24, &[], &[]), LeapFpsSnapshot::default());
        tracker.handle_command(LeapCalibrationCommand::CaptureStep);
        tracker.process_frame(2, 32, 24, &frame(32, 24, &palm_shape(0), &palm_shape(1)), LeapFpsSnapshot::default());
        tracker.handle_command(LeapCalibrationCommand::CaptureStep);
        tracker.process_frame(3, 32, 24, &frame(32, 24, &pointing_shape(0), &pointing_shape(1)), LeapFpsSnapshot::default());

        let mut latest = tracker.process_frame(4, 32, 24, &frame(32, 24, &pointing_shape(0), &pointing_shape(1)), LeapFpsSnapshot::default());
        latest = tracker.process_frame(5, 32, 24, &frame(32, 24, &pointing_shape(0), &pointing_shape(1)), LeapFpsSnapshot::default());
        latest = tracker.process_frame(6, 32, 24, &frame(32, 24, &pointing_shape(0), &pointing_shape(1)), LeapFpsSnapshot::default());

        assert_eq!(latest.state, LeapTrackingState::Pointing);
        assert!(matches!(latest.fingertip, Some(LeapFingerTarget { x, y }) if x > 0.0 && y > 0.0));
        assert!(latest.mouse_locked);
    }

    #[test]
    fn one_noisy_frame_does_not_flip_to_palm() {
        let mut tracker = LeapCalibratedTracker::new();
        tracker.handle_command(LeapCalibrationCommand::Start);
        tracker.handle_command(LeapCalibrationCommand::CaptureStep);
        tracker.process_frame(1, 32, 24, &frame(32, 24, &[], &[]), LeapFpsSnapshot::default());
        tracker.handle_command(LeapCalibrationCommand::CaptureStep);
        tracker.process_frame(2, 32, 24, &frame(32, 24, &palm_shape(0), &palm_shape(1)), LeapFpsSnapshot::default());

        let noisy = tracker.process_frame(3, 32, 24, &frame(32, 24, &palm_shape(0), &palm_shape(1)), LeapFpsSnapshot::default());

        assert_ne!(noisy.state, LeapTrackingState::Palm);
        assert!(noisy.temporal_score < 1.0);
    }
}
```

- [ ] **Step 2: Export module and run first test**

Add to `src/lib.rs`:

```rust
pub mod leap_calibration;
```

Add to `src/main.rs` module declarations:

```rust
mod leap_calibration;
```

Run: `rtk nix develop -c cargo test --features gui empty_scene_calibration_reports_no_hand`

Expected: FAIL because the stub keeps calibration at `Idle`.

- [ ] **Step 3: Implement calibration state transitions**

Replace `LeapCalibratedTracker` with fields and command handling:

```rust
#[derive(Debug, Clone)]
struct CalibrationProfile {
    background_left: Vec<u8>,
    background_right: Vec<u8>,
    palm_min_pixels: u32,
    palm_max_pixels: u32,
    pointing_min_extension: f32,
}

#[derive(Debug)]
pub struct LeapCalibratedTracker {
    step: LeapCalibrationStep,
    pending_capture: bool,
    profile: Option<CalibrationProfile>,
    recent: std::collections::VecDeque<LeapTrackingState>,
    last_stable: LeapTrackingState,
}

impl LeapCalibratedTracker {
    pub fn new() -> Self {
        Self {
            step: LeapCalibrationStep::Idle,
            pending_capture: false,
            profile: None,
            recent: std::collections::VecDeque::with_capacity(5),
            last_stable: LeapTrackingState::NoHand,
        }
    }

    pub fn handle_command(&mut self, command: LeapCalibrationCommand) {
        match command {
            LeapCalibrationCommand::Start => {
                self.step = LeapCalibrationStep::EmptyScene;
                self.pending_capture = false;
                self.profile = None;
                self.recent.clear();
                self.last_stable = LeapTrackingState::NoHand;
            }
            LeapCalibrationCommand::Cancel => {
                self.step = LeapCalibrationStep::Idle;
                self.pending_capture = false;
            }
            LeapCalibrationCommand::CaptureStep => {
                if self.step != LeapCalibrationStep::Idle && self.step != LeapCalibrationStep::Complete {
                    self.pending_capture = true;
                }
            }
            LeapCalibrationCommand::Reset => {
                *self = Self::new();
            }
        }
    }
}
```

Implement private helpers with these exact names so later tasks can target them: `split_luma`, `foreground_candidate`, `capture_current_step`, `score_frame`, `push_temporal_state`, and `tracking_telemetry`.

- [ ] **Step 4: Implement frame scoring rules**

In `process_frame`, do this in order:

```rust
let (left, right) = split_luma(bytes, width, height);
if self.pending_capture {
    self.capture_current_step(&left, &right, width, height);
}
let scored = self.score_frame(&left, &right, width, height);
let temporal_state = self.push_temporal_state(scored.state);
self.tracking_telemetry(frame, scored, temporal_state, fps)
```

The scoring rules must satisfy the tests:

- No background profile: return `NoHand` with reason `Calibration required`.
- Empty-scene profile and no foreground: return `NoHand` with reason `No foreground above calibrated background`.
- Foreground in only one eye: return `Uncertain` and stereo score below `0.60`.
- Foreground in both eyes but shape outside palm range: return `Uncertain`.
- Palm-like foreground with stereo agreement: candidate state `Palm`.
- Pointing-like foreground after point-finger calibration: candidate state `Pointing` with normalized fingertip target.
- Stable states require three matching recent candidate frames. Before that, report `Uncertain` unless the candidate is `NoHand`.

- [ ] **Step 5: Run calibrated tracker tests**

Run each filter separately:

```bash
rtk nix develop -c cargo test --features gui empty_scene_calibration_reports_no_hand
rtk nix develop -c cargo test --features gui calibrated_static_keyboard_blob_is_rejected
rtk nix develop -c cargo test --features gui stable_palm_requires_shape_and_stereo_agreement
rtk nix develop -c cargo test --features gui pointing_requires_pointing_calibration_and_temporal_stability
rtk nix develop -c cargo test --features gui one_noisy_frame_does_not_flip_to_palm
```

Expected: each command reports PASS.

- [ ] **Step 6: Commit**

```bash
rtk git add src/leap_calibration.rs src/lib.rs src/main.rs
rtk git commit -m "feat: add calibrated Leap CV tracker"
```

---

### Task 3: IPC Schema For Calibration Commands And Tracking Telemetry

**Files:**

- Modify: `proto/handrail.capnp`
- Modify: `src/ipc.rs`
- Modify: `src/gui/state.rs` test helper `command_names`
- Test: `src/ipc.rs`, `src/gui/state.rs`

- [ ] **Step 1: Write failing IPC tests**

Add to `src/ipc.rs` tests:

```rust
#[tokio::test]
async fn leap_calibration_command_round_trips() {
    let original = Command::LeapCalibration {
        action: crate::leap_calibration::LeapCalibrationCommand::CaptureStep,
    };
    let mut buf: Vec<u8> = Vec::new();
    let mut cursor = Cursor::new(&mut buf);
    write_message(&mut cursor, build_command(&original)).await.unwrap();

    let mut read_cursor = Cursor::new(buf.as_slice());
    let back = read_command(&mut read_cursor).await.unwrap();

    assert!(matches!(
        back,
        Command::LeapCalibration { action: crate::leap_calibration::LeapCalibrationCommand::CaptureStep }
    ));
}

#[tokio::test]
async fn raw_leap_tracking_telemetry_round_trips() {
    use crate::spatial::{
        LeapCalibrationStep, LeapFingerTarget, LeapTrackingState, LeapTrackingTelemetry, RawTelemetry,
    };

    let original = Telemetry::RawTelemetry(RawTelemetry::LeapTracking(LeapTrackingTelemetry {
        frame: 44,
        state: LeapTrackingState::Pointing,
        reason: "stable pointing".into(),
        shape_score: 0.81,
        stereo_score: 0.72,
        temporal_score: 1.0,
        confidence: 0.84,
        fingertip: Some(LeapFingerTarget { x: 0.20, y: 0.30 }),
        calibration_step: LeapCalibrationStep::Complete,
        calibration_progress: 1.0,
        mouse_locked: true,
        capture_fps: 28.0,
        tracking_fps: 27.5,
        preview_fps: 25.0,
    }));

    let mut buf: Vec<u8> = Vec::new();
    let mut cursor = Cursor::new(&mut buf);
    write_message(&mut cursor, build_telemetry(&original)).await.unwrap();

    let mut read_cursor = Cursor::new(buf.as_slice());
    let back = read_telemetry(&mut read_cursor).await.unwrap();

    match back {
        Telemetry::RawTelemetry(RawTelemetry::LeapTracking(tracking)) => {
            assert_eq!(tracking.frame, 44);
            assert_eq!(tracking.state, LeapTrackingState::Pointing);
            assert_eq!(tracking.reason, "stable pointing");
            assert!((tracking.shape_score - 0.81).abs() < 1e-5);
            assert!((tracking.stereo_score - 0.72).abs() < 1e-5);
            assert!((tracking.temporal_score - 1.0).abs() < 1e-5);
            assert_eq!(tracking.fingertip.unwrap().x, 0.20);
            assert_eq!(tracking.calibration_step, LeapCalibrationStep::Complete);
            assert!(tracking.mouse_locked);
            assert!((tracking.capture_fps - 28.0).abs() < 1e-5);
        }
        other => panic!("wrong variant: {other:?}"),
    }
}
```

Run: `rtk nix develop -c cargo test --features gui leap_calibration_command_round_trips`

Expected: FAIL because `Command::LeapCalibration` does not exist.

- [ ] **Step 2: Extend Cap'n Proto schema**

Modify `proto/handrail.capnp`:

```capnp
struct RawTelemetryUpdate {
  source       @0 :Text;
  label        @1 :Text;
  frame        @2 :UInt64;
  width        @3 :UInt32;
  height       @4 :UInt32;
  bytesUsed    @5 :UInt64;
  meanLuma     @6 :Float32;
  maxLuma      @7 :UInt8;
  presence     @8 :Bool;
  centroidX    @9 :Float32;
  centroidY    @10 :Float32;
  signalPixels @11 :UInt32;
  confidence   @12 :Float32;
  previewWidth @13 :UInt32;
  previewHeight @14 :UInt32;
  leftRgba @15 :Data;
  rightRgba @16 :Data;
  threshold @17 :UInt8;
  coverage @18 :Float32;
  bboxMinX @19 :Int32;
  bboxMinY @20 :Int32;
  bboxMaxX @21 :Int32;
  bboxMaxY @22 :Int32;
  absentReason @23 :Text;
  bboxPresent @24 :Bool;
  trackingState @25 :Text;
  trackingReason @26 :Text;
  shapeScore @27 :Float32;
  stereoScore @28 :Float32;
  temporalScore @29 :Float32;
  fingertipX @30 :Float32 = -1.0;
  fingertipY @31 :Float32 = -1.0;
  calibrationStep @32 :Text;
  calibrationProgress @33 :Float32;
  mouseLocked @34 :Bool = true;
  captureFps @35 :Float32;
  trackingFps @36 :Float32;
  previewFps @37 :Float32;
}

struct LeapCalibrationCommand {
  action @0 :Text; # "start" | "cancel" | "capture_step" | "reset"
}
```

Append to the `Command` union:

```capnp
leapCalibration @8 :LeapCalibrationCommand;
```

- [ ] **Step 3: Add Rust command variant and helpers**

In `src/ipc.rs`, import `LeapCalibrationCommand`:

```rust
use crate::leap_calibration::LeapCalibrationCommand;
```

Extend the `crate::spatial` import list with:

```rust
LeapCalibrationStep, LeapFingerTarget, LeapTrackingState, LeapTrackingTelemetry,
```

Extend `Command`:

```rust
LeapCalibration { action: LeapCalibrationCommand },
```

Add helpers:

```rust
fn leap_calibration_action_str(action: LeapCalibrationCommand) -> &'static str {
    match action {
        LeapCalibrationCommand::Start => "start",
        LeapCalibrationCommand::Cancel => "cancel",
        LeapCalibrationCommand::CaptureStep => "capture_step",
        LeapCalibrationCommand::Reset => "reset",
    }
}

fn parse_leap_calibration_action(value: &str) -> Option<LeapCalibrationCommand> {
    match value {
        "start" => Some(LeapCalibrationCommand::Start),
        "cancel" => Some(LeapCalibrationCommand::Cancel),
        "capture_step" => Some(LeapCalibrationCommand::CaptureStep),
        "reset" => Some(LeapCalibrationCommand::Reset),
        _ => None,
    }
}
```

Update `build_command` match:

```rust
Command::LeapCalibration { action } => {
    let mut b = root.reborrow().init_leap_calibration();
    b.set_action(leap_calibration_action_str(*action));
}
```

Update `decode_command` match:

```rust
Which::LeapCalibration(b) => {
    let b = b?;
    let action = b.get_action()?.to_str()?;
    Command::LeapCalibration {
        action: parse_leap_calibration_action(action)
            .ok_or_else(|| anyhow!("unknown Leap calibration action: {action}"))?,
    }
}
```

- [ ] **Step 4: Encode/decode `RawTelemetry::LeapTracking`**

Update `build_telemetry` in the `RawTelemetry` match:

```rust
RawTelemetry::LeapTracking(tracking) => {
    b.set_source("leap_tracking");
    b.set_label(tracking.state.as_str());
    b.set_frame(tracking.frame);
    b.set_presence(matches!(tracking.state, LeapTrackingState::Palm | LeapTrackingState::Pointing));
    b.set_confidence(tracking.confidence);
    b.set_tracking_state(tracking.state.as_str());
    b.set_tracking_reason(tracking.reason.as_str());
    b.set_shape_score(tracking.shape_score);
    b.set_stereo_score(tracking.stereo_score);
    b.set_temporal_score(tracking.temporal_score);
    if let Some(target) = tracking.fingertip {
        b.set_fingertip_x(target.x);
        b.set_fingertip_y(target.y);
    } else {
        b.set_fingertip_x(-1.0);
        b.set_fingertip_y(-1.0);
    }
    b.set_calibration_step(tracking.calibration_step.as_str());
    b.set_calibration_progress(tracking.calibration_progress);
    b.set_mouse_locked(tracking.mouse_locked);
    b.set_capture_fps(tracking.capture_fps);
    b.set_tracking_fps(tracking.tracking_fps);
    b.set_preview_fps(tracking.preview_fps);
}
```

Update `decode_telemetry` before the `leap_preview` branch:

```rust
if source == "leap_tracking" {
    let tracking_state = b.get_tracking_state()?.to_str()?;
    let calibration_step = b.get_calibration_step()?.to_str()?;
    let fingertip_x = b.get_fingertip_x();
    let fingertip_y = b.get_fingertip_y();
    Telemetry::RawTelemetry(RawTelemetry::LeapTracking(LeapTrackingTelemetry {
        frame: b.get_frame(),
        state: LeapTrackingState::parse(tracking_state).unwrap_or(LeapTrackingState::Uncertain),
        reason: b.get_tracking_reason()?.to_string()?,
        shape_score: b.get_shape_score(),
        stereo_score: b.get_stereo_score(),
        temporal_score: b.get_temporal_score(),
        confidence: b.get_confidence(),
        fingertip: if fingertip_x >= 0.0 && fingertip_y >= 0.0 {
            Some(LeapFingerTarget { x: fingertip_x, y: fingertip_y })
        } else {
            None
        },
        calibration_step: LeapCalibrationStep::parse(calibration_step).unwrap_or(LeapCalibrationStep::Idle),
        calibration_progress: b.get_calibration_progress(),
        mouse_locked: b.get_mouse_locked(),
        capture_fps: b.get_capture_fps(),
        tracking_fps: b.get_tracking_fps(),
        preview_fps: b.get_preview_fps(),
    }))
} else if source == "leap_preview" {
```

- [ ] **Step 5: Update GUI test command helper**

In `src/gui/state.rs` test helper `command_names`, add:

```rust
Command::LeapCalibration { .. } => "leap_calibration",
```

- [ ] **Step 6: Run IPC tests**

```bash
rtk nix develop -c cargo test --features gui leap_calibration_command_round_trips
rtk nix develop -c cargo test --features gui raw_leap_tracking_telemetry_round_trips
```

Expected: each command reports PASS.

- [ ] **Step 7: Commit**

```bash
rtk git add proto/handrail.capnp src/ipc.rs src/gui/state.rs
rtk git commit -m "feat: extend IPC for Leap calibration"
```

---

### Task 4: Daemon Calibration Control And Telemetry Publishing

**Files:**

- Modify: `src/main.rs`
- Test: `src/main.rs`

- [ ] **Step 1: Write failing dispatch test**

Add to `src/main.rs` tests:

```rust
#[tokio::test]
async fn dispatch_maps_leap_calibration_command_to_control() {
    let (control_tx, mut control_rx) = mpsc::channel(1);

    dispatch_ipc_command(
        Command::LeapCalibration {
            action: leap_calibration::LeapCalibrationCommand::Start,
        },
        &control_tx,
    )
    .await;

    let received = control_rx.recv().await.expect("control message");
    assert!(matches!(
        received,
        ControlMsg::LeapCalibration(leap_calibration::LeapCalibrationCommand::Start)
    ));
}
```

Run: `rtk nix develop -c cargo test --features gui dispatch_maps_leap_calibration_command_to_control`

Expected: FAIL because `ControlMsg::LeapCalibration` does not exist.

- [ ] **Step 2: Add control channel to Leap task**

Modify imports:

```rust
use leap_calibration::{LeapCalibratedTracker, LeapCalibrationCommand, LeapFpsSnapshot};
use std::sync::mpsc as std_mpsc;
use std::time::{Duration, Instant};
```

Extend `ControlMsg`:

```rust
LeapCalibration(LeapCalibrationCommand),
```

Extend `LeapTaskHandle`:

```rust
struct LeapTaskHandle {
    cancel: Arc<AtomicBool>,
    command_tx: std_mpsc::Sender<LeapCalibrationCommand>,
    join: tokio::task::JoinHandle<()>,
}
```

In `spawn_leap_task`, create and pass a standard channel:

```rust
let (command_tx, command_rx) = std_mpsc::channel::<LeapCalibrationCommand>();
let join = tokio::task::spawn_blocking(move || {
    run_leap_capture_loop(
        leap_device_path,
        leap_width,
        leap_height,
        telemetry_tx,
        state,
        task_cancel,
        command_rx,
    );
});
LeapTaskHandle { cancel, command_tx, join }
```

Add `command_rx: std_mpsc::Receiver<LeapCalibrationCommand>` to `run_leap_capture_loop`.

- [ ] **Step 3: Dispatch IPC calibration command**

In `dispatch_ipc_command`, add:

```rust
Command::LeapCalibration { action } => ControlMsg::LeapCalibration(action),
```

In `handle_control`, add:

```rust
ControlMsg::LeapCalibration(action) => {
    if let Some(task) = leap_task.as_ref() {
        let _ = task.command_tx.send(action);
    } else {
        warn!(action = ?action, "Leap calibration command ignored because Leap task is not running");
    }
}
```

- [ ] **Step 4: Publish tracking telemetry from capture loop**

Inside `run_leap_capture_loop`, after capture opens and before the loop:

```rust
let mut tracker = LeapCalibratedTracker::new();
let mut capture_rate = RateMeter::new();
let mut tracking_rate = RateMeter::new();
let mut preview_rate = RateMeter::new();
```

Add private helper near `sleep_with_cancel`:

```rust
struct RateMeter {
    last: Option<Instant>,
    fps: f32,
}

impl RateMeter {
    fn new() -> Self {
        Self { last: None, fps: 0.0 }
    }

    fn mark(&mut self, now: Instant) -> f32 {
        if let Some(last) = self.last.replace(now) {
            let dt = now.saturating_duration_since(last).as_secs_f32();
            if dt > 0.0 {
                let sample = 1.0 / dt;
                self.fps = if self.fps == 0.0 { sample } else { self.fps * 0.80 + sample * 0.20 };
            }
        } else {
            self.last = Some(now);
        }
        self.fps
    }
}
```

At the start of each successful frame branch, drain commands:

```rust
while let Ok(command) = command_rx.try_recv() {
    tracker.handle_command(command);
}
```

After `frame_telemetry` and primitive detection:

```rust
let now = Instant::now();
let capture_fps = capture_rate.mark(now);
let tracking_start = Instant::now();
let tracking = tracker.process_frame(
    frame.frame,
    frame.width,
    frame.height,
    &frame.bytes,
    LeapFpsSnapshot {
        capture_fps,
        tracking_fps: tracking_rate.mark(tracking_start),
        preview_fps: preview_rate.fps,
    },
);
```

After `stereo_preview`:

```rust
let preview_fps = preview_rate.mark(Instant::now());
let mut tracking = tracking;
tracking.preview_fps = preview_fps;
let raw_tracking = RawTelemetry::LeapTracking(tracking.clone());
```

Publish it:

```rust
let _ = telemetry_tx.send(Telemetry::RawTelemetry(raw_tracking));
let _ = telemetry_tx.send(Telemetry::Interaction(spatial::leap_tracking_event(&tracking)));
```

Keep the existing primitive telemetry during this task so old QML continues to function until GUI wiring is complete.

- [ ] **Step 5: Remove fixed 250 ms preview throttle**

Replace:

```rust
sleep_with_cancel(&cancel, Duration::from_millis(250));
```

with:

```rust
std::thread::yield_now();
```

This should make the V4L2 stream pace the loop instead of forcing roughly 4 FPS.

- [ ] **Step 6: Run daemon tests**

```bash
rtk nix develop -c cargo test --features gui dispatch_maps_leap_calibration_command_to_control
rtk nix develop -c cargo test --features gui --bin handrail
```

Expected: both commands PASS.

- [ ] **Step 7: Commit**

```bash
rtk git add src/main.rs
rtk git commit -m "feat: wire Leap calibration into daemon"
```

---

### Task 5: GUI State And QObjects For Leap Calibration

**Files:**

- Modify: `src/gui/state.rs`
- Modify: `src/gui/qobjects.rs`
- Test: `src/gui/state.rs`, `src/gui/qobjects.rs`

- [ ] **Step 1: Write failing GUI state tests**

Add to `src/gui/state.rs` tests:

```rust
#[test]
fn leap_calibration_commands_are_daemon_commands() {
    let mut state = GuiState::new();

    let start = state.start_leap_calibration();
    let capture = state.capture_leap_calibration_step();
    let cancel = state.cancel_leap_calibration();
    let reset = state.reset_leap_calibration();

    assert_eq!(command_names(&start), vec!["leap_calibration"]);
    assert_eq!(command_names(&capture), vec!["leap_calibration"]);
    assert_eq!(command_names(&cancel), vec!["leap_calibration"]);
    assert_eq!(command_names(&reset), vec!["leap_calibration"]);
}

#[test]
fn leap_tracking_telemetry_hydrates_gui_state() {
    use crate::spatial::{
        LeapCalibrationStep, LeapFingerTarget, LeapTrackingState, LeapTrackingTelemetry, RawTelemetry,
    };

    let mut state = GuiState::new();
    state.apply_telemetry(Telemetry::RawTelemetry(RawTelemetry::LeapTracking(LeapTrackingTelemetry {
        frame: 55,
        state: LeapTrackingState::Pointing,
        reason: "stable pointing".into(),
        shape_score: 0.8,
        stereo_score: 0.7,
        temporal_score: 1.0,
        confidence: 0.83,
        fingertip: Some(LeapFingerTarget { x: 0.25, y: 0.75 }),
        calibration_step: LeapCalibrationStep::Complete,
        calibration_progress: 1.0,
        mouse_locked: true,
        capture_fps: 28.0,
        tracking_fps: 27.0,
        preview_fps: 24.0,
    })));

    let tracking = state.last_leap_tracking.as_ref().expect("tracking stored");
    assert_eq!(tracking.state, LeapTrackingState::Pointing);
    assert_eq!(state.last_raw_telemetry, "Leap Pointing 83% · stable pointing");
}
```

Run: `rtk nix develop -c cargo test --features gui leap_calibration_commands_are_daemon_commands`

Expected: FAIL because the GUI state methods do not exist.

- [ ] **Step 2: Add GUI state storage and commands**

In `GuiState`, add:

```rust
pub last_leap_tracking: Option<crate::spatial::LeapTrackingTelemetry>,
```

Initialize with `last_leap_tracking: None,` in `GuiState::new()`.

Add methods:

```rust
pub fn start_leap_calibration(&mut self) -> Vec<Command> {
    vec![Command::LeapCalibration { action: crate::leap_calibration::LeapCalibrationCommand::Start }]
}

pub fn cancel_leap_calibration(&mut self) -> Vec<Command> {
    vec![Command::LeapCalibration { action: crate::leap_calibration::LeapCalibrationCommand::Cancel }]
}

pub fn capture_leap_calibration_step(&mut self) -> Vec<Command> {
    vec![Command::LeapCalibration { action: crate::leap_calibration::LeapCalibrationCommand::CaptureStep }]
}

pub fn reset_leap_calibration(&mut self) -> Vec<Command> {
    vec![Command::LeapCalibration { action: crate::leap_calibration::LeapCalibrationCommand::Reset }]
}
```

In `apply_raw_telemetry`, add a `LeapTracking` branch:

```rust
RawTelemetry::LeapTracking(tracking) => {
    self.last_raw_telemetry = format!(
        "Leap {} {:.0}% · {}",
        tracking.state.label(),
        tracking.confidence * 100.0,
        tracking.reason,
    );
    self.last_leap_tracking = Some(tracking);
}
```

- [ ] **Step 3: Add QML properties and invokables**

In `src/gui/qobjects.rs`, add qproperties:

```rust
#[qproperty(QString, leap_tracking_state)]
#[qproperty(QString, leap_tracking_reason)]
#[qproperty(QString, leap_shape_score_text)]
#[qproperty(QString, leap_stereo_score_text)]
#[qproperty(QString, leap_temporal_score_text)]
#[qproperty(QString, leap_fingertip_text)]
#[qproperty(QString, leap_calibration_step)]
#[qproperty(f32, leap_calibration_progress)]
#[qproperty(QString, leap_mouse_lock_text)]
#[qproperty(QString, leap_fps_text)]
```

Add matching fields to `HandrailAppModelRust` and defaults:

```rust
leap_tracking_state: QString::from("No Hand"),
leap_tracking_reason: QString::from("No calibrated Leap tracking frame yet"),
leap_shape_score_text: QString::from("---%"),
leap_stereo_score_text: QString::from("---%"),
leap_temporal_score_text: QString::from("---%"),
leap_fingertip_text: QString::from("--,--"),
leap_calibration_step: QString::from("Idle"),
leap_calibration_progress: 0.0,
leap_mouse_lock_text: QString::from("Mouse Locked"),
leap_fps_text: QString::from("capture -- · tracking -- · preview --"),
```

Add invokables:

```rust
#[qinvokable]
#[cxx_name = "startLeapCalibration"]
fn start_leap_calibration(self: Pin<&mut HandrailAppModel>);

#[qinvokable]
#[cxx_name = "cancelLeapCalibration"]
fn cancel_leap_calibration(self: Pin<&mut HandrailAppModel>);

#[qinvokable]
#[cxx_name = "captureLeapCalibrationStep"]
fn capture_leap_calibration_step(self: Pin<&mut HandrailAppModel>);

#[qinvokable]
#[cxx_name = "resetLeapCalibration"]
fn reset_leap_calibration(self: Pin<&mut HandrailAppModel>);
```

Implement each by calling the `GuiState` method and `send_commands`.

- [ ] **Step 4: Sync tracking properties**

In `sync_leap_properties`, derive strings from `state.last_leap_tracking` and set the new properties. Use helper functions:

```rust
fn score_text(value: f32) -> String {
    format!("{:.0}%", value.clamp(0.0, 1.0) * 100.0)
}

fn leap_fingertip_text(tracking: Option<&crate::spatial::LeapTrackingTelemetry>) -> String {
    tracking
        .and_then(|tracking| tracking.fingertip)
        .map(|target| format!("{:.2},{:.2}", target.x, target.y))
        .unwrap_or_else(|| "--,--".to_string())
}

fn leap_fps_text(tracking: Option<&crate::spatial::LeapTrackingTelemetry>) -> String {
    tracking
        .map(|tracking| format!(
            "capture {:.1} · tracking {:.1} · preview {:.1}",
            tracking.capture_fps,
            tracking.tracking_fps,
            tracking.preview_fps,
        ))
        .unwrap_or_else(|| "capture -- · tracking -- · preview --".to_string())
}
```

Also change `leap_presence_text` to prefer calibrated tracking state when available, leaving primitive fallback only for old telemetry.

- [ ] **Step 5: Run GUI state tests**

```bash
rtk nix develop -c cargo test --features gui leap_calibration_commands_are_daemon_commands
rtk nix develop -c cargo test --features gui leap_tracking_telemetry_hydrates_gui_state
rtk nix develop -c cargo test --features gui --bin handrail-gui
```

Expected: each command PASS.

- [ ] **Step 6: Commit**

```bash
rtk git add src/gui/state.rs src/gui/qobjects.rs
rtk git commit -m "feat: surface Leap calibration state in GUI model"
```

---

### Task 6: QML Leap Calibration Surface

**Files:**

- Modify: `qml/Handrail/pages/CalibrationPage.qml`
- Modify: `qml/Handrail/components/LeapPreview.qml`
- Test: `src/gui/state.rs`

- [ ] **Step 1: Write failing QML regression test**

Add to `src/gui/state.rs` tests:

```rust
#[test]
fn qml_surfaces_leap_guided_calibration_controls() {
    let calibration = include_str!("../../qml/Handrail/pages/CalibrationPage.qml");
    let leap = include_str!("../../qml/Handrail/components/LeapPreview.qml");

    for expected in [
        "Leap Calibration",
        "startLeapCalibration",
        "captureLeapCalibrationStep",
        "cancelLeapCalibration",
        "resetLeapCalibration",
        "leap_calibration_step",
        "leap_tracking_state",
        "leap_mouse_lock_text",
    ] {
        assert!(calibration.contains(expected), "missing {expected}");
    }

    for expected in [
        "trackingState",
        "shapeScoreText",
        "stereoScoreText",
        "temporalScoreText",
        "fpsText",
        "Mouse Locked",
    ] {
        assert!(leap.contains(expected), "missing {expected}");
    }
}
```

Run: `rtk nix develop -c cargo test --features gui qml_surfaces_leap_guided_calibration_controls`

Expected: FAIL because QML does not expose the Leap calibration controls yet.

- [ ] **Step 2: Extend LeapPreview properties and telemetry rows**

Add properties to `LeapPreview.qml` root:

```qml
property string trackingState: "No Hand"
property string trackingReason: "No calibrated Leap tracking frame yet"
property string shapeScoreText: "---%"
property string stereoScoreText: "---%"
property string temporalScoreText: "---%"
property string fingertipText: "--,--"
property string mouseLockText: "Mouse Locked"
property string fpsText: "capture -- · tracking -- · preview --"
```

Change the status chip to use calibrated state:

```qml
StatusChip {
    text: root.trackingState
    accent: root.trackingState === "Pointing" || root.trackingState === "Palm" ? Theme.green : (root.trackingState === "Uncertain" ? Theme.amber : Theme.muted)
}
```

Add rows under existing telemetry rows:

```qml
TelemetryRow { label: "Shape"; value: root.shapeScoreText; accent: Theme.green }
TelemetryRow { label: "Stereo"; value: root.stereoScoreText; accent: Theme.cyan }
TelemetryRow { label: "Temporal"; value: root.temporalScoreText; accent: Theme.amber }
TelemetryRow { label: "Fingertip"; value: root.fingertipText; accent: Theme.green }
TelemetryRow { label: "Mouse"; value: root.mouseLockText; accent: Theme.amber }
```

Change the diagnostic marquee text to include calibrated reason and FPS:

```qml
MarqueeText {
    text: root.trackingReason + " · " + root.fpsText
    color: Theme.text
    pixelSize: 12
    Layout.fillWidth: true
}
```

- [ ] **Step 3: Pass new properties from Mission Control**

Find the `LeapPreview` instance in `qml/Handrail/pages/MissionControlPage.qml` and add:

```qml
trackingState: root.appModel.leap_tracking_state
trackingReason: root.appModel.leap_tracking_reason
shapeScoreText: root.appModel.leap_shape_score_text
stereoScoreText: root.appModel.leap_stereo_score_text
temporalScoreText: root.appModel.leap_temporal_score_text
fingertipText: root.appModel.leap_fingertip_text
mouseLockText: root.appModel.leap_mouse_lock_text
fpsText: root.appModel.leap_fps_text
```

- [ ] **Step 4: Add Leap calibration frame to CalibrationPage**

Add a new `Frame` near the top of `CalibrationPage.qml`, before the existing Myo calibration card:

```qml
Frame {
    Layout.fillWidth: true
    padding: 16

    background: Rectangle {
        radius: Theme.radius
        color: Theme.panel
        border.color: Qt.rgba(0.18, 0.91, 1.0, 0.28)
        border.width: 1
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 14

        RowLayout {
            Layout.fillWidth: true
            spacing: 12

            ColumnLayout {
                Layout.fillWidth: true
                spacing: 4

                Label {
                    text: "Leap Calibration"
                    color: Theme.text
                    font.pixelSize: 20
                    font.bold: true
                    Layout.fillWidth: true
                }

                Label {
                    text: root.appModel.leap_tracking_reason
                    color: Theme.muted
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                }
            }

            StatusChip {
                text: root.appModel.leap_tracking_state
                accent: root.appModel.leap_tracking_state === "Pointing" || root.appModel.leap_tracking_state === "Palm" ? Theme.green : Theme.amber
            }
        }

        ProgressBar {
            value: root.appModel.leap_calibration_progress
            Layout.fillWidth: true
        }

        GridLayout {
            Layout.fillWidth: true
            columns: root.narrow ? 1 : 4
            columnSpacing: 12
            rowSpacing: 12

            MetricCard { label: "Step"; value: root.appModel.leap_calibration_step; accent: Theme.cyan }
            MetricCard { label: "Shape"; value: root.appModel.leap_shape_score_text; accent: Theme.green }
            MetricCard { label: "Stereo"; value: root.appModel.leap_stereo_score_text; accent: Theme.cyan }
            MetricCard { label: "Mouse"; value: root.appModel.leap_mouse_lock_text; accent: Theme.amber }
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: 10

            Button { text: "Start Leap Calibration"; Layout.fillWidth: true; onClicked: root.appModel.startLeapCalibration() }
            Button { text: "Capture Step"; Layout.fillWidth: true; onClicked: root.appModel.captureLeapCalibrationStep() }
            Button { text: "Cancel Leap"; Layout.fillWidth: true; onClicked: root.appModel.cancelLeapCalibration() }
            Button { text: "Reset Leap"; Layout.fillWidth: true; onClicked: root.appModel.resetLeapCalibration() }
        }
    }
}
```

- [ ] **Step 5: Run QML regression and GUI smoke tests**

```bash
rtk nix develop -c cargo test --features gui qml_surfaces_leap_guided_calibration_controls
rtk nix develop -c cargo test --features gui --bin handrail-gui
```

Expected: both commands PASS.

- [ ] **Step 6: Commit**

```bash
rtk git add qml/Handrail/pages/CalibrationPage.qml qml/Handrail/components/LeapPreview.qml qml/Handrail/pages/MissionControlPage.qml src/gui/state.rs
rtk git commit -m "feat: add Leap calibration QML surface"
```

---

### Task 7: Scenario Lab And Contrast Polish

**Files:**

- Modify: `qml/Handrail/pages/ScenarioLabPage.qml`
- Modify: `qml/Handrail/components/ScenarioCard.qml`
- Modify: `src/gui/state.rs`
- Test: `src/gui/state.rs`

- [ ] **Step 1: Write failing polish regression test**

Add to `src/gui/state.rs` tests:

```rust
#[test]
fn scenario_lab_spacing_and_score_text_are_constrained() {
    let lab = include_str!("../../qml/Handrail/pages/ScenarioLabPage.qml");
    let card = include_str!("../../qml/Handrail/components/ScenarioCard.qml");

    assert!(lab.contains("topInsetClearance"));
    assert!(lab.contains("anchors.topMargin: root.topInsetClearance"));
    assert!(card.contains("scoreBubble"));
    assert!(card.contains("font.pixelSize: 11"));
    assert!(card.contains("Layout.maximumWidth"));
}

#[test]
fn qml_does_not_introduce_hardcoded_black_foregrounds() {
    let qml_files = [
        include_str!("../../qml/Handrail/Main.qml"),
        include_str!("../../qml/Handrail/pages/CalibrationPage.qml"),
        include_str!("../../qml/Handrail/pages/MissionControlPage.qml"),
        include_str!("../../qml/Handrail/pages/ScenarioLabPage.qml"),
        include_str!("../../qml/Handrail/components/LeapPreview.qml"),
        include_str!("../../qml/Handrail/components/ScenarioCard.qml"),
        include_str!("../../qml/Handrail/components/MetricCard.qml"),
        include_str!("../../qml/Handrail/components/StatusChip.qml"),
    ];

    for qml in qml_files {
        assert!(!qml.contains("color: \"black\""));
        assert!(!qml.contains("color: \"#000\""));
        assert!(!qml.contains("color: \"#000000\""));
    }
}
```

Run: `rtk nix develop -c cargo test --features gui scenario_lab_spacing_and_score_text_are_constrained`

Expected: FAIL because the QML does not contain the new constraints.

- [ ] **Step 2: Add Scenario Lab separator clearance**

In `ScenarioLabPage.qml`, add:

```qml
readonly property int topInsetClearance: Theme.separatorMargin + 10
```

Change the content column top margin:

```qml
anchors.topMargin: root.topInsetClearance
```

Move the decorative line down from the top edge enough that it does not touch the rounded frame edge:

```qml
anchors.topMargin: 8
anchors.leftMargin: 12
anchors.rightMargin: 12
```

- [ ] **Step 3: Constrain Scenario Card score bubble and text**

In `ScenarioCard.qml`, add `id: scoreBubble` to the upper-right background circle and set it to `40x40`:

```qml
Rectangle {
    id: scoreBubble
    width: 40
    height: 40
    radius: 20
    anchors.right: parent.right
    anchors.top: parent.top
    anchors.margins: 12
    color: root.accent
    opacity: 0.10
}
```

Change the score label:

```qml
Label {
    text: root.score
    color: root.accent
    font.family: "monospace"
    font.pixelSize: 11
    font.bold: true
    horizontalAlignment: Text.AlignRight
    elide: Text.ElideRight
    Layout.preferredWidth: 42
    Layout.maximumWidth: 42
}
```

- [ ] **Step 4: Run polish tests**

```bash
rtk nix develop -c cargo test --features gui scenario_lab_spacing_and_score_text_are_constrained
rtk nix develop -c cargo test --features gui qml_does_not_introduce_hardcoded_black_foregrounds
```

Expected: both commands PASS.

- [ ] **Step 5: Commit**

```bash
rtk git add qml/Handrail/pages/ScenarioLabPage.qml qml/Handrail/components/ScenarioCard.qml src/gui/state.rs
rtk git commit -m "fix: polish Scenario Lab calibration visuals"
```

---

### Task 8: End-To-End Verification And Deployment To Ruin

**Files:**

- Modify only if verification reveals a defect in files from Tasks 1-7.

- [ ] **Step 1: Run full local Rust verification**

```bash
rtk nix develop -c cargo test --features gui --lib
```

Expected: PASS, with all library tests passing.

- [ ] **Step 2: Run GUI binary tests**

```bash
rtk nix develop -c cargo test --features gui --bin handrail-gui
```

Expected: PASS.

- [ ] **Step 3: Run daemon binary tests**

```bash
rtk nix develop -c cargo test --features gui --bin handrail
```

Expected: PASS.

- [ ] **Step 4: Run format check**

```bash
rtk nix develop -c cargo fmt -- --check
```

Expected: PASS with no formatting diff.

- [ ] **Step 5: Push Handrail branch if user requested remote deployment**

```bash
rtk git status --short
rtk git log --oneline -10
rtk git push
```

Expected: push succeeds. Do not push if the user has not asked for remote deployment from this branch.

- [ ] **Step 6: Update NixOS test worktree for `ruin` deployment**

Use `/home/jean/Sources/nixos/.worktrees/handrail-gui-test`.

```bash
rtk nix flake update handrail
rtk nixos-rebuild test --flake .#ruin --target-host ruin --sudo
```

Expected: rebuild completes and switches test system.

- [ ] **Step 7: Launch GUI on `ruin` with COSMIC Wayland environment**

```bash
rtk ssh ruin 'XDG_RUNTIME_DIR=/run/user/1000 DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus WAYLAND_DISPLAY=wayland-1 DISPLAY=:1 XDG_CURRENT_DESKTOP=COSMIC XDG_SESSION_TYPE=wayland QT_QPA_PLATFORM=wayland systemctl --user restart handrail-gui-manual.service'
```

Expected: service restarts without shell error.

- [ ] **Step 8: Verify remote services and journals**

```bash
rtk ssh ruin 'XDG_RUNTIME_DIR=/run/user/1000 DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus systemctl --user is-active handrail-gui-manual.service && systemctl --user is-active handrail.service && systemctl --user is-active jkm-daemon.service'
rtk proxy ssh ruin 'XDG_RUNTIME_DIR=/run/user/1000 DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus journalctl --user -u handrail-gui-manual.service --since=-2min --no-pager -o cat'
```

Expected: all services report `active`; recent GUI journal contains no QML load errors and no recursive layout warnings.

- [ ] **Step 9: Live UAT checklist**

Confirm manually on `ruin`:

- No hand over Leap reports `No Hand` or `Uncertain`, not `Palm` or `Pointing`.
- Keyboard and desk do not produce stable `Palm` or `Pointing` after empty-scene calibration.
- Guided steps progress through `Empty Scene`, `Open Palm`, `Point Finger`, `Verify No False Positives`, and `Complete`.
- Leap preview is visibly more continuous than the previous roughly 3 FPS result, or `leap_fps_text` makes the measured bottleneck clear.
- Calibration text is legible; no black text on dark panels.
- Scenario Lab separator and score bubbles no longer show the reported spacing/sizing defects.

- [ ] **Step 10: Commit fixes from verification only if needed**

If verification reveals a defect, fix the smallest relevant file set, rerun the failed verification, then stage the known files touched by this plan explicitly and commit:

```bash
rtk git status --short
rtk git add src/leap_calibration.rs src/lib.rs src/main.rs src/spatial.rs proto/handrail.capnp src/ipc.rs src/gui/state.rs src/gui/qobjects.rs qml/Handrail/components/LeapPreview.qml qml/Handrail/pages/CalibrationPage.qml qml/Handrail/pages/MissionControlPage.qml qml/Handrail/pages/ScenarioLabPage.qml qml/Handrail/components/ScenarioCard.qml
rtk git commit -m "fix: close Leap calibration verification gap"
```

Expected: commit contains only verification fixes.

---

## Plan Self-Review Notes

- Spec coverage: tracking model is covered by Tasks 1-2; IPC/telemetry by Task 3; daemon workflow and FPS by Task 4; GUI calibration surface by Tasks 5-6; Scenario Lab and contrast polish by Task 7; local and remote verification by Task 8.
- Scope boundary: no ML pipeline, no proprietary Ultraleap dependency, no mouse movement output, and no persisted calibration profile in this slice.
- Type consistency: use `LeapTrackingState`, `LeapCalibrationStep`, `LeapTrackingTelemetry`, `LeapFingerTarget`, `RawTelemetry::LeapTracking`, `Command::LeapCalibration`, and `LeapCalibrationCommand` consistently across Rust, IPC, and QML bindings.
