# Hand Tracking Feature Parity CV Design

**Date:** 2026-06-25
**Status:** Draft design direction for the next Handrail slice
**Reader:** a future Handrail maintainer or agent continuing the Leap/Myo hand-interface work
**Post-read action:** finish the current guided Leap calibration slice, then build the recording/evaluation harness before attempting full SDK-like hand tracking.

## Context

Handrail already has a Rust daemon, Myo BLE/IMU/pose handling, uinput output, Qt/QML Mission Control, Leap v1 V4L2 discovery/capture, stereo preview, primitive luma tracking, and a calibrated Leap tracking module in progress. Deployment and hardware UAT happen on `ruin`, where the Leap is connected and the Myo can be connected.

The current Leap tracker is intentionally conservative. It is trying to become truthful about `No Hand`, `Uncertain`, `Palm`, and `Pointing` before any mouse output is trusted. That remains the right immediate step. However, matching or surpassing the proprietary Leap/Ultraleap SDK requires a larger CV architecture than thresholded blobs.

Public Ultraleap documentation describes SDK-level hand tracking as palm position/velocity, palm normal, hand direction, fingers, bones/joints, pinch/grab utilities, tracking confidence, and engine/runtime integration. Handrail should not copy proprietary runtime code or depend on the proprietary tracking service. The clean-room target is an independent sensor-to-semantics pipeline that can choose between Leap-only, Myo-only, and Myo+Leap fusion.

## Product Goal

Build a fully functional hand interface that can use either Leap Motion or Myo as the primary input and can fuse both when available:

- **Leap-only:** optical hand presence, 2D/3D hand position, pointing/fingertip target, pinch/grab/scroll/select gestures, and eventually skeletal hand pose.
- **Myo-only:** arm/wrist orientation, relative pointer, engagement/clutch, haptics, coarse poses, optional raw EMG capture/classification if exposed by the BLE path.
- **Fusion:** Myo supplies robust arm orientation, clutch/engagement, haptic feedback, and low-latency fallback while Leap supplies optical hand/finger geometry and intent.

## Feature Parity Target

Treat the proprietary SDK as the reference interface, not as implementation source.

### Tier 0: Current/Fast Safety Baseline

- Device discovery and health.
- Continuous raw stereo preview.
- Frame-rate metrics split into capture, tracking, preview publish, and GUI update.
- Conservative `No Hand`/`Uncertain`/`Palm`/`Pointing` state.
- Mouse output locked unless tracking is stable and explicitly enabled.

### Tier 1: Interaction Parity

This is the first product-usable target and should precede full skeletons.

- Stable hand presence and hand leaving-frame events.
- Palm centroid, bounding box, motion vector, and confidence.
- Pointing fingertip target in normalized coordinates.
- Pinch/grab/scroll/select intent with temporal confirmation.
- Scenario Lab measurements for click without drift, drag stability, scroll entry/exit, typing safety, and fatigue posture.
- Myo+Leap fusion policy for click suppression, clutch, haptic confirmation, and fallback.

### Tier 2: Spatial Geometry Parity

- Stereo calibration for Leap v1 cameras: intrinsics, distortion, baseline, rectification, and disparity-to-depth.
- 3D palm point, fingertip point, hand ray, and coarse palm normal.
- Normalized, desktop, and spatial coordinate transforms with explicit confidence.
- Per-user and per-placement calibration profiles for tabletop vs mounted positions.

### Tier 3: Skeletal API Parity

- 21-ish hand keypoints or equivalent joint model.
- Finger curl/extension, per-finger confidence, and bone direction estimates.
- Left/right hand identity if multiple hands become visible.
- Temporal hand identity across occlusions.
- SDK-shaped client API adapters, while the internal Handrail API remains semantic and device-independent.

### Tier 4: Surpass Proprietary SDK For This Use Case

- Myo haptics and engagement as first-class feedback, which the Leap SDK alone cannot provide.
- Fatigue-aware pointer and gesture policies tuned for desktop/window-control workflows.
- Transparent explanations and replayable traces for every accidental click/drag/scroll.
- Open training/evaluation datasets captured on `ruin` instead of black-box tuning.

## CV Pipeline Needed

### 1. Sensor and Calibration Layer

Required work:

- Capture raw YUYV frames losslessly enough for offline replay.
- Split stereo luma correctly and validate frame geometry on `ruin`.
- Control or at least record exposure/gain/IR LED/camera parameters through V4L2/UVC where possible.
- Add calibration profiles for empty scene, palm, pointing finger, and false-positive checks.
- Add stereo calibration fixtures: chessboard/dot-grid captures, intrinsics, distortion, rectification maps, and baseline estimate.

Why it matters: SDK parity depends on stable geometry. Without camera calibration, any 3D claim will be a heuristic.

### 2. Classical CV Hand Candidate Layer

Required work:

- Background subtraction against calibrated empty scene.
- Adaptive thresholding per eye and per region, not one global magic number.
- Morphological cleanup, connected components, contours, convex hulls, and convexity defects.
- Shape scoring for palm-like blobs vs keyboard/desk/object false positives.
- Fingertip candidate extraction from contour protrusions.
- Stereo agreement: candidates must agree across both Leap cameras before becoming trusted.

This is enough for Tier 1 if kept conservative and measured.

Research note: keep the classical layer geometric rather than dimension-template based. The current calibration profiles are useful safety guardrails, but they should evolve toward connected-component/contour candidates that are normalized against frame size and recent track history. Convex hull and convexity-defect style fingertip extraction is a known baseline for hand gesture CV: use it to propose protruding fingertip candidates, then reject candidates that do not survive stereo agreement and temporal tracking.

### 3. Temporal Tracking Layer

Required work:

- Constant-velocity or Kalman/One-Euro filtered tracks for palm and fingertips.
- State machine with hysteresis: `NoHand`, `Uncertain`, `Palm`, `Pointing`, `PinchCandidate`, `PinchConfirmed`, `GrabCandidate`, `TrackingLost`.
- Per-signal confidence and reasons for suppression.
- Latency budget reporting so filtering does not make interaction feel laggy.

This prevents one noisy frame from clicking, dragging, or scrolling.

Research note: smooth user-facing points with an adaptive low-pass such as the One Euro filter rather than a fixed heavy average. The 1€ filter raises cutoff while motion is fast, reducing lag, and lowers cutoff while motion is slow, reducing jitter. That matches the pointer/UI requirement better than a static smoothing knob. Use Kalman/constant-velocity tracks for identity/prediction and a 1€-style filter at the final palm/fingertip output seam.

Short-term GUI rule: raw preview frame publication must not clear the visible image while the next frame is loading. Keep the last decoded frame visible and swap only after the replacement reaches `Image.Ready`, otherwise the Leap panel flashes even when capture is healthy.

### 4. Stereo 3D Layer

Required work:

- Rectify both Leap camera images.
- Match candidate fingertips/palm features across eyes.
- Estimate disparity and depth for stable tracked points.
- Reject impossible depth jumps and out-of-volume points.
- Publish `Normalized` and `Spatial` coordinates with calibration metadata.

This unlocks real hand rays, spatial pointing, and better SDK parity.

### 5. Model-Based / ML Layer

Classical CV should be pushed until it fails under measured scenarios. For SDK-like skeletons, add a replaceable tracker backend:

- Option A: lightweight ONNX keypoint model trained/fine-tuned from Handrail captures and synthetic/labelled data.
- Option B: MediaPipe-like hand landmark backend if licensing and runtime dependencies fit NixOS/mobile constraints.
- Option C: custom small model that predicts palm/fingertip/keypoints from Leap stereo luma.

Do not put ML behind the GUI first. Put it behind replay tests so the same frames can compare classical vs ML vs fused outputs.

Skeletal-framework direction: do not make calibration depend on one exact X/Y/Z bounding-box template. Treat palm, fingertip, and later joints as tracked landmarks on a coarse hand graph: palm center/normal/direction first, fingertip ray second, 21-ish keypoints later. Calibration should tune priors and safety thresholds, not memorize a single hand size or distance. Moving objects are false-positive fixtures until they can be assigned to a persistent hand track with plausible stereo depth, shape, and motion.

### 6. Fusion Layer

Required work:

- Myo orientation and engagement gate remain usable without Leap.
- Leap confidence can gate Myo click/drag/scroll actions.
- Myo haptic feedback confirms mode changes and accepted gestures.
- If Leap tracking drops, Myo-only pointer continues safely.
- If Myo disconnects, Leap-only interaction remains possible with stricter confidence thresholds.

Fusion should output semantic events, not raw hardware facts.

## Data and Evaluation Harness

Before chasing skeleton quality, build repeatable data capture and scoring:

- Record raw Leap frames, primitive/tracking telemetry, IPC events, config, and optional Myo IMU/pose streams into replay bundles.
- Add a CLI replay runner that feeds captured Leap frames through any tracker backend and emits comparable telemetry.
- Add scenario labels: no hand, palm, pointing, pinch, grab, scroll, typing nearby, object false-positive, hand entering/leaving.
- Add metrics: false positives per minute, click drift px, drag release error, scroll onset latency, tracking lost recovery time, fps/latency, and CPU budget.
- Store small synthetic fixtures in-repo; keep real captures out of git unless deliberately curated and size-controlled.

This is the main unlock for surpassing the proprietary SDK in Handrail's target workflows.

## Immediate Next Slices

1. **Finish and verify guided Leap calibration.** The in-progress code already adds calibrated states, IPC fields, daemon commands, QML diagnostics, and tests. Validation should continue on live frames after the pointing capture and complete only after consecutive clean no-hand frames, so a user does not get stuck waiting for a final manual false-positive capture. Resolve local GUI build permission issues or verify on a clean worktree, then deploy to `ruin`.
2. **Add a replay bundle format.** Capture raw frames plus telemetry on `ruin`; run tracker tests locally without hardware.
3. **Promote the current calibrated tracker into a backend trait.** Keep classical CV as backend 1; make room for stereo and ML backends without touching GUI/IPC clients.
4. **Implement stereo calibration and depth for palm/fingertip.** This is the bridge from Tier 1 interaction to Tier 2 spatial geometry.
5. **Add Scenario Lab scoring for real interaction tasks.** Start with false-positive/no-hand safety and click-without-drift.
6. **Then evaluate ML/keypoint tracking.** Only after replay data exists and the classical baseline is measurable.

## Deployment and UAT on `ruin`

Recommended validation loop:

1. Build locally through the flake/dev shell.
2. Deploy the Handrail flake input to `ruin` from the NixOS repo.
3. On `ruin`, verify:
   - `handrail.service` is active and not restart-looping.
   - `handrail-gui-manual.service` can launch the QML GUI.
   - the Leap V4L2 node resolves automatically.
   - no-hand scene reports `No Hand` or `Uncertain`, never stable `Palm`/`Pointing`.
   - palm and pointing calibration steps advance and publish scores/reasons.
   - Myo-only behavior remains safe when Leap is disabled or uncertain.

## Acceptance Criteria For This Direction

- Handrail has a documented parity ladder from conservative tracking to skeletal hand API.
- Every Leap-generated control event is backed by confidence, temporal stability, and a replayable reason.
- Classical CV can be evaluated against real `ruin` captures before ML is introduced.
- Myo and Leap remain independent usable sources with fusion as an enhancement, not a requirement.
- The proprietary SDK is used only as a behavioral/API benchmark, not as source code or runtime dependency.
