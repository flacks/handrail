# Device Lifecycle Controls Design

## Summary

Handrail needs a runtime source-control plane before more Leap tracking or Myo movement tuning. The current daemon starts Myo and Leap sources once at boot, then keeps hunting or capturing until the service stops. That makes the GUI report optimistic device state, keeps Leap hot when raw capture is failing, and gives the user no way to put the Myo away to charge.

This milestone adds GUI-controlled source lifecycle management for Myo and Leap: each source can be enabled or disabled at runtime, disabling releases the hardware path, and re-enabling resumes hunting/streaming. It also tightens status semantics so “connected” means useful telemetry is actually available, not just that a low-level handle exists.

## Current Evidence

The daemon log on `ruin` shows `Mode -> mouse` commands arriving through IPC, so the GUI-to-daemon command path works. The same logs show Leap capture failures repeating every 250ms with `failed to open Leap V4L2 device /dev/v4l/by-id/usb-Leap_Motion_Leap_Motion_Controller-video-index0`, which means the source can stay hot and noisy even when it is not useful.

The Myo BLE code sends `MyoEvent::Connected` immediately after `device.connect()`, before GATT discovery, notification subscription, and `initialize_myo()`. That can make the GUI show Myo connected while IMU telemetry is not ready, matching the observed “connected but no stats” and calibration stuck at rest.

The daemon save path also prefers the resolved config file. On `ruin`, that file is generated into `/nix/store`, so GUI Save fails with a read-only filesystem error. Calibration and tuning work need a writable save target before they can be trusted.

The Handrail flake already uses `crane`. Faster iteration should focus on the deployment workflow and package split rather than “migrating to crane” from scratch.

## Goals

- Add runtime GUI controls to disable and re-enable Myo independently.
- Add runtime GUI controls to disable and re-enable Leap independently.
- Disabling Myo stops BLE hunting/reconnect attempts and disconnects/releases the band path so it can be charged or put away.
- Disabling Leap stops capture/retry loops and releases V4L resources so the device cools down.
- Status distinguishes disabled, hunting/connecting, connected, streaming, paused, and error states without pretending telemetry exists.
- Myo calibration receives IMU telemetry only after the BLE source is actually streaming.
- GUI Save writes to a writable user config path when the startup config path is immutable.
- Frequent development deploys use `nixos-rebuild test --target-host ruin --sudo` with a local Handrail input override.

## Non-Goals

- Do not tune Myo pointer algorithms until Myo readiness and telemetry are reliable.
- Do not treat raw Leap threshold detection as production tracking.
- Do not wire Leap into pointer output or fusion decisions in this milestone.
- Do not add proprietary Ultraleap SDK/runtime dependencies.
- Do not replace the existing crane setup; improve how we use it during iteration.

## Interface Options Considered

### Option A: Minimal Command Plane

Expose one source-control command plus snapshots. The GUI sends `{ source, target }` where target is `enabled` or `disabled` for this milestone, with room for `paused` later. The daemon returns/publishes a full source snapshot.

This is the smallest public surface and keeps BLE/V4L details private. The trade-off is that the daemon owns all transition validation and “resume” semantics.

### Option B: Pluggable Source Runtime

Define a `RuntimeSource` trait with `set_mode`, `status`, and subscriptions. Myo, Leap, and future Fusion become registered source drivers behind a `SourceSupervisor`.

This is the most flexible long-term shape, especially for fusion as a virtual source. The trade-off is more abstraction before the current two hardware sources are stable.

### Option C: GUI-Optimized Toggle API

Expose `command_source(source, Enable|Disable|Pause|Resume)` and `snapshot()`. The GUI common case is trivial: one toggle per source plus a snapshot request.

This matches how users think about the problem, but `Pause` and `Resume` can become ambiguous if some drivers keep a cheap connection while others release hardware.

## Recommended Design

Use a hybrid of A and C now, while leaving a clean path to B later.

The public IPC surface should add a source command with two fields: source id (`"myo"` or `"leap"`) and target (`"enabled"` or `"disabled"`). Internally the daemon should represent desired source state separately from observed source state. The GUI should render a simple toggle per source using the observed state and desired enabled flag.

Future `"paused"` and `"resume"` targets can be added without changing the basic command shape. Fusion can later become a virtual source after Myo and Leap are reliable.

## Runtime Semantics

When Myo is enabled, the daemon may hunt, connect, discover GATT, subscribe to notifications, initialize the band, and then report streaming after IMU/classifier data is ready. It should not report connected/streaming just because `device.connect()` succeeded.

When Myo is disabled, the daemon stops scan/reconnect work, disconnects if connected, clears stale IMU readiness, and publishes disabled status. It may keep user configuration such as device address and gesture bindings in memory.

When Leap is enabled, the daemon resolves the V4L capture node and starts capture. The preferred capture implementation should own a persistent stream instead of opening the device for every frame. If capture fails, it should publish error status with bounded retry/backoff instead of logging every 250ms forever.

When Leap is disabled, the daemon stops capture/retry work, drops the V4L stream/device handle, clears stale preview/primitives, and publishes disabled status.

## GUI Semantics

The Mission Control top band should show source-level controls for Myo and Leap. Each source card should explain both desired state and observed state, for example `Myo: enabled, hunting` or `Leap: disabled, released`.

The GUI should prompt the user for review after each visible milestone: lifecycle controls, calibration changes, tracking diagnostics, and algorithm/fusion behavior. Browser mockups can be used when comparing visual layouts, but text is sufficient for source-control semantics.

## Calibration And Tracking Position

Myo calibration should not advance based on stale or absent telemetry. The calibration wizard should show a clear reason when it is waiting: source disabled, hunting, connected but not streaming, no IMU frames, not at rest, or not engaged.

Leap raw preview is diagnostic, not calibrated tracking. Raw IR frames can be precise input data, but our current threshold-based detector is not equivalent to the original Leap tracking stack. Full Leap support should proceed through calibration/diagnostics first: stable frame capture, exposure/noise characterization, background model, hand segmentation, confidence calibration, then intent/fusion.

## Deployment Workflow

Implementation happens in `/home/jean/Projects/handrail/.worktrees/device-lifecycle-controls` on branch `device-lifecycle-controls`.

Frequent runtime checks on `ruin` should use the NixOS repo with a local Handrail override, for example:

```bash
rtk nixos-rebuild test --flake .#ruin --target-host ruin --sudo --override-input handrail path:/home/jean/Projects/handrail/.worktrees/device-lifecycle-controls
```

Final deployment should switch from a pushed Handrail commit and a NixOS lock bump, but iteration should use `test` so the generation is not made persistent until behavior is validated.

## Acceptance Criteria

- The GUI can disable Myo while the daemon is running.
- The GUI can re-enable Myo and the daemon resumes hunting/streaming.
- The GUI can disable Leap while the daemon is running.
- The GUI can re-enable Leap and the daemon resumes capture attempts.
- Disabling Leap stops repeated capture error logs and releases the capture loop.
- Myo status does not report streaming until the BLE stream is actually ready.
- Calibration rest stage explains why it is not advancing when IMU frames are absent.
- Save config no longer attempts to write to `/nix/store` on `ruin`.
- `nixos-rebuild test --target-host ruin --sudo` deploys local worktree builds for review.
