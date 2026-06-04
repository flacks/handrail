# Handrail Unified Spatial Input Daemon Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Evolve the current Myo mouse daemon into Handrail, the first milestone of a unified Myo + Leap spatial input daemon, while preserving existing Myo pointer behavior.

**Architecture:** Add a stable semantic interaction layer in front of hardware-specific Myo and Leap details. Keep the daemon, Iced GUI, TUI, and IPC shape from the current project, but route mouse output through an adapter and expose device-independent status, events, commands, and raw telemetry. Leap support starts as experimental V4L2 raw capture with testable frame parsing, not SDK-quality hand tracking.

**Out of scope:** Do not add Jarvis code, Jarvis IPC, Jarvis runtime dependencies, or Jarvis flake inputs in this milestone. Jarvis integration is documented as future modular work once Jarvis stabilizes independently.

**Naming:** Use the approved Handrail names throughout this milestone: package and daemon `handrail`, library crate `handrail`, GUI `handrail-gui`, TUI `handrail-tui`, IPC schema `handrail.capnp`, generated schema module `handrail_capnp`, config dir `handrail`, runtime socket `handrail.sock`, and Nix package/module names `handrail`. Do not add `myo-mouse` compatibility aliases unless explicitly requested.

**Execution constraint:** Commit commands in this plan are checkpoint guidance. Do not run them in this session unless the user explicitly asks for commits.

**Tech Stack:** Rust 2024, Tokio, Cap'n Proto, Iced 0.14, `bluer`, `evdev`, `v4l`, Nix flakes/crane/treefmt.

---

## File Structure

- Create `src/spatial.rs`: stable semantic status/event/telemetry types plus Myo translation helpers.
- Create `src/output.rs`: output adapter trait and `UinputPointerOutput` wrapper around the existing virtual mouse.
- Create `src/leap.rs`: experimental Leap V4L2 capture source, frame statistics, and pure frame parsing helpers.
- Modify `src/lib.rs`: export new shared modules for GUI/TUI/client use.
- Modify `src/main.rs`: wire semantic events/status into the daemon loop, move `uinput` writes behind the adapter, and optionally spawn the Leap task.
- Modify `src/config.rs`: add additive source configuration for Myo and Leap without breaking existing config files.
- Rename `proto/myo_mouse.capnp` to `proto/handrail.capnp`: keep the existing IPC schema and add additive telemetry variants for daemon status, interaction events, and raw telemetry.
- Modify `src/ipc.rs`: encode/decode new telemetry variants while keeping existing Myo telemetry variants working.
- Modify `src/bin/gui.rs`: show unified device status and last semantic interaction while preserving the current calibration controls.
- Modify `Cargo.toml`: add the V4L2 capture dependency.
- Modify `flake.nix`: add V4L runtime/dev dependency if the `v4l` crate requires system headers or libs in this environment.
- Modify `config.toml.example`: document the new `[sources]`, `[sources.myo]`, and `[sources.leap]` settings.

## Task 0: Rename Project Surface to Handrail

**Files:**

- Modify: `Cargo.toml`
- Modify: `build.rs`
- Rename: `proto/myo_mouse.capnp` to `proto/handrail.capnp`
- Modify: `src/lib.rs`
- Modify: `src/main.rs`
- Modify: `src/ipc.rs`
- Modify: `src/bin/gui.rs`
- Modify: `src/bin/tui.rs`
- Modify: `src/config.rs`
- Modify: `src/input.rs`
- Modify: `config.toml.example`
- Modify: `flake.nix`
- Modify: `nixos/module.nix`

- [ ] **Step 1: Rename Cargo package, library, and binaries**

In `Cargo.toml`, replace the package, library, and binary names with:

```toml
[package]
name = "handrail"
version = "0.1.0"
edition = "2024"
description = "Unified Myo and Leap spatial input daemon"
license = "MIT"
build = "build.rs"

[lib]
name = "handrail"
path = "src/lib.rs"

[[bin]]
name = "handrail"
path = "src/main.rs"

[[bin]]
name = "handrail-gui"
path = "src/bin/gui.rs"
required-features = ["gui"]

[[bin]]
name = "handrail-tui"
path = "src/bin/tui.rs"
required-features = ["tui"]
```

- [ ] **Step 2: Rename the Cap'n Proto schema and codegen module**

Run: `rtk git mv proto/myo_mouse.capnp proto/handrail.capnp`

In `build.rs`, use the renamed schema:

```rust
fn main() {
    capnpc::CompilerCommand::new()
        .src_prefix("proto")
        .file("proto/handrail.capnp")
        .run()
        .expect("compiling Cap'n Proto schema");
    println!("cargo:rerun-if-changed=proto/handrail.capnp");
}
```

In `src/lib.rs` and `src/main.rs`, rename the generated schema module:

```rust
#[allow(clippy::all)]
#[allow(dead_code)]
#[allow(non_snake_case)]
#[allow(non_camel_case_types)]
#[allow(unused_imports)]
pub mod handrail_capnp {
    include!(concat!(env!("OUT_DIR"), "/handrail_capnp.rs"));
}
```

In `src/ipc.rs`, update the schema import:

```rust
use crate::handrail_capnp as schema;
```

Update the top comment in `proto/handrail.capnp` to say `Handrail daemon IPC`.

- [ ] **Step 3: Rename commands, socket paths, config paths, and UI strings**

Apply these concrete replacements in source and config docs:

```text
myo-mouse -> handrail
myo_mouse -> handrail
myo-mouse-gui -> handrail-gui
myo-mouse-tui -> handrail-tui
myo_mouse_capnp -> handrail_capnp
myo-mouse.sock -> handrail.sock
$XDG_CONFIG_HOME/myo-mouse/config.toml -> $XDG_CONFIG_HOME/handrail/config.toml
$HOME/.config/myo-mouse/config.toml -> $HOME/.config/handrail/config.toml
```

In `src/config.rs`, the default config and socket helpers should use:

```rust
.map(|d| d.join("handrail").join("config.toml"))
```

and:

```rust
Some(dir.join("handrail.sock"))
```

In `src/input.rs`, the virtual input device name should be:

```rust
.name("handrail")
```

In `src/bin/gui.rs`, import the renamed crate:

```rust
use handrail::{config, ipc};
```

In `src/bin/tui.rs`, import from `handrail` instead of `myo_mouse`.

- [ ] **Step 4: Rename Nix package and module surfaces**

In `flake.nix`, rename local package bindings and outputs:

```nix
handrail = craneLib.buildPackage (
  commonArgs
  // {
    inherit cargoArtifacts;
    cargoExtraArgs = "--bin handrail";
  }
);

handrail-gui =
  pkgs.runCommand "handrail-gui"
    {
      nativeBuildInputs = [ pkgs.makeWrapper ];
    }
    ''
      mkdir -p $out/bin
      makeWrapper ${handrail-with-gui}/bin/handrail-gui $out/bin/handrail-gui \
        --prefix LD_LIBRARY_PATH : ${guiLibPath}
      ln -s ${handrail}/bin/handrail $out/bin/handrail
    '';
```

Use `packages.default = handrail`, `packages.daemon = handrail`, `packages.gui = handrail-gui`, `checks = { inherit handrail; ... }`, and `nixosModules.handrail = import ./nixos/module.nix`.

In `nixos/module.nix`, rename the option namespace and service:

```nix
cfg = config.module.handrail;
options.module.handrail = {
  enable = lib.mkEnableOption "Handrail spatial input daemon";
```

Use `inputs.handrail.packages.${pkgs.system}.default`, service name `systemd.user.services.handrail`, executable `bin/handrail`, and `RuntimeDirectory = "handrail"`.

- [ ] **Step 5: Run rename checks**

Run: `rtk cargo test --lib`

Expected: library tests pass after the crate and schema module rename.

Run: `rtk cargo check --bin handrail`

Expected: daemon binary checks successfully.

Run: `rtk cargo check --features gui --bin handrail-gui`

Expected: GUI binary checks successfully.

Run: `rtk cargo check --features tui --bin handrail-tui`

Expected: TUI binary checks successfully.

- [ ] **Step 6: Search for accidental old names in active source**

Run: `rtk grep "myo-mouse|myo_mouse|myo_mouse_capnp|myo-mouse-gui|myo-mouse-tui" Cargo.toml build.rs src proto config.toml.example flake.nix nixos`

Expected: no matches in active source, schema, Nix, or example config. Matches in old handoff docs, `transcript.md`, or local untracked `config.toml` are acceptable and should not block this task.

- [ ] **Step 7: Commit checkpoint**

```bash
rtk git add Cargo.toml build.rs proto/handrail.capnp src config.toml.example flake.nix nixos/module.nix
rtk git commit -m "refactor: rename project to handrail"
```

Do not add local `config.toml`; it is hardware/user config.

## Task 1: Add Semantic Spatial Types

**Files:**

- Create: `src/spatial.rs`
- Modify: `src/lib.rs`

- [ ] **Step 1: Write the semantic type module with unit tests**

Create `src/spatial.rs` with this initial content:

```rust
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    Myo,
    Leap,
}

impl DeviceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            DeviceKind::Myo => "myo",
            DeviceKind::Leap => "leap",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "myo" => Some(DeviceKind::Myo),
            "leap" => Some(DeviceKind::Leap),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceState {
    Disabled,
    Disconnected,
    Connecting,
    Connected,
    Streaming,
    Error,
}

impl DeviceState {
    pub fn as_str(self) -> &'static str {
        match self {
            DeviceState::Disabled => "disabled",
            DeviceState::Disconnected => "disconnected",
            DeviceState::Connecting => "connecting",
            DeviceState::Connected => "connected",
            DeviceState::Streaming => "streaming",
            DeviceState::Error => "error",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "disabled" => Some(DeviceState::Disabled),
            "disconnected" => Some(DeviceState::Disconnected),
            "connecting" => Some(DeviceState::Connecting),
            "connected" => Some(DeviceState::Connected),
            "streaming" => Some(DeviceState::Streaming),
            "error" => Some(DeviceState::Error),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoordinateSpace {
    Device,
    Normalized,
    Desktop,
    Spatial,
}

impl CoordinateSpace {
    pub fn as_str(self) -> &'static str {
        match self {
            CoordinateSpace::Device => "device",
            CoordinateSpace::Normalized => "normalized",
            CoordinateSpace::Desktop => "desktop",
            CoordinateSpace::Spatial => "spatial",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "device" => Some(CoordinateSpace::Device),
            "normalized" => Some(CoordinateSpace::Normalized),
            "desktop" => Some(CoordinateSpace::Desktop),
            "spatial" => Some(CoordinateSpace::Spatial),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceStatus {
    pub kind: DeviceKind,
    pub state: DeviceState,
    pub label: String,
    pub message: String,
    pub battery: Option<u8>,
    pub quality: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonStatus {
    pub mode: String,
    pub devices: Vec<DeviceStatus>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InteractionEvent {
    pub kind: InteractionKind,
    pub source: DeviceKind,
    pub coordinate_space: CoordinateSpace,
    pub confidence: f32,
    pub label: String,
    pub dx: i32,
    pub dy: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InteractionKind {
    Presence,
    Pose,
    Gesture,
    Motion,
    Control,
    Intent,
}

impl InteractionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            InteractionKind::Presence => "presence",
            InteractionKind::Pose => "pose",
            InteractionKind::Gesture => "gesture",
            InteractionKind::Motion => "motion",
            InteractionKind::Control => "control",
            InteractionKind::Intent => "intent",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "presence" => Some(InteractionKind::Presence),
            "pose" => Some(InteractionKind::Pose),
            "gesture" => Some(InteractionKind::Gesture),
            "motion" => Some(InteractionKind::Motion),
            "control" => Some(InteractionKind::Control),
            "intent" => Some(InteractionKind::Intent),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum RawTelemetry {
    Myo { label: String },
    LeapFrame(LeapFrameTelemetry),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LeapFrameTelemetry {
    pub frame: u64,
    pub width: u32,
    pub height: u32,
    pub bytes_used: usize,
    pub mean_luma: f32,
    pub max_luma: u8,
}

pub fn myo_motion_event(dx: i32, dy: i32, active: bool, engaged: bool) -> InteractionEvent {
    InteractionEvent {
        kind: InteractionKind::Motion,
        source: DeviceKind::Myo,
        coordinate_space: CoordinateSpace::Desktop,
        confidence: if active && engaged { 1.0 } else { 0.5 },
        label: if engaged { "myo_pointer_engaged" } else { "myo_pointer_idle" }.into(),
        dx,
        dy,
    }
}

pub fn myo_pose_event(label: String, active: bool) -> InteractionEvent {
    InteractionEvent {
        kind: InteractionKind::Pose,
        source: DeviceKind::Myo,
        coordinate_space: CoordinateSpace::Device,
        confidence: if active { 1.0 } else { 0.8 },
        label,
        dx: 0,
        dy: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enum_string_round_trips() {
        assert_eq!(DeviceKind::parse(DeviceKind::Myo.as_str()), Some(DeviceKind::Myo));
        assert_eq!(DeviceState::parse(DeviceState::Streaming.as_str()), Some(DeviceState::Streaming));
        assert_eq!(CoordinateSpace::parse(CoordinateSpace::Desktop.as_str()), Some(CoordinateSpace::Desktop));
        assert_eq!(InteractionKind::parse(InteractionKind::Motion.as_str()), Some(InteractionKind::Motion));
    }

    #[test]
    fn myo_motion_event_marks_engagement() {
        let event = myo_motion_event(3, -4, true, true);
        assert_eq!(event.kind, InteractionKind::Motion);
        assert_eq!(event.source, DeviceKind::Myo);
        assert_eq!(event.coordinate_space, CoordinateSpace::Desktop);
        assert_eq!(event.dx, 3);
        assert_eq!(event.dy, -4);
        assert_eq!(event.label, "myo_pointer_engaged");
        assert!((event.confidence - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn myo_pose_event_is_device_space() {
        let event = myo_pose_event("Fist".into(), false);
        assert_eq!(event.kind, InteractionKind::Pose);
        assert_eq!(event.coordinate_space, CoordinateSpace::Device);
        assert_eq!(event.label, "Fist");
        assert_eq!(event.dx, 0);
        assert_eq!(event.dy, 0);
    }
}
```

- [ ] **Step 2: Export the module**

Modify `src/lib.rs` so the module list includes `spatial`:

```rust
pub mod config;
pub mod filters;
pub mod ipc;
pub mod protocol;
pub mod spatial;
```

- [ ] **Step 3: Run the new tests and verify they pass**

Run: `rtk cargo test spatial::tests --lib`

Expected: all three `spatial::tests::*` tests pass.

- [ ] **Step 4: Commit**

```bash
rtk git add src/lib.rs src/spatial.rs
rtk git commit -m "feat: add spatial interaction event types"
```

## Task 2: Add Source Configuration Without Breaking Existing Configs

**Files:**

- Modify: `src/config.rs`
- Modify: `config.toml.example`

- [ ] **Step 1: Add failing config tests**

In `src/config.rs`, inside the existing `#[cfg(test)] mod tests`, add these tests before `tempdir_for_test()`:

```rust
    #[test]
    fn config_defaults_enable_myo_and_disable_leap() {
        let cfg = Config::default();
        assert!(cfg.sources.myo.enabled);
        assert!(!cfg.sources.leap.enabled);
        assert_eq!(cfg.sources.leap.device_path.as_deref(), Some("/dev/video5"));
    }

    #[test]
    fn old_config_without_sources_still_loads() {
        let toml = r#"
scan_timeout_secs = 15

[imu]
pointing_mode = "gyro"
deadzone_deg_s = 25.0
sensitivity = 0.18
curve_exponent = 1.4
ema_alpha = 0.3
one_euro_min_cutoff = 0.4
one_euro_beta = 0.10
max_delta = 80

[gestures]
pose_hold_ms = 80
require_unlock = false
safety_double_tap_disable = false
engagement_required = true

[gestures.bindings]
fist = "left_button_hold"
fingers_spread = "engage_pointer"
wave_in = "scroll_up"
wave_out = "scroll_down"
custom = []
"#;
        let cfg: Config = toml::from_str(toml).expect("old config should parse");
        assert!(cfg.sources.myo.enabled);
        assert!(!cfg.sources.leap.enabled);
    }
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `rtk cargo test config::tests::config_defaults_enable_myo_and_disable_leap config::tests::old_config_without_sources_still_loads --lib`

Expected: FAIL because `Config` has no `sources` field.

- [ ] **Step 3: Add source config types**

In `src/config.rs`, add `sources` to `Config` after `ipc_socket`:

```rust
    #[serde(default)]
    pub sources: SourceConfig,
```

Add these types after `OperatingMode`:

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceConfig {
    #[serde(default = "defaults::source_enabled")]
    pub myo: MyoSourceConfig,
    #[serde(default)]
    pub leap: LeapSourceConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MyoSourceConfig {
    #[serde(default = "defaults::enabled")]
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LeapSourceConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "defaults::leap_device_path")]
    pub device_path: Option<String>,
    #[serde(default = "defaults::leap_width")]
    pub width: u32,
    #[serde(default = "defaults::leap_height")]
    pub height: u32,
}

impl Default for SourceConfig {
    fn default() -> Self {
        Self {
            myo: MyoSourceConfig::default(),
            leap: LeapSourceConfig::default(),
        }
    }
}

impl Default for MyoSourceConfig {
    fn default() -> Self {
        Self { enabled: true }
    }
}

impl Default for LeapSourceConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            device_path: defaults::leap_device_path(),
            width: defaults::leap_width(),
            height: defaults::leap_height(),
        }
    }
}
```

In `impl Default for Config`, set the new field:

```rust
            sources: SourceConfig::default(),
```

In `mod defaults`, add:

```rust
    pub fn enabled() -> bool {
        true
    }
    pub fn source_enabled() -> super::MyoSourceConfig {
        super::MyoSourceConfig { enabled: true }
    }
    pub fn leap_device_path() -> Option<String> {
        Some("/dev/video5".into())
    }
    pub fn leap_width() -> u32 {
        640
    }
    pub fn leap_height() -> u32 {
        240
    }
```

- [ ] **Step 4: Update the example config**

In `config.toml.example`, add this section after the IPC socket comments:

```toml
# ─────────────────────────────────────────────────────────────────────────────
# Input sources
# ─────────────────────────────────────────────────────────────────────────────
[sources.myo]
enabled = true

# Leap Motion v1 support is experimental. The controller appears as a UVC/V4L2
# camera on Linux. On ruin it has been observed at /dev/video5 with 640x240 YUYV.
[sources.leap]
enabled = false
device_path = "/dev/video5"
width = 640
height = 240
```

- [ ] **Step 5: Run config tests and verify they pass**

Run: `rtk cargo test config::tests --lib`

Expected: all `config::tests::*` pass.

- [ ] **Step 6: Commit**

```bash
rtk git add src/config.rs config.toml.example
rtk git commit -m "feat: add configurable input sources"
```

## Task 3: Introduce Output Adapter Boundary

**Files:**

- Create: `src/output.rs`
- Modify: `src/lib.rs`
- Modify: `src/main.rs`

- [ ] **Step 1: Add the output adapter module**

Create `src/output.rs`:

```rust
use anyhow::Result;

use crate::input::VirtualMouse;

pub trait PointerOutput {
    fn move_cursor(&mut self, dx: i32, dy: i32) -> Result<()>;
    fn left_button(&mut self, pressed: bool) -> Result<()>;
    fn right_button(&mut self, pressed: bool) -> Result<()>;
    fn middle_button(&mut self, pressed: bool) -> Result<()>;
    fn scroll(&mut self, delta: i32) -> Result<()>;
}

pub struct UinputPointerOutput {
    mouse: VirtualMouse,
}

impl UinputPointerOutput {
    pub fn new() -> Result<Self> {
        Ok(Self {
            mouse: VirtualMouse::new()?,
        })
    }
}

impl PointerOutput for UinputPointerOutput {
    fn move_cursor(&mut self, dx: i32, dy: i32) -> Result<()> {
        self.mouse.move_cursor(dx, dy)
    }

    fn left_button(&mut self, pressed: bool) -> Result<()> {
        self.mouse.left_button(pressed)
    }

    fn right_button(&mut self, pressed: bool) -> Result<()> {
        self.mouse.right_button(pressed)
    }

    fn middle_button(&mut self, pressed: bool) -> Result<()> {
        self.mouse.middle_button(pressed)
    }

    fn scroll(&mut self, delta: i32) -> Result<()> {
        self.mouse.scroll(delta)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct RecordingOutput {
        events: Vec<String>,
    }

    impl PointerOutput for RecordingOutput {
        fn move_cursor(&mut self, dx: i32, dy: i32) -> Result<()> {
            self.events.push(format!("move:{dx}:{dy}"));
            Ok(())
        }
        fn left_button(&mut self, pressed: bool) -> Result<()> {
            self.events.push(format!("left:{pressed}"));
            Ok(())
        }
        fn right_button(&mut self, pressed: bool) -> Result<()> {
            self.events.push(format!("right:{pressed}"));
            Ok(())
        }
        fn middle_button(&mut self, pressed: bool) -> Result<()> {
            self.events.push(format!("middle:{pressed}"));
            Ok(())
        }
        fn scroll(&mut self, delta: i32) -> Result<()> {
            self.events.push(format!("scroll:{delta}"));
            Ok(())
        }
    }

    #[test]
    fn trait_supports_pointer_actions_without_uinput() {
        let mut out = RecordingOutput { events: Vec::new() };
        out.move_cursor(1, -2).unwrap();
        out.left_button(true).unwrap();
        out.scroll(3).unwrap();
        assert_eq!(out.events, vec!["move:1:-2", "left:true", "scroll:3"]);
    }
}
```

- [ ] **Step 2: Export output from the library facade**

Modify `src/lib.rs`:

```rust
pub mod output;
```

- [ ] **Step 3: Use the adapter in the daemon**

In `src/main.rs`, add the module and imports near the existing module list/imports:

```rust
mod output;

use output::{PointerOutput, UinputPointerOutput};
```

Replace:

```rust
use input::VirtualMouse;
```

with no import for `VirtualMouse`.

Replace the mouse construction:

```rust
let mouse = Arc::new(Mutex::new(VirtualMouse::new()?));
```

with:

```rust
let mouse = Arc::new(Mutex::new(UinputPointerOutput::new()?));
```

Update function parameter types in `handle_ble_event`, `apply_actions`, and call sites from:

```rust
mouse: &Arc<Mutex<VirtualMouse>>,
```

to:

```rust
mouse: &Arc<Mutex<UinputPointerOutput>>,
```

- [ ] **Step 4: Run output tests**

Run: `rtk cargo test output::tests --lib`

Expected: `trait_supports_pointer_actions_without_uinput` passes without requiring `/dev/uinput`.

- [ ] **Step 5: Run existing daemon tests**

Run: `rtk cargo test --lib`

Expected: all library tests pass.

- [ ] **Step 6: Commit**

```bash
rtk git add src/lib.rs src/main.rs src/output.rs
rtk git commit -m "feat: route pointer output through adapter"
```

## Task 4: Add Leap Raw Frame Parsing and V4L2 Source

**Files:**

- Modify: `Cargo.toml`
- Modify: `flake.nix`
- Create: `src/leap.rs`
- Modify: `src/lib.rs`

- [ ] **Step 1: Add the Rust dependency**

In `Cargo.toml`, add this dependency near `evdev`:

```toml
# Linux V4L2 capture for Leap Motion v1 raw frames.
v4l = { version = "0.14", features = ["v4l2"] }
```

- [ ] **Step 2: Add V4L development tools to the Nix dev shell**

In `flake.nix`, add `v4l-utils` to `devShells.default.packages` near input debugging tools:

```nix
              pkgs.v4l-utils # v4l2-ctl for Leap Motion raw frame debugging
```

If `rtk cargo check` later fails because the `v4l` crate needs a system library, add `pkgs.libv4l` to `buildInputs`:

```nix
          buildInputs = with pkgs; [
            dbus
            libv4l
          ];
```

- [ ] **Step 3: Add Leap frame parsing tests and implementation**

Create `src/leap.rs`:

```rust
use anyhow::{Context, Result};
use v4l::{buffer::Type, io::mmap::Stream, io::traits::CaptureStream, prelude::*, FourCC};

use crate::spatial::LeapFrameTelemetry;

#[derive(Debug, Clone)]
pub struct LeapConfig {
    pub device_path: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone)]
pub struct LeapFrame {
    pub frame: u64,
    pub width: u32,
    pub height: u32,
    pub bytes: Vec<u8>,
}

pub fn frame_telemetry(frame: u64, width: u32, height: u32, bytes: &[u8]) -> LeapFrameTelemetry {
    let mut sum: u64 = 0;
    let mut max_luma = 0u8;
    let mut samples = 0u64;

    for pair in bytes.chunks_exact(2) {
        let left = pair[0];
        let right = pair[1];
        sum += left as u64 + right as u64;
        max_luma = max_luma.max(left).max(right);
        samples += 2;
    }

    let mean_luma = if samples == 0 {
        0.0
    } else {
        sum as f32 / samples as f32
    };

    LeapFrameTelemetry {
        frame,
        width,
        height,
        bytes_used: bytes.len(),
        mean_luma,
        max_luma,
    }
}

pub fn split_interleaved_stereo(bytes: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let mut left = Vec::with_capacity(bytes.len() / 2);
    let mut right = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        left.push(pair[0]);
        right.push(pair[1]);
    }
    (left, right)
}

pub fn capture_once(config: &LeapConfig) -> Result<LeapFrame> {
    let mut dev = Device::with_path(&config.device_path)
        .with_context(|| format!("failed to open Leap V4L2 device {}", config.device_path))?;

    let mut fmt = dev.format().context("failed to read Leap V4L2 format")?;
    fmt.width = config.width;
    fmt.height = config.height;
    fmt.fourcc = FourCC::new(b"YUYV");
    let fmt = dev.set_format(&fmt).context("failed to set Leap V4L2 format")?;

    let mut stream = Stream::with_buffers(&mut dev, Type::VideoCapture, 4)
        .context("failed to create Leap V4L2 mmap stream")?;
    let (buf, meta) = stream.next().context("failed to capture Leap V4L2 frame")?;

    Ok(LeapFrame {
        frame: meta.sequence as u64,
        width: fmt.width,
        height: fmt.height,
        bytes: buf.to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_interleaved_stereo_splits_left_and_right_bytes() {
        let (left, right) = split_interleaved_stereo(&[1, 10, 2, 20, 3, 30]);
        assert_eq!(left, vec![1, 2, 3]);
        assert_eq!(right, vec![10, 20, 30]);
    }

    #[test]
    fn frame_telemetry_reports_mean_and_max_luma() {
        let t = frame_telemetry(9, 2, 1, &[10, 20, 30, 40]);
        assert_eq!(t.frame, 9);
        assert_eq!(t.width, 2);
        assert_eq!(t.height, 1);
        assert_eq!(t.bytes_used, 4);
        assert_eq!(t.max_luma, 40);
        assert!((t.mean_luma - 25.0).abs() < f32::EPSILON);
    }
}
```

- [ ] **Step 4: Export the Leap module**

Modify `src/lib.rs`:

```rust
pub mod leap;
```

- [ ] **Step 5: Run Leap parsing tests**

Run: `rtk cargo test leap::tests --lib`

Expected: both Leap parsing tests pass and do not require hardware.

- [ ] **Step 6: Run a hardware smoke check on ruin without changing code**

Run: `rtk ssh ruin "v4l2-ctl -d /dev/video5 --stream-mmap --stream-count=1 --verbose"`

Expected: output includes `VIDIOC_STREAMON returned 0` and a `cap dqbuf` line with nonzero `bytesused` for `/dev/video5`. If `/dev/video5` moved, run `rtk ssh ruin "v4l2-ctl --list-devices"` and update local config rather than hard-coding a different path.

- [ ] **Step 7: Commit**

```bash
rtk git add Cargo.toml flake.nix src/lib.rs src/leap.rs
rtk git commit -m "feat: add experimental Leap frame capture"
```

## Task 5: Add IPC Variants for Unified Status, Interactions, and Raw Telemetry

**Files:**

- Modify: `proto/handrail.capnp`
- Modify: `src/ipc.rs`

- [ ] **Step 1: Extend the Cap'n Proto schema additively**

In `proto/handrail.capnp`, add these structs after `BatteryUpdate`:

```capnp
struct DeviceStatusUpdate {
  kind    @0 :Text;      # "myo" | "leap"
  state   @1 :Text;      # "disabled" | "disconnected" | "connecting" | "connected" | "streaming" | "error"
  label   @2 :Text;
  message @3 :Text;
  battery @4 :Int16;     # -1 = unknown, otherwise 0..=100
  quality @5 :Float32;   # -1.0 = unknown, otherwise 0.0..=1.0
}

struct DaemonStatusUpdate {
  mode     @0 :Text;
  devices  @1 :List(DeviceStatusUpdate);
  warnings @2 :List(Text);
}

struct InteractionUpdate {
  kind            @0 :Text;    # see spatial::InteractionKind
  source          @1 :Text;    # see spatial::DeviceKind
  coordinateSpace @2 :Text;    # see spatial::CoordinateSpace
  confidence      @3 :Float32;
  label           @4 :Text;
  dx              @5 :Int32;
  dy              @6 :Int32;
}

struct RawTelemetryUpdate {
  source    @0 :Text;
  label     @1 :Text;
  frame     @2 :UInt64;
  width     @3 :UInt32;
  height    @4 :UInt32;
  bytesUsed @5 :UInt64;
  meanLuma  @6 :Float32;
  maxLuma   @7 :UInt8;
}
```

Then extend the `Telemetry` union without renumbering existing fields:

```capnp
    daemonStatus @5 :DaemonStatusUpdate;
    interaction  @6 :InteractionUpdate;
    rawTelemetry @7 :RawTelemetryUpdate;
```

- [ ] **Step 2: Add IPC round-trip tests first**

In `src/ipc.rs`, inside `#[cfg(test)] mod tests`, add:

```rust
    #[tokio::test]
    async fn interaction_telemetry_round_trips() {
        let original = Telemetry::Interaction(crate::spatial::InteractionEvent {
            kind: crate::spatial::InteractionKind::Motion,
            source: crate::spatial::DeviceKind::Myo,
            coordinate_space: crate::spatial::CoordinateSpace::Desktop,
            confidence: 0.75,
            label: "myo_pointer_engaged".into(),
            dx: 8,
            dy: -3,
        });
        let mut buf: Vec<u8> = Vec::new();
        let mut cursor = Cursor::new(&mut buf);
        write_message(&mut cursor, build_telemetry(&original)).await.unwrap();
        let mut read_cursor = Cursor::new(buf.as_slice());
        let back = read_telemetry(&mut read_cursor).await.unwrap();
        match back {
            Telemetry::Interaction(i) => {
                assert_eq!(i.kind, crate::spatial::InteractionKind::Motion);
                assert_eq!(i.source, crate::spatial::DeviceKind::Myo);
                assert_eq!(i.coordinate_space, crate::spatial::CoordinateSpace::Desktop);
                assert_eq!(i.dx, 8);
                assert_eq!(i.dy, -3);
                assert_eq!(i.label, "myo_pointer_engaged");
            }
            other => panic!("wrong variant: {:?}", other),
        }
    }

    #[tokio::test]
    async fn raw_leap_telemetry_round_trips() {
        let original = Telemetry::RawTelemetry(crate::spatial::RawTelemetry::LeapFrame(
            crate::spatial::LeapFrameTelemetry {
                frame: 11,
                width: 640,
                height: 240,
                bytes_used: 307200,
                mean_luma: 21.5,
                max_luma: 240,
            },
        ));
        let mut buf: Vec<u8> = Vec::new();
        let mut cursor = Cursor::new(&mut buf);
        write_message(&mut cursor, build_telemetry(&original)).await.unwrap();
        let mut read_cursor = Cursor::new(buf.as_slice());
        let back = read_telemetry(&mut read_cursor).await.unwrap();
        match back {
            Telemetry::RawTelemetry(crate::spatial::RawTelemetry::LeapFrame(t)) => {
                assert_eq!(t.frame, 11);
                assert_eq!(t.width, 640);
                assert_eq!(t.height, 240);
                assert_eq!(t.bytes_used, 307200);
                assert_eq!(t.max_luma, 240);
            }
            other => panic!("wrong variant: {:?}", other),
        }
    }
```

- [ ] **Step 3: Run the tests to verify they fail**

Run: `rtk cargo test ipc::tests::interaction_telemetry_round_trips ipc::tests::raw_leap_telemetry_round_trips --lib`

Expected: FAIL because `Telemetry::Interaction` and `Telemetry::RawTelemetry` are not defined.

- [ ] **Step 4: Extend Rust telemetry types**

In `src/ipc.rs`, extend `Telemetry`:

```rust
    DaemonStatus(crate::spatial::DaemonStatus),
    Interaction(crate::spatial::InteractionEvent),
    RawTelemetry(crate::spatial::RawTelemetry),
```

Update `build_telemetry` with new match arms that set the new schema structs. Use each enum's `as_str()` for text fields. For `RawTelemetry::Myo`, set `source = "myo"`, `label`, `frame = 0`, `width = 0`, `height = 0`, `bytesUsed = 0`, `meanLuma = -1.0`, `maxLuma = 0`.

Update `decode_telemetry` with new `Which::DaemonStatus`, `Which::Interaction`, and `Which::RawTelemetry` arms. For unknown strings, default to `DeviceKind::Myo`, `InteractionKind::Intent`, and `CoordinateSpace::Device` so old/future clients do not panic.

- [ ] **Step 5: Run IPC tests**

Run: `rtk cargo test ipc::tests --lib`

Expected: all IPC round-trip tests pass, including old Myo variants.

- [ ] **Step 6: Commit**

```bash
rtk git add proto/handrail.capnp src/ipc.rs
rtk git commit -m "feat: add unified IPC telemetry variants"
```

## Task 6: Wire Semantic Events and Leap Telemetry in the Daemon

**Files:**

- Modify: `src/main.rs`

- [ ] **Step 1: Add semantic interaction sends for Myo IMU and pose events**

In `src/main.rs`, add imports:

```rust
use spatial::{DeviceKind, DeviceState, DeviceStatus, RawTelemetry};
```

In the Myo IMU branch after existing `Telemetry::Imu` send, add:

```rust
                let _ = telemetry_tx.send(Telemetry::Interaction(spatial::myo_motion_event(
                    dx,
                    dy,
                    mouse_active,
                    engaged,
                )));
```

In the classifier branch after existing `Telemetry::Pose` send, add:

```rust
            let _ = telemetry_tx.send(Telemetry::Interaction(spatial::myo_pose_event(
                pose_label,
                mouse_active,
            )));
```

If ownership of `pose_label` conflicts with the existing `Telemetry::Pose` send, clone it for the old telemetry:

```rust
                pose: pose_label.clone(),
```

- [ ] **Step 2: Add daemon snapshot status helper**

Add this helper near `SharedState`:

```rust
fn build_daemon_status(
    mode: config::OperatingMode,
    myo_connected: bool,
    myo_address: Option<String>,
    battery: Option<u8>,
    leap_enabled: bool,
    leap_message: String,
) -> spatial::DaemonStatus {
    let mut devices = Vec::new();
    devices.push(DeviceStatus {
        kind: DeviceKind::Myo,
        state: if myo_connected { DeviceState::Connected } else { DeviceState::Disconnected },
        label: myo_address.unwrap_or_else(|| "Myo armband".into()),
        message: if myo_connected { "connected".into() } else { "disconnected".into() },
        battery,
        quality: None,
    });
    devices.push(DeviceStatus {
        kind: DeviceKind::Leap,
        state: if leap_enabled { DeviceState::Connecting } else { DeviceState::Disabled },
        label: "Leap Motion Controller".into(),
        message: leap_message,
        battery: None,
        quality: None,
    });
    spatial::DaemonStatus {
        mode: mode.as_str().into(),
        devices,
        warnings: Vec::new(),
    }
}
```

- [ ] **Step 3: Broadcast unified daemon status on snapshots**

Extend `SharedState` to include Leap state:

```rust
    leap_enabled: bool,
    leap_message: String,
```

Initialize those fields from config:

```rust
        leap_enabled: cfg.sources.leap.enabled,
        leap_message: if cfg.sources.leap.enabled { "starting".into() } else { "disabled".into() },
```

In `ControlMsg::SendSnapshot`, after old status/mode/battery sends, add:

```rust
            let daemon_status = build_daemon_status(
                snap.mode,
                snap.last_status.connected,
                snap.last_status.address.clone(),
                snap.last_battery,
                snap.leap_enabled,
                snap.leap_message.clone(),
            );
            let _ = telemetry_tx.send(Telemetry::DaemonStatus(daemon_status));
```

- [ ] **Step 4: Spawn experimental Leap capture when enabled**

After BLE task spawn, add:

```rust
    if cfg.sources.leap.enabled {
        let telemetry_tx = telemetry_tx.clone();
        let state = state.clone();
        let leap_cfg = leap::LeapConfig {
            device_path: cfg
                .sources
                .leap
                .device_path
                .clone()
                .unwrap_or_else(|| "/dev/video5".into()),
            width: cfg.sources.leap.width,
            height: cfg.sources.leap.height,
        };
        tokio::task::spawn_blocking(move || match leap::capture_once(&leap_cfg) {
            Ok(frame) => {
                let t = leap::frame_telemetry(frame.frame, frame.width, frame.height, &frame.bytes);
                let _ = telemetry_tx.send(Telemetry::RawTelemetry(RawTelemetry::LeapFrame(t)));
            }
            Err(e) => {
                let _ = telemetry_tx.send(Telemetry::RawTelemetry(RawTelemetry::Myo {
                    label: format!("leap capture failed: {e:#}"),
                }));
                if let Ok(mut guard) = state.try_lock() {
                    guard.leap_message = format!("error: {e:#}");
                }
            }
        });
    }
```

This is intentionally one-frame capture for the first milestone. Continuous streaming belongs in a follow-up task after IPC and GUI can prove the telemetry path.

- [ ] **Step 5: Run daemon build check**

Run: `rtk cargo check --features gui`

Expected: build passes. If `spawn_blocking` cannot use `tokio::sync::Mutex::try_lock` as written, replace that error-state update with a best-effort telemetry-only warning and do not block the milestone on shared Leap status mutation.

- [ ] **Step 6: Run tests**

Run: `rtk cargo test --lib`

Expected: all library tests pass.

- [ ] **Step 7: Commit**

```bash
rtk git add src/main.rs
rtk git commit -m "feat: broadcast unified daemon telemetry"
```

## Task 7: Surface Unified Status in the Iced GUI

**Files:**

- Modify: `src/bin/gui.rs`

- [ ] **Step 1: Add GUI state for unified telemetry**

In `src/bin/gui.rs`, add fields to `struct App` after `battery`:

```rust
    devices: Vec<handrail::spatial::DeviceStatus>,
    last_interaction: String,
    last_leap_frame: String,
```

Initialize them in `App::new()`:

```rust
            devices: Vec::new(),
            last_interaction: "-".into(),
            last_leap_frame: "-".into(),
```

- [ ] **Step 2: Handle new telemetry variants**

In `Message::Telemetry(t)` handling, add match arms:

```rust
                    Telemetry::DaemonStatus(status) => {
                        self.devices = status.devices;
                    }
                    Telemetry::Interaction(event) => {
                        self.last_interaction = format!(
                            "{} from {} ({:.0}%): {} dx={} dy={}",
                            event.kind.as_str(),
                            event.source.as_str(),
                            event.confidence * 100.0,
                            event.label,
                            event.dx,
                            event.dy
                        );
                    }
                    Telemetry::RawTelemetry(handrail::spatial::RawTelemetry::LeapFrame(frame)) => {
                        self.last_leap_frame = format!(
                            "frame {} {}x{} bytes={} mean={:.1} max={}",
                            frame.frame,
                            frame.width,
                            frame.height,
                            frame.bytes_used,
                            frame.mean_luma,
                            frame.max_luma
                        );
                    }
                    Telemetry::RawTelemetry(handrail::spatial::RawTelemetry::Myo { label }) => {
                        self.last_leap_frame = label;
                    }
```

- [ ] **Step 3: Render the new status lines**

In `fn view(&self)`, near the existing lines that show `status`, `battery`, and `last pose`, add:

```rust
                text(format!("last interaction: {}", self.last_interaction)).size(14),
                text(format!("last leap frame: {}", self.last_leap_frame)).size(14),
```

Add a simple device summary before the mode buttons:

```rust
        let device_summary = if self.devices.is_empty() {
            column![text("devices: waiting for daemon snapshot").size(14)].spacing(4)
        } else {
            self.devices.iter().fold(column![].spacing(4), |col, device| {
                col.push(text(format!(
                    "{}: {} - {}",
                    device.kind.as_str(),
                    device.state.as_str(),
                    device.message
                )).size(14))
            })
        };
```

Then include `device_summary` in the top-level column near the existing status block.

- [ ] **Step 4: Run GUI check**

Run: `rtk cargo check --features gui --bin handrail-gui`

Expected: GUI binary compiles.

- [ ] **Step 5: Run library tests**

Run: `rtk cargo test --lib`

Expected: all library tests pass.

- [ ] **Step 6: Commit**

```bash
rtk git add src/bin/gui.rs
rtk git commit -m "feat: show unified input status in gui"
```

## Task 8: Final Verification and Documentation Cleanup

**Files:**

- Modify: `docs/superpowers/specs/2026-06-03-unified-spatial-input-daemon-design.md` only if implementation discovers a mismatch.
- Modify: `docs/superpowers/plans/2026-06-03-unified-spatial-input-daemon-implementation.md` only if a plan step had to be corrected during execution.

- [ ] **Step 1: Run full library tests**

Run: `rtk cargo test --lib`

Expected: all tests pass.

- [ ] **Step 2: Run feature checks**

Run: `rtk cargo check --features gui --bin handrail-gui`

Expected: GUI binary checks successfully.

Run: `rtk cargo check --bin handrail`

Expected: daemon binary checks successfully.

- [ ] **Step 3: Run Nix formatting**

Run: `rtk nix fmt`

Expected: formatter exits 0. If it changes files, inspect the diff and include those files in the final commit.

- [ ] **Step 4: Run hardware smoke checks on ruin**

Run: `rtk ssh ruin "v4l2-ctl -d /dev/video5 --stream-mmap --stream-count=1 --verbose"`

Expected: one nonzero Leap frame or a clear device-path error. A device-path error is acceptable only if documented in the final summary with the output of `rtk ssh ruin "v4l2-ctl --list-devices"`.

Run: `rtk ssh ruin "test -w /dev/uinput && printf writable || printf not-writable"`

Expected: `writable`.

- [ ] **Step 5: Run git status and diff review**

Run: `rtk git status --short`

Expected: only intended project files are modified; pre-existing untracked `config.toml` remains uncommitted unless the user explicitly says otherwise.

Run: `rtk git diff --stat`

Expected: changes are limited to the planned Rust, Cap'n Proto, config, Nix, and docs files.

- [ ] **Step 6: Final commit**

```bash
rtk git add Cargo.toml flake.nix config.toml.example proto/handrail.capnp src docs/superpowers/specs/2026-06-03-unified-spatial-input-daemon-design.md docs/superpowers/plans/2026-06-03-unified-spatial-input-daemon-implementation.md
rtk git commit -m "feat: unify Myo and Leap spatial input foundation"
```

Do not add `config.toml`; it is local hardware/user config.

## Self-Review

Spec coverage:

- Stable status/event/command/telemetry streams: Tasks 1, 5, 6, and 7.
- Full `myo-mouse` to Handrail technical rename: Task 0.
- Existing Myo behavior through output adapter: Task 3 and Task 6.
- Iced GUI status/control surface: Task 7.
- Experimental Leap raw telemetry from V4L2: Task 4 and Task 6.
- Leap tracking can remain primitive while schema supports future interactions: Task 1 and Task 5.
- Degraded Myo-only/Leap-only operation: Task 2 source config and Task 6 one-frame Leap task.

Placeholder scan:

- No steps rely on unspecified tests or vague edge-case instructions.

Type consistency:

- `spatial::InteractionEvent`, `spatial::RawTelemetry`, and `spatial::LeapFrameTelemetry` are defined in Task 1 and used consistently by Tasks 4 through 7.
- `PointerOutput` and `UinputPointerOutput` are defined in Task 3 and only used in daemon internals.
- Config source fields are added in Task 2 before daemon wiring uses them in Task 6.
