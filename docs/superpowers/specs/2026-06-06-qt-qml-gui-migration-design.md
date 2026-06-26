# Qt/QML GUI Migration Design

## Reader And Action

This document is for the next Handrail implementer. After reading it, they should be able to plan a direct replacement of the current Iced `handrail-gui` with a Qt 6/QML GUI backed by Rust and CXX-Qt, while preserving the daemon IPC boundary and full current GUI behavior.

## Context

Handrail now has a functional Iced Mission Control GUI with Myo orientation controls, Leap diagnostics, calibration/mapping flows, gesture settings, scenario cards, autosave, and IPC snapshot hydration. It works, but Iced is proving hard to glue into the visual and interaction model Handrail needs.

The next GUI should support a more polished, responsive, and durable interface for both desktop and mobile Linux. The main target remains a powerful laptop or desktop that can comfortably run Myo and Leap together. A secondary compatibility target is old GLES 2.0-class mobile Linux hardware such as PinePhone A64 running Mobile NixOS/SXMO, assuming the daemon can practically power the Myo and/or Leap there.

Qt/QML is selected because it offers mature small-screen layout primitives, better visual polish, and practical compatibility with old mobile GPU stacks where many newer UI toolkits struggle.

## Decision

Replace Iced directly with Qt 6/QML under the existing `handrail-gui` binary name and `gui` feature.

Use Rust plus current CXX-Qt integration patterns:

- Rust owns IPC, telemetry decoding, command serialization, config snapshot hydration, autosave command ordering, and QML-facing model/controller objects.
- QML owns rendering, layout, animation, responsive behavior, and interaction surfaces.
- The GUI remains an IPC-only daemon client. It does not link daemon runtime internals or directly own BLE, V4L, uinput, Myo, or Leap device logic.
- The daemon, TUI, Cap'n Proto schema, config types, and device-processing modules remain the stable source of truth.

The migration is a hard cutover in the final branch state: `handrail-gui` becomes Qt/QML and the Iced GUI code/dependency is removed once full parity exists.

## Migration Approach

Use a staged implementation plan internally, but do not ship a partial replacement.

The implementation should build Qt/QML parity in vertical slices:

1. Qt/CXX-Qt skeleton, QML resource packaging, Nix wrapping, daemon IPC connection, and app model.
2. Mode/source controls and config snapshot hydration.
3. Myo pointer controls and diagnostics.
4. Leap preview, primitives, confidence, and absence diagnostics.
5. Gesture settings and custom bindings.
6. Calibration/mapping lab and recommendation review.
7. Scenario Lab cards and results.
8. Final Iced removal and packaging cleanup.

During implementation, temporary side-by-side internal code is acceptable if it reduces risk. The completed branch should not leave a second shipped Iced GUI path.

## Architecture

The Qt GUI is a separate process that talks to the existing daemon over the Cap'n Proto Unix socket.

Runtime flow:

1. QML user action calls a CXX-Qt-exposed Rust method.
2. Rust controller validates and maps the action to a `Command`.
3. Rust IPC task writes the command to the daemon socket.
4. Rust IPC task reads `Telemetry` frames from the daemon.
5. Rust updates QML-facing model properties and emits signals.
6. QML reacts declaratively and animates/display updates.

This keeps daemon lifecycle and hardware control isolated from the Qt event loop. If the GUI crashes or restarts on a constrained device, the daemon can continue input processing.

## QML-Facing Model Boundary

Do not expose raw IPC structs directly to QML as the primary API. Expose small Rust-owned QObject-style models/controllers with stable properties and invokable methods.

Core objects:

- `HandrailAppModel`: connection state, daemon status, active operating mode, source states, IPC health, save/snapshot status.
- `ImuModel`: pointing mode, speed, deadzone, sharpness, smoothness, fast-move responsiveness, max step, roll calibration, raw IMU values, bias/rest state, arm signs, gravity, roll, confidence, pre-filter deltas, roll captured state.
- `GestureModel`: pose bindings, custom pose bindings, safety double tap, engagement required, pose hold duration.
- `LeapModel`: device status, raw stereo preview frames, primitive detections, confidence, absence reasons, luma summaries.
- `CalibrationModel`: wizard stage, rest/capture state, directed mapping prompts, captured samples, recommendation review, apply/continue state.
- `ScenarioModel`: scenario cards, observed samples, pass/watch/fail results.

Models should be Rust-owned because Rust already owns IPC, config semantics, and validation. QML should not become the source of truth for daemon configuration.

## FFI Hygiene Guardrails

Qt/QML remains the right GUI direction for Handrail because it gives the project the best combination of mature small-screen Linux support, visual polish, conservative GLES-compatible rendering, and a clear split between presentation and Rust-owned daemon/client behavior. The risk to manage is not Qt itself; it is allowing the CXX-Qt bridge to become a large, untested FFI dumping ground.

The CXX-Qt bridge must stay a thin adapter:

- Rust modules own behavior, validation, IPC commands, calibration state, CV/tracking state, config semantics, and autosave ordering.
- QML owns layout, presentation, interaction affordances, and animation.
- CXX-Qt QObjects only translate Rust state and commands into QML-facing properties and invokables.
- C++ glue remains limited to Qt registration/build integration and must not accumulate Handrail policy.

Every QML-facing bridge addition must be covered by the bridge audit tests in `src/gui/qobjects.rs`. Those tests compare exposed `qproperty`/`qinvokable` names with QML `appModel`/`handrailModel` references, fail on dead public bridge entries, and fail on QML references that no longer exist in the Rust bridge. If a bridge member is intentionally reserved for a near-term QML slice, it must be added to the explicit intentional-unreferenced allowlist in the test module with a follow-up task; the default allowlist is empty.

The preferred future shape is still several smaller QObjects (`AppModel`, `MyoModel`, `LeapModel`, `CalibrationModel`, `ScenarioModel`) rather than one giant `HandrailAppModel`. Until that split happens, the audit tests are the guardrail that prevents dead FFI surface from silently accumulating.

## Visual Design

The visual direction is **Futurist Lab UI**: a live experimental instrument cockpit rather than a generic settings panel.

Principles:

- Dark, high-contrast canvas with luminous cyan, green, and amber signal accents.
- Polished diagnostic cards with live values, status chips, signal traces, and calibration state.
- Large readable typography and touch targets that remain usable on small screens.
- Desktop layouts use a multi-panel cockpit. Narrow/mobile layouts stack cards and promote large controls.
- Animations should be smooth but conservative: opacity, transform, numeric transitions, simple signal movement.
- Avoid heavy shader effects, complicated particle systems, blur-heavy scenes, and GPU-dependent tricks that are likely to fail on GLES 2.0-class hardware.
- Visual richness should come from composition, hierarchy, color, spacing, and lightweight motion.

## Full Parity Requirement

Qt/QML must reach current Iced GUI parity before Iced is removed.

Required parity:

- Daemon connect/disconnect state and IPC recovery.
- Operating mode and source controls.
- Myo pointer controls: pointing mode, speed, deadzone, sharpness, smoothness, fast-move responsiveness, max step, recenter/capture roll.
- Myo diagnostics: gyro, accelerometer, quaternion, bias, rest, arm signs, gravity, roll, roll confidence, pre-filter deltas, roll captured state.
- Gesture settings and custom pose bindings.
- Calibration/mapping lab, including directed motion prompts and recommendation review.
- Leap diagnostics: raw stereo preview, primitives, confidence, absence reasons.
- Scenario Lab cards and results.
- Config snapshot hydration and autosave behavior matching current GUI.
- Keyboard accessibility equivalents where meaningful, plus touch-first affordances.

## Experimental Tuning Lab Requirement

The Qt/QML GUI is not only a polished replacement. It is also the experimental lab for wrangling Myo, Leap, and future fusion behavior live.

Required behavior:

- Expose all practical Myo and Leap tuning controls in the GUI, not only calibration-derived settings.
- Let users manually adjust Myo and Leap behavior without rerunning calibration.
- Treat calibration as a helper, not a gate to configuring the system.
- Keep everyday controls and advanced/lab controls visually separated, but keep advanced controls reachable.
- Provide explicit numeric readouts for important controls.
- Add fine-step affordances where slider precision matters.
- Clicking, tapping, pressing, focusing, or dragging a slider must never reset the value unexpectedly, trap it at zero, or make it impossible to adjust.
- Autosave only after valid control updates and preserve unrelated config fields.
- Myo, Leap, and future fusion policy should be observable and tunable from the GUI.

The Iced bug where interacting with a slider could reset a value to zero must be treated as a class of regression to prevent in the Qt implementation.

## Qt Compatibility Constraints

Use Qt 6 and current CXX-Qt best practices. Implementation planning must verify exact crate, Qt module, build-system, and QML resource requirements from current CXX-Qt documentation before coding.

QML should be conservative enough for GLES 2.0-class mobile Linux:

- Prefer Qt Quick Controls and simple QML primitives.
- Avoid requiring Kirigami or KDE frameworks in the first pass.
- Avoid assuming desktop OpenGL features unavailable on PinePhone A64-class hardware.
- Keep the scene graph simple and responsive.
- Make preview rendering and animations degrade gracefully on low-end hardware.

The primary desktop experience should still be visually rich and polished.

## Packaging And Build

The existing `gui` feature should become the Qt/QML GUI feature. Iced should be removed from `Cargo.toml` once Qt parity is complete.

Nix packaging must be updated so `handrail-gui` wraps the Qt runtime correctly. The current wrapper is Iced/winit-oriented and should be replaced with Qt/QML runtime dependencies and QML import/resource handling.

The flake source filter must include QML files, Qt resources, build scripts, and any generated bridge inputs required by CXX-Qt. The build should continue to produce:

- `handrail` daemon package.
- `handrail-gui` package/wrapper.
- Existing NixOS module check.

## Testing And Verification

The migration requires stronger tests than the Iced source-string UI checks.

Required automated coverage:

- Rust model/controller tests for IPC command generation.
- Config snapshot hydration tests for all QML-facing models.
- Autosave ordering tests.
- Preservation tests for unrelated config fields during GUI writes.
- Slider/control semantics tests: press/focus/drag do not reset values; outputs stay bounded; fine-step controls emit expected deltas.
- QML smoke tests where feasible: app engine loads, core pages instantiate, required object names/properties exist.
- Nix build/wrapper tests for `handrail-gui` launch dependencies.

Required manual or runtime verification:

- Desktop visual review at large, medium, and narrow window sizes.
- Narrow/mobile layout review targeting PinePhone-like dimensions.
- `nixos-rebuild test` deployment to `ruin` and user service verification.
- Real hardware UAT for Myo mode switching, Air Pointer, Canvas Gyro roll capture, Leap preview/diagnostics, autosave, and small-screen control usability.

## Non-Goals

This migration does not require:

- Rewriting the daemon.
- Replacing Cap'n Proto IPC.
- Replacing the TUI.
- Adding Leap as a primary pointer source.
- Depending on proprietary Ultraleap runtime.
- Adding Kirigami or KDE dependencies in the first pass.
- Shipping a partial Qt GUI while keeping Iced as the active GUI.

## Open Implementation Questions

These questions must be resolved during planning or research before coding:

- Which exact CXX-Qt version and build setup should be used with Rust 2024 and the current Nix flake?
- Which Qt 6 modules are required for QML, controls, image/texture updates, and optional charts/traces?
- What is the cleanest way to push Leap preview frames from Rust into QML without excessive copying?
- What QML smoke-test approach is practical in the Nix/dev-shell environment?
- How much of the current Iced source tests should be replaced by model tests versus QML smoke tests?

## Success Criteria

The migration is successful when:

- `handrail-gui` launches as a Qt/QML application and Iced is no longer a dependency.
- Full current GUI parity is available.
- The Futurist Lab UI direction is visible on desktop and remains usable on small screens.
- Myo and Leap controls are tunable without rerunning calibration.
- Slider/value controls do not reset unexpectedly and have tests covering that behavior.
- IPC, autosave, snapshot hydration, and config preservation behavior match or improve on the current GUI.
- Nix packages and the NixOS module check pass.
- `nixos-rebuild test` to `ruin` succeeds and `handrail.service` remains healthy.
