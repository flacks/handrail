# Handrail unified spatial input daemon design

**Date:** 2026-06-03
**Status:** Approved design direction; Handrail naming approved; implementation plan updated
**Reader:** a future engineer or agent landing cold on the existing Myo mouse work and the Leap Motion experiments
**Post-read action:** implement the first milestone: evolve the current Myo daemon into Handrail, a unified Myo + Leap spatial input daemon, without coupling it to Simula, Smithay, Iced, Jarvis, or `uinput` as the core abstraction.

## Context

The current Myo work is a Rust daemon with an Iced calibration GUI, a TUI, a Cap'n Proto Unix-socket control plane, and a Linux virtual mouse output. It already solves the hard Myo-specific pieces: BLE connection, IMU parsing, pose handling, engagement gating, haptics, live config, and `uinput` output.

The Leap Motion v1 work should not depend on the proprietary Ultraleap tracking service. The useful local sources are reverse-engineering and raw-frame references: OpenLeap for protocol/frame observations, `rUVC` for Rust UVC control ideas, `rawviewer` for V4L2 viewing, and `leapuvc` as a license-constrained conceptual reference. On `ruin`, the Leap is visible through `uvcvideo` and can stream non-zero `YUYV` frames, so a Linux/NixOS capture path is practical.

The long-term product is larger than a mouse driver. The desired direction is a spatial computing stack that can use Myo, Leap Motion, and eventually Jarvis voice/agent automation to manipulate windows in 360-degree 3D space. Jarvis is being developed independently, so this daemon should not take a direct Jarvis dependency in the first milestone. The intended future shape is a modular Jarvis input or command bridge, likely supplied through a Nix flake input, after Jarvis exposes stable integration points. There are two possible window-management paths: bridge into Simula/Monado first, or build a simpler Smithay-based Wayland compositor later. The input daemon should support both by exposing device-independent interaction events.

## Naming decision

The project name is Handrail. This is a full technical rename, not just branding. The package and daemon binary should be `handrail`; the GUI and TUI binaries should be `handrail-gui` and `handrail-tui`; the Rust library crate should be `handrail`; the IPC schema should be `handrail.capnp`; the generated schema module should be `handrail_capnp`; the default config path should be `$XDG_CONFIG_HOME/handrail/config.toml`; the runtime socket should be `$XDG_RUNTIME_DIR/handrail.sock`; and Nix package/module names should use `handrail`.

Do not add `myo-mouse` compatibility aliases unless a concrete external consumer appears. The current project is still early enough that a clean rename is preferable to carrying old names through every command, module, and config path.

## Goals

- Preserve the working Myo behavior while renaming the project from `myo-mouse` to Handrail and reframing it from a mouse-only tool to a spatial input daemon.
- Add Leap Motion v1 as a second input source through Linux V4L2/UVC capture, with raw telemetry available for debugging and calibration.
- Expose stable semantic events such as hand, pose, gesture, motion, control, and intent.
- Keep `uinput`, Simula, Smithay, Iced, and Jarvis as adapters or clients, not as the daemon's core abstraction.
- Keep the Iced GUI as the primary calibration and control surface.
- Support degraded operation: Myo-only, Leap-only, both devices fused, or no hardware connected with useful diagnostics.

## Non-goals

- Building the Smithay compositor in the first milestone.
- Matching Ultraleap SDK-quality skeletal tracking in the first milestone.
- Depending on the proprietary Ultraleap tracking service or Leap SDK as a runtime requirement.
- Making Jarvis voice automation part of the daemon core, adding a Jarvis flake input, or building a Jarvis command bridge in the first milestone.
- Treating raw Myo packets or raw Leap frames as stable application APIs.

## Architecture

The daemon should have a stable public client API backed by an internal ports-and-adapters pipeline.

```
Myo BLE source ─────┐
                   ├─ source normalization ─ calibration ─ fusion ─ semantic events ─ clients/adapters
Leap V4L2 source ──┘                                            │
                                                                 └─ raw telemetry/debug streams
```

The public API is optimized for the common callers: the Iced GUI, a local `uinput` bridge, a future Simula bridge, and a future compositor bridge. Those clients should only need status, semantic events, and commands.

The internal API is composable. Device sources, calibration stages, tracking stages, fusion stages, and output adapters can be swapped without changing the public semantic event contract.

## Public daemon API

The approved direction is a hybrid of a small public client API and an internal pipeline.

```rust
pub struct UnifiedInputDaemon;

impl UnifiedInputDaemon {
    pub async fn start(config: DaemonConfig) -> Result<Self, InputError>;

    pub fn status(&self) -> impl Stream<Item = DaemonStatus>;

    pub fn events(&self) -> impl Stream<Item = InteractionEvent>;

    pub async fn command(&self, command: InputCommand) -> Result<CommandAck, InputError>;

    pub fn telemetry(&self, filter: TelemetryFilter) -> impl Stream<Item = RawTelemetry>;
}
```

Normal clients consume `status()` and `events()`. Calibration and debug tools can opt into `telemetry()`. Runtime changes go through `command()`.

The daemon should keep the existing Unix-socket IPC style, but the IPC schema should mirror this API rather than exposing Myo-only concepts. Additive Cap'n Proto fields and unions are still the right shape.

## Semantic event model

The product API is the semantic event stream. Events describe interaction, not hardware packets and not OS input events.

```rust
pub enum InteractionEvent {
    Presence(PresenceEvent),
    Hand(HandEvent),
    Pose(PoseEvent),
    Gesture(GestureEvent),
    Motion(MotionEvent),
    Control(ControlEvent),
    Intent(IntentEvent),
}
```

Each event should carry a timestamp, source/fusion attribution, confidence, and coordinate-space metadata. The same event shape must work whether it was produced by the Myo, the Leap, both together, or a future voice/agent adapter.

Initial event examples:

- `Motion::Pointer` for a normalized pointer location or ray.
- `Motion::Orientation` for Myo wrist/arm orientation.
- `Gesture::Grab`, `Gesture::Release`, `Gesture::Pinch`, and `Gesture::Swipe`.
- `Control::Select`, `Control::Cancel`, `Control::Scroll`, and `Control::Navigate`.
- `Intent::ManipulateWindow`, `Intent::Recenter`, and `Intent::ModeSwitch` as higher-level fusion outputs.

The daemon should not force every consumer to use high-level intents. A Simula or Smithay bridge can consume lower-level motion/gesture events and implement its own policy.

## Device sources

### Myo source

The Myo source should initially be lifted from the existing daemon. It remains responsible for BLE scanning, connecting, reconnecting, IMU/classifier/battery subscriptions, haptic commands, and pose decoding.

The current engagement-gated mouse behavior should become a default output profile rather than the core purpose of the daemon. Myo-specific telemetry remains available for GUI diagnostics and replay tests.

### Leap source

The Leap source should start with V4L2 capture because the controller already appears as a Linux UVC device and streams real frames. The first source implementation should negotiate a known working format, split/normalize the interleaved stereo IR image data, and expose raw frames to telemetry.

Reverse-engineering references are reference material, not dependencies, unless their licenses are clear. OpenLeap and `rUVC` are valuable for understanding initialization and calibration controls, but their code should not be copied directly without resolving licensing.

The first Leap tracking backend can be classical CV: thresholding, blob/hand centroid, fingertip-ish heuristics, and confidence scoring. The API must allow a later MediaPipe/ONNX or custom stereo hand tracker to replace it without changing clients.

## Fusion and coordinate spaces

Fusion should be conservative at first. If both devices are present, Myo can provide arm orientation, engagement, and haptic feedback while Leap provides hand position and pinch/grab estimates. If one source disappears, the daemon should emit a device status warning and continue with the remaining source.

Coordinate spaces should be explicit:

- `Device`: raw source-local coordinates.
- `Normalized`: device-independent 2D/3D values suitable for GUI calibration.
- `Desktop`: pointer-like coordinates for `uinput` and conventional apps.
- `Spatial`: 3D world/ray coordinates for Simula or a future compositor.

The first milestone can use `Normalized` and `Desktop`. `Spatial` should be represented in the event schema early so the Simula/Smithay bridge does not need a breaking change later.

## Iced GUI

The Iced GUI remains the primary human-facing control surface.

It should evolve from a Myo calibration GUI into a spatial input dashboard:

- Large explicit mode control: disabled, pointer, spatial, calibration.
- Device cards for Myo and Leap with connection, battery, signal/tracking quality, and warnings.
- Live semantic event preview: active pose, gesture, pointer/ray, confidence, engagement state.
- Leap IR preview at reduced FPS with overlayed tracking primitives.
- Calibration wizard for Myo rest/engagement, Leap exposure/position, pointer sensitivity, and gesture thresholds.
- Advanced panels for raw telemetry, V4L2 controls, smoothing, deadzones, and profile export/import.

The GUI should talk to the daemon through the same public API/IPC as every other client. It should not link directly to Myo or Leap source internals.

## Output adapters

Adapters translate semantic events into a target system.

Initial adapter:

- `uinput` pointer adapter: preserves today's Myo mouse behavior and adds Leap-assisted pointer/pinch actions.

Near-term adapters:

- Simula bridge: maps semantic events into Simula-style gaze/pointer/grab/telekinesis actions so workflows can be validated before a new compositor exists.
- Replay/log adapter: records raw telemetry and semantic events for testing, tuning, and offline tracker development.

Later adapters:

- Smithay compositor bridge: consumes semantic events directly as compositor input state.
- Jarvis bridge: a deferred modular integration that lets Jarvis voice/agent workflows trigger daemon commands or compositor intents through a permissioned command channel. This should be implemented outside the daemon core, preferably as a separate module wired through a Nix flake input once Jarvis has stable integration surfaces.

## Deferred Jarvis integration

Jarvis integration is intentional but not part of the first milestone. Keep the semantic command and intent model general enough that a later Jarvis module can act as another client or high-level input source, but do not shape the daemon around Jarvis-specific APIs yet.

Revisit this when three conditions are true: the daemon's command API is stable, Jarvis has settled its own module boundaries, and the integration can be added as an optional flake input rather than a runtime dependency. The first useful bridge should be narrow: Jarvis sends permissioned commands such as mode changes, recentering, or window-manipulation intents; the daemon returns explicit acknowledgements and status events.

## Simula, Smithay, and low-power feasibility

Simula is the fastest way to validate spatial interaction ideas because it already has a VR window-management vocabulary: gaze focus, surface cursors, telekinesis, grabbing, scaling, workspaces, and Monado/OpenXR integration. Its current Leap path still expects the proprietary Leap daemon, so the unified input daemon should not depend on that; instead, it should eventually bridge semantic events into Simula-like controls.

A simpler native compositor is plausible with Smithay after the interaction semantics are proven. Smithay gives Rust Wayland compositor building blocks and examples. A new compositor should start with a 2D desktop plus spatial layout model, not with full VR rendering.

PinePhone A64-class hardware is a severe constraint. A basic Wayland compositor with simple transforms and few windows is plausible. High-FPS Leap tracking, MediaPipe/ONNX inference, heavy 3D effects, and complex shaders are not realistic locally on that hardware. For low-power devices, the likely modes are Myo-only input, simplified Leap heuristics at low FPS, remote/offloaded tracking, and conservative rendering.

## First milestone

The first implementation milestone should be a renamed/reframed daemon while keeping the existing Myo behavior working.

Acceptance criteria:

- The daemon exposes device-independent status, event, command, and telemetry streams.
- Existing Myo pointer behavior works through a `uinput` adapter rather than Myo-specific daemon code.
- The Iced GUI can show daemon status and send mode/config commands through the unified API.
- The Leap source can be enabled as an experimental device source and stream raw telemetry from the V4L2 device.
- Leap tracking may be primitive, but the event API must already support future hand/gesture/pinch events.
- If Leap is absent, the daemon still works as the current Myo mouse.
- If Myo is absent, the daemon can still show Leap device status and raw telemetry.

## Roadmap

1. **Unify the daemon boundary.** Rename concepts from Myo-only mouse control to spatial input. Introduce semantic events and adapters while preserving current behavior.
2. **Add Leap raw capture.** Implement V4L2 capture, frame normalization, telemetry preview, and GUI diagnostics.
3. **Add primitive Leap interaction.** Produce pointer, presence, pinch/grab, and confidence events from classical CV.
4. **Add fusion profiles.** Combine Myo engagement/haptics/orientation with Leap hand tracking for better control.
5. **Bridge to Simula.** Validate window grab/move/scale workflows using Simula's existing interaction concepts.
6. **Prototype Smithay compositor.** Build the smallest compositor that can receive semantic events and arrange windows spatially.
7. **Integrate Jarvis later.** Add a modular Jarvis bridge as an optional flake input after Jarvis stabilizes independently and compositor commands are stable.

## Testing strategy

- Keep Myo parser and gesture tests from the existing project.
- Add schema tests for additive IPC evolution.
- Add event-contract tests that verify Myo events are translated into semantic events without requiring hardware.
- Add replay fixtures for Myo telemetry and Leap raw frames.
- Add hardware smoke tests gated behind explicit commands for `ruin` or any machine with devices connected.
- Add GUI-level smoke tests for mode switching and status rendering where feasible.

## Decision

The daemon's stable contract is semantic interaction events plus status, commands, and optional telemetry. Myo and Leap are sources. `uinput`, Simula, Smithay, and Iced are immediate clients or adapters. Jarvis is a documented future integration point, not a first-milestone dependency. This keeps the first milestone grounded in working Myo code while leaving the path open to spatial window management and voice/agent automation.
