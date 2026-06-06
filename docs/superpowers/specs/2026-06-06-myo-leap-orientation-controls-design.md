# Myo And Leap Orientation Controls Design

## Reader And Action

This document is for the next Handrail implementer. After reading it, they should be able to plan a practical implementation slice for Myo orientation compensation, user-facing tuning controls, and instrumentation that can grow into Leap and Myo+Leap fusion labs.

## Context

Handrail now has a usable Iced Mission Control surface, autosaved settings, restored gesture controls, and a Myo mapping lab. The current default Myo pointer path is still a relative gyroscope path. It compensates for the arm and Myo USB direction reported by the armband, but it does not compensate arbitrary roll of the band around the forearm.

That means the logo direction can affect the cursor direction. If the logo is facing up, movement feels better. If the band is rotated around the arm, the same physical motion can map to a different cursor direction.

The desired behavior is configurable:

- Relative mouse-like motion: moving the forearm should feel like moving a physical mouse on a 2D canvas, regardless of logo roll.
- Air-pointer motion: the cursor should follow where the forearm is aimed in 3D space.

The app is expected to become a serious experimental driver platform: Myo, Leap, and then fusion of both. The design must keep the common path practical while preserving enough debug, trace, measurement, and lab instrumentation to refine algorithms. Advanced controls can be exposed now and hidden behind advanced menus later.

## Decision

Add a practical-first pointing stack with three primary Myo pointer modes:

1. `Canvas Gyro`: the stable default. It is relative mouse-like movement with a fixed roll calibration captured from gravity during rest or recenter.
2. `Canvas Gyro Auto-Level`: an experimental relative mode. It continuously adapts roll correction from gravity with conservative filtering.
3. `Air Pointer`: an experimental absolute-ish pointer mode. It uses the Myo orientation quaternion to derive yaw and pitch deltas.

Keep `Manual Gyro` available as an advanced fallback and diagnostic tool, but do not make manual axis mapping the primary daily path.

Expose pointer feel controls directly in Mission Control:

- Speed
- Deadzone
- Curve or sharpness
- Smoothing at rest
- Smoothing release during fast movement
- Maximum per-frame cursor delta

Expose algorithm diagnostics in an advanced section:

- Raw gyro, accelerometer, and quaternion
- Bias estimate
- Rest state
- Estimated gravity vector
- Fixed roll calibration angle
- Live roll correction angle
- Pre-filter and post-filter cursor deltas
- Active pointing mode and confidence state

## Pointer Modes

### Canvas Gyro

Canvas Gyro is the default mode.

It starts from corrected gyroscope readings and rotates the selected motion components into a canonical screen canvas frame. The roll correction is captured from gravity while the arm is still. Once captured, it remains fixed until the next recenter, calibration, or explicit reset.

This mode should feel stable. It should not chase every acceleration spike as if it were a new gravity vector. If the band shifts physically on the arm, the user can recenter or run the short calibration again.

Canvas Gyro should preserve the existing safety and smoothing pipeline:

- Bias correction
- Rest gate
- Spike rejection
- Roll compensation
- Mapping transform
- Deadzone
- Curve
- 1€ filter
- Sensitivity and max-delta clamp

### Canvas Gyro Auto-Level

Canvas Gyro Auto-Level is advanced and experimental.

It uses the accelerometer to continuously estimate the gravity/up direction and slowly adapts roll correction while the band is in low-motion or trustworthy motion states. It should adapt quickly enough to recover from a shifted band, but slowly enough to avoid treating intentional arm movement as gravity.

Auto-level should have visible confidence diagnostics. When confidence is low, it should either freeze the last good roll correction or blend extremely slowly.

This mode should never be the only way to make the pointer usable. Fixed roll calibration remains the stable default.

### Air Pointer

Air Pointer uses the Myo orientation quaternion.

It is not the same UX as Canvas Gyro. It should feel like aiming or steering in space, not like sliding a mouse over a desk. It remains experimental because the Myo's firmware orientation may drift or be uncalibrated.

Air Pointer should still use the common downstream feel controls where possible: deadzone, curve, 1€ filter, speed, and max delta.

## Calibration And Recenter Model

Recenter should do more than clear filters. In Canvas Gyro modes, it should also capture or refresh the current roll reference when the arm is still enough.

The short calibration flow should support:

- Hold still to estimate gyro bias and gravity/up.
- Capture fixed roll correction for Canvas Gyro.
- Show whether the accelerometer magnitude is close to 1g.
- Show whether roll confidence is good enough to trust.
- Allow continuing with current settings without applying a recommendation.

Calibration should not require the user to understand raw axes. The primary text should describe physical outcomes: "Logo Roll Captured", "Gravity Stable", "Canvas Frame Ready", and "Auto-Level Confidence".

Manual mapping and raw axis controls remain available for experiments and recovery.

## User Controls

Mission Control should expose a practical pointer-feel card.

Required controls:

- Pointing Mode: Canvas Gyro, Canvas Gyro Auto-Level, Air Pointer, and advanced Manual Gyro fallback.
- Speed: maps to sensitivity.
- Deadzone: filters tremor and accidental micro-motion.
- Sharpness: maps to the velocity curve exponent.
- Smoothness: maps primarily to 1€ minimum cutoff.
- Fast-Move Responsiveness: maps primarily to 1€ beta.
- Max Step: maps to maximum per-frame delta.
- Recenter / Capture Roll: forces a fresh stable reference.

Controls should autosave using the existing config-save path.

Labels should be user-facing. Raw config names can remain in tooltips, diagnostics, or advanced views, but the main controls should speak in terms of speed, smoothness, sharpness, and stability.

## Instrumentation Model

Handrail should treat instrumentation as a first-class interface, not a pile of ad hoc debug text.

Each input subsystem should report comparable diagnostic signals:

- Raw input summary
- Preprocessed signal summary
- Confidence or quality score
- Active calibration state
- Final contribution to pointer movement
- Reasons for suppressing or freezing output

For Myo, that means IMU, pose, rest, bias, gravity, roll, mode, and cursor deltas.

For Leap, that means camera frames, detected primitives, hand confidence, centroid, depth or scale proxy if available, and reasons for absence.

For fusion, that means which device currently dominates, which device is gated, which signals are combined, and why.

The UI can initially show these in advanced cards. Later, the same data can power hidden debug panels, trace exports, and scenario-lab scoring.

## Data Model

Add explicit config for the new pointer mode and roll behavior instead of overloading existing axis fields.

The config should distinguish:

- The high-level pointing mode.
- Manual gyro axis mapping.
- Fixed roll compensation state.
- Live auto-level enablement and tuning.
- Pointer feel settings.

Persisted calibration values should be safe to ignore if stale. If a saved roll calibration is missing, invalid, or from a different mode, the daemon should fall back to neutral correction and ask the user to recenter or calibrate.

Existing configs should continue to load with sane defaults.

## Module Boundaries

Do not grow the GUI or daemon loop into algorithm dumping grounds.

The implementation should keep boundaries small:

- Myo orientation math: pure functions for gravity, roll angle, frame rotation, confidence, and quaternion-derived deltas.
- Myo processing state: owns bias, rest, roll calibration, filters, and latest diagnostics.
- Config and IPC: carry settings and snapshots.
- Mission Control: renders controls and diagnostics, but does not own math.
- Scenario Lab: evaluates observable behavior and quality, not implementation internals.

This boundary is important because Leap and fusion will need the same treatment. The long-term direction is separate input analyzers feeding a common fusion and instrumentation layer.

## Non-Goals

This design does not require:

- Replacing Iced.
- Depending on the proprietary Ultraleap runtime.
- Making Leap a primary pointer in the same slice as Myo roll compensation.
- Solving full Myo+Leap fusion immediately.
- Hiding advanced controls now.
- Removing the manual gyro fallback.

The next implementation should be a Myo-first slice that creates reusable instrumentation patterns for Leap and fusion.

## Testing

Implementation should be test-first for behavior changes.

Required test coverage:

- Roll compensation maps the same physical forearm motion to the same canvas direction when the band is rolled around the forearm.
- Fixed roll calibration remains stable when accelerometer confidence drops during movement.
- Live auto-level adapts only when gravity confidence is high.
- Recenter clears filters and refreshes roll reference in Canvas Gyro modes.
- Air Pointer continues to produce yaw/pitch deltas without depending on manual gyro axes.
- Pointer-feel controls update config and autosave in command order.
- IPC snapshots round-trip any new config or diagnostic fields.
- Old configs load with defaults that preserve safe behavior.

Runtime tests should include physical Myo checks:

- Wear the band logo-up, logo-sideways, and logo-down; Canvas Gyro should preserve cursor direction after capture.
- Shift the band while Auto-Level is active; the correction should recover only when confidence is good.
- Compare speed, smoothness, and sharpness controls live and confirm they are understandable.

## Runtime Acceptance

The next slice is acceptable when:

- Canvas Gyro can be calibrated quickly and makes logo roll stop affecting direction.
- Auto-Level is clearly marked experimental and does not destabilize the default path.
- Air Pointer is selectable and diagnosable as a different UX.
- Speed and smoothing controls are visible without editing config files.
- Advanced diagnostics expose enough signal to explain bad behavior without adding temporary logs.
- Existing autosave and NixOS service persistence still work.

## Risks

- Accelerometer-derived gravity can be polluted by arm acceleration. This is why fixed roll capture is the default and live auto-level is experimental.
- Quaternion mode may drift if the Myo firmware orientation is uncalibrated. It needs diagnostics and should not replace Canvas Gyro by default.
- Too many controls can overwhelm the practical workflow. Keep a simple pointer-feel card at the top and push raw details into advanced sections.
- Persisting bad calibration can make future sessions confusing. Saved roll calibration needs validity checks and clear recenter affordances.
- Leap and fusion scope can balloon. This design intentionally uses Myo roll compensation as the first slice while shaping reusable instrumentation boundaries.
