# Myo + Leap Fusion Mission Control Design

**Date:** 2026-06-04
**Status:** Approved design direction; implementation plan pending
**Reader:** a future Handrail maintainer or agent implementing the first Myo + Leap fusion mouse milestone
**Post-read action:** build the first scenario-driven fusion mouse slice without regressing the current Myo pointer behavior.

## Context

Handrail currently has a working Myo-driven relative pointer, a V4L2 Leap Motion v1 frame source, stable Leap device discovery, IPC telemetry, an Iced GUI, and a NixOS user service. The Leap source can capture raw frames, but it does not yet produce useful hand primitives or intent events. The GUI is still closer to a calibration/settings utility than the main cockpit for a new input modality.

The next direction is a fusion mouse: Myo remains the stable pointer-motion source, while Leap adds hand presence, hover, pinch, grab, scroll, and confidence. The hard part is not just wiring devices together. Myo algorithms already need careful human tuning, and Leap will need the same. The system must therefore include scenario coverage, visible diagnostics, and repeatable scoring from the start.

## Product Direction

Handrail's GUI should become Mission Control: a beautiful, explanatory instrument panel for human-computer interaction. It should feel like a serious cockpit, not a wall of sliders.

Mission Control has four persistent zones:

- **Device Rail:** Myo, Leap, and Output cards with live state, confidence, calibration status, and per-device calibration actions.
- **Central Fusion Canvas:** the memorable visual stage showing Myo motion trail, Leap hand volume, pointer ray, pinch/grab/scroll overlays, and fusion confidence.
- **Explanation Panel:** contextual plain-English help for the selected device, scenario, algorithm, or control.
- **Scenario Lab Strip:** human usage tests represented as cards with status, score, trace, and next tuning suggestion.

The selected visual direction is Mission Control as the shell, Scenario Workbench as a deeper Lab mode, and Constellation-style visuals as the hero language for the central canvas.

## First Fusion Model

The first fusion behavior is **Myo aim + Leap intent**.

- Myo provides cursor motion.
- Leap provides hand presence, hover/pinch/grab/scroll intent, and confidence.
- Fusion decides whether to suppress motion, click, drag, scroll, warn, or refuse action.
- Output remains the existing Linux pointer path for the first milestone.

This deliberately avoids using Leap as the primary pointer source until raw tracking is good enough. It also preserves the current Myo pointer behavior when Leap is disabled or uncertain.

## Leap Driver Pipeline

The Leap driver should be layered so each stage can be understood, visualized, tested, and replaced independently.

### Frame Source

The frame source opens the stable V4L2 capture node, captures raw YUYV frames, and emits frame telemetry. It should expose frame size, bytes used, sequence number, brightness metrics, and capture errors.

### Image Conditioning

Image conditioning prepares frames for primitive detection. It should support raw view, threshold view, and blob/contour debug overlays for the GUI. Initial implementation can stay simple: brightness normalization, thresholding, and stereo split hooks.

### Hand Primitive Tracker

The primitive tracker produces simple facts before any high-level gesture claim:

- hand presence candidate,
- rough centroid,
- bounding box,
- motion vector,
- bright fingertip-ish points when available,
- confidence score.

Every primitive must carry confidence. Downstream code should not treat a one-frame visual artifact as truth.

### Intent Classifier

The first intent classifier converts primitives into temporally confirmed intents:

- `presence`,
- `hover`,
- `pinch_candidate`,
- `pinch_confirmed`,
- `grab_candidate`,
- `scroll_candidate`,
- `hand_leaving_frame`.

Temporal confirmation windows are required so one bad frame does not click, drag, or scroll.

### Fusion Policy

Fusion consumes Myo motion and Leap intent. Early policies should support:

- suppressing Myo motion during Leap click onset to prevent click drift,
- triggering click, drag, or scroll only above confidence thresholds,
- reporting low-confidence states instead of pretending they are stable,
- disabling Leap-driven click behavior when no hand is present,
- keeping current Myo-only behavior when Leap is disabled.

## Calibration Model

Calibration becomes device-specific setup plus scenario validation.

### Myo Calibration

Myo calibration covers rest/bias convergence, arm orientation, engagement pose, motion axes, sensitivity, recenter behavior, and currently selected pointing algorithm. It must support rerunning only Myo calibration without touching Leap.

### Leap Calibration

Leap calibration covers camera health, brightness, usable hand volume, no-hand baseline, pinch/grab threshold, scroll posture, and hand leaving-frame behavior. It must expose visuals that show why a frame is or is not trusted.

### Fusion Calibration

Fusion calibration covers cross-device behavior: click without drift, drag stability, scroll entry/exit, typing safety, fatigue posture, and mode-switch recovery.

Each device card in Mission Control gets its own calibration action. The user can recalibrate Myo, Leap, or Fusion independently.

## Scenario Lab

The Scenario Lab is the algorithm acceptance surface. It exists so Handrail can tune against real human use instead of vibes.

The first milestone must include these scenario cards:

- **Precision pointing:** small target acquisition, cursor settling, tremor rejection, no overshoot.
- **Fast traversal:** cross-screen movement, acceleration curve, recenter and clutch behavior.
- **Click without drift:** selection intent without cursor jump during pinch, tap, or click onset.
- **Drag and drop:** hold, move, release; avoid accidental release or stuck button.
- **Scrolling:** clear entry/exit and controllable speed.
- **Typing nearby:** hands near keyboard or Leap should not produce ghost pointer or gesture events.
- **Mode switching:** enter/exit mouse mode, recover from mistakes, haptic and visual confirmation.
- **Fatigue posture:** works with relaxed arm and hand positions, not only theatrical air gestures.

Each measured scenario should eventually produce:

- raw telemetry window,
- selected algorithm parameters,
- detected events,
- visible pass/fail reason,
- score or confidence,
- suggested tuning next step.

The first implementation can ship every card with some cards marked `not yet measured`, but at least one scenario should become a real measurement in the first fusion milestone. Recommended first measured scenario: click without drift, because it directly benefits Myo aim + Leap intent.

## GUI Language

Mission Control should be beautiful, sensical, and explanatory.

### Visual Requirements

- Dark, high-contrast cockpit theme.
- Device sections remain visible while calibrating.
- Central canvas is the visual anchor and should show live interaction state, not just charts.
- Scenario cards use stable dynamic numbers and clear pass/watch/fail language.
- Advanced tuning appears contextually, not as the default first screen.

### Explanation Requirements

No algorithm term should appear without a plain-English explanation. Friendly labels come first and technical names second:

- `Adaptive smoothing` / `1 Euro filter`: smooths jitter at rest while reacting faster during intentional movement.
- `Clutch` / `engagement gate`: only sends pointer motion when the user is intentionally steering.
- `Click stability` / `motion suppression window`: prevents cursor movement while a click is being recognized.
- `Trust` / `fusion confidence`: how strongly Handrail trusts the combined device interpretation.

Every advanced control should include:

- one-sentence meaning,
- increase-if guidance,
- decrease-if guidance,
- live visual effect where possible.

### Accessibility And Polish

- Interactive controls need at least 40px hit areas.
- Controls must be keyboard navigable with visible focus.
- Live status updates should be screen-reader friendly where practical.
- Dynamic numbers should use tabular formatting to avoid layout jump.
- Motion should be purposeful and respect reduced-motion preferences.
- Buttons and panels should feel tactile without becoming noisy.

## Configuration Policy

Handrail should not keep a repo-local `config.toml` as normal state. The policy is generate-on-save:

- built-in defaults are used at startup,
- GUI/TUI Save writes the resolved XDG config only when requested,
- `config.toml.example` remains reference documentation,
- the current untracked repo-local `config.toml` should be deleted,
- future user-specific config files should live under XDG config paths and stay out of git,
- NixOS host config remains declarative where needed.

The example config must stop implying that `/dev/video5` is the normal Leap path. Leap auto-discovery is the default; `device_path` is only an override for debugging or unusual systems.

## First Milestone Scope

### In Scope

- Remove local repo `config.toml` from the working tree.
- Update `config.toml.example` for generate-on-save config and Leap auto-discovery.
- Add Leap driver pipeline boundaries for frame source, image conditioning hooks, primitive telemetry, and intent telemetry.
- Implement first-pass Leap primitives: frame health, brightness/contrast metrics, hand-presence candidate, and centroid-ish position when signal is usable.
- Add fusion event types for Myo aim + Leap intent.
- Revamp the GUI shell toward Mission Control: device rail, central fusion canvas, explanation panel, scenario strip.
- Add explanations/tooltips for current Myo tuning terms.
- Add Scenario Lab skeleton with all human scenarios present as cards.
- Implement one measured scenario, preferably click without drift or typing safety.
- Preserve current Myo pointer behavior.

### Out Of Scope

- Full skeletal hand tracking.
- True 3D stereo reconstruction.
- Leap replacing Myo as pointer source.
- Full automated scoring for every scenario.
- Jarvis, Simula, or Smithay integration.
- Major IPC rewrite beyond additive telemetry/events needed for the first build.

## Implementation Strategy

Use vertical slices so each increment is useful and testable:

1. Config cleanup and reference-doc update.
2. Leap primitive telemetry.
3. Fusion event model.
4. Mission Control GUI shell.
5. Scenario Lab skeleton.
6. First measured scenario.

Each slice should leave the daemon usable and preserve Myo-only operation.
