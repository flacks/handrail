# Myo Orientation And Mapping Lab Design

## Reader And Action

This document is for the next Handrail implementer. After reading it, they should be able to plan and build the first Myo orientation/mapping lab without needing the design conversation.

## Context

The current calibration wizard has a motion step that asks the user to move through cursor quadrants. Runtime review showed that this is the wrong mental model. It verifies that cursor output can reach four areas, but it does not help the user understand or correct the relationship between forearm motion, Myo sensor axes, and cursor direction.

The practical user target wears the Myo on top of the forearm with the band face up. The band sits closer to the elbow than a generic diagram might show, but that does not materially change the orientation assumption. The Myo's own on-device gesture calibration works well enough for pose detection, so this lab should focus on pointing orientation and mapping, not gesture recognition.

## Decision

Replace the current motion quadrant step with a guided vector-fit lab.

The lab should prioritize practical setup, then expose diagnostics when the recommendation is confusing. The app should not ask the user to describe band placement. It should assume top-of-forearm, band face up.

## User Flow

The calibration wizard keeps the existing rest and engagement stages, then replaces the motion stage.

1. Rest: user holds still while Handrail estimates gyro bias and validates stillness.
2. Engage: user holds the engagement pose to confirm the gesture gate.
3. Directed movement capture: user performs cursor-intent prompts: move right, move left, move up, move down, then hold still.
4. Review mapping: Handrail displays a recommended mapping and explains why it was recommended.
5. Apply explicitly: Handrail changes daemon config only when the user chooses to apply the recommendation.

The lab is suggest-only. It may compute and display recommendations continuously, but it must not auto-apply config changes after a movement prompt.

## Mapping Model

During directed movement capture, the lab records bias-corrected gyro vectors for each prompt and fits a 2D transform:

```text
bias-corrected gyro [gx, gy, gz] -> cursor [dx, dy]
```

The recommendation should include:

- cursor X source axis and sign
- cursor Y source axis and sign
- per-axis gain
- cross-axis skew correction when intended straight movement consistently leaks into the other cursor axis
- a confidence or quality readout based on signal strength, repeat consistency, and straightness

The UI should explain the recommendation in user-facing terms. Example:

```text
When you tried to move right, Handrail mostly saw gyro Z positive.
That motion also leaked upward, so the recommended mapping subtracts a small X component from Y.
```

## Pipeline Boundary

This slice targets gyro pointing mode only.

The intended pipeline is:

```text
raw gyro
  -> bias correction
  -> selected axes and signs
  -> mapping transform: per-axis gain and skew
  -> deadzone
  -> velocity curve
  -> 1 Euro filter
  -> cursor dx/dy
```

The mapping transform belongs before deadzone, curve, and filtering so the corrected motion shape is what downstream smoothing sees.

## Config Model

Keep the current axis and invert controls:

- `gyro_x_axis`
- `gyro_y_axis`
- `gyro_invert_x`
- `gyro_invert_y`

Add persistent fields for the new transform:

- `gyro_gain_x`
- `gyro_gain_y`
- `gyro_skew_x_from_y`
- `gyro_skew_y_from_x`

Global `sensitivity` remains the coarse multiplier. Per-axis gain balances the calibrated X/Y response before global sensitivity is applied.

Existing configs must continue to load with neutral defaults:

- gains default to `1.0`
- skew fields default to `0.0`

## Assistive Diagnostics

The lab should reject or downgrade recommendations when the input data is poor.

For each prompt, show:

- signal strength: whether the Myo saw enough movement
- direction match: whether measured motion aligns with requested cursor intent
- repeat consistency: whether repeated attempts look similar
- cross-axis leakage: whether intended horizontal motion strongly produces vertical motion, or vice versa
- stillness drift: whether hold-still samples show drift that would pollute the fit

If quality is poor, the lab should say why and provide a next action:

- Movement too weak; try a larger wrist motion.
- Motion was mostly diagonal; retake this prompt.
- Hold-still drift is high; redo rest calibration.
- Left and right disagree; check if the band slipped.

The lab must not silently present a high-confidence mapping from bad data.

## Manual Controls

Manual controls remain available during review. The user can adjust axis, invert, gain, and skew directly if the recommendation is wrong or only partially right.

The default interaction should still be recommendation-first:

1. Run prompts.
2. Review explanation and diagnostics.
3. Apply recommendation, retake movement, or manually adjust.

## Non-Goals

This slice does not:

- redesign Myo gesture recognition
- infer or ask for band placement in the app
- auto-apply mapping changes
- redesign Leap tracking or fusion
- solve quaternion pointing mode
- redesign the whole Mission Control layout

## Testing

Implementation should include tests for:

- fitting bias-corrected gyro samples to intended cursor vectors
- weak movement rejection
- diagonal or ambiguous movement rejection
- inconsistent repeat detection
- high stillness-drift detection
- config round-trip for new gain and skew fields
- IMU pipeline behavior showing gain and skew affect output before deadzone and filtering
- GUI text/state checks showing the old quadrant language is gone and directed prompts/recommendation states are present

## Runtime Acceptance

After implementation, deploy with the normal non-persistent test generation to `ruin`.

Runtime acceptance criteria:

- The wizard no longer asks the user to trace a circle or fill quadrants.
- The lab guides rest, engagement, right, left, up, down, hold-still, and review.
- The lab displays a plausible mapping recommendation without applying it automatically.
- The user can inspect why the recommendation was made.
- Applying and saving the recommendation makes gyro-mode cursor motion feel less skewed than before.

## Risks

- A mathematically plausible fit can still feel bad if the prompt data is noisy. Diagnostics and retake controls are required.
- Full skew support touches config, IPC, and the IMU pipeline. Keep the transform small and explicit.
- A richer lab can become visually dense. Keep the default path fast, with diagnostics available but secondary.
- This lab improves Myo pointing; it does not address current Leap preview stutter or confidence instability.
