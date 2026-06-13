# Leap Guided Calibration Design

Date: 2026-06-12
Status: Approved design; pending written-spec review

## Context

Handrail Lab currently publishes Leap preview frames and primitive tracking derived from luma thresholding. This made the preview cohesive after persistent V4L2 capture, but the tracker can still classify keyboard, desk objects, or bright IR regions as hand presence. The next priority is reliable hand and finger calibration/tracking, not mouse control.

The first successful version should make the GUI truthfully report whether a hand or pointing finger is present. Absolute pointing, relative mouse movement, and gestures can follow only if they are low-cost extensions after the tracking state is trustworthy.

## Goals

- Replace vague bright-blob presence with conservative calibrated tracking states.
- Guide the user through empty-scene, open-palm, and pointing-finger calibration.
- Reject static desk, keyboard, and object false positives whenever possible.
- Publish explainable diagnostics so failures are visible in the GUI.
- Improve Leap preview continuity by measuring and separating capture, tracking, preview, and GUI update rates.
- Fix the current GUI polish defects that affect the calibration surface: illegible black text, Scenario Lab separator spacing, and Scenario Card score bubble sizing.

## Non-Goals

- Do not depend on proprietary Ultraleap runtime or SDK components.
- Do not build a machine-learning training pipeline in this slice.
- Do not enable mouse output until tracking is stable enough to avoid accidental cursor movement.
- Do not move Leap decision-making into QML; the daemon remains the source of truth.

## Direction Chosen

Use guided calibrated classical computer vision.

Three options were considered:

1. Conservative guided CV: background calibration, hand-shape samples, pointing samples, stereo agreement, temporal smoothing, explicit state output.
2. Background subtraction only: quick, but still too likely to confuse arbitrary new objects with hands.
3. Dataset capture and ML now: useful later, but premature before measuring how far classical CV gets.

The chosen direction is option 1. It is inspectable, testable with synthetic frames, independent of proprietary SDKs, and creates the capture/diagnostic hooks needed if ML becomes necessary later.

## Tracking Model

Add a calibrated tracking layer around the existing Leap primitive tracker. The layer owns a runtime calibration profile with:

- Empty-scene luma baseline for each Leap camera.
- Noise floor describing normal desk, keyboard, and lighting variation.
- Open-palm sample ranges for area, aspect ratio, contour solidity, and palm-sized blob geometry.
- Pointing sample ranges for fingertip-like protrusions, fingertip direction, and palm-to-tip geometry.
- Recent-frame history for temporal stability.

Each frame flows through:

1. Background subtraction against the empty-scene baseline.
2. Foreground cleanup and blob extraction.
3. Contour and shape scoring.
4. Fingertip candidate extraction from finger-like protrusions.
5. Stereo agreement scoring between left and right camera views.
6. Temporal smoothing over recent frames.
7. Conservative classification.

The output state should be explicit. Internal enum names omit spaces; GUI labels use Title Case with spaces.

- `NoHand`: no plausible hand candidate.
- `Uncertain`: foreground exists but shape, stereo, or temporal evidence is insufficient.
- `Palm`: calibrated hand-shaped blob is stable.
- `Pointing`: stable palm plus fingertip target is visible.
- `TrackingLost`: a previously stable hand disappeared or became inconsistent.

Mouse readiness depends on `Pointing` stability over multiple frames. Until then, the GUI displays mouse output as locked.

## Calibration Workflow

The daemon owns calibration sessions. The GUI sends commands over the existing IPC channel and displays daemon-published progress.

User-facing steps:

1. Empty Scene: ask the user to remove hands and moving objects for roughly two seconds. The daemon learns per-camera background and noise floor.
2. Open Palm: ask the user to hold a stable open palm above the Leap. The daemon records shape ranges and stereo agreement.
3. Point Finger: ask the user to point a finger. The daemon records fingertip geometry relative to the palm.
4. Verify No False Positives: ask the user to remove the hand again. The daemon verifies that keyboard/desk/object blobs do not classify as `Palm` or `Pointing`.

The GUI shows a stepper, live stereo previews, current prompt, progress/confidence, tracking state, shape score, stereo score, temporal score, and mouse lock state. Calibration can be cancelled and restarted without changing persisted config.

## IPC And Telemetry

Keep the current Unix-socket Cap'n Proto IPC model.

Add these calibration commands:

- Start Leap calibration.
- Cancel Leap calibration.
- Capture the current calibration step.
- Reset the active calibration profile.

Add these Leap tracking telemetry fields:

- Tracking state.
- State reason.
- Shape score.
- Stereo score.
- Temporal stability score.
- Candidate bounding boxes or centroids for diagnostics.
- Fingertip target when stable.
- Calibration step and progress while a session is active.

The GUI must treat this telemetry as display state only. It should not reinterpret raw frame data to make hand-presence decisions.

## Preview FPS And Continuity

Preview FPS is a separate pipeline concern from tracking correctness.

The daemon should measure and publish enough timing data to identify the bottleneck:

- V4L2 capture FPS.
- Tracking FPS.
- Preview generation FPS.
- Preview publish FPS.
- GUI image update FPS, if available from the GUI side.

Capture should remain continuous. If preview encoding or IPC is the bottleneck, diagnostics can be throttled separately from preview images. The first target is a visibly live preview while keeping calibrated tracking stable through temporal smoothing.

## GUI Polish Scope

This slice includes the current UAT-visible defects because they affect trust in the calibration interface.

- Eliminate illegible black text by tightening QML palette usage and adding regression checks for obvious hardcoded dark foregrounds.
- Add visible spacing around Scenario Lab decorative separators so lines do not touch cards, controls, or pills.
- Reduce Scenario Card score percentage text so values fit inside the upper-right bubble.
- Use clear conservative labels: `No Hand`, `Uncertain`, `Palm`, `Pointing`, `Tracking Lost`, and `Mouse Locked`.

## Testing Strategy

Use test-driven implementation for behavior changes.

Rust tracker tests:

- Empty calibrated scene reports `NoHand`.
- Static keyboard-like bright blobs do not become `Palm`.
- Random bright objects without hand-like shape report `Uncertain` or `NoHand`.
- Pointing cannot become stable until empty, palm, and pointing calibration samples exist.
- One noisy frame cannot flip from `NoHand` to `Palm` or `Pointing`.
- Stereo mismatch lowers confidence or prevents stable hand classification.

IPC tests:

- Calibration commands round-trip through Cap'n Proto encoding and decoding.
- Calibration telemetry round-trips with state, progress, scores, and reason fields.

GUI regression tests:

- New QML helper components are registered for deployment.
- Known recursive layout patterns stay absent.
- Calibration labels use approved state wording.
- Scenario Lab separator spacing and Scenario Card score sizing remain constrained.
- Obvious hardcoded black foregrounds are not introduced in QML surfaces.

Verification on `ruin`:

- Deploy with the NixOS test worktree.
- Confirm `handrail.service`, `handrail-gui-manual.service`, and `jkm-daemon.service` are active.
- Confirm the GUI journal has no QML load errors or recursive layout warnings.
- Confirm live UAT shows conservative `No Hand` when no hand is present.

## Rollout

Implement in vertical slices:

1. Add calibrated tracking data structures and conservative states behind tests.
2. Add calibration IPC and telemetry round-trips.
3. Add daemon calibration session handling and frame-processing integration.
4. Add GUI calibration surface and diagnostics.
5. Add preview FPS instrumentation and address the measured bottleneck.
6. Apply Scenario Lab and palette polish fixes.
7. Deploy to `ruin` for UAT.

Mouse control remains locked unless the implementation naturally produces a stable `Pointing` target and a low-risk output gate. If mouse output is added, it must default off and require explicit user activation.

## Acceptance Criteria

- With no hand over the Leap, the GUI reports `No Hand` or `Uncertain`, not hand present.
- Keyboard or static desk objects do not produce stable `Palm` or `Pointing` states after empty-scene calibration.
- Guided calibration completes through empty scene, palm, pointing, and false-positive verification steps.
- `Pointing` is only reported after stable calibrated palm and fingertip evidence across both cameras.
- The preview is visibly more continuous than the current roughly 3 FPS UAT result, or the measured bottleneck is explicitly reported for follow-up.
- Calibration/mouse status text is legible and uses the approved wording.
- Scenario Lab separators and score bubbles no longer have the reported visual defects.
- Tests pass locally with the GUI feature enabled before deployment.
