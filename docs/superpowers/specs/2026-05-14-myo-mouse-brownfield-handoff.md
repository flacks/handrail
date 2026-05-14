# myo-mouse Brownfield Handoff Spec

> **For agentic workers:** This is a _brownfield_ handoff spec — a snapshot of an
> in-flight project so a fresh agent can continue without re-deriving prior
> decisions. It is not a feature plan. To pick up a specific sub-project from
> the **Open Work** section, brainstorm that sub-project via
> `superpowers:brainstorming` (or skip straight to `superpowers:writing-plans`
> if the scope is clear) and reference this document for context.

**Goal (project):** Turn a Thalmic Myo armband into a Linux HID device — a
virtual mouse driven by IMU + classifier-pose data over BLE GATT, paired with
touchpad tap-to-click for fast L/R/M clicks alongside arm-driven cursor motion.
The user wears the band on the left upper forearm while typing on a split
keyboard; cursor motion is engagement-gated so typing-induced micro-motion
doesn't move the cursor.

**Architecture:** Rust workspace (single crate, three bins). A
backgroundable daemon owns the BLE connection, runs the IMU/gesture pipeline,
and writes to `/dev/uinput`. Clients (an iced GUI and a ratatui TUI) connect
over a Unix-socket Cap'n Proto stream to control mode + tune the config live,
and to render telemetry. Nix flake builds everything; Hydra-targeted on
`x86_64-linux`.

**Tech stack:** Rust edition 2024, bluer (D-Bus BlueZ), evdev (uinput),
tokio, Cap'n Proto (`capnp` / `capnp-futures`), iced 0.14 (canvas + tokio),
ratatui 0.29 with crossterm 0.28, byteorder, serde with toml. Build via
flake-parts, crane, and rust-overlay. Format/lint via treefmt-nix and
git-hooks.nix.

---

## Project Overview

### What the daemon does

1. Scans BLE for a device advertising the Myo info UUID; connects.
2. Subscribes to: IMU @ 50 Hz, classifier events (poses + arm-sync), battery
   service notifications. Writes a SetMode command so the band streams data.
3. Parses IMU frames (little-endian int16 ×10 → quaternion, accel, gyro).
4. Runs the cursor pipeline: bias-correct gyro, rest-gate with hysteresis,
   1€ filter, deadzone, power-law curve, sensitivity scaling → pixel deltas.
5. Writes pixel deltas to a uinput virtual mouse — but only when the daemon
   is in `OperatingMode::Mouse` _and_ the engagement pose is held (if
   `engagement_required` is on, which is the default).
6. Broadcasts telemetry to any IPC clients (IMU frames, pose events, mode
   changes, battery, bias estimate, at-rest flag).

### How the user actually uses it

The Myo lives on the left upper forearm. The user types with both hands on a
split keyboard, points with the right-hand trackpad/trackpoint by default,
and uses the Myo only when consciously engaging. A pose held by the left
hand (default: fingers-spread) toggles engagement on; releasing it toggles
off. While engaged, wrist motion drives the cursor; touchpad taps drive
clicks. This pairing only works if typing-induced motion is fully suppressed
when not engaged, which is why `engagement_required` defaults to `true`.

### Current state, in one line

The daemon connects, calibrates, and drives the cursor through engagement
gating. The visual calibration wizard in the GUI walks the user from
"I just put on the band" to "cursor works", and persists tweaks to
`$XDG_CONFIG_HOME/myo-mouse/config.toml`.

---

## Repo Layout

```
myo-mouse/
├── flake.nix              Nix flake (rust-overlay, crane, treefmt, git-hooks,
│                          hydraJobs.x86_64-linux for daemon/gui/checks)
├── Cargo.toml             single workspace, three bins (myo-mouse, ..-gui, ..-tui)
├── build.rs               capnpc invocation against proto/myo_mouse.capnp
├── proto/myo_mouse.capnp  IPC schema (Telemetry + Command unions)
├── src/
│   ├── lib.rs             pub modules + capnp codegen re-export
│   ├── main.rs            daemon entry, event loop, IPC server (599 lines)
│   ├── protocol.rs        BLE wire format: UUIDs, parse_imu, parse_classifier_event,
│   │                      command builders, scale factors (516)
│   ├── ble.rs             bluer GATT subscriptions, reconnect loop (449)
│   ├── imu.rs             cursor pipeline: rest gate, bias estimator, hysteresis,
│   │                      1€ filter, axis remap, quat→yaw/pitch (677)
│   ├── gestures.rs        pose state machine, engagement edge-trigger, custom-pose
│   │                      lookup, safety double-tap (590)
│   ├── filters.rs         1€ filter implementation (Casiez 2012) (161)
│   ├── input.rs           evdev uinput virtual mouse (126)
│   ├── config.rs          Config / ImuConfig / GestureConfig / PoseBindings,
│   │                      XDG path resolution, save/load (555)
│   ├── ipc.rs             capnp encoding/decoding, async read/write helpers (577)
│   └── bin/
│       ├── gui.rs         iced 0.14 GUI: settings + calibration wizard (1524)
│       └── tui.rs         ratatui 0.29 TUI: same controls, keyboard-driven (781)
├── nixos/module.nix       NixOS module: uinput group, libinput tap-to-click
├── vendor/
│   ├── myohw.h            Apache-2.0 reference from thalmiclabs/myo-bluetooth
│   └── README.md          Notes on which spec sections we use vs. defer
├── docs/superpowers/specs/this-file.md
└── config.toml.example    Annotated reference config
```

---

## Architecture

### Process model

```
┌─────────────────┐         ┌──────────────────────────────┐
│  Myo armband    │ ◀─BLE─▶ │  myo-mouse daemon            │
│  (BLE peripheral)         │  ├─ bluer task               │
└─────────────────┘         │  ├─ IPC server task          │
                            │  └─ main event loop:         │
                            │     ble_evt_rx + control_rx  │
                            │     → imu_proc → gesture_proc│
                            │     → uinput VirtualMouse    │
                            └────┬─────────────────────────┘
                                 │ Unix socket
                                 │ capnp frames
                            ┌────┴────────────┬────────────────┐
                            ▼                 ▼                ▼
                      myo-mouse-gui    myo-mouse-tui     any IPC client
                      (iced)           (ratatui)
```

Daemon is single-process, tokio-driven. All state guarded by `Arc<Mutex<…>>`:
`mouse`, `imu_proc`, `gesture_proc`, `live_config`, `state`. Channels are
`tokio::mpsc` for control + BLE commands; `tokio::broadcast` for telemetry
fan-out to all IPC clients.

### Data flow per IMU frame (50 Hz from band, telemetry @ 25 Hz)

```
band ─[BLE notify, 20 bytes LE]─▶ parse_imu()           protocol.rs
                                       │
                                       ▼ ImuData{orient, accel, gyro}
                                  imu_proc.process()    imu.rs
                                       │
                                       ▼ (dx, dy) pixels
                       gesture_proc.pointer_active()?   gestures.rs
                                       │
                                  yes  │  no
                                       ▼  ▼
                                 mouse.move_cursor(dx, dy)
                                                    OR  drop
                                       │
                                       ▼
                              Telemetry::Imu broadcast  ipc.rs / capnp
                              (dx/dy always sent regardless of pointer_active)
```

Classifier events flow through `gesture_proc.handle_event()` which is the
sole owner of `engaged: bool` state and the active pose-hold.

### IPC schema (proto/myo_mouse.capnp)

Two top-level unions exchanged as length-prefixed capnp frames:

- `Telemetry` — daemon → client. Variants: `imu | pose | status | mode | battery`.
  `ImuFrame` carries orientation/gyro/accel/dx/dy/active/engaged/biasGyro/atRest.
- `Command` — client → daemon. Variants: `setMode | setImuConfig | setGestureConfig
| recenter | saveConfig | vibrate | requestSnapshot`.

Wire format is `capnp_futures::serialize` (length-prefixed). Sockets bridged
via `tokio_util::compat`. New clients trigger `RequestSnapshot` → daemon
re-broadcasts last status + mode + battery.

Field append-only convention: new fields go at the next `@N` index, never
renumber. Decoder uses `.ok()` + defaults for fields that may be missing on
older peers.

---

## Critical Gotchas / Lessons Learned

These are non-obvious facts a future agent will hit. Each cost real
debugging time during build-out.

### 1. Myo wire format is **little-endian**, despite myohw.h

`vendor/myohw.h` line 49 says _"All values are big-endian."_ — this is wrong
for the IMU and classifier-event packets. Every working community Myo lib
(myo.js, pymyo) and the actual firmware emit LE int16s for these structs.
The comment in the header refers to the UUID byte sequence above it.

If you re-touch `src/protocol.rs::parse_imu` or
`parse_classifier_event`, keep `LittleEndian`. Symptom of getting it wrong:
gyro reads in the hundreds-of-deg/s when the band is stationary; standard
poses (Fist=0x0001, FingersSpread=0x0004) come through as `Custom(0x0100)`,
`Custom(0x0400)` etc.

Unit tests `test_parse_imu_accel_at_rest_reads_one_g` and
`test_parse_classifier_pose_fingers_spread` lock this in.

### 2. `imu_calibrated: 0` is the user's default state

The Myo's firmware Madgwick fusion expects a per-band factory calibration
that Myo Connect (Windows/Mac, now defunct) used to write. Without it (=
all bands sold via secondary market today), the fused orientation
quaternion drifts badly. **Do not use quaternion-mode pointing as the
default.** `PointingMode::Gyro` with continuous bias estimation is the
correct default and is set as such in `src/config.rs`. Quaternion remains
in the enum as a debug option.

### 3. Engagement gating is mandatory, not optional

The user's workflow is "Myo on arm while typing". Free-running gyro→cursor
makes the cursor stutter on every keystroke even after bias correction,
because real wrist/forearm motion during typing is in the 20–80 deg/s range
— right at the edge of what's distinguishable from "intent to move cursor".
The only robust answer is to gate cursor motion on an explicit pose
(`PoseAction::EngagePointer`). `GestureConfig.engagement_required` defaults
`true`. Default `bindings.fingers_spread = EngagePointer`.

Engagement is **edge-triggered** in `gestures.rs::handle_pose`, not
hold-timer-driven. On the rising edge we emit `Action::Recenter` (so the
arm motion that produces the engage pose doesn't get re-emitted as cursor
delta on the next IMU frame) and `Action::Vibrate(Short)` (haptic
confirmation). Releasing fires `release_all_buttons` so a "drag via fist
while engaged" can't strand a press.

**The `engaged` flag flips in all modes**, not just `Mouse` mode. The
calibration wizard runs the daemon in `Disabled` and still needs the
engagement validation to work. The mode-and-engagement check happens at
`pointer_active()` and at `fire_pose_action`, not at the state flip itself.

### 4. The rest gate has hysteresis

`src/imu.rs` exposes `REST_ENTER_THRESHOLD = 25.0` deg/s, `REST_EXIT_THRESHOLD
= 35.0`. Once the band is classified at-rest, it requires the larger
threshold to flip back out. Without hysteresis the gate flapped at the
boundary during typing-induced micro-motion and produced visible cursor
stutter. Don't tighten these without re-testing on the user's setup.

### 5. Bias estimation is **continuous and aggressive**

Two rates: `BIAS_ALPHA_REST = 0.05` while the rest gate is engaged, and
`BIAS_ALPHA_LOW_MOTION = 0.005` when motion is light but not at full rest.
This is the "auto-recalibrate" loop the user asked for explicitly. Bias is
tracked on **all three axes** (`bias: [f32; 3]`), not just the two
configured for cursor mapping, because runtime axis remaps would otherwise
leave a stale bias on the newly-selected axis. Bias is wiped on
`ImuProcessor::reset()` (called on arm-sync) so a re-don starts fresh.

### 6. IPC subscription needs a function-pointer builder in iced 0.14

`Subscription::run_with_id(id, stream)` is gone in iced 0.14. The new API,
`Subscription::run_with(data, fn(&D) -> Stream)`, demands a **function
pointer** — not a capturing closure. Our IPC subscription wraps the
socket path in `SocketPathKey(PathBuf)` and uses a free `ipc_stream` fn so
the builder signature matches. Return type is `BoxStream<'static, Message>`
to satisfy the fn-pointer's strict type identity.

### 7. iced 0.14 specific API changes that bit us

| What                                                   | Where                                 |
| ------------------------------------------------------ | ------------------------------------- |
| `iced::application(boot, update, view).title(…).run()` | not `run_with(boot)`                  |
| `iced::widget::operation::focus_next`                  | not `iced::widget::focus_next`        |
| `iced::widget::Id::new("…")`                           | not `text_input::Id`                  |
| `keyboard::listen()` + `filter_map`                    | not `keyboard::on_key_press(handler)` |
| `Space::new().height(h)`                               | not `Space::with_height(h)`           |
| `checkbox(value).label(s)`                             | not `checkbox(s, value)`              |
| `progress_bar(range, v).girth(h)`                      | not `.height(h)`                      |
| `canvas::Text.align_x: text::Alignment`                | not `alignment::Horizontal`           |
| theme callback must be a fn pointer                    | closure trips HRTB-lifetime mismatch  |

### 8. capnp codegen emits absolute `crate::myo_mouse_capnp` paths

Both `src/lib.rs` and `src/main.rs` declare their own `mod myo_mouse_capnp`
referencing `OUT_DIR`. Don't try to consolidate — the codegen's hard-coded
crate path means each binary needs its own module at crate root.

### 9. bluer notification stream is `!Unpin`

In `src/ble.rs` it's stored as `Pin<Box<dyn futures::Stream<Item = Vec<u8>>

- Send>>`. Don't refactor to a non-pinned variable.

### 10. `vendor/` is verbatim upstream

`vendor/myohw.h` is the Apache-2.0 reference. `flake.nix`'s treefmt
`globalExcludes` and pre-commit `end-of-file-fixer` /
`trim-trailing-whitespace` hooks all skip `vendor/**`. If you add anything
to `vendor/`, preserve it byte-identically.

### 11. NixOS-specific runtime concerns

- The daemon needs `uinput` and `bluetooth` group membership. See
  `nixos/module.nix` for the module that grants both + sets
  `RuntimeDirectory = "myo-mouse"` for the IPC socket.
- The iced GUI dlopen-loads `wayland`, `libxkbcommon`, `libGL`,
  `vulkan-loader`, etc. at runtime; these are in `flake.nix`'s
  `guiRuntimeLibs` and the dev-shell `LD_LIBRARY_PATH`. The `nix run
.#gui` artifact wraps the binary with `makeWrapper` to inject the same
  paths outside the dev shell.
- Pre-commit's clippy hook was removed because pkg-config isn't in PATH
  outside `nix develop`. Clippy still runs in `nix flake check`. Don't
  re-add clippy to pre-commit without solving the path issue.

---

## Configuration Surface

### File location

`$XDG_CONFIG_HOME/myo-mouse/config.toml` (falls back to
`$HOME/.config/myo-mouse/config.toml`). Daemon **auto-loads** on startup if
the path exists, **uses defaults** otherwise and remembers the path for
the first save. The `--config` CLI flag overrides path resolution. Tests
`config_save_load_roundtrips_calibration_tweaks` and
`config_save_creates_parent_dir` guard this.

### Schema (relevant fields, see `src/config.rs` for full)

```toml
device_address = "C1:A1:02:…"   # optional; auto-scan if absent
initial_mode = "disabled"       # "disabled" | "mouse"
scan_timeout_secs = 15
ipc_socket = "/run/user/1000/myo-mouse.sock"

[imu]
pointing_mode = "gyro"          # gyro (default) | quaternion
gyro_x_axis = "y"               # x | y | z   (which gyro axis drives cursor X)
gyro_y_axis = "z"
gyro_invert_x = false
gyro_invert_y = false
deadzone_deg_s = 25.0
sensitivity = 0.18              # tuned for 3840-wide screens
curve_exponent = 1.4
one_euro_min_cutoff = 0.4
one_euro_beta = 0.10
max_delta = 80

[gestures]
pose_hold_ms = 80
safety_double_tap_disable = false
engagement_required = true      # ← critical default

[gestures.bindings]
fist = "left_button_hold"
fingers_spread = "engage_pointer"   # ← critical default
wave_in = "scroll_up"
wave_out = "scroll_down"
custom = [
  { raw_hex = 0x0400, name = "thumb_pinch", action = "right_click" },
]
```

`PoseAction` enum (in `src/config.rs`): `none | left_click | right_click |
middle_click | left_button_hold | scroll_up | scroll_down | recenter |
engage_pointer`.

### GUI / TUI Reset Defaults

GUI button "reset to defaults", Ctrl+0, or TUI capital `R`. Wipes
`ImuConfig + PoseBindings + safety_double_tap_disable + engagement_required`
to `Default::default()` and pushes to daemon. Does **not** auto-save —
user clicks "save config" or completes calibration to persist.

---

## Calibration Wizard (the visible UX)

`src/bin/gui.rs::calibration_view`. Four stages:

| Stage      | Auto-advances when                    | Visual                                                                                                                                                                                                                        |
| ---------- | ------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1 — Rest   | 50 consecutive at_rest frames (~2 s)  | live `\|gyro\|` bar, per-axis raw gyro readouts, bias estimate with green/amber/orange tint, `\|accel\|≈1g` ground-truth check                                                                                                |
| 2 — Engage | 75 consecutive engaged frames (~3 s)  | `EngagementCircle` canvas: filled disc with clockwise green sweep ring + countdown text + "ENGAGED/idle" label                                                                                                                |
| 3 — Motion | **manual** (user clicks "continue →") | `MotionPlot` canvas: crosshair + 4 quadrants that fill green + fading cyan trail of recent dx/dy. Inline axis-mapping controls (X/Y picker + invert toggles) push changes live. "↻ reset quadrants" button clears and retries |
| 4 — Done   | terminal                              | summary + Done/Restart buttons. "continue →" from stage 3 also triggered a `SaveConfig` so tweaks are on disk                                                                                                                 |

Calibration enters by setting the daemon's mode to `Disabled` (so cursor
doesn't fly during stages 1–3). Stage 3 still receives real `(dx, dy)` in
telemetry because the IMU pipeline runs unconditionally — only the **uinput
cursor write** is gated on `pointer_active`. See `src/main.rs`
`handle_ble_event` around the `Imu` arm.

---

## Build & Run

```bash
# Dev shell (NixOS):
nix develop

# Inside the dev shell:
cargo build --features 'gui tui'
cargo test --features 'gui tui'
cargo clippy --all-targets --features 'gui tui' -- -D warnings
cargo fmt    # OR  nix fmt    # both must agree (treefmt-nix pins rustfmt)

# Full CI (mirrors Hydra):
nix flake check

# Run individual bins:
nix run .#daemon    # myo-mouse — needs uinput + bluetooth perms
nix run .#gui       # myo-mouse-gui — wrapped with LD_LIBRARY_PATH
# TUI: cargo run --features tui --bin myo-mouse-tui    (no nix run target)
```

`--enable-mouse` CLI flag forces initial mode to `Mouse` for debugging.
Default is `Disabled` — the UI is the source of truth for mode changes.

### Daemon CLI

```
myo-mouse [OPTIONS]
  -c, --config <FILE>
  -d, --device <ADDR>             BLE MAC of the band (overrides config)
  -l, --log-level <LEVEL>         default: info
      --ipc-socket <PATH|none>    override $XDG_RUNTIME_DIR/myo-mouse.sock
      --enable-mouse              force initial mode = Mouse
```

`RUST_LOG=info` or `=debug` gives more detail; the daemon logs
`Classifier event: Pose(pose_0xNNNN)` so users can verify firmware-reported
hex matches their custom-pose bindings.

---

## Test Coverage

55 unit tests at last count, all green on `nix flake check`. Highlights:

- **`src/protocol.rs`**: round-trip parses, hex/decimal pose interpretation,
  LE byte-order regression guards (gravity-on-accel + fingers-spread).
- **`src/imu.rs`**: deadzone math, settle/spike/rest behavior, quaternion
  yaw/pitch extraction, axis-sign flips for the four arm/x-direction
  combinations, auto-bias-recovery from a +5 deg/s offset, rest-gate
  hysteresis (no flapping inside the 25–35 dead-band), quaternion-mode
  drift suppression.
- **`src/gestures.rs`**: default-disabled, pose-fired actions in Mouse
  mode, custom-pose engagement, engagement-gated `pointer_active`,
  safety double-tap path, engagement-in-Disabled-mode (the calibration
  scenario), custom pose 0x1024 binding round-trip.
- **`src/ipc.rs`**: IMU/Mode/Recenter/ImuConfig/custom-pose-bindings round
  trips through capnp.
- **`src/config.rs`**: save/load round-trip preserves every field; first
  save creates parent dir.
- **`src/filters.rs`**: 1€ filter convergence, jitter attenuation, fast-ramp
  tracking, reset.

What's **not** covered by tests yet: BLE reconnect logic, uinput write
errors, GUI/TUI interaction (no end-to-end UI tests).

---

## Open Work

Listed in rough priority order. Each item is a candidate for its own
`writing-plans` plan; the bullets give a future agent enough context to
brainstorm before planning.

### P0 — Raw IMU mode + own Mahony/Madgwick fusion

The big lever for `imu_calibrated: 0` bands. The firmware's IMU is
sending us pre-fused quaternion + filtered accel/gyro. With raw mode
(`myohw_imu_mode_send_raw = 0x04` from `vendor/myohw.h`), we get the
sensor's actual raw samples and can run our own fusion that doesn't rely
on the firmware's broken calibration. Likely produces a _much_ smoother
cursor under poor conditions.

Sketch:

- Add `ImuMode::SendRaw` to the command builder in `protocol.rs` (already
  in the enum, just not used).
- Add a fusion module (Mahony is simpler than Madgwick and good enough).
- Add `PointingMode::Stable` (or rename Gyro) that consumes the
  internally-fused orientation rather than firmware's.
- A/B vs. current pipeline; keep current as fallback.

### P1 — MotionEventCharacteristic 0x0502 (hardware tap events)

The band emits `tap_direction + tap_count` events when the user taps the
band itself. These could be wired as a faster click source alongside the
touchpad. See `vendor/myohw.h::myohw_motion_event_t`. Subscribe to
char `0x0502` in `src/ble.rs`, parse via a new function in `protocol.rs`,
expose as `MyoEvent::Tap{direction, count}`, route through
`gestures::handle_event`.

### P1 — EMG service (200 Hz) for click intent

`vendor/myohw.h` documents 8 EMG channels at 200 Hz across four
characteristics (`0x0105`/`0x0205`/`0x0305`/`0x0405`). RMS across channels
detects a clench _much_ faster than the pose classifier (~50 ms vs
~200 ms). Wire it as an alternative click trigger, gated behind a config
flag because it's noisy.

### P2 — Full GUI tab accessibility

Stock iced 0.14 only makes `text_input` widgets focusable. `pick_list`,
`slider`, `button`, `checkbox` are not in the tab order. Workarounds in
place: Ctrl+letter shortcuts mirror the TUI for all primary actions.

If a future user really needs Tab-cycle across every control, the path is
either:

- Wait for upstream iced to add focus to more widgets, or
- Build an app-level focus state machine (track focused index, visually
  highlight, route Tab/Enter/Space/arrows manually). Significant work; the
  Ctrl+letter approach probably covers 90% of the value.

### P2 — `vibrate2` rich haptics

`vendor/myohw.h::myohw_command_vibrate2 = 0x07` lets us send custom waveforms
(up to 6 steps, each with duration + strength). Currently we only use
`myohw_command_vibrate` (simple short/medium/long). Wire `vibrate2` and
emit it on calibration stage transitions for cleaner haptic feedback.

### P3 — BLE reconnect testing + recovery polish

`src/ble.rs` has reconnect logic but it's not covered by tests. Worth
hardening — power-cycle the band during typical use, verify the daemon
re-establishes cleanly without leaking notifications.

### P3 — Cap'n Proto Daemon mode for headless installs

Right now the daemon and clients always run on the same machine via Unix
socket. Some users would want headless boxes (e.g., a Raspberry Pi
glued to the keyboard) driving a remote desktop. Capnp-RPC over TCP would
unlock that. Out of scope until someone asks.

---

## References

### Authoritative

- `vendor/myohw.h` — official Thalmic Bluetooth spec (Apache-2.0). The
  source of truth for service UUIDs, packet layouts, scale factors,
  command opcodes, pose enums. **Read this before touching `protocol.rs`.**
- `vendor/README.md` — our notes on what we use vs. defer from the spec.

### Memory / context

- `~/.claude/projects/-home-jean-Projects-myo-mouse/memory/MEMORY.md`
  — auto-memory of user identity, project goals, the typing-with-Myo use
  case insight (the critical UX reframing that drove engagement gating).

### External

- "1€ filter" — Casiez et al, 2012. Implementation in `src/filters.rs`.
- `iced` 0.14 docs at `docs.rs/iced/0.14.0`. The migration sweep from
  0.13 → 0.14 lives in commit `3e5ae16`.

---

## Glossary

- **Engagement** — the user holding a pose bound to `PoseAction::EngagePointer`.
  Gates cursor motion when `engagement_required = true`.
- **Pointer-active** — daemon mode is `Mouse` AND (engagement not required
  OR currently engaged). Determines whether IMU deltas actually move the
  uinput cursor. Distinct from `mouse_active` which only reflects mode.
- **Recenter** — invalidate the quaternion-mode `last_yaw`/`last_pitch`
  reference and reset filters. Emitted on engage edge to prevent the
  engaging-pose's arm motion from being re-emitted as cursor delta.
- **Rest gate** — `ImuProcessor.at_rest` flag with hysteresis. While true,
  cursor output is hard-zeroed and bias-tracking runs aggressively.
- **Bias** — per-axis gyro offset estimate (`bias: [f32; 3]`), subtracted
  before any cursor math. Continuously tracked.
- **Arm orientation** — the band reports which arm (Left/Right) and
  X-direction (toward wrist/elbow) it's on after the arm-sync gesture.
  `ArmOrientation::axis_signs()` produces the (sign_x, sign_y) flips that
  map raw axes to "left/right is cursor left/right" regardless of how the
  band is worn.
- **Custom pose** — any classifier-emitted u16 pose code that isn't a
  named variant (Rest/Fist/WaveIn/WaveOut/FingersSpread/DoubleTap/Unknown).
  Stored as `Pose::Custom(u16)`. User-bindable via the GUI/TUI editor.
- **Engagement edge** — the boundary frame on which `is_engage_pose()`
  transitions between false and true. Engagement state changes are
  edge-triggered (not hold-timer-driven) so the user feels instant
  response when making/releasing the pose.

---

## Process Notes for Future Agents

- The user works in `auto` mode and prefers terse responses with no
  trailing summary. Commit when work is green. Don't ask permission for
  routine local actions; do confirm before destructive ops.
- `nix flake check` is the source of truth for "is this ready" — it runs
  build + clippy + fmt + treefmt + pre-commit. Run it before declaring
  victory.
- Commit message style: imperative subject, blank line, body explaining
  _why_ not _what_. Always include the `Co-Authored-By` trailer the
  built-in Bash workflow generates. See `git log --oneline` for the
  established style.
- The user has rebuilt this project multiple times. Don't redo decisions
  unless you have new information; reference this doc and the relevant
  commit instead.
- If you need to add a memory entry about the user or project, follow the
  conventions in the `~/.claude` global instructions — write to the
  project memory dir, update `MEMORY.md` index.
