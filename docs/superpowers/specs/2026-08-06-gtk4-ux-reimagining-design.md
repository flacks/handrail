# GTK4 UX Reimagining Design

**Date:** 2026-08-06

## Decision

Replace the Qt/QML frontend with a Rust GTK4/libadwaita frontend under the existing `handrail-gui` binary and `gui` Cargo feature. Handrail no longer owns a C++ registration unit, CXX-Qt QObject bridge, QML resources, or custom FFI surface.

The daemon remains authoritative. The GTK application continues to communicate with it through the existing typed Cap'n Proto Unix-socket protocol and reuses the toolkit-independent `GuiState`, calibration logic, scenario model, and IPC reconnect loop.

## UX Direction

The previous frontend exposed most telemetry and controls in one long Mission Control page. That was useful during early instrumentation, but it made routine readiness and calibration hard to scan.

The GTK frontend is organized around user tasks:

1. **Overview**
   - Answer “Can I use spatial input now?” first.
   - Show one readiness headline and one next-action sentence.
   - Keep mode, daemon, Myo, and Leap status visible without leading with raw channels.
   - Put the safety-critical Disabled/Mouse choice near the readiness summary.

2. **Calibration**
   - Keep per-device calibration in distinct Leap Motion and Myo sections.
   - Keep Leap calibration sequential and explicit, and show its source power state before offering controls.
   - Explain why pointer output remains locked.
   - Show the current tracking state, calibration step, progress, and reason; hide optional progress/reason surfaces while empty.
   - Keep Start, Capture, Cancel, and Reset together.

3. **Diagnostics**
   - Summarize scenario checks as cards.
   - Preserve detailed telemetry in state and IPC, but reveal it as supporting evidence rather than the primary navigation hierarchy.

## Architecture

```text
handrail daemon
    ↕ typed Cap'n Proto over Unix socket
existing async IPC reconnect loop
    ↕ bounded Tokio/std channels
GuiState (toolkit-independent authority for client state/actions)
    ↓
GTK view-model projection
    ↓
GTK4/libadwaita widgets on the GLib main context
```

GTK objects stay on the GLib main thread. Tokio owns only the socket loop. Telemetry crosses into the GUI as plain owned Rust values, and UI actions cross back as existing `Command` values.

## Migration Boundary

The hard cutover removes:

- `cxx`, `cxx-qt`, `cxx-qt-lib`, and `cxx-qt-build` dependencies;
- the project-owned C++ QML registration unit;
- the generated QObject bridge;
- QML sources and Qt-specific Nix wrapping;
- Qt/QML language-server state.

The replacement adds:

- `gtk4` and `libadwaita` Rust bindings;
- GTK4/libadwaita Nix build and wrapping inputs;
- a headless `--smoke-test` mode that presents the real widget tree and exits;
- pure readiness view-model tests.

The generated GTK bindings depend on their upstream `-sys` crates internally, but Handrail itself contains no unsafe/custom GUI FFI boundary.

## Current Vertical Slice

The first slice provides:

- a real GTK application window;
- Overview, Calibration, and Diagnostics pages;
- live daemon IPC/reconnect and telemetry application;
- Disabled/Mouse controls;
- Myo/Leap source toggles;
- recenter control;
- Leap calibration Start/Capture/Cancel/Reset controls;
- scenario-card rendering;
- deterministic view-model tests and fatal-critical headless widget smoke.

## Follow-up UX Slices

1. Replace generic source toggle buttons with explicit stateful rows and unavailable/config-loading explanations.
2. Add a guided Myo calibration section under Calibration, then a responsive preferences page for pointer tuning and gesture bindings; use disclosure groups so expert controls do not dominate routine use.
3. Add a native stereo Leap preview with bounded refresh and no temporary-file URL bridge.
4. Improve calibration into a guided stepper with one primary action per step.
5. Add compact diagnostics drill-down for raw IMU, detector scores, and interaction events.
6. Perform operator-owned visual and hardware UAT on the target before deployment.
7. Resume the deterministic Leap record/replay/evaluation harness after the GTK migration foundation is accepted.
