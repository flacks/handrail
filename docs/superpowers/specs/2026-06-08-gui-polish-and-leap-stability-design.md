# GUI Polish and Leap Stability Design

## Goal

Make the Handrail Lab GUI feel stable, scannable, and comfortable to use during live calibration. Fix scrolling, layout jitter, and typography inconsistencies. Stabilize Leap camera capture before pursuing skeletal tracking.

## UI Polish

### Text Handling

- **Status words** (`streaming`, `disabled`, `waiting`, `not measured`, `pass`, `watch`, `fail`) use Title Case via `Theme.titleCase()`.
- **Full sentences** (detector summaries, absence reasons, messages) use normal sentence case. Remove `Theme.titleCase()` wrapping from sentence-length text.
- **Any clipped live text** uses a reusable `MarqueeText` component that carousels smoothly when content exceeds available width. Short text displays statically. Sentence-length text keeps sentence case; short statuses use Title Case.

### Layout Spacing

- **Horizontal separators** (blue accent bars) get symmetrical spacing: equal `Layout.topMargin` and `Layout.bottomMargin` matching the section gap above.
- **Space after separators** before rounded-card content increases to at least `Theme.gap` (16px).
- **Section grouping** becomes explicit: Device Status → Leap Preview → Source/Mode Controls → Myo Pointer Lab → Scenario Lab. Each section is a clearly bounded card or group.

### Element Sizing

- **MetricCard** values use fixed-width reserved space with tabular digits (`font-variant-numeric: tabular-nums` equivalent via monospace) to prevent layout shift.
- **Coverage bars** use compact 0-100% progress indicators, not full-width cards.
- **Long text** carousels by default when it is not fully visible. Tooltip or click-to-expand is allowed for dense diagnostic text where continuous motion would be distracting.

### Scrolling

- Replace current fixed `wheelBoost: 220` with a stronger, input-aware scroll path.
- Handle angle wheel (scrollwheel), pixel wheel (trackpad), and high-resolution knob deltas separately.
- Angle-delta devices: target page-feeling movement, roughly 240-360px per 120-degree wheel step, so Ploopy Knob and trackball scroll wheels are no longer sluggish.
- Pixel-delta devices (trackpad, high-resolution wheels): preserve fine control but multiply small deltas enough to feel responsive, with a floor for tiny repeated deltas.
- Add momentum/inertia: after scroll release, continue with decaying velocity over ~300ms.
- Ensure bounds-safe clamping without visual rubber-band overshoot.

## Leap Preview Redesign (Instrument Panel)

### Layout

- **Left/right infrared previews** remain visually dominant at the top.
- **Telemetry** moves below previews as compact fixed-width rows. Left column contains visual indicators (progress bars for coverage, confidence, signal strength). Right column contains tabular numeric values (centroid, frame number, threshold).
- **Detector summary** and **absence reason** use sentence case with tooltip/expand for long text.

### Stability

- All numeric fields reserve fixed width to prevent resize jitter.
- Progress bars use fixed track width; only fill width animates.
- Status chips use fixed minimum width.

## Leap Algorithm Path

### Phase 1: Capture Stability

- **Root cause investigation**: `LeapCapture::next_frame()` calls `capture_once()` every frame, which likely reopens/reconfigures V4L2 capture instead of keeping a persistent stream. Confirm this with code and runtime evidence before changing the capture implementation.
- **Fix**: Implement persistent V4L2 `Stream` that stays open across frames. Use `Stream::next()` for frame delivery.
- **Verify**: Measure frame delivery rate and jitter before/after.

### Phase 2: Primitive Tracking

- After capture is stable, improve threshold/centroid/coverage detection.
- Add calibration prompts that guide user through hand positioning.
- Stabilize confidence calculation.

### Phase 3: Skeletal Tracking (if needed)

- Only after reliable frame delivery and primitive tracking exist.
- Evaluate whether primitive centroid/bounding-box is sufficient for control mapping.
- If insufficient, plan open ML/CV infrastructure for hand-pose estimation. Do not add a proprietary Ultraleap SDK/runtime dependency.

## Constraints

- Binary name remains `handrail-gui`.
- Cargo feature `gui` required.
- Qt 6 + CXX-Qt 0.8.
- IPC-only over Cap'n Proto Unix socket.
- No proprietary Ultraleap SDK dependency.
- Target `ruin` deployment via NixOS flake.

## Success Criteria

- Scrolling feels natural with scrollwheel, trackpad, and knob.
- No layout jitter during live Leap telemetry updates.
- Status text uses consistent Title Case; sentences use sentence case.
- Leap preview remains visually stable while values change.
- Leap frame delivery is continuous without stutter.
- All existing tests pass; new tests cover carousel text and scroll behavior.
