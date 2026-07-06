# Sway Multi-HID Fusion Design

> **For Hermes:** Use subagent-driven-development skill to implement this plan task-by-task.

**Goal:** Make Myo + Leap Motion act like one intentional input system on Sway instead of two devices that fight each other.

**Architecture:** Keep the runtime target compositor-agnostic by emitting one fused Linux uinput device that Sway/libinput sees as a normal mouse. Leap tracking produces intent samples; Myo IMU produces relative motion. A pure `fusion` policy arbitrates whether Myo deltas pass through, are temporarily suppressed, or become Leap-driven click/gesture actions.

**Tech Stack:** Rust 2024, Tokio, Linux uinput via `evdev`, Leap V4L2 tracking, Myo BLE/IMU, Qt 6/QML GUI through CXX-Qt.

---

## Current Architecture Found with codebase-memory

- `src/input.rs` already creates a uinput relative mouse with buttons and hi-res wheel. This is the right target for Sway because Sway consumes it through libinput as a normal HID device.
- `src/output.rs` abstracts pointer output, but currently only has uinput and noop implementations.
- `src/fusion.rs` existed as a pure/tested policy but was not wired into `src/main.rs` runtime motion output.
- `src/main.rs` ran Leap and Myo independently: Leap produced telemetry, while Myo directly emitted cursor deltas when pointer-active.
- The GUI is already Qt 6/QML via CXX-Qt (`cxx-qt = 0.8`); there is no remaining Iced migration to do before the fusion work.

## Sway Target Decision

Use uinput/libinput as the primary target for Sway.

Reasons:

1. Sway intentionally restricts arbitrary Wayland clients from moving the pointer.
2. uinput gives compositor-agnostic behavior across Sway, COSMIC, wlroots compositors, and X11.
3. It matches the existing permissions model documented by the project: `uinput` group + `/dev/uinput` access.
4. It keeps the algorithm independent from GUI toolkit decisions.

Future Sway-specific work should be diagnostics and validation, not a different output path: inspect the handrail device with `swaymsg -t get_inputs`, `libinput debug-events`, and `evtest`.

## Qt Bridges / C++ Verdict

Do not migrate away from CXX-Qt right now.

The project already uses Rust + QML through CXX-Qt and only has a tiny hand-written C++ registration file. The painful part of Handrail is the sensing/fusion/calibration loop, not the GUI bridge. A beta Qt Bridges migration would add risk without improving Myo/Leap arbitration, Sway delivery, or calibration. Revisit only if:

- CXX-Qt blocks Qt 6/QML parity work,
- the hand-written C++ surface grows materially,
- or Qt Bridges Rust support becomes stable enough to remove build complexity without feature loss.

## Fusion Policy Direction

The runtime should maintain a single `FusionState`:

1. Leap tracking frames map into `LeapIntentSample`:
   - stable pointing + fingertip + mouse_locked => `Hover`
   - stable palm + mouse_locked => `GrabCandidate`
   - uncertain => `Presence`
   - tracking lost => `HandLeavingFrame`
   - no hand / incomplete tracking => `None`
2. Myo IMU deltas map into `MyoMotionSample`.
3. The fusion policy decides:
   - pass Myo deltas when there is no strong Leap intent,
   - suppress short Myo drift while Leap is claiming hover/grab/scroll intent,
   - suppress click drift and emit click actions for future high-confidence pinch.
4. The daemon emits only the fused action to `PointerOutputDevice`, so Sway sees one coherent virtual pointer stream.

## First Implemented Slice

This design's first code slice wires Leap tracking intent into the daemon's Myo motion path:

- `src/fusion.rs`
  - added Leap tracking -> intent mapping,
  - added hover/grab/scroll short suppression frames,
  - added tests for stable pointing suppressing Myo motion and incomplete pointing not claiming motion.
- `src/main.rs`
  - added a Leap intent channel from the blocking Leap task to the async daemon loop,
  - added shared `FusionState`,
  - routed Myo raw deltas through fusion before uinput output,
  - left Sway output through existing uinput path.

## Next Implementation Tasks

### Task 1: Add Leap index-finger relative pointer mode

Objective: Let stable Leap index pointing drive the fused uinput cursor directly, with Myo motion suppressed while Leap owns the pointer.

Files:

- Modify: `src/fusion.rs`
- Modify: `src/main.rs`
- Modify: `src/spatial.rs`
- Tests: `cargo test fusion -- --nocapture`

Steps:

1. Add red tests for stable fingertip acquisition, large-delta clamping, and missing-fingertip release.
2. Add a pure fusion pointer path that converts normalized fingertip deltas into desktop-relative cursor deltas.
3. Clamp large deltas so a comfortable small hand range can cover multiple monitors without unsafe jumps.
4. Route full Leap tracking telemetry into the daemon fusion state, not just `LeapIntentSample`, so Leap can move the pointer even when Myo has no IMU event.
5. Emit fused Leap pointer telemetry labels such as `leap_pointer_move`.
6. Run `nix develop -c cargo test fusion -- --nocapture` and `nix develop -c cargo check --features 'gui tui'`.

### Task 2: Add tray / Waybar control surface

Objective: Provide a persistent status icon with fast right-click actions for the daemon during Sway testing.

Files:

- Modify/Create: GUI/tray binary or Qt application entry point under `src/bin` / `src/gui`
- Modify: NixOS/Home Manager packaging if a new binary/service is added
- Tests: focused IPC command tests plus GUI compile check

Steps:

1. Prefer StatusNotifier/AppIndicator-compatible tray integration so Waybar's tray module can show it on Sway.
2. Show daemon state from IPC: Myo enabled/disabled/streaming, Leap enabled/disabled/streaming, active mode, and calibration status.
3. Right-click menu actions: enable/disable Myo, enable/disable Leap, set mode disabled/mouse, open calibration GUI, restart user daemon, open logs/status.
4. Keep the tray thin: it should call existing IPC/control paths rather than own device logic.
5. Add NixOS module/Home Manager wiring so ruin starts the tray with the user session when enabled.

### Task 3: Add Sway validation command notes

Objective: Make the out-of-box Sway path easy to verify on real hardware.

Files:

- Modify: docs under `docs/superpowers/specs` or README

Steps:

1. Document `swaymsg -t get_inputs | jq '.[] | select(.name | test("handrail"; "i"))'`.
2. Document `sudo evtest` to confirm REL_X/REL_Y/BTN_LEFT events.
3. Document `libinput debug-events --show-keycodes` for compositor-level validation.
4. Mention NixOS requirements: `hardware.uinput.enable = true`, user in `uinput`, Leap `/dev/video*` access.

### Task 4: Introduce click/pinch source once Leap can detect pinch

Objective: Make Leap pinch produce a click while suppressing Myo drift.

Files:

- Modify: Leap tracking/calibration module where pinch primitive is detected
- Modify: `src/fusion.rs`
- Modify: `src/main.rs`

Steps:

1. Add a red test for high-confidence pinch telemetry mapping to `LeapIntentKind::PinchConfirmed`.
2. Ensure fusion emits `FusionAction::LeftClick` once and suppresses configured drift frames.
3. Verify with `RecordingOutput` or a new test seam that button press/release is emitted without cursor movement.

### Task 5: Tune suppression windows from real Sway sessions

Objective: Calibrate defaults against typing, pointing, and hand-leaving-frame behavior.

Files:

- Modify: `src/fusion.rs`
- Optional Modify: `src/config.rs` if defaults need user tuning

Steps:

1. Record sessions with Myo typing nearby, Leap hover, and hand leaving frame.
2. Add replay fixtures or unit tests that encode these scenarios.
3. Only expose config fields after the fixed defaults prove insufficient.

## Verification

Commands used for the first slice:

```bash
nix develop -c cargo test fusion -- --nocapture
nix develop -c cargo check --features 'gui tui'
```

Known warning: Qt/CXX generated C++ emits `_FORTIFY_SOURCE requires compiling with optimization (-O)` in debug builds. Existing skill notes identify this as a known CXX-Qt debug warning, not a failure.
