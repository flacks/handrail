# Fusion-aware Calibration Design

**Date:** 2026-08-07
**Status:** Proposed; first safety invariant implemented as a TDD tracer slice
**Base:** `c288484` (`feat(gui): replace Qt frontend with GTK4`)

## Decision

Present calibration as one guided Handrail workflow, but keep the underlying calibration products separate:

1. **Myo source profile** — IMU rest/bias behavior, arm orientation, roll, and axis mapping.
2. **Leap source profile** — capture geometry, background model, detector/backend parameters, and shape/landmark quality.
3. **Fusion validation profile** — source roles, output eligibility, arbitration thresholds, and interaction acceptance results.

The daemon owns all three profiles and the active calibration session. The GTK client projects typed state and sends typed commands; it does not own sample collection, advancement, recommendations, or profile activation.

Calibration and output are separate concerns. Source drivers may continue producing observations while calibration is active, but observations without an accepted compatible profile cannot claim fused output.

## Current Architecture

```text
Myo BLE samples
    -> ImuProcessor
    -> raw relative dx/dy + IMU telemetry
    -> FusionState::handle_myo_motion

Leap V4L2 frames
    -> LeapCalibratedTracker (also owns ephemeral Leap calibration)
    -> LeapTrackingTelemetry
    -> FusionState::handle_leap_tracking

FusionState
    -> FusionDecision
    -> main event loop checks GestureProcessor::pointer_active
    -> uinput PointerOutputDevice
```

### Current ownership split

| Concern                                        | Current owner                                                        | Persistence                            | Control path                         |
| ---------------------------------------------- | -------------------------------------------------------------------- | -------------------------------------- | ------------------------------------ |
| Myo guided mapping stages and captured samples | `gui::calibration` / `GuiState`                                      | Only accepted `ImuConfig` fields       | GUI-local state, then `SetImuConfig` |
| Myo live bias/rest/roll state                  | `ImuProcessor`                                                       | Roll fields can be saved; bias is live | Daemon telemetry/config              |
| Leap calibration stages and profile            | `LeapCalibratedTracker` in capture task                              | None                                   | `Command::LeapCalibration`           |
| Leap profile activation                        | Implicit mutation during capture                                     | None                                   | Next captured frame                  |
| Fusion arbitration                             | `FusionState`                                                        | Hard-coded defaults                    | Direct Leap/Myo observations         |
| Output gate                                    | Split between tracking fields, `FusionState`, and `GestureProcessor` | Operating mode/config                  | Main loop                            |

## Problems to Correct

1. **Calibration authority is split across GUI and daemon.** Closing or reconnecting the GUI can destroy a Myo calibration session, while Leap calibration survives the GUI but disappears when its capture task restarts.
2. **Leap calibration is a single-frame mutation pipeline.** Empty, palm, and pointing captures replace profile state from one requested frame; there is no sample-quality acceptance result before advancing.
3. **No persistent, versioned Leap profile exists.** Source disable/enable, capture restart, or daemon restart creates a fresh tracker and loses calibration.
4. **Fusion consumes tracker workflow fields.** It knows `LeapCalibrationStep` and the ambiguous `mouse_locked` boolean rather than consuming an explicit qualified source observation.
5. **Calibration does not own one output-inhibition boundary.** Before this branch, a high-confidence pointing frame from an incomplete Leap calibration could claim fusion suppression and pointer movement.
6. **Commands are step-blind.** `CaptureStep` has no session identity, expected phase, sample count, quality result, or stale-command rejection.
7. **Cancel and reset are equivalent for Leap.** Both erase the in-memory profile. A cancelled recalibration cannot restore the previously accepted profile.
8. **There is no fusion validation stage.** Per-source calibration can finish without proving that source arbitration, handoff, suppression, and pointer activation behave coherently together.

## Target Data Flow

```text
raw hardware sample
    -> source driver / tracker backend
       -> SourceObservation
       -> DriverCalibrationSample

CalibrationCoordinator (daemon authority)
    -> owns session, prompt, sample window, quality, previous profile
    -> asks one driver to collect/evaluate
    -> atomically accepts or restores versioned SourceProfile
    -> globally inhibits output while a guided session is active

qualified SourceObservation + SourceEligibility
    -> FusionDriver
    -> FusionDecision + decision reason
    -> operating-mode gate
    -> uinput output

record/replay harness
    -> injects the same raw samples below source tracking/calibration
    -> captures SourceObservation, CalibrationStatus, and FusionDecision
```

## Typed State and Commands

The public schema should express stable lifecycle state without forcing the GUI to interpret tracker internals.

```rust
pub enum CalibrationTarget {
    Source(DeviceKind),
    Fusion,
}

pub enum CalibrationPhase {
    Inactive,
    Preparing,
    Capturing,
    Evaluating,
    Review,
    Complete,
    Failed,
}

pub struct CalibrationStatus {
    pub session_id: Option<u64>,
    pub target: Option<CalibrationTarget>,
    pub phase: CalibrationPhase,
    pub prompt: String,
    pub progress: f32,
    pub accepted_samples: u32,
    pub required_samples: u32,
    pub quality: Option<f32>,
    pub blockers: Vec<String>,
    pub can_capture: bool,
    pub can_continue: bool,
    pub can_accept: bool,
    pub output_inhibited: bool,
}

pub enum CalibrationCommand {
    Start { target: CalibrationTarget },
    Capture { session_id: u64 },
    Continue { session_id: u64 },
    Retake { session_id: u64 },
    Accept { session_id: u64 },
    Cancel { session_id: u64 },
    Reset { target: CalibrationTarget },
}
```

Driver-specific diagnostics remain a typed detail payload under `CalibrationStatus`; they do not become top-level workflow phases.

`LeapTrackingTelemetry::mouse_locked` should not be carried forward as the output contract. Replace it with an explicit source eligibility projection such as:

```rust
pub struct SourceEligibility {
    pub profile_state: ProfileState,
    pub observation_qualified: bool,
    pub output_allowed: bool,
    pub reason: EligibilityReason,
}
```

The fusion driver consumes eligibility plus normalized observations, not a calibration-step enum.

## Workflow

### 1. Prepare

- Require daemon connection and the selected physical source to be streaming.
- Enter daemon-owned calibration mode.
- Inhibit all uinput output, while continuing telemetry and producing a non-emitting fused preview.
- Snapshot the previously accepted profile for cancel/rollback.

### 2. Calibrate sources independently

**Myo**

- Establish rest/bias quality over a time window.
- Confirm engagement pose and arm orientation.
- Capture repeated cardinal movements and hold-still samples.
- Produce a reviewable mapping recommendation without activating it yet.

**Leap**

- Confirm frame geometry/backend compatibility.
- Capture multiple empty-scene samples and derive a stable background model.
- Capture repeated open-palm and pointing samples across a bounded usable volume.
- Evaluate stereo, temporal, shape/landmark, false-positive, and reacquisition quality.
- Produce a reviewable profile without activating it yet.

Either source can be calibrated without requiring the other source to be present.

### 3. Validate fusion

Run a short non-emitting interaction sequence using accepted candidate source profiles:

1. Myo-only motion passes through.
2. Leap pointing activates only after qualified acquisition.
3. Source handoff produces no jump.
4. Leap intent suppresses Myo drift only for the intended bounded interval.
5. Hand loss releases Leap ownership and returns cleanly to Myo.
6. Disabled mode and calibration mode emit no real pointer/button output.

This stage validates orchestration; it does not rewrite camera or IMU source profiles.

### 4. Review and accept

- Show measured quality and blockers.
- Atomically persist the accepted profile revision(s).
- Activate them together only after persistence succeeds.
- Clear output inhibition and require an explicit transition to Mouse mode.

### 5. Cancel or reset

- **Cancel** restores the previously accepted profile and clears the candidate session.
- **Reset** explicitly deletes only the selected accepted profile after confirmation.
- Neither operation silently changes unrelated source profiles.

## Output Invariants

1. An observation from an uncalibrated, incompatible, evaluating, failed, or stale profile cannot move, click, scroll, or suppress another source.
2. Starting calibration clears every existing fusion ownership/suppression claim before the next output decision.
3. Calibration keeps telemetry live but globally inhibits uinput emission.
4. A source task restart cannot silently turn an accepted profile into an unqualified default or vice versa.
5. Profile acceptance is atomic: persistence failure leaves the previous active profile unchanged.
6. Replay and live capture use the same tracker, calibration coordinator, eligibility projection, and fusion driver; only the sample source differs.

## Migration Slices

### Slice 0 — Safety gate (this branch)

RED proved that `PointFinger` telemetry could produce Leap pointer movement and suppress Myo. GREEN requires `LeapCalibrationStep::Complete` before Leap can claim fusion output and clears stale Leap ownership while calibration is incomplete.

This is deliberately a compatibility guard. It does not make `LeapCalibrationStep` the final fusion API.

### Slice 1 — Explicit source eligibility

- Add `SourceEligibility` and make `FusionState` consume it.
- Replace the ambiguous `mouse_locked` contract.
- Keep an IPC compatibility projection for existing clients while migrating tests.

### Slice 2 — Daemon calibration coordinator

- Add session identity, typed phases, output inhibition, stale-command rejection, and rollback.
- Adapt existing Leap commands through the coordinator temporarily.
- Expose one `CalibrationStatus` telemetry stream.

### Slice 3 — Persistent source profiles

- Version Leap profiles by backend, device identity, frame geometry, and format.
- Move Myo sample collection/recommendation from `GuiState` into the daemon.
- Preserve accepted profile activation across GUI and source-task restarts.

### Slice 4 — Fusion validation

- Add non-emitting fusion decisions and acceptance metrics.
- Drive the GTK guided workflow from typed coordinator state.
- Keep expert diagnostics behind disclosure rather than in the primary stepper.

### Slice 5 — Deterministic replay/evaluation

- Finish the approved versioned bundle format.
- Replay raw samples through source calibration/tracking and fusion validation.
- Require byte-stable machine-readable results for identical input/config/backend revisions.
- Keep live capture semantics unchanged until replay evidence justifies a tracker/backend change.

## First Verification Evidence

The first focused regression is:

```text
incomplete Leap calibration
+ high-confidence Pointing observation
+ valid fingertip
=> no Leap pointer decision
=> no Myo suppression claim
=> Myo delta passes through unchanged
```

The test was observed RED against `c288484` and GREEN after adding the compatibility safety gate.
