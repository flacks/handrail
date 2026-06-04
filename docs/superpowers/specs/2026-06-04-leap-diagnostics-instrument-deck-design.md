# Leap Diagnostics Instrument Deck Design

**Date:** 2026-06-04
**Status:** Approved design direction; implementation plan pending
**Reader:** a future Handrail maintainer or agent implementing Leap diagnostics, responsive Mission Control layout, and the `ruin` Myo host configuration
**Post-read action:** implement a raw-first Leap diagnostics deck and `ruin` Myo address configuration without regressing current daemon behavior.

## Context

Handrail now has a working daemon, an Iced GUI, a NixOS user service, stable Leap Motion v1 discovery, and raw Leap frame capture. On `ruin`, the Leap source is discovered and streams frames, but the GUI cannot show what the controller sees. The current hand-presence result can look wrong or random because the UI only exposes summaries such as mean luma, max luma, signal count, centroid, and confidence.

That is not enough for calibration. Before Handrail can tune Leap presence, intent, pinch, grab, scroll, or fusion behavior, the GUI must make the camera input and detector interpretation visible. A user should be able to answer: did the Leap see my hand, did noise/reflection look like a hand, and why did Handrail make that decision?

The current Mission Control shell also needs layout hardening. Live measurements can change text height and shift nearby controls vertically. That makes buttons move while the user is trying to click them. Portrait windows also need to be first-class, not an accidental overflow state.

## Goals

- Show a live raw stereo preview of the Leap input.
- Show the detector's threshold or mask overlay beside the raw stereo view.
- Expose detector internals that explain false positives and false negatives.
- Keep all controls in stable positions while live telemetry updates.
- Make the GUI comfortable in portrait and landscape windows.
- Configure `ruin` to target the user's Myo by Bluetooth address instead of generic scanning.
- Keep Leap diagnostics diagnostic-only until the detector is trustworthy.

## Non-Goals

- Full skeletal hand tracking.
- True 3D reconstruction from the stereo pair.
- Leap replacing Myo as the primary pointer source.
- Leap-driven clicks, drags, or scrolls becoming active output in this slice.
- A proprietary Ultraleap runtime dependency.
- A wholesale rewrite of IPC or the GUI framework.

## Data Flow

The daemon should publish Leap diagnostics over the existing IPC stream with additive message fields or additive telemetry variants. Existing clients must continue to work.

Two layers are needed:

- **Frame summary telemetry:** the existing cheap summary fields remain available for status cards and logs.
- **Preview telemetry:** a new downsampled grayscale stereo preview, plus detector overlay data from the same captured frame.

The preview should not send the full native YUYV frame on every update. A small diagnostic image is enough and protects IPC and GUI rendering cost. The default target should be approximately `160x120` per eye. If Iced rendering proves too costly, `128x96` per eye is acceptable.

Preview telemetry should include:

- frame sequence,
- source frame dimensions,
- preview dimensions,
- left-eye grayscale pixels,
- right-eye grayscale pixels,
- detector threshold,
- optional binary mask or mask summary,
- centroid,
- bounding box when present,
- confidence,
- presence decision.

The daemon should derive the preview and detector facts from the same frame. The GUI should never have to guess which raw frame produced which presence decision.

## Detector Observability

The first diagnostic slice should favor observability over clever detection. If the detector is wrong, the GUI should make the reason visible.

Expose these values:

- frame sequence,
- mean luma,
- max luma,
- dynamic threshold,
- signal pixel count,
- coverage ratio,
- centroid,
- bounding box,
- raw presence decision,
- smoothed presence decision when smoothing exists,
- confidence,
- no-hand reason when absent.

Useful no-hand reasons include:

- low contrast,
- too few signal pixels,
- unstable centroid,
- frame too dark,
- frame saturated,
- capture stale.

The current bright-pixel heuristic may remain conservative initially. Tuning should come after the preview shows what the Leap sees under real lighting and hand positions.

## GUI Direction: Responsive Instrument Deck

Use the selected **Responsive Instrument Deck** layout.

The GUI should have stable regions:

- **Top control band:** title, daemon status, Myo status, Leap status, operating mode, mode buttons, recenter, save, and calibration entry points.
- **Main deck cards:** raw stereo preview, detector overlay, Myo aim/output, and fusion explanation.
- **Metrics strip:** fixed-height numeric tiles for frame and detector values.
- **Scenario strip:** scrollable or wrapping cards below the main deck.

In landscape, the main deck cards can sit in multiple columns. In portrait, they should stack as full-width cards. The top controls should stay reachable and should not be pushed around by telemetry text.

### Raw Stereo Card

The raw stereo card shows left and right grayscale previews. It should support a centroid crosshair and a simple frame-age indicator. The user should be able to tell whether the Leap is seeing a hand, glare, background edges, or sensor noise.

### Detector Overlay Card

The detector overlay card shows the threshold or mask representation used by the detector. It should show the presence decision as a clear badge and keep the raw numbers nearby.

### Myo Aim And Output Card

The Myo card should distinguish raw Myo motion from authorized pointer output. It should show whether a frame moved the cursor, whether engagement allowed it, and whether the current mode suppresses it.

### Fusion Explanation Card

The explanation card should state how Handrail currently maps device input to output. In this slice, Leap remains diagnostic and Myo remains the pointer source.

## Layout Stability Rules

Live telemetry must not move buttons.

Apply these rules throughout Mission Control:

- Controls live in fixed-height rows or cards.
- Dynamic numeric values use tabular formatting.
- Device status messages have reserved space and wrap or clip inside it.
- Large diagnostic content scrolls inside its card instead of resizing neighboring controls.
- Scenario cards may scroll horizontally or wrap below the deck, but they must not steal height from the top control band.
- Portrait is a supported layout, not an afterthought.

The goal is simple: while the user is aiming at a button, live noise from device measurements must never shift that button.

## Myo Host Configuration For `ruin`

`ruin` should set the existing Handrail NixOS module option for the user's Myo address:

```nix
module.handrail.deviceAddress = "C3:F0:AD:C4:A7:7E";
```

This value is the normalized Bluetooth address from the user's Myo inventory JSONC. The NixOS module already turns this option into a daemon `--device` argument. With the option set, the deployed user service should target that Myo instead of repeatedly scanning for any armband.

The generated Handrail TOML can remain focused on Leap policy:

```toml
[sources.leap]
enabled = true
```

If Myo still fails after the address is configured, the next investigation layer is BLE pairing, adapter state, permissions, device availability, or address formatting in the BLE stack. The Handrail configuration root cause would be resolved at that point.

## Verification

Implementation should be verified in layers.

For unit-level behavior:

- preview downsampling preserves left/right eye separation,
- preview dimensions and pixel counts are consistent,
- detector telemetry reports threshold, coverage, centroid, and absent reasons,
- layout helper logic chooses stacked cards for portrait-shaped bounds and multi-column cards for wide bounds,
- stable metric formatting does not change string width for ordinary value changes.

For local Handrail verification:

- Rust formatting check passes,
- library tests pass,
- GUI build/check passes,
- TUI build/check still passes if IPC types change,
- clippy passes with warnings denied.

For `ruin` deployment verification:

- the generated user service command includes the configured Myo address,
- `handrail.service` starts and remains active,
- the IPC socket exists,
- the GUI receives Leap preview telemetry,
- the raw stereo preview updates while Leap is streaming,
- detector overlay values update without moving controls,
- Myo logs no longer show generic repeated scan timeouts caused by missing address configuration.

## Implementation Notes

Build this in vertical slices:

1. Add `ruin` Myo address configuration and verify the service command line.
2. Add Leap preview/downsample helpers with tests.
3. Extend detector telemetry with threshold, coverage, bounds, and reason fields.
4. Extend IPC additively for preview telemetry.
5. Render raw stereo preview and detector overlay in the GUI.
6. Refactor Mission Control layout into stable responsive cards.
7. Verify on `ruin` with live Leap and Myo hardware.

Keep Leap output diagnostic-only during this work. The preview exists to make the detector falsifiable before it controls clicks, drags, or scrolling.
