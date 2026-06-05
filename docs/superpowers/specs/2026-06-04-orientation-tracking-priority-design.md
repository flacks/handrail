# Orientation And Tracking Priority Design

## Context

The device lifecycle controls are now deployed to `ruin` and runtime validation shows the core enable/disable behavior works:

- Myo OFF/ON works.
- Leap OFF/ON works.
- The daemon remains active after test deployment.
- The GUI now exposes source controls, but its control band and IPC/device status area degrade at narrow widths.

The next work should not jump directly into skeletal tracking or fusion. The current blocker is that the UI and calibration model do not make the Myo coordinate problem understandable. The Myo pointer works only partially and is skewed relative to how the band is worn. Calibration step 3 currently asks for motion through quadrants, but it does not explain the relationship between forearm movement, band orientation, sensor axes, and cursor output.

## Priority Order

1. Fix GUI responsiveness and IPC/Devices organization.
2. Redesign calibration step 3 into a Myo orientation/mapping lab.
3. Improve the Myo pointing algorithm using a calibrated transform.
4. Improve Leap small-movement tracking from raw infrared frames.
5. Revisit Myo + Leap fusion after both individual signals are trustworthy.

## Slice 1: Responsive Control Band And Device Status

The immediate slice makes the current deployed GUI usable for runtime review.

### Problems

- Narrow windows cut off top-band buttons horizontally.
- `IPC / Devices` currently truncates meaningful state, for example `LINK disconnected (disa`.
- Device state is compressed into one fixed-width line, which hides exactly the source lifecycle information users need while testing Myo/Leap toggles.

### Design

Replace the fixed-width status text with small responsive status cards:

- `IPC`: connection state and daemon link text, allowed to wrap.
- `Myo`: state, short message, battery if present, quality if present.
- `Leap`: state, short message, quality if present.
- `Controls`: mode/source/action buttons in wrapping rows.

The control band remains fixed above the scroll region, but its contents wrap vertically instead of overflowing horizontally. Landscape can use compact rows. Portrait and narrow windows can stack groups.

Acceptance criteria:

- No top-band button is clipped horizontally at narrow window widths.
- `LINK disconnected (disabled)` or equivalent status text is readable, not hard-clipped mid-word.
- Myo and Leap state can be understood without parsing a dense one-line summary.
- Existing Leap preview overflow behavior remains unchanged.

## Slice 2: Myo Orientation/Mapping Lab

The motion stage should become a visual explanation and calibration tool for the way this specific Myo is worn. Defaults should target Jean's practical wearing position, while axis/sign controls remain available.

### Conceptual Model

```text
       shoulder
          |
       upper arm
          |
      forearm axis
          |
      [ MYO band ]        sensor axes rotate with band placement
       /   |   \
      X    Y    Z         raw gyro/quaternion axes
          |
        wrist  ---> intended cursor movement
```

The UI should show three things at once:

- How the band is assumed to sit on the forearm.
- Which raw Myo axis currently drives cursor X and cursor Y.
- Whether each axis is inverted and how strongly it contributes.

The calibration task should ask for simple named movements instead of abstract quadrants:

- Move wrist/forearm left/right.
- Move wrist/forearm up/down.
- Hold still.

For each movement, the UI should show expected cursor direction versus measured cursor direction. If measured motion is skewed, inverted, or too weak, the axis mapping controls should make the correction visible.

Acceptance criteria:

- The user can understand why a given band orientation maps to cursor movement.
- The default mapping is tuned for Jean's normal band placement.
- Manual axis/sign controls remain available.
- The visualization explains skew rather than hiding it behind a quadrant checklist.

## Slice 3: Myo Algorithm Refinement

The Myo algorithm should gain a calibration-derived transform layer between raw IMU processing and cursor output.

Pipeline:

```text
raw Myo gyro/quaternion
  -> rest/bias correction
  -> calibrated axis transform
  -> sign/gain/skew correction
  -> deadzone/filtering
  -> cursor dx/dy
```

The first implementation should stay simple:

- Store selected source axes for cursor X/Y.
- Store per-axis inversion.
- Store per-axis gain.
- Optionally store a small cross-axis skew correction if observed data proves it is needed.

Avoid adding complex orientation inference until the visual lab shows exactly which errors remain.

## Slice 4: Leap Small-Movement Tracking

Leap work should first improve robust small-motion tracking from the raw stereo infrared frames, not full skeletal tracking.

Initial path:

- Stabilize bright-region detection over time.
- Track centroid and bounding-box deltas across frames.
- Add temporal smoothing and confidence hysteresis.
- Add diagnostics that show tiny hand/finger movements in the preview.

Only after that should skeletal reverse engineering begin. A skeleton model without stable low-level motion signals would be misleading.

## Slice 5: Fusion Later

Fusion should wait until Myo and Leap each provide understandable, independently useful signals.

Likely split:

- Myo: coarse intent, clicks, engagement, fallback pointer motion.
- Leap: fine movement, hover position, small motion hints.

Fusion should be a downstream policy layer, not a workaround for broken individual tracking.

## Risks

- UI-only fixes can make the app prettier without improving tracking. The first slice must stay focused on making runtime state readable.
- Myo calibration can overfit one wearing position. That is acceptable for this project because Jean is the practical target user, but manual overrides must remain visible.
- Leap skeletal tracking can consume a lot of time before raw signal quality is proven. Start with low-level motion diagnostics.

## Decision

Proceed in this order:

1. Implement responsive top-band and clearer IPC/device cards.
2. Implement the Myo orientation/mapping lab.
3. Use the mapping lab data to tune the Myo transform.
4. Improve Leap small-movement tracking.
5. Revisit fusion.
