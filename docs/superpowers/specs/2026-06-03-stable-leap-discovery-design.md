# Stable Leap Motion discovery design

**Date:** 2026-06-03
**Status:** Approved design direction; implementation pending
**Reader:** a future Handrail maintainer or agent implementing Leap startup behavior
**Post-read action:** implement and verify Leap Motion discovery without depending on volatile `/dev/videoN` names.

## Context

Handrail can already capture a raw Leap Motion v1 frame through Linux V4L2 when pointed at the right video node. On `ruin`, the current capture node happened to be `/dev/video5`, but that name is assigned dynamically by the kernel and can change when cameras are added, removed, or enumerated in a different order.

The daemon must not require host configuration to know today's `/dev/videoN` assignment. Host configuration should only express policy, such as whether the Leap source is enabled. The daemon should resolve the actual V4L2 capture node at startup from stable device metadata.

Observed Leap v1 metadata on Linux:

- USB vendor ID: `f182`
- USB model/product ID: `0003`
- V4L product: `Leap Motion Controller`
- Capture node has V4L capabilities containing `capture`
- Metadata-only node does not expose video capture
- Stable udev by-id naming includes a `video-index0` capture symlink and a `video-index1` metadata symlink

## Goals

- Discover the Leap Motion capture node automatically when Leap is enabled and no explicit device path is configured.
- Keep an explicit device-path override for debugging, unusual systems, and test fixtures.
- Avoid hard-coding `/dev/video5` or any other dynamic video node in NixOS host config.
- Reject metadata-only nodes before attempting frame capture.
- Report clear daemon status when Leap is enabled but no matching capture node is available.

## Non-goals

- Implementing full hand tracking or skeletal tracking.
- Supporting every historical Leap hardware revision before seeing its metadata.
- Requiring proprietary Ultraleap services or SDK libraries.
- Adding a custom udev rule unless built-in udev metadata proves insufficient.

## Configuration Model

The Leap source remains explicitly enabled or disabled:

```toml
[sources.leap]
enabled = true
```

`device_path` becomes an optional manual override. The built-in default should be null. When the field is absent or null, Handrail discovers the capture node automatically. When it is set, Handrail uses that path exactly and surfaces any open or capture failure directly.

Recommended default semantics:

- `sources.leap.enabled = false`: do not probe or open Leap devices.
- `sources.leap.enabled = true` and `device_path = null`: auto-discover a matching capture node.
- `sources.leap.enabled = true` and `device_path = "..."`: use the configured path as an override.

## Discovery Strategy

Discovery should be deterministic and conservative.

1. If a device path override is configured, return it without scanning.
2. Prefer stable by-id symlinks for Leap Motion capture devices.
3. Fall back to scanning video device nodes and reading udev properties.
4. Select only devices matching the Leap USB IDs and V4L capture capability.
5. Return a structured error if no matching capture node is found.

The preferred by-id match should require all of the following:

- Path is under the V4L by-id namespace.
- Name identifies `Leap_Motion_Controller` or equivalent Leap metadata.
- Name identifies the capture index, currently `video-index0` for the observed v1 controller.
- Resolved target is a readable V4L video node.

A by-id candidate should still be validated as a capture device before frame capture. The symlink name is a useful ordering hint, not the sole source of truth.

The fallback metadata match should require all of the following:

- `ID_VENDOR_ID=f182`
- `ID_MODEL_ID=0003`
- `ID_V4L_CAPABILITIES` contains `capture`

The capture-capability check is required because the same physical controller may expose a metadata-only node. Opening that node as a video capture stream will fail or produce useless data.

## Error Handling and Status

When Leap is enabled, startup should distinguish these cases:

- `discovering`: the source is probing for a capture device.
- `streaming`: a frame was captured successfully.
- `error`: discovery or capture failed, with a human-readable reason.
- `disabled`: Leap was disabled by config.

Good error messages should name the failing stage:

- `Leap discovery failed: no f182:0003 V4L capture device found`
- `Leap discovery failed: matched device has no capture capability`
- `Leap capture failed: failed to open configured Leap V4L2 device ...`

The GUI and TUI can continue to consume the existing daemon-status and raw-telemetry streams. They do not need to know whether a path came from config or discovery, but diagnostics may include the selected path.

## NixOS Integration

The `ruin` host should enable the Leap source without pinning a dynamic device node. The host config should pass a generated TOML file or equivalent daemon config with `sources.leap.enabled = true` and no `device_path` override.

This keeps hardware identity in Handrail and host policy in NixOS:

- Handrail owns device discovery.
- NixOS owns whether this machine should run the Leap source.
- Users can still override the path explicitly for debugging.

## Testing

Unit tests should cover discovery selection using injected directory and metadata readers rather than requiring real hardware.

Test cases:

- Uses explicit override without scanning.
- Uses auto-discovery when `device_path` is absent or null.
- Prefers a matching by-id capture symlink over generic video-node scanning.
- Ignores metadata-only Leap nodes without capture capability.
- Ignores non-Leap cameras even when they expose capture capability.
- Returns a useful not-found error when no Leap capture node exists.
- Preserves disabled behavior by not probing when Leap is disabled.

On hardware, verification should confirm:

- The controller appears on USB as `f182:0003`.
- The selected node exposes V4L capture capability.
- A single raw frame can be captured and reported through daemon telemetry.
- Restarting the daemon after video-node renumbering still discovers the controller.

## Rejected Alternative: Pin `/dev/video5`

Pinning `/dev/video5` is acceptable as a one-off diagnostic command, but not as maintained configuration. The name is dynamic and can silently point at a different camera after enumeration changes.

## Rejected Alternative: Custom Udev Alias First

A custom alias such as `/dev/handrail/leap0` would make host config stable, but it adds an extra NixOS and udev integration layer before the daemon has exhausted the metadata Linux already provides. Keep this as a later fallback if built-in by-id and udev-property discovery is not enough.
