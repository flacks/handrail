# Iced Myo Autosave Bug Fix Design

## Reader And Action

This document is for the next Handrail implementer. After reading it, they should be able to plan and build the next bug-fix slice without needing this conversation or the live debugging notes.

## Context

The latest runtime review showed that the new Myo mapping lab and Mission Control shell are close, but not yet usable enough for daily iteration.

Observed problems:

- Calibration can stall or feel crashed during mapping prompts, then requires a GUI restart before it can advance again.
- Myo cursor motion still feels rotated or skewed after a successful calibration.
- Gesture configuration is no longer visible in the main GUI, even though the state and IPC update paths still exist.
- The app is hard to use in a thin window.
- The visible Save button feels redundant because settings should persist automatically.
- Persisting config currently fails in the NixOS user service: the daemon chooses the XDG config path, but the service sandbox only allows writes to the user runtime directory while home is read-only.
- Visible copy needs Title Case, `1€ Filter`, and no `->` or `x` button text.

The Handrail daemon is not crashing in the latest evidence. The live user service is active, running, and has zero restarts. That means this slice should target UI reachability, config persistence, and Myo mapping semantics rather than a daemon restart loop.

## Decision

Keep Iced and deliver a focused bug-fix slice.

The slice has six parts:

1. Make XDG config persistence work under the NixOS user-service sandbox.
2. Autosave GUI settings changes and remove the visible Save button.
3. Make Mission Control usable at a 360 by 640 window and centered on large windows.
4. Restore reachable gesture configuration controls in the GUI.
5. Make Myo calibration default-first and diagnostic-first instead of arbitrary-transform-first.
6. Clean up visible copy.

Do not migrate to Qt or QML in this slice. There is no evidence yet that Iced is the blocker.

## Persistence Model

The daemon already resolves config correctly:

- An explicit immutable Nix-store config path can be used for startup defaults.
- Runtime saves fall back to the XDG user config path instead of trying to write into the Nix store.

The failing layer is the NixOS user-service sandbox. The module should keep the service hardened, but create and whitelist the Handrail XDG config directory so the daemon can write the persisted user config.

The persisted file should remain the normal user config. Do not add repo-local `config.toml` files.

## Autosave Model

GUI settings changes should persist without a visible Save button.

Autosave should apply to persistent settings:

- IMU tuning outside incomplete calibration flows
- gesture bindings and engagement settings
- source enabled or disabled choices
- reset defaults

Autosave should not apply to transient actions:

- switching current operating mode
- recentering
- vibration tests
- moving between calibration prompts
- incomplete mapping-lab capture

This distinction keeps startup safe. The daemon should still start disabled by default unless the user deliberately persists a different startup mode through an existing manual path.

When sending multiple commands for one setting change, the GUI should preserve command order. A settings update should reach the daemon before its corresponding save command.

The TUI may keep its manual save key for debugging and operator control.

## Mission Control Layout

Mission Control should be usable at 360 by 640.

The current fixed-height control band is too tall in narrow layouts. Replace the fixed narrow control-band budget with a scroll-first shell:

- Put all primary controls, status cards, diagnostics, settings, and scenario cards inside a reachable vertical scroll area at narrow widths.
- Keep the most important controls near the top: current mode, source toggles, recenter, calibration, and status.
- Keep the Leap diagnostics and scenario cards reachable below the controls.
- On wide windows, constrain the main content to a comfortable maximum width and center it, rather than stretching every panel across the full screen.
- Avoid horizontal-only content for required controls. Horizontal scrolling is acceptable only for secondary scenario cards if every card remains optional.

The layout should preserve the existing Mission Control visual direction. This is a usability fix, not a redesign.

## Gesture Settings

Restore visible gesture configuration in the GUI.

The app already has message handlers and state for built-in pose actions, custom pose bindings, safety double-tap disable, and engagement-required. The new UI should render those controls again inside the scrollable settings area.

Required controls:

- Fist action
- Fingers-spread action
- Wave-in action
- Wave-out action
- Engagement Required toggle
- Safety Double-Tap Disable toggle
- Custom pose binding add, remove, and action controls
- Use-last-pose helper for custom bindings

The restored controls should use the existing config model. Do not introduce a second gesture settings format.

## Myo Mapping Semantics

The personal default should remain simple:

- Cursor X uses gyro Y.
- Cursor Y uses gyro Z.
- Gain defaults to 1.0.
- Skew defaults to 0.0.

Live evidence showed the Myo syncing as left arm with x direction toward elbow, and the runtime pipeline already accounts for arm signs. The current default axes already match the desired personal setup. The next fix should avoid letting calibration turn a good baseline into a confusing arbitrary transform.

Calibration should become default-first and diagnostic-first:

- The mapping lab should explain the current baseline before asking for directed prompts.
- Completing calibration should not require applying a recommendation.
- Recommendation text should say whether the captured motion agrees with the baseline.
- Applying a recommendation should remain explicit and should be visually secondary to continuing with the current mapping.
- Large skew or unexpected axis changes should be presented as diagnostics to review, not as an obvious success path.
- Manual mapping controls may remain available, but they should not be the primary path.

The lab should still reject bad prompt data. If prompt data is weak, inconsistent, diagonal, or not still during the stillness prompt, it should tell the user what to retake instead of producing a confident recommendation.

## Copy Requirements

Visible GUI copy should be cleaned up while touching the affected views.

Requirements:

- Button labels use Title Case.
- Section labels and major text use Title Case unless telemetry values are intentionally raw.
- Use `1€ Filter`, not `1 Euro filter`.
- Do not use `->` in button text.
- Do not use a leading `x` to mean cancel or close in button text.
- Avoid all-caps button labels unless the text is telemetry or a status token.

## Non-Goals

This slice does not:

- Replace Iced.
- Rewrite Leap tracking.
- Make Leap a primary input source.
- Depend on the proprietary Ultraleap runtime or SDK.
- Change the daemon IPC schema unless implementation proves it is required for autosave status.
- Add repo-local config files.
- Redesign Myo gesture recognition.

Leap remains diagnostic-only until detector and fusion stability are proven in a separate evidence-driven pass.

## Testing

Implementation should use test-first changes for behavior changes.

Required coverage:

- NixOS module rendering includes a writable Handrail XDG config path while retaining runtime directory access.
- GUI code no longer renders a visible Save button in Mission Control.
- Persistent GUI settings changes send a config update and then a save command in order.
- Mode switching does not autosave as part of normal GUI interaction.
- Gesture settings controls are represented in the Mission Control view source.
- Narrow layout helper tests cover 360 by 640 behavior.
- Large layout helper tests cover centered maximum-width content.
- Mapping lab copy explains the baseline gyro Y and gyro Z mapping.
- Mapping lab completion can continue without applying a recommendation when current settings are acceptable.
- Copy regression tests prevent `continue ->`, `x cancel calibration`, and all-caps primary button labels from returning.

Full verification should run through the Nix development shell:

```bash
rtk nix develop -c cargo fmt -- --check
rtk nix develop -c cargo test --lib
rtk nix develop -c cargo test --bin handrail
rtk nix develop -c cargo test --features gui --bin handrail-gui
rtk nix develop -c cargo check --features gui --bin handrail-gui
```

## Runtime Acceptance

Deploy to `ruin` with the normal non-persistent test generation before asking for runtime review.

Runtime acceptance criteria:

- The user can open the GUI in a thin window and reach every control by scrolling.
- The visible Save button is gone.
- Changing a setting creates or updates the XDG config file under the user's config directory.
- Gesture bindings are visible and editable again.
- Calibration no longer feels like it must discover a new mapping before finishing.
- The default Myo motion path starts from gyro Y and gyro Z with neutral gain and skew.
- Button and label copy follows the stated copy requirements.

## Risks

- Autosaving every slider tick could write frequently. Prefer the simplest correct ordered save first; add debounce only if runtime evidence shows a problem.
- Whitelisting home writes too broadly weakens the service sandbox. The implementation should whitelist the smallest practical Handrail config path.
- Rendering all settings in Mission Control can make the page dense. The narrow requirement favors reachability over compactness, but advanced controls should stay visually secondary.
- The mapping lab can still produce mathematically plausible but bad recommendations from poor movement data. The default-first path and explicit apply reduce the damage.
