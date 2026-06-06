# Qt QML GUI Migration Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the existing Iced `handrail-gui` with a Qt 6/QML GUI that preserves current GUI parity, keeps IPC as the only daemon boundary, and delivers the Futurist Lab UI direction on desktop and small Linux screens.

**Architecture:** Rust owns daemon IPC, command ordering, telemetry hydration, autosave semantics, calibration state, scenario scoring, and CXX-Qt QObjects. QML owns layout, rendering, touch/keyboard interaction surfaces, lightweight animation, responsive composition, and visual polish. The migration is staged internally but the completed branch leaves `handrail-gui` as a Qt/QML app and removes Iced.

**Tech Stack:** Rust 2024, Qt 6, CXX-Qt 0.8, QML/Qt Quick Controls, Cap'n Proto IPC, Tokio background IPC task, Nix flakes/crane, existing verification through `rtk nix develop -c <command>`.

---

## Research Notes

- Current CXX-Qt docs use `cxx = "1.0.95"`, `cxx-qt = "0.8"`, `cxx-qt-lib = { version = "0.8", features = ["qt_full"] }`, and `cxx-qt-build = { version = "0.8", features = ["link_qt_object_files"] }`.
- Current CXX-Qt Cargo setup uses `CxxQtBuilder::new_qml_module(QmlModule::new("com.handrail.app").qml_file("qml/Handrail/Main.qml"))`, `.files(["src/gui/qobjects.rs"])`, `.qt_module("Network")`, and `.build()`.
- Current CXX-Qt executable setup uses `QGuiApplication`, `QQmlApplicationEngine`, `QQmlEngine`, `QUrl`, and a resource URL such as `qrc:/qt/qml/<module path>/qml/main.qml`.
- CXX-Qt background-thread updates should use `impl cxx_qt::Threading for HandrailAppModel {}` and `qt_thread().queue(|mut model| { model.as_mut().set_connected(true); })` to mutate QObjects on the Qt event loop.
- Qt dynamic preview images should use the `image://` provider pattern or an equivalent bounded-copy Qt image path; QML `Image { cache: false }` prevents stale provider frames.

## File Structure

- Modify `Cargo.toml`: replace the `iced` optional dependency with CXX-Qt/Qt dependencies under the existing `gui` feature after Qt parity is ready. During early migration tasks, keep Iced until the Qt binary fully replaces it.
- Modify `build.rs`: keep Cap'n Proto generation for all builds; add CXX-Qt/QML generation only when `CARGO_FEATURE_GUI` is set.
- Modify `flake.nix`: include QML/resource files in the source filter, add Qt build/runtime inputs, set `QMAKE`, wrap the GUI with Qt runtime hooks/imports, and keep daemon/NixOS checks.
- Modify `src/lib.rs`: add `#[cfg(feature = "gui")] pub mod gui;` so pure GUI backend tests and Qt bridge objects can live outside the binary.
- Create `src/gui/mod.rs`: feature-gated GUI backend module root.
- Create `src/gui/state.rs`: pure Rust GUI state, telemetry hydration, display-friendly state fields, and command generation.
- Create `src/gui/calibration.rs`: pure calibration/mapping lab state extracted from the Iced binary.
- Create `src/gui/scenario_lab.rs`: move current scenario scoring out of `src/bin/gui/scenario_lab.rs`.
- Create `src/gui/controls.rs`: bounded numeric control semantics used by QML sliders, step buttons, and text entry.
- Create `src/gui/qobjects.rs`: CXX-Qt bridge and QML-facing `HandrailAppModel` QObject.
- Create `src/gui/ipc_task.rs`: Tokio IPC client task that reconnects to the daemon, sends `RequestSnapshot`, forwards commands, and queues model updates on the Qt thread.
- Replace `src/bin/gui.rs`: Qt application entry point, module imports, QML engine setup, IPC task bootstrap.
- Keep `src/bin/gui/mission_control.rs` and `src/bin/gui/scenario_lab.rs` only until the final Iced removal task.
- Create `qml/Handrail/Main.qml`: application shell and page composition.
- Create `qml/Handrail/Theme.qml`: Futurist Lab UI colors, spacing, and typography constants.
- Create `qml/Handrail/components/MetricCard.qml`: reusable live metric card.
- Create `qml/Handrail/components/FineSlider.qml`: robust slider with numeric readout, text entry, and fine-step buttons.
- Create `qml/Handrail/components/StatusChip.qml`: status/quality chip.
- Create `qml/Handrail/components/SignalTrace.qml`: lightweight Canvas/Shape-free trace using simple QML primitives.
- Create `qml/Handrail/pages/MissionControlPage.qml`: mode/source controls, status deck, Myo/Leap diagnostics, pointer controls, gesture controls, scenario strip.
- Create `qml/Handrail/pages/CalibrationPage.qml`: rest/engage/mapping/done wizard.
- Create `qml/Handrail/pages/ScenarioLabPage.qml`: expanded scenario cards and results.
- Modify `docs/superpowers/README.md`: link this implementation plan.

Keep all QML under `qml/Handrail/` so the CXX-Qt `QmlModule` maps cleanly to a single `com.handrail.app` module.

## Task 1: Extract A Pure GUI Backend Before Qt Wiring

**Files:**

- Modify: `src/lib.rs`
- Create: `src/gui/mod.rs`
- Create: `src/gui/state.rs`
- Create: `src/gui/calibration.rs`
- Create: `src/gui/scenario_lab.rs`
- Create: `src/gui/controls.rs`
- Keep unchanged for now: `src/bin/gui.rs`, `src/bin/gui/mission_control.rs`, `src/bin/gui/scenario_lab.rs`

- [ ] **Step 1: Add the GUI module gate**

In `src/lib.rs`, add this line after `pub mod fusion;`:

```rust
#[cfg(feature = "gui")]
pub mod gui;
```

- [ ] **Step 2: Create the GUI module root**

Create `src/gui/mod.rs` with:

```rust
pub mod calibration;
pub mod controls;
pub mod scenario_lab;
pub mod state;

#[cfg(feature = "gui")]
pub mod qobjects;

#[cfg(feature = "gui")]
pub mod ipc_task;
```

- [ ] **Step 3: Write backend command-ordering tests first**

Create `src/gui/state.rs` with these tests and imports first. They should fail because the backend types do not exist yet:

```rust
use crate::config::{GestureConfig, ImuConfig, OperatingMode};
use crate::ipc::Command;
use crate::spatial::{DeviceKind, SourceTarget};

#[cfg(test)]
mod tests {
    use super::*;

    fn command_names(commands: &[Command]) -> Vec<&'static str> {
        commands
            .iter()
            .map(|command| match command {
                Command::SetMode(_) => "set_mode",
                Command::SetImuConfig(_) => "set_imu",
                Command::SetGestureConfig(_) => "set_gesture",
                Command::Recenter => "recenter",
                Command::SaveConfig { .. } => "save",
                Command::Vibrate { .. } => "vibrate",
                Command::RequestSnapshot => "snapshot",
                Command::SetSourceTarget { .. } => "set_source",
            })
            .collect()
    }

    #[test]
    fn imu_updates_autosave_after_live_config_update() {
        let commands = imu_config_commands(ImuConfig::default(), true);

        assert_eq!(command_names(&commands), vec!["set_imu", "save"]);
    }

    #[test]
    fn gesture_updates_autosave_after_live_config_update() {
        let commands = gesture_config_commands(GestureConfig::default(), true);

        assert_eq!(command_names(&commands), vec!["set_gesture", "save"]);
    }

    #[test]
    fn mode_updates_do_not_autosave_startup_mode() {
        let commands = mode_commands(OperatingMode::Mouse);

        assert_eq!(command_names(&commands), vec!["set_mode"]);
    }

    #[test]
    fn source_toggle_autosaves_when_allowed() {
        let commands = source_toggle_commands(DeviceKind::Leap, false, true);

        assert_eq!(command_names(&commands), vec!["set_source", "save"]);
        assert!(matches!(
            commands[0],
            Command::SetSourceTarget {
                source: DeviceKind::Leap,
                target: SourceTarget::Disabled,
            }
        ));
    }

    #[test]
    fn reset_defaults_autosaves_after_both_configs() {
        let commands = reset_defaults_commands(ImuConfig::default(), GestureConfig::default(), true);

        assert_eq!(command_names(&commands), vec!["set_imu", "set_gesture", "save"]);
    }
}
```

- [ ] **Step 4: Run backend tests to verify failure**

Run:

```bash
rtk nix develop -c cargo test --features gui --lib gui::state::tests
```

Expected: FAIL to compile because `imu_config_commands`, `gesture_config_commands`, `mode_commands`, `source_toggle_commands`, and `reset_defaults_commands` are not defined.

- [ ] **Step 5: Implement command helpers**

Add this implementation above the tests in `src/gui/state.rs`:

```rust
fn save_config_command() -> Command {
    Command::SaveConfig { path: None }
}

pub fn commands_with_optional_save(mut commands: Vec<Command>, autosave: bool) -> Vec<Command> {
    if autosave {
        commands.push(save_config_command());
    }
    commands
}

pub fn imu_config_commands(imu: ImuConfig, autosave: bool) -> Vec<Command> {
    commands_with_optional_save(vec![Command::SetImuConfig(imu)], autosave)
}

pub fn gesture_config_commands(gesture: GestureConfig, autosave: bool) -> Vec<Command> {
    commands_with_optional_save(vec![Command::SetGestureConfig(gesture)], autosave)
}

pub fn source_toggle_command(source: DeviceKind, enabled: bool) -> Command {
    Command::SetSourceTarget {
        source,
        target: if enabled {
            SourceTarget::Enabled
        } else {
            SourceTarget::Disabled
        },
    }
}

pub fn source_toggle_commands(source: DeviceKind, enabled: bool, autosave: bool) -> Vec<Command> {
    commands_with_optional_save(vec![source_toggle_command(source, enabled)], autosave)
}

pub fn reset_defaults_commands(imu: ImuConfig, gesture: GestureConfig, autosave: bool) -> Vec<Command> {
    commands_with_optional_save(vec![Command::SetImuConfig(imu), Command::SetGestureConfig(gesture)], autosave)
}

pub fn mode_commands(mode: OperatingMode) -> Vec<Command> {
    vec![Command::SetMode(mode)]
}
```

- [ ] **Step 6: Add telemetry hydration tests**

Append these tests to `src/gui/state.rs`:

```rust
#[test]
fn config_snapshot_hydrates_imu_and_gestures() {
    use crate::config::{PoseAction, PoseBindings};
    use crate::ipc::{ConfigSnapshotTelemetry, Telemetry};

    let mut state = GuiState::new();
    let mut imu = ImuConfig::default();
    imu.sensitivity = 0.31;

    let gestures = GestureConfig {
        pose_hold_ms: 123,
        require_unlock: true,
        safety_double_tap_disable: true,
        engagement_required: false,
        bindings: PoseBindings {
            fist: PoseAction::RightClick,
            ..PoseBindings::default()
        },
    };

    state.apply_telemetry(Telemetry::ConfigSnapshot(ConfigSnapshotTelemetry {
        imu: imu.clone(),
        gestures: gestures.clone(),
    }));

    assert_eq!(state.imu.sensitivity, 0.31);
    assert_eq!(state.gestures.pose_hold_ms, 123);
    assert!(state.gestures.require_unlock);
    assert!(state.gestures.safety_double_tap_disable);
    assert!(!state.gestures.engagement_required);
    assert!(matches!(state.gestures.bindings.fist, PoseAction::RightClick));
}

#[test]
fn gesture_mutation_preserves_legacy_require_unlock_value() {
    let mut state = GuiState::new();
    state.gestures.require_unlock = true;

    let commands = state.set_engagement_required(false);

    let Command::SetGestureConfig(sent) = &commands[0] else {
        panic!("expected first command to set gesture config");
    };
    assert!(sent.require_unlock);
    assert!(!sent.engagement_required);
}
```

- [ ] **Step 7: Implement `GuiState` hydration and gesture mutation**

Add this implementation to `src/gui/state.rs` above the tests:

```rust
use crate::config::{CustomPoseBinding, PoseAction, PoseBindings};
use crate::ipc::{ConfigSnapshotTelemetry, ImuTelemetry, StatusTelemetry, Telemetry};
use crate::spatial::{DeviceStatus, RawTelemetry};
use std::collections::VecDeque;

#[derive(Debug, Clone)]
pub struct GuiState {
    pub mode: OperatingMode,
    pub imu: ImuConfig,
    pub gestures: GestureConfig,
    pub status: String,
    pub last_pose: String,
    pub last_pose_hex: Option<u16>,
    pub last_imu: Option<ImuTelemetry>,
    pub battery: Option<u8>,
    pub devices: Vec<DeviceStatus>,
    pub last_interaction: String,
    pub last_raw_telemetry: String,
    pub last_leap_preview: Option<crate::spatial::LeapPreviewTelemetry>,
    pub last_leap_primitives: Option<crate::spatial::LeapPrimitiveTelemetry>,
    pub autosave_enabled: bool,
    pub new_binding_hex: String,
    pub new_binding_name: String,
    pub new_binding_action: PoseAction,
    pub scenario_samples: VecDeque<crate::gui::scenario_lab::ImuScenarioSample>,
    pub scenario_cards: Vec<crate::gui::scenario_lab::ScenarioCard>,
}

impl GuiState {
    pub fn new() -> Self {
        Self {
            mode: OperatingMode::Disabled,
            imu: ImuConfig::default(),
            gestures: GestureConfig::default(),
            status: "disconnected".into(),
            last_pose: "-".into(),
            last_pose_hex: None,
            last_imu: None,
            battery: None,
            devices: Vec::new(),
            last_interaction: "-".into(),
            last_raw_telemetry: "-".into(),
            last_leap_preview: None,
            last_leap_primitives: None,
            autosave_enabled: true,
            new_binding_hex: "0x0400".into(),
            new_binding_name: String::new(),
            new_binding_action: PoseAction::None,
            scenario_samples: VecDeque::with_capacity(crate::gui::scenario_lab::MOTION_TRAIL_LEN),
            scenario_cards: crate::gui::scenario_lab::default_scenarios(),
        }
    }

    pub fn apply_telemetry(&mut self, telemetry: Telemetry) {
        match telemetry {
            Telemetry::Imu(imu) => {
                if self.scenario_samples.len() == crate::gui::scenario_lab::MOTION_TRAIL_LEN {
                    self.scenario_samples.pop_front();
                }
                self.scenario_samples.push_back(crate::gui::scenario_lab::ImuScenarioSample::from(&imu));
                if let Some(card) = self
                    .scenario_cards
                    .iter_mut()
                    .find(|card| card.title == "Typing nearby")
                {
                    *card = crate::gui::scenario_lab::typing_nearby_card(&self.scenario_samples);
                }
                self.last_imu = Some(imu);
            }
            Telemetry::Pose(pose) => {
                if let Some(hex_str) = pose.pose.split("0x").nth(1) {
                    self.last_pose_hex = u16::from_str_radix(
                        hex_str.trim_end_matches(|c: char| !c.is_ascii_hexdigit()),
                        16,
                    )
                    .ok();
                }
                self.last_pose = pose.pose;
            }
            Telemetry::Status(StatusTelemetry { connected, address, message }) => {
                self.status = match (connected, address) {
                    (true, Some(addr)) => format!("Myo {addr} ({message})"),
                    (false, _) => format!("disconnected ({message})"),
                    (true, None) => format!("connected ({message})"),
                };
            }
            Telemetry::Mode(mode) => self.mode = mode,
            Telemetry::Battery(level) => self.battery = Some(level),
            Telemetry::DaemonStatus(status) => self.devices = status.devices,
            Telemetry::ConfigSnapshot(ConfigSnapshotTelemetry { imu, gestures }) => {
                self.imu = imu;
                self.gestures = gestures;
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
            Telemetry::RawTelemetry(RawTelemetry::LeapFrame(frame)) => {
                self.last_raw_telemetry = format!(
                    "frame {} {}x{} bytes={} mean={:.1} max={}",
                    frame.frame, frame.width, frame.height, frame.bytes_used, frame.mean_luma, frame.max_luma
                );
            }
            Telemetry::RawTelemetry(RawTelemetry::LeapPrimitives(primitive)) => {
                self.last_raw_telemetry = if primitive.presence {
                    format!(
                        "Leap hand {:.0}% centroid=({:.2}, {:.2}) signal={} mean={:.1} max={}",
                        primitive.confidence * 100.0,
                        primitive.centroid_x,
                        primitive.centroid_y,
                        primitive.signal_pixels,
                        primitive.mean_luma,
                        primitive.max_luma
                    )
                } else {
                    format!(
                        "Leap no hand signal={} mean={:.1} max={}",
                        primitive.signal_pixels, primitive.mean_luma, primitive.max_luma
                    )
                };
                self.last_leap_primitives = Some(primitive);
            }
            Telemetry::RawTelemetry(RawTelemetry::LeapPreview(preview)) => {
                self.last_raw_telemetry = format!(
                    "Leap preview frame {} {}x{} threshold={}",
                    preview.frame, preview.preview_width, preview.preview_height, preview.threshold
                );
                self.last_leap_preview = Some(preview);
            }
            Telemetry::RawTelemetry(RawTelemetry::Myo { label }) => self.last_raw_telemetry = label,
        }
    }

    pub fn set_engagement_required(&mut self, required: bool) -> Vec<Command> {
        self.gestures.engagement_required = required;
        gesture_config_commands(self.gestures.clone(), self.autosave_enabled)
    }

    pub fn set_safety_double_tap_disable(&mut self, enabled: bool) -> Vec<Command> {
        self.gestures.safety_double_tap_disable = enabled;
        gesture_config_commands(self.gestures.clone(), self.autosave_enabled)
    }

    pub fn set_mode(&mut self, mode: OperatingMode) -> Vec<Command> {
        self.mode = mode;
        mode_commands(mode)
    }

    pub fn set_source(&self, source: DeviceKind, enabled: bool) -> Vec<Command> {
        source_toggle_commands(source, enabled, self.autosave_enabled)
    }

    pub fn reset_defaults(&mut self) -> Vec<Command> {
        self.imu = ImuConfig::default();
        self.gestures = GestureConfig::default();
        reset_defaults_commands(self.imu.clone(), self.gestures.clone(), self.autosave_enabled)
    }

    pub fn add_custom_binding(&mut self, raw_hex: u16, name: String, action: PoseAction) -> Vec<Command> {
        let name = if name.trim().is_empty() {
            format!("pose_{:#06x}", raw_hex)
        } else {
            name
        };
        self.gestures.bindings.custom.push(CustomPoseBinding { raw_hex, name, action });
        gesture_config_commands(self.gestures.clone(), self.autosave_enabled)
    }

    pub fn set_binding_action(&mut self, slot: BindingSlot, action: PoseAction) -> Vec<Command> {
        match slot {
            BindingSlot::Fist => self.gestures.bindings.fist = action,
            BindingSlot::FingersSpread => self.gestures.bindings.fingers_spread = action,
            BindingSlot::WaveIn => self.gestures.bindings.wave_in = action,
            BindingSlot::WaveOut => self.gestures.bindings.wave_out = action,
            BindingSlot::Custom(index) => {
                if let Some(binding) = self.gestures.bindings.custom.get_mut(index) {
                    binding.action = action;
                }
            }
        }
        gesture_config_commands(self.gestures.clone(), self.autosave_enabled)
    }
}

impl Default for GuiState {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindingSlot {
    Fist,
    FingersSpread,
    WaveIn,
    WaveOut,
    Custom(usize),
}
```

- [ ] **Step 8: Move scenario lab into the library GUI module**

Create `src/gui/scenario_lab.rs` by copying the current contents of `src/bin/gui/scenario_lab.rs`, then change the first line to:

```rust
use crate::ipc::ImuTelemetry;
```

Add this constant near the imports so state code can share the same cap:

```rust
pub const MOTION_TRAIL_LEN: usize = 120;
```

- [ ] **Step 9: Add bounded control semantics tests**

Create `src/gui/controls.rs` with tests first:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slider_press_keeps_existing_value_inside_range() {
        let control = NumericControl::new("Speed", 0.18, 0.02, 0.60, 0.01);

        assert_eq!(control.press_without_drag(), 0.18);
    }

    #[test]
    fn slider_drag_clamps_without_snapping_to_zero() {
        let control = NumericControl::new("Deadzone", 25.0, 0.0, 80.0, 0.5);

        assert_eq!(control.clamped_drag(-100.0), 0.0);
        assert_eq!(control.clamped_drag(31.25), 31.25);
        assert_eq!(control.clamped_drag(100.0), 80.0);
    }

    #[test]
    fn fine_step_uses_declared_increment_and_bounds() {
        let control = NumericControl::new("Smoothness", 0.4, 0.05, 3.0, 0.05);

        assert_eq!(control.step_down(0.06), 0.05);
        assert_eq!(control.step_up(2.98), 3.0);
        assert_eq!(control.step_up(0.40), 0.45);
    }
}
```

- [ ] **Step 10: Implement bounded control semantics**

Add this implementation above the tests in `src/gui/controls.rs`:

```rust
#[derive(Debug, Clone, PartialEq)]
pub struct NumericControl {
    pub label: &'static str,
    pub value: f32,
    pub min: f32,
    pub max: f32,
    pub step: f32,
}

impl NumericControl {
    pub fn new(label: &'static str, value: f32, min: f32, max: f32, step: f32) -> Self {
        Self {
            label,
            value: value.clamp(min, max),
            min,
            max,
            step,
        }
    }

    pub fn press_without_drag(&self) -> f32 {
        self.value
    }

    pub fn clamped_drag(&self, value: f32) -> f32 {
        value.clamp(self.min, self.max)
    }

    pub fn step_up(&self, current: f32) -> f32 {
        snap_to_step((current + self.step).min(self.max), self.step)
    }

    pub fn step_down(&self, current: f32) -> f32 {
        snap_to_step((current - self.step).max(self.min), self.step)
    }
}

fn snap_to_step(value: f32, step: f32) -> f32 {
    if step <= 0.0 {
        return value;
    }
    (value / step).round() * step
}
```

- [ ] **Step 11: Run backend tests to verify pass**

Run:

```bash
rtk nix develop -c cargo test --features gui --lib gui::
```

Expected: PASS for the new `gui::state`, `gui::controls`, and `gui::scenario_lab` tests.

- [ ] **Step 12: Commit the backend extraction**

Run:

```bash
rtk git add src/lib.rs src/gui/mod.rs src/gui/state.rs src/gui/controls.rs src/gui/scenario_lab.rs
rtk git commit -m "refactor: extract gui backend state"
```

## Task 2: Add The Qt/CXX-Qt Skeleton Without Removing Iced Yet

**Files:**

- Modify: `Cargo.toml`
- Modify: `build.rs`
- Modify: `flake.nix`
- Create: `src/gui/qobjects.rs`
- Create: `qml/Handrail/Main.qml`
- Create: `qml/Handrail/Theme.qml`
- Create: `qml/Handrail/components/MetricCard.qml`
- Replace later, not yet: `src/bin/gui.rs`

- [ ] **Step 1: Update Cargo feature dependencies for dual-toolkit staging**

In `Cargo.toml`, keep Iced temporarily and add CXX-Qt dependencies. Replace the current GUI feature/dependency block with:

```toml
# Build the GUI. During the Qt migration this feature temporarily includes both
# the legacy Iced UI and the new Qt/QML stack; the final cleanup removes Iced.
gui = ["iced", "iced/image", "dep:cxx", "dep:cxx-qt", "dep:cxx-qt-lib"]
```

Replace the GUI dependency section with:

```toml
# Legacy GUI, removed after Qt/QML parity.
iced = { version = "0.14", features = ["tokio", "canvas"], optional = true }

# Qt/QML GUI via CXX-Qt.
cxx = { version = "1.0.95", optional = true }
cxx-qt = { version = "0.8", optional = true }
cxx-qt-lib = { version = "0.8", features = ["qt_full"], optional = true }
```

Replace `[build-dependencies]` with:

```toml
[build-dependencies]
capnpc = "0.20"
cxx-qt-build = { version = "0.8", features = ["link_qt_object_files"] }
```

- [ ] **Step 2: Update `build.rs` to run CXX-Qt only for GUI builds**

Replace `build.rs` with:

```rust
use cxx_qt_build::{CxxQtBuilder, QmlModule};

fn main() {
    capnpc::CompilerCommand::new()
        .src_prefix("proto")
        .file("proto/handrail.capnp")
        .run()
        .expect("compiling Cap'n Proto schema");
    println!("cargo:rerun-if-changed=proto/handrail.capnp");

    if std::env::var_os("CARGO_FEATURE_GUI").is_some() {
        CxxQtBuilder::new_qml_module(
            QmlModule::new("com.handrail.app")
                .qml_file("qml/Handrail/Main.qml")
                .qml_file("qml/Handrail/Theme.qml")
                .qml_file("qml/Handrail/components/MetricCard.qml"),
        )
        .qt_module("Network")
        .files(["src/gui/qobjects.rs"])
        .build();

        println!("cargo:rerun-if-changed=qml/Handrail/Main.qml");
        println!("cargo:rerun-if-changed=qml/Handrail/Theme.qml");
        println!("cargo:rerun-if-changed=qml/Handrail/components/MetricCard.qml");
        println!("cargo:rerun-if-changed=src/gui/qobjects.rs");
    }
}
```

- [ ] **Step 3: Write a minimal QObject bridge**

Create `src/gui/qobjects.rs` with:

```rust
use core::pin::Pin;
use cxx_qt_lib::QString;

#[cxx_qt::bridge(namespace = "handrail")]
pub mod ffi {
    impl cxx_qt::Threading for HandrailAppModel {}

    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qproperty(QString, connection_status)]
        #[qproperty(QString, active_mode)]
        #[qproperty(bool, connected)]
        type HandrailAppModel = super::HandrailAppModelRust;

        #[qinvokable]
        #[cxx_name = "setMode"]
        fn set_mode(self: Pin<&mut HandrailAppModel>, mode: &QString);
    }
}

#[derive(Default)]
pub struct HandrailAppModelRust {
    connection_status: QString,
    active_mode: QString,
    connected: bool,
}

impl ffi::HandrailAppModel {
    pub fn set_mode(mut self: Pin<&mut Self>, mode: &QString) {
        self.as_mut().set_active_mode(mode.clone());
    }
}
```

- [ ] **Step 4: Add minimal QML resources**

Create `qml/Handrail/Theme.qml` with:

```qml
pragma Singleton
import QtQuick

QtObject {
    readonly property color canvas: "#071014"
    readonly property color panel: "#0d1b22"
    readonly property color panelRaised: "#132733"
    readonly property color text: "#e2f7f3"
    readonly property color muted: "#8aa0a6"
    readonly property color cyan: "#54d7ff"
    readonly property color green: "#63f29a"
    readonly property color amber: "#ffb454"
    readonly property int gap: 12
    readonly property int radius: 18
}
```

Create `qml/Handrail/components/MetricCard.qml` with:

```qml
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import com.handrail.app

Frame {
    id: root
    property string label: "Metric"
    property string value: "--"
    property string accent: Theme.cyan

    padding: 14
    background: Rectangle {
        radius: Theme.radius
        color: Theme.panel
        border.width: 1
        border.color: Qt.rgba(0.33, 0.84, 1.0, 0.28)
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 4

        Label {
            text: root.label
            color: Theme.muted
            font.pixelSize: 12
            Layout.fillWidth: true
        }

        Label {
            text: root.value
            color: root.accent
            font.pixelSize: 22
            font.family: "monospace"
            Layout.fillWidth: true
        }
    }
}
```

Create `qml/Handrail/Main.qml` with:

```qml
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import com.handrail.app

ApplicationWindow {
    id: root
    width: 980
    height: 720
    minimumWidth: 360
    minimumHeight: 640
    visible: true
    title: "Handrail Lab"
    color: Theme.canvas

    HandrailAppModel {
        id: appModel
        connectionStatus: "booting"
        activeMode: "disabled"
        connected: false
    }

    ScrollView {
        anchors.fill: parent
        contentWidth: availableWidth

        ColumnLayout {
            width: root.width
            spacing: Theme.gap

            Label {
                text: "Handrail Futurist Lab"
                color: Theme.text
                font.pixelSize: root.width < 520 ? 26 : 34
                Layout.margins: 18
            }

            GridLayout {
                columns: root.width < 620 ? 1 : 3
                columnSpacing: Theme.gap
                rowSpacing: Theme.gap
                Layout.fillWidth: true
                Layout.margins: 18

                MetricCard { label: "IPC"; value: appModel.connectionStatus; accent: Theme.amber; Layout.fillWidth: true }
                MetricCard { label: "Mode"; value: appModel.activeMode; accent: Theme.green; Layout.fillWidth: true }
                MetricCard { label: "Daemon"; value: appModel.connected ? "linked" : "waiting"; accent: Theme.cyan; Layout.fillWidth: true }
            }
        }
    }
}
```

- [ ] **Step 5: Update the flake source filter and Qt inputs**

In `flake.nix`, replace the `nativeBuildInputs`, `buildInputs`, `guiRuntimeLibs`, `guiLibPath`, `src`, `commonArgs`, and `handrail-with-gui` setup with the following shape. Keep surrounding `let` bindings unchanged.

```nix
          nativeBuildInputs = with pkgs; [
            pkg-config
            capnproto
            llvmPackages.libclang
          ];

          qtNativeBuildInputs = with pkgs; [
            qt6.wrapQtAppsHook
          ];

          buildInputs = with pkgs; [
            dbus
          ];

          qtBuildInputs = with pkgs.qt6; [
            qtbase
            qtdeclarative
            qtquickcontrols2
          ];

          src = lib.cleanSourceWith {
            src = ./.;
            filter = path: type:
              (lib.hasSuffix ".capnp" path)
              || (lib.hasSuffix ".qml" path)
              || (lib.hasSuffix ".qrc" path)
              || (craneLib.filterCargoSources path type);
            name = "source";
          };

          commonArgs = {
            inherit src nativeBuildInputs buildInputs;
            LIBCLANG_PATH = libclangPath;
            BINDGEN_EXTRA_CLANG_ARGS = bindgenExtraClangArgs;
          };
```

Update `handrail-with-gui` to include Qt inputs and `QMAKE`:

```nix
          handrail-with-gui = craneLib.buildPackage (
            commonArgs
            // {
              inherit cargoArtifacts;
              cargoExtraArgs = "--features gui";
              nativeBuildInputs = commonArgs.nativeBuildInputs ++ qtNativeBuildInputs;
              buildInputs = commonArgs.buildInputs ++ qtBuildInputs;
              QMAKE = "${pkgs.qt6.qtbase.dev}/bin/qmake";
            }
          );
```

Update `devShells.default` so it includes Qt tools and exposes `QMAKE`:

```nix
          devShells.default = pkgs.mkShell {
            nativeBuildInputs = nativeBuildInputs ++ qtNativeBuildInputs ++ [ config.treefmt.build.wrapper ];
            buildInputs = buildInputs ++ qtBuildInputs;

            packages = [
              rustToolchain
              pkgs.bluez
              pkgs.bluez-tools
              pkgs.evtest
              pkgs.libevdev
              pkgs.v4l-utils
              pkgs.cargo-watch
              pkgs.cargo-expand
              pkgs.qt6.qttools
            ];

            PKG_CONFIG_PATH = "${pkgs.dbus.dev}/lib/pkgconfig";
            LIBCLANG_PATH = libclangPath;
            BINDGEN_EXTRA_CLANG_ARGS = bindgenExtraClangArgs;
            QMAKE = "${pkgs.qt6.qtbase.dev}/bin/qmake";
```

Keep the existing `shellHook` text after those assignments.

- [ ] **Step 6: Run skeleton build checks**

Run:

```bash
rtk nix develop -c cargo check --features gui --bin handrail-gui
```

Expected: PASS if CXX-Qt can find Qt and still compiles the legacy Iced binary.

Run:

```bash
rtk nix develop -c cargo test --features gui --lib gui::state::tests
```

Expected: PASS.

- [ ] **Step 7: Commit the Qt skeleton**

Run:

```bash
rtk git add Cargo.toml Cargo.lock build.rs flake.nix src/lib.rs src/gui/qobjects.rs qml/Handrail/Main.qml qml/Handrail/Theme.qml qml/Handrail/components/MetricCard.qml
rtk git commit -m "build: add cxx qt gui skeleton"
```

## Task 3: Replace The GUI Entry Point And Start IPC From Qt

**Files:**

- Replace: `src/bin/gui.rs`
- Create: `src/gui/ipc_task.rs`
- Modify: `src/gui/qobjects.rs`
- Modify: `qml/Handrail/Main.qml`

- [ ] **Step 1: Write IPC queue tests**

Add these tests to `src/gui/ipc_task.rs` first:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::Command;
    use tokio::sync::mpsc;

    #[tokio::test]
    async fn command_queue_preserves_order() {
        let (tx, mut rx) = mpsc::channel(4);
        enqueue_commands(&tx, vec![Command::RequestSnapshot, Command::SaveConfig { path: None }]).await;

        assert!(matches!(rx.recv().await, Some(Command::RequestSnapshot)));
        assert!(matches!(rx.recv().await, Some(Command::SaveConfig { path: None })));
    }
}
```

- [ ] **Step 2: Implement the command queue helper and IPC task skeleton**

Create `src/gui/ipc_task.rs` with:

```rust
use crate::ipc::{self, Command, Telemetry};
use std::path::PathBuf;
use tokio::net::UnixStream;
use tokio::sync::mpsc;
use tokio_util::compat::{TokioAsyncReadCompatExt, TokioAsyncWriteCompatExt};

pub async fn enqueue_commands(tx: &mpsc::Sender<Command>, commands: Vec<Command>) {
    for command in commands {
        if tx.send(command).await.is_err() {
            return;
        }
    }
}

pub async fn run_ipc_loop(
    socket_path: PathBuf,
    mut command_rx: mpsc::Receiver<Command>,
    telemetry_tx: mpsc::Sender<Telemetry>,
) {
    loop {
        match UnixStream::connect(&socket_path).await {
            Ok(stream) => {
                let _ = command_rx.send(Command::RequestSnapshot).await;
                run_connected_ipc(stream, &mut command_rx, &telemetry_tx).await;
            }
            Err(_) => tokio::time::sleep(std::time::Duration::from_secs(2)).await,
        }
    }
}

async fn run_connected_ipc(
    stream: UnixStream,
    command_rx: &mut mpsc::Receiver<Command>,
    telemetry_tx: &mpsc::Sender<Telemetry>,
) {
    let (read_half, write_half) = stream.into_split();
    let mut reader = read_half.compat();
    let mut writer = write_half.compat_write();

    loop {
        tokio::select! {
            telemetry = ipc::read_telemetry(&mut reader) => {
                match telemetry {
                    Ok(telemetry) => {
                        if telemetry_tx.send(telemetry).await.is_err() {
                            return;
                        }
                    }
                    Err(_) => return,
                }
            }
            command = command_rx.recv() => {
                match command {
                    Some(command) => {
                        let message = ipc::build_command(&command);
                        if ipc::write_message(&mut writer, message).await.is_err() {
                            return;
                        }
                    }
                    None => return,
                }
            }
        }
    }
}
```

If `command_rx.send(Command::RequestSnapshot)` fails to compile because `mpsc::Receiver` cannot send, fix it by sending `RequestSnapshot` directly to the writer after the split:

```rust
let snapshot = ipc::build_command(&Command::RequestSnapshot);
if ipc::write_message(&mut writer, snapshot).await.is_err() {
    return;
}
```

- [ ] **Step 3: Replace the binary entry point with Qt**

Replace `src/bin/gui.rs` with:

```rust
use cxx_qt::casting::Upcast;
use cxx_qt_lib::{QGuiApplication, QQmlApplicationEngine, QQmlEngine, QUrl};
use std::pin::Pin;

pub mod gui {
    pub use handrail::gui::*;
}

fn main() {
    let mut app = QGuiApplication::new();
    let mut engine = QQmlApplicationEngine::new();

    if let Some(engine) = engine.as_mut() {
        engine.load(&QUrl::from("qrc:/qt/qml/com/handrail/app/qml/Handrail/Main.qml"));
    }

    if let Some(engine) = engine.as_mut() {
        let engine: Pin<&mut QQmlEngine> = engine.upcast_pin();
        engine.on_quit(|_| {}).release();
    }

    if let Some(app) = app.as_mut() {
        app.exec();
    }
}
```

- [ ] **Step 4: Run Qt binary compile check**

Run:

```bash
rtk nix develop -c cargo check --features gui --bin handrail-gui
```

Expected: PASS. If `qrc:/qt/qml/com/handrail/app/qml/Handrail/Main.qml` is wrong, inspect the generated resource path from CXX-Qt and update only the path string.

- [ ] **Step 5: Add a QML smoke test command to the plan notes**

Run this manually from the dev shell:

```bash
rtk nix develop -c env QT_QPA_PLATFORM=offscreen cargo run --features gui --bin handrail-gui
```

Expected: the process starts without QML import errors. Stop it with Ctrl+C after startup logs show no engine load failure.

- [ ] **Step 6: Commit the Qt entry point**

Run:

```bash
rtk git add src/bin/gui.rs src/gui/ipc_task.rs src/gui/qobjects.rs qml/Handrail/Main.qml
rtk git commit -m "feat: launch handrail gui with qt qml"
```

## Task 4: Port Mode, Source, Snapshot, And Status Controls

**Files:**

- Modify: `src/gui/qobjects.rs`
- Modify: `src/gui/state.rs`
- Modify: `qml/Handrail/Main.qml`
- Create: `qml/Handrail/components/StatusChip.qml`
- Create: `qml/Handrail/pages/MissionControlPage.qml`

- [ ] **Step 1: Add QObject property coverage tests through pure state**

Add these tests to `src/gui/state.rs`:

```rust
#[test]
fn mode_and_source_controls_generate_daemon_commands() {
    let mut state = GuiState::new();

    let mode = state.set_mode(OperatingMode::Mouse);
    let source = state.set_source(DeviceKind::Myo, false);

    assert!(matches!(mode[0], Command::SetMode(OperatingMode::Mouse)));
    assert!(matches!(
        source[0],
        Command::SetSourceTarget {
            source: DeviceKind::Myo,
            target: SourceTarget::Disabled,
        }
    ));
}
```

- [ ] **Step 2: Extend `HandrailAppModel` properties**

In `src/gui/qobjects.rs`, add these properties to `HandrailAppModel`:

```rust
#[qproperty(QString, myo_state)]
#[qproperty(QString, leap_state)]
#[qproperty(QString, myo_message)]
#[qproperty(QString, leap_message)]
#[qproperty(QString, battery_text)]
#[qproperty(bool, myo_enabled)]
#[qproperty(bool, leap_enabled)]
```

Add invokables:

```rust
#[qinvokable]
#[cxx_name = "setSourceEnabled"]
fn set_source_enabled(self: Pin<&mut HandrailAppModel>, source: &QString, enabled: bool);

#[qinvokable]
#[cxx_name = "recenter"]
fn recenter(self: Pin<&mut HandrailAppModel>);

#[qinvokable]
#[cxx_name = "saveConfig"]
fn save_config(self: Pin<&mut HandrailAppModel>);
```

Add corresponding Rust fields to `HandrailAppModelRust`:

```rust
myo_state: QString,
leap_state: QString,
myo_message: QString,
leap_message: QString,
battery_text: QString,
myo_enabled: bool,
leap_enabled: bool,
```

- [ ] **Step 3: Wire invokables to pending commands**

Add a command sender field to `HandrailAppModelRust`:

```rust
command_tx: Option<tokio::sync::mpsc::Sender<crate::ipc::Command>>,
state: crate::gui::state::GuiState,
```

Implement invokables with non-blocking `try_send`:

```rust
impl ffi::HandrailAppModel {
    pub fn set_source_enabled(mut self: Pin<&mut Self>, source: &QString, enabled: bool) {
        let source = source.to_string();
        let source = match source.as_str() {
            "myo" => crate::spatial::DeviceKind::Myo,
            "leap" => crate::spatial::DeviceKind::Leap,
            _ => return,
        };
        let commands = self.as_mut().rust_mut().state.set_source(source, enabled);
        self.as_mut().send_commands(commands);
    }

    pub fn recenter(mut self: Pin<&mut Self>) {
        self.as_mut().send_commands(vec![crate::ipc::Command::Recenter]);
    }

    pub fn save_config(mut self: Pin<&mut Self>) {
        self.as_mut().send_commands(vec![crate::ipc::Command::SaveConfig { path: None }]);
    }

    fn send_commands(mut self: Pin<&mut Self>, commands: Vec<crate::ipc::Command>) {
        let Some(tx) = self.as_ref().rust().command_tx.clone() else {
            return;
        };
        for command in commands {
            let _ = tx.try_send(command);
        }
    }
}
```

- [ ] **Step 4: Add the mission control QML page**

Create `qml/Handrail/components/StatusChip.qml` with:

```qml
import QtQuick
import QtQuick.Controls
import com.handrail.app

Label {
    id: root
    property string tone: "amber"
    padding: 8
    color: Theme.text
    font.pixelSize: 12
    background: Rectangle {
        radius: 999
        color: tone === "green" ? Qt.rgba(0.39, 0.95, 0.60, 0.16)
             : tone === "cyan" ? Qt.rgba(0.33, 0.84, 1.0, 0.16)
             : Qt.rgba(1.0, 0.70, 0.33, 0.16)
        border.width: 1
        border.color: tone === "green" ? Theme.green : tone === "cyan" ? Theme.cyan : Theme.amber
    }
}
```

Create `qml/Handrail/pages/MissionControlPage.qml` with:

```qml
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import com.handrail.app

ColumnLayout {
    id: root
    property var appModel
    spacing: Theme.gap

    RowLayout {
        Layout.fillWidth: true
        spacing: Theme.gap

        Button { text: "Disabled"; onClicked: appModel.setMode("disabled") }
        Button { text: "Mouse"; onClicked: appModel.setMode("mouse") }
        Button { text: appModel.myoEnabled ? "Myo Off" : "Myo On"; onClicked: appModel.setSourceEnabled("myo", !appModel.myoEnabled) }
        Button { text: appModel.leapEnabled ? "Leap Off" : "Leap On"; onClicked: appModel.setSourceEnabled("leap", !appModel.leapEnabled) }
        Button { text: "Recenter"; onClicked: appModel.recenter() }
        Button { text: "Save"; onClicked: appModel.saveConfig() }
    }

    GridLayout {
        columns: root.width < 620 ? 1 : 3
        Layout.fillWidth: true
        rowSpacing: Theme.gap
        columnSpacing: Theme.gap

        MetricCard { label: "IPC"; value: appModel.connectionStatus; accent: Theme.amber; Layout.fillWidth: true }
        MetricCard { label: "Myo"; value: appModel.myoState + " / " + appModel.myoMessage; accent: Theme.cyan; Layout.fillWidth: true }
        MetricCard { label: "Leap"; value: appModel.leapState + " / " + appModel.leapMessage; accent: Theme.green; Layout.fillWidth: true }
    }
}
```

Update `qml/Handrail/Main.qml` to replace the inline grid with:

```qml
MissionControlPage {
    appModel: appModel
    width: root.width
    Layout.fillWidth: true
    Layout.margins: 18
}
```

- [ ] **Step 5: Run mode/source checks**

Run:

```bash
rtk nix develop -c cargo test --features gui --lib gui::state::tests::mode_and_source_controls_generate_daemon_commands
```

Expected: PASS.

Run:

```bash
rtk nix develop -c cargo check --features gui --bin handrail-gui
```

Expected: PASS.

- [ ] **Step 6: Commit mode/source controls**

Run:

```bash
rtk git add src/gui/qobjects.rs src/gui/state.rs qml/Handrail/Main.qml qml/Handrail/components/StatusChip.qml qml/Handrail/pages/MissionControlPage.qml
rtk git commit -m "feat: port gui status and source controls"
```

## Task 5: Port Myo Pointer Controls And Diagnostics

**Files:**

- Modify: `src/gui/state.rs`
- Modify: `src/gui/qobjects.rs`
- Modify: `qml/Handrail/components/FineSlider.qml`
- Modify: `qml/Handrail/pages/MissionControlPage.qml`

- [ ] **Step 1: Add Myo tuning tests**

Add these tests to `src/gui/state.rs`:

```rust
#[test]
fn myo_pointer_tuning_preserves_other_imu_fields_and_autosaves() {
    let mut state = GuiState::new();
    state.imu.roll_calibration_valid = true;
    state.imu.roll_calibration_rad = 1.25;

    let commands = state.set_sensitivity(0.33);

    let Command::SetImuConfig(sent) = &commands[0] else {
        panic!("expected imu config command");
    };
    assert_eq!(sent.sensitivity, 0.33);
    assert!(sent.roll_calibration_valid);
    assert_eq!(sent.roll_calibration_rad, 1.25);
    assert!(matches!(commands[1], Command::SaveConfig { path: None }));
}

#[test]
fn max_step_rounds_to_integer_without_zero_reset() {
    let mut state = GuiState::new();

    let commands = state.set_max_delta(42.7);

    let Command::SetImuConfig(sent) = &commands[0] else {
        panic!("expected imu config command");
    };
    assert_eq!(sent.max_delta, 43);
}
```

- [ ] **Step 2: Implement Myo tuning state methods**

Add methods to `impl GuiState` in `src/gui/state.rs`:

```rust
pub fn set_sensitivity(&mut self, value: f32) -> Vec<Command> {
    self.imu.sensitivity = value.clamp(0.02, 0.60);
    imu_config_commands(self.imu.clone(), self.autosave_enabled)
}

pub fn set_deadzone(&mut self, value: f32) -> Vec<Command> {
    self.imu.deadzone_deg_s = value.clamp(0.0, 80.0);
    imu_config_commands(self.imu.clone(), self.autosave_enabled)
}

pub fn set_curve_exponent(&mut self, value: f32) -> Vec<Command> {
    self.imu.curve_exponent = value.clamp(1.0, 2.2);
    imu_config_commands(self.imu.clone(), self.autosave_enabled)
}

pub fn set_one_euro_min_cutoff(&mut self, value: f32) -> Vec<Command> {
    self.imu.one_euro_min_cutoff = value.clamp(0.05, 3.0);
    imu_config_commands(self.imu.clone(), self.autosave_enabled)
}

pub fn set_one_euro_beta(&mut self, value: f32) -> Vec<Command> {
    self.imu.one_euro_beta = value.clamp(0.0, 0.40);
    imu_config_commands(self.imu.clone(), self.autosave_enabled)
}

pub fn set_max_delta(&mut self, value: f32) -> Vec<Command> {
    self.imu.max_delta = value.clamp(10.0, 180.0).round() as i32;
    imu_config_commands(self.imu.clone(), self.autosave_enabled)
}
```

- [ ] **Step 3: Add `FineSlider.qml`**

Create `qml/Handrail/components/FineSlider.qml` with:

```qml
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import com.handrail.app

ColumnLayout {
    id: root
    property string label: "Control"
    property real value: 0
    property real from: 0
    property real to: 1
    property real stepSize: 0.01
    signal committed(real value)

    spacing: 6

    RowLayout {
        Layout.fillWidth: true
        Label { text: root.label; color: Theme.text; Layout.fillWidth: true }
        TextField {
            text: Number(root.value).toFixed(root.stepSize < 0.1 ? 2 : 1)
            inputMethodHints: Qt.ImhFormattedNumbersOnly
            horizontalAlignment: TextInput.AlignRight
            Layout.preferredWidth: 92
            onAccepted: {
                const parsed = Number(text)
                if (!Number.isNaN(parsed)) root.committed(Math.max(root.from, Math.min(root.to, parsed)))
            }
        }
    }

    RowLayout {
        Layout.fillWidth: true
        Button { text: "-"; onClicked: root.committed(Math.max(root.from, root.value - root.stepSize)) }
        Slider {
            id: slider
            from: root.from
            to: root.to
            value: root.value
            stepSize: root.stepSize
            live: false
            Layout.fillWidth: true
            onMoved: root.committed(value)
        }
        Button { text: "+"; onClicked: root.committed(Math.min(root.to, root.value + root.stepSize)) }
    }
}
```

- [ ] **Step 4: Expose Myo properties and invokables through QObject**

Add qproperties for all Myo controls and diagnostics:

```rust
#[qproperty(f32, sensitivity)]
#[qproperty(f32, deadzone)]
#[qproperty(f32, sharpness)]
#[qproperty(f32, smoothness)]
#[qproperty(f32, fast_move_responsiveness)]
#[qproperty(i32, max_step)]
#[qproperty(QString, pointing_mode)]
#[qproperty(QString, gyro_text)]
#[qproperty(QString, accel_text)]
#[qproperty(QString, quaternion_text)]
#[qproperty(QString, gravity_text)]
#[qproperty(QString, roll_text)]
#[qproperty(QString, roll_confidence_text)]
#[qproperty(QString, pre_filter_text)]
#[qproperty(bool, roll_captured)]
```

Add invokables:

```rust
#[qinvokable]
#[cxx_name = "setSensitivity"]
fn set_sensitivity(self: Pin<&mut HandrailAppModel>, value: f32);
#[qinvokable]
#[cxx_name = "setDeadzone"]
fn set_deadzone(self: Pin<&mut HandrailAppModel>, value: f32);
#[qinvokable]
#[cxx_name = "setSharpness"]
fn set_sharpness(self: Pin<&mut HandrailAppModel>, value: f32);
#[qinvokable]
#[cxx_name = "setSmoothness"]
fn set_smoothness(self: Pin<&mut HandrailAppModel>, value: f32);
#[qinvokable]
#[cxx_name = "setFastMoveResponsiveness"]
fn set_fast_move_responsiveness(self: Pin<&mut HandrailAppModel>, value: f32);
#[qinvokable]
#[cxx_name = "setMaxStep"]
fn set_max_step(self: Pin<&mut HandrailAppModel>, value: f32);
```

- [ ] **Step 5: Render Myo control and diagnostics cards in QML**

Append this section inside `MissionControlPage.qml`:

```qml
Frame {
    Layout.fillWidth: true
    padding: 16
    background: Rectangle { radius: Theme.radius; color: Theme.panel; border.color: Qt.rgba(0.33, 0.84, 1.0, 0.24); border.width: 1 }

    ColumnLayout {
        anchors.fill: parent
        spacing: Theme.gap

        Label { text: "Myo Pointer Lab"; color: Theme.text; font.pixelSize: 22 }
        FineSlider { label: "Speed"; value: appModel.sensitivity; from: 0.02; to: 0.60; stepSize: 0.01; onCommitted: appModel.setSensitivity(value); Layout.fillWidth: true }
        FineSlider { label: "Deadzone"; value: appModel.deadzone; from: 0; to: 80; stepSize: 0.5; onCommitted: appModel.setDeadzone(value); Layout.fillWidth: true }
        FineSlider { label: "Sharpness"; value: appModel.sharpness; from: 1.0; to: 2.2; stepSize: 0.05; onCommitted: appModel.setSharpness(value); Layout.fillWidth: true }
        FineSlider { label: "Smoothness"; value: appModel.smoothness; from: 0.05; to: 3.0; stepSize: 0.05; onCommitted: appModel.setSmoothness(value); Layout.fillWidth: true }
        FineSlider { label: "Fast-Move Responsiveness"; value: appModel.fastMoveResponsiveness; from: 0; to: 0.40; stepSize: 0.01; onCommitted: appModel.setFastMoveResponsiveness(value); Layout.fillWidth: true }
        FineSlider { label: "Max Step"; value: appModel.maxStep; from: 10; to: 180; stepSize: 1; onCommitted: appModel.setMaxStep(value); Layout.fillWidth: true }

        GridLayout {
            columns: root.width < 620 ? 1 : 3
            Layout.fillWidth: true
            MetricCard { label: "Gyro"; value: appModel.gyroText; Layout.fillWidth: true }
            MetricCard { label: "Accel"; value: appModel.accelText; Layout.fillWidth: true }
            MetricCard { label: "Roll"; value: appModel.rollText + " / " + appModel.rollConfidenceText; Layout.fillWidth: true }
        }
    }
}
```

- [ ] **Step 6: Run Myo verification**

Run:

```bash
rtk nix develop -c cargo test --features gui --lib gui::state::tests::myo_pointer_tuning_preserves_other_imu_fields_and_autosaves
rtk nix develop -c cargo test --features gui --lib gui::controls::tests
rtk nix develop -c cargo check --features gui --bin handrail-gui
```

Expected: all pass.

- [ ] **Step 7: Commit Myo controls**

Run:

```bash
rtk git add src/gui/state.rs src/gui/qobjects.rs qml/Handrail/components/FineSlider.qml qml/Handrail/pages/MissionControlPage.qml
rtk git commit -m "feat: port myo pointer controls to qt"
```

## Task 6: Port Leap Diagnostics And Preview

**Files:**

- Modify: `src/gui/state.rs`
- Modify: `src/gui/qobjects.rs`
- Create: `qml/Handrail/components/LeapPreview.qml`
- Modify: `qml/Handrail/pages/MissionControlPage.qml`

- [ ] **Step 1: Add Leap hydration tests**

Add tests to `src/gui/state.rs`:

```rust
#[test]
fn leap_preview_hydrates_latest_frame_metadata() {
    use crate::spatial::{LeapPreviewTelemetry, RawTelemetry};

    let mut state = GuiState::new();
    state.apply_telemetry(Telemetry::RawTelemetry(RawTelemetry::LeapPreview(LeapPreviewTelemetry {
        frame: 6,
        source_width: 640,
        source_height: 240,
        preview_width: 3,
        preview_height: 1,
        left_rgba: vec![5, 5, 5, 255, 6, 6, 6, 255, 7, 7, 7, 255],
        right_rgba: vec![8, 8, 8, 255, 9, 9, 9, 255, 10, 10, 10, 255],
        threshold: 55,
    })));

    let preview = state.last_leap_preview.as_ref().expect("preview stored");
    assert_eq!(preview.frame, 6);
    assert_eq!(preview.threshold, 55);
    assert_eq!(state.last_raw_telemetry, "Leap preview frame 6 3x1 threshold=55");
}
```

- [ ] **Step 2: Expose Leap properties through QObject**

Add qproperties:

```rust
#[qproperty(QString, leap_preview_source_left)]
#[qproperty(QString, leap_preview_source_right)]
#[qproperty(QString, leap_frame_text)]
#[qproperty(QString, leap_presence_text)]
#[qproperty(QString, leap_centroid_text)]
#[qproperty(QString, leap_confidence_text)]
#[qproperty(QString, leap_absence_reason)]
```

Use an image provider or bounded `image://handrail-leap/left/<frame>` source. The model must update the source string with the frame number so QML reloads the provider image.

- [ ] **Step 3: Add Leap preview QML**

Create `qml/Handrail/components/LeapPreview.qml` with:

```qml
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import com.handrail.app

Frame {
    id: root
    property string leftSource: ""
    property string rightSource: ""
    property string frameText: "waiting"
    property string presenceText: "unknown"

    padding: 14
    background: Rectangle { radius: Theme.radius; color: Theme.panel; border.color: Qt.rgba(0.39, 0.95, 0.60, 0.22); border.width: 1 }

    ColumnLayout {
        anchors.fill: parent
        spacing: Theme.gap
        Label { text: "Leap Infrared Preview"; color: Theme.text; font.pixelSize: 20 }
        RowLayout {
            Layout.fillWidth: true
            Image { source: root.leftSource; cache: false; fillMode: Image.PreserveAspectFit; Layout.fillWidth: true; Layout.preferredHeight: 120 }
            Image { source: root.rightSource; cache: false; fillMode: Image.PreserveAspectFit; Layout.fillWidth: true; Layout.preferredHeight: 120 }
        }
        Label { text: root.frameText + " / " + root.presenceText; color: Theme.muted; wrapMode: Text.WordWrap; Layout.fillWidth: true }
    }
}
```

- [ ] **Step 4: Add Leap panel to mission control**

Append this to `MissionControlPage.qml` after the Myo card:

```qml
LeapPreview {
    leftSource: appModel.leapPreviewSourceLeft
    rightSource: appModel.leapPreviewSourceRight
    frameText: appModel.leapFrameText
    presenceText: appModel.leapPresenceText + " " + appModel.leapConfidenceText
    Layout.fillWidth: true
}
```

- [ ] **Step 5: Run Leap checks**

Run:

```bash
rtk nix develop -c cargo test --features gui --lib gui::state::tests::leap_preview_hydrates_latest_frame_metadata
rtk nix develop -c cargo check --features gui --bin handrail-gui
```

Expected: PASS.

- [ ] **Step 6: Commit Leap diagnostics**

Run:

```bash
rtk git add src/gui/state.rs src/gui/qobjects.rs qml/Handrail/components/LeapPreview.qml qml/Handrail/pages/MissionControlPage.qml
rtk git commit -m "feat: port leap diagnostics to qt"
```

## Task 7: Port Gesture Settings And Custom Bindings

**Files:**

- Modify: `src/gui/state.rs`
- Modify: `src/gui/qobjects.rs`
- Create: `qml/Handrail/components/GestureBindings.qml`
- Modify: `qml/Handrail/pages/MissionControlPage.qml`

- [ ] **Step 1: Add custom binding tests**

Add tests to `src/gui/state.rs`:

```rust
#[test]
fn custom_pose_binding_defaults_empty_name_from_hex() {
    let mut state = GuiState::new();

    let commands = state.add_custom_binding(0x1024, String::new(), PoseAction::LeftClick);

    let Command::SetGestureConfig(sent) = &commands[0] else {
        panic!("expected gesture command");
    };
    assert_eq!(sent.bindings.custom[0].raw_hex, 0x1024);
    assert_eq!(sent.bindings.custom[0].name, "pose_0x1024");
    assert!(matches!(sent.bindings.custom[0].action, PoseAction::LeftClick));
}
```

- [ ] **Step 2: Expose gesture properties and invokables**

Add qproperties:

```rust
#[qproperty(bool, engagement_required)]
#[qproperty(bool, safety_double_tap_disable)]
#[qproperty(QString, fist_action)]
#[qproperty(QString, fingers_spread_action)]
#[qproperty(QString, wave_in_action)]
#[qproperty(QString, wave_out_action)]
#[qproperty(QString, last_pose_hex_text)]
#[qproperty(QString, custom_bindings_json)]
```

Add invokables:

```rust
#[qinvokable]
#[cxx_name = "setEngagementRequired"]
fn set_engagement_required(self: Pin<&mut HandrailAppModel>, required: bool);
#[qinvokable]
#[cxx_name = "setSafetyDoubleTapDisable"]
fn set_safety_double_tap_disable(self: Pin<&mut HandrailAppModel>, enabled: bool);
#[qinvokable]
#[cxx_name = "setBuiltInBinding"]
fn set_built_in_binding(self: Pin<&mut HandrailAppModel>, slot: &QString, action: &QString);
#[qinvokable]
#[cxx_name = "addCustomBinding"]
fn add_custom_binding(self: Pin<&mut HandrailAppModel>, raw_hex: &QString, name: &QString, action: &QString);
```

Parse actions with this helper in `src/gui/state.rs`:

```rust
pub fn parse_pose_action(value: &str) -> PoseAction {
    match value {
        "none" => PoseAction::None,
        "left_click" => PoseAction::LeftClick,
        "right_click" => PoseAction::RightClick,
        "middle_click" => PoseAction::MiddleClick,
        "left_button_hold" => PoseAction::LeftButtonHold,
        "scroll_up" => PoseAction::ScrollUp,
        "scroll_down" => PoseAction::ScrollDown,
        "recenter" => PoseAction::Recenter,
        "engage_pointer" => PoseAction::EngagePointer,
        _ => PoseAction::None,
    }
}
```

- [ ] **Step 3: Add gesture QML**

Create `qml/Handrail/components/GestureBindings.qml` with built-in slots and toggles:

```qml
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import com.handrail.app

Frame {
    id: root
    property var appModel
    readonly property var actionOptions: ["none", "left_click", "right_click", "middle_click", "left_button_hold", "scroll_up", "scroll_down", "recenter", "engage_pointer"]

    padding: 16
    background: Rectangle { radius: Theme.radius; color: Theme.panel; border.color: Qt.rgba(1.0, 0.70, 0.33, 0.20); border.width: 1 }

    ColumnLayout {
        anchors.fill: parent
        spacing: Theme.gap
        Label { text: "Gesture Settings"; color: Theme.text; font.pixelSize: 22 }
        CheckBox { text: "Engagement Required"; checked: appModel.engagementRequired; onToggled: appModel.setEngagementRequired(checked) }
        CheckBox { text: "Safety Double-Tap Disable"; checked: appModel.safetyDoubleTapDisable; onToggled: appModel.setSafetyDoubleTapDisable(checked) }

        Repeater {
            model: [
                { label: "Fist Action", slot: "fist", value: appModel.fistAction },
                { label: "Fingers-Spread Action", slot: "fingers_spread", value: appModel.fingersSpreadAction },
                { label: "Wave-In Action", slot: "wave_in", value: appModel.waveInAction },
                { label: "Wave-Out Action", slot: "wave_out", value: appModel.waveOutAction }
            ]
            delegate: RowLayout {
                Layout.fillWidth: true
                Label { text: modelData.label; color: Theme.text; Layout.fillWidth: true }
                ComboBox {
                    model: root.actionOptions
                    currentIndex: Math.max(0, root.actionOptions.indexOf(modelData.value))
                    onActivated: appModel.setBuiltInBinding(modelData.slot, root.actionOptions[currentIndex])
                    Layout.preferredWidth: 220
                }
            }
        }
    }
}
```

- [ ] **Step 4: Add gesture panel to mission control**

Append to `MissionControlPage.qml`:

```qml
GestureBindings {
    appModel: root.appModel
    Layout.fillWidth: true
}
```

- [ ] **Step 5: Run gesture checks**

Run:

```bash
rtk nix develop -c cargo test --features gui --lib gui::state::tests::custom_pose_binding_defaults_empty_name_from_hex
rtk nix develop -c cargo check --features gui --bin handrail-gui
```

Expected: PASS.

- [ ] **Step 6: Commit gesture settings**

Run:

```bash
rtk git add src/gui/state.rs src/gui/qobjects.rs qml/Handrail/components/GestureBindings.qml qml/Handrail/pages/MissionControlPage.qml
rtk git commit -m "feat: port gesture settings to qt"
```

## Task 8: Port Calibration And Mapping Lab

**Files:**

- Modify: `src/gui/calibration.rs`
- Modify: `src/gui/state.rs`
- Modify: `src/gui/qobjects.rs`
- Create: `qml/Handrail/pages/CalibrationPage.qml`
- Modify: `qml/Handrail/Main.qml`

- [ ] **Step 1: Move calibration tests from the Iced binary**

Create `src/gui/calibration.rs` using the existing `CalibrationStage`, `MappingLabState`, `MAPPING_PROMPTS`, `REST_FRAMES`, `ENGAGE_FRAMES`, `prompt_title`, `prompt_instruction`, `mapping_baseline_text`, `recommendation_review_text`, and `advance_calibration` logic from `src/bin/gui.rs`.

Add these tests first:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{GyroAxis, ImuConfig, PointingMode};
    use crate::ipc::ImuTelemetry;

    fn test_imu() -> ImuTelemetry {
        ImuTelemetry {
            frame: 1,
            orientation: [1.0, 0.0, 0.0, 0.0],
            gyroscope: [10.0, 25.0, -5.0],
            accelerometer: [0.0, 0.0, 1.0],
            dx: 0,
            dy: 0,
            mouse_active: false,
            pointer_active: false,
            engaged: true,
            bias_gyro: [1.0, 2.0, 3.0],
            at_rest: false,
            arm_sign_x: 1.0,
            arm_sign_y: 1.0,
            gravity: [0.0, 0.0, 0.0],
            roll_rad: 0.0,
            roll_confidence: 0.0,
            pre_filter_x: 0.0,
            pre_filter_y: 0.0,
            roll_calibrated: false,
        }
    }

    #[test]
    fn mapping_lab_records_bias_corrected_gyro_samples() {
        let mut lab = MappingLabState::new();

        lab.record(&test_imu());

        assert_eq!(lab.samples.len(), 1);
        assert_eq!(lab.samples[0].gyro, [9.0, 23.0, -8.0]);
    }

    #[test]
    fn mapping_baseline_text_mentions_canvas_baseline() {
        let text = mapping_baseline_text(&ImuConfig::default());

        assert!(text.contains("Cursor X Uses Gyro Y"));
        assert!(text.contains("Cursor Y Uses Gyro Z"));
        assert!(text.contains("Neutral Gain"));
        assert!(text.contains("No Skew"));
    }
}
```

- [ ] **Step 2: Run calibration tests to verify failure**

Run:

```bash
rtk nix develop -c cargo test --features gui --lib gui::calibration::tests
```

Expected: FAIL until the existing calibration logic is moved into `src/gui/calibration.rs`.

- [ ] **Step 3: Implement calibration module by moving existing pure logic**

Move the existing calibration/mapping code from `src/bin/gui.rs` into `src/gui/calibration.rs`. Move these exact source regions from the current file, then make the listed items public where later tasks need them:

- `src/bin/gui.rs:220-240`: `CalibrationStage`, `REST_FRAMES`, and `ENGAGE_FRAMES`.
- `src/bin/gui.rs:243-339`: `MappingLabState`, `MAPPING_PROMPTS`, and mapping-lab methods.
- `src/bin/gui.rs:341-343`: `gyro_magnitude`.
- `src/bin/gui.rs:393-412`: `CalibrationStage::label` and `CalibrationStage::progress`.
- `src/bin/gui.rs:1076-1111`: `advance_calibration`.
- `src/bin/gui.rs:1113-1146`: `calibration_wait_reason`.
- `src/bin/gui.rs:1148-1166`: `prompt_title` and `prompt_instruction`.
- `src/bin/gui.rs:1168-1183`: `quality_label` and `title_axis`.
- `src/bin/gui.rs:1185-1241`: `mapping_baseline_text` and `recommendation_review_text`.

After the move, the public API must include:

```rust
pub const REST_FRAMES: u32 = 50;
pub const ENGAGE_FRAMES: u32 = 75;
pub const MIN_MAPPING_CAPTURE_MAGNITUDE: f32 = 8.0;

#[derive(Debug, Clone)]
pub enum CalibrationStage {
    Rest { frames: u32 },
    Engage { frames: u32 },
    MappingLab { lab: MappingLabState },
    Done,
}

#[derive(Debug, Clone)]
pub struct MappingLabState {
    pub prompt_index: usize,
    pub samples: Vec<crate::myo_mapping::MappingSample>,
    pub recommendation: Option<crate::myo_mapping::MappingRecommendation>,
    pub arm_sign_x: f32,
    pub arm_sign_y: f32,
}
```

Also make these functions public with their moved bodies unchanged: `advance_calibration`, `calibration_wait_reason`, `prompt_title`, `prompt_instruction`, `quality_label`, `mapping_baseline_text`, and `recommendation_review_text`.

- [ ] **Step 4: Add calibration invokables and QML page**

Add QObject qproperties:

```rust
#[qproperty(bool, calibration_active)]
#[qproperty(QString, calibration_stage)]
#[qproperty(f32, calibration_progress)]
#[qproperty(QString, calibration_wait_reason)]
#[qproperty(QString, mapping_prompt_title)]
#[qproperty(QString, mapping_prompt_instruction)]
#[qproperty(QString, mapping_review_text)]
#[qproperty(bool, mapping_can_apply)]
#[qproperty(bool, mapping_can_continue)]
```

Add invokables:

```rust
#[qinvokable]
#[cxx_name = "startCalibration"]
fn start_calibration(self: Pin<&mut HandrailAppModel>);
#[qinvokable]
#[cxx_name = "cancelCalibration"]
fn cancel_calibration(self: Pin<&mut HandrailAppModel>);
#[qinvokable]
#[cxx_name = "advanceMappingPrompt"]
fn advance_mapping_prompt(self: Pin<&mut HandrailAppModel>);
#[qinvokable]
#[cxx_name = "retakeMappingPrompt"]
fn retake_mapping_prompt(self: Pin<&mut HandrailAppModel>);
#[qinvokable]
#[cxx_name = "applyMappingRecommendation"]
fn apply_mapping_recommendation(self: Pin<&mut HandrailAppModel>);
```

Create `qml/Handrail/pages/CalibrationPage.qml` with:

```qml
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import com.handrail.app

ColumnLayout {
    id: root
    property var appModel
    spacing: Theme.gap

    Label { text: "Calibration Lab"; color: Theme.text; font.pixelSize: 28 }
    Label { text: appModel.calibrationStage; color: Theme.amber; font.pixelSize: 16 }
    ProgressBar { value: appModel.calibrationProgress; Layout.fillWidth: true }
    Label { text: appModel.calibrationWaitReason; color: Theme.amber; wrapMode: Text.WordWrap; Layout.fillWidth: true }

    MetricCard { label: appModel.mappingPromptTitle; value: appModel.mappingPromptInstruction; Layout.fillWidth: true }
    MetricCard { label: "Recommendation"; value: appModel.mappingReviewText; accent: Theme.green; Layout.fillWidth: true }

    RowLayout {
        Layout.fillWidth: true
        Button { text: "Retake Movement"; onClicked: appModel.retakeMappingPrompt() }
        Button { text: "Continue"; enabled: appModel.mappingCanContinue; onClicked: appModel.advanceMappingPrompt() }
        Button { text: "Apply Recommended Mapping"; enabled: appModel.mappingCanApply; onClicked: appModel.applyMappingRecommendation() }
        Button { text: "Cancel Calibration"; onClicked: appModel.cancelCalibration() }
    }
}
```

- [ ] **Step 5: Route calibration in `Main.qml`**

Replace the main page body with a conditional stack:

```qml
Loader {
    Layout.fillWidth: true
    Layout.margins: 18
    sourceComponent: appModel.calibrationActive ? calibrationComponent : missionComponent
}

Component { id: missionComponent; MissionControlPage { appModel: appModel; width: root.width } }
Component { id: calibrationComponent; CalibrationPage { appModel: appModel; width: root.width } }
```

- [ ] **Step 6: Run calibration checks**

Run:

```bash
rtk nix develop -c cargo test --features gui --lib gui::calibration::tests
rtk nix develop -c cargo check --features gui --bin handrail-gui
```

Expected: PASS.

- [ ] **Step 7: Commit calibration port**

Run:

```bash
rtk git add src/gui/calibration.rs src/gui/state.rs src/gui/qobjects.rs qml/Handrail/Main.qml qml/Handrail/pages/CalibrationPage.qml
rtk git commit -m "feat: port calibration lab to qt"
```

## Task 9: Port Scenario Lab And Responsive Futurist Layout

**Files:**

- Modify: `src/gui/state.rs`
- Modify: `src/gui/qobjects.rs`
- Create: `qml/Handrail/components/ScenarioCard.qml`
- Create: `qml/Handrail/pages/ScenarioLabPage.qml`
- Modify: `qml/Handrail/pages/MissionControlPage.qml`
- Modify: `qml/Handrail/Theme.qml`

- [ ] **Step 1: Keep scenario tests passing after the move**

Run:

```bash
rtk nix develop -c cargo test --features gui --lib gui::scenario_lab::tests
```

Expected: PASS, proving the moved `Typing nearby` card behavior still matches the Iced implementation.

- [ ] **Step 2: Expose scenarios as JSON for QML**

Add qproperty:

```rust
#[qproperty(QString, scenario_cards_json)]
```

Add a formatter in `src/gui/state.rs`:

```rust
pub fn scenario_cards_json(&self) -> String {
    let rows = self
        .scenario_cards
        .iter()
        .map(|card| {
            format!(
                r#"{{"title":"{}","description":"{}","status":"{:?}","score":"{}","detail":"{}"}}"#,
                json_escape(card.title),
                json_escape(card.description),
                card.status,
                card.score.map(|score| format!("{:.0}%", score * 100.0)).unwrap_or_else(|| "--%".into()),
                json_escape(&card.detail)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!("[{rows}]")
}
```

Add helper:

```rust
fn json_escape(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}
```

- [ ] **Step 3: Add scenario card QML**

Create `qml/Handrail/components/ScenarioCard.qml` with:

```qml
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import com.handrail.app

Frame {
    id: root
    property string title: "Scenario"
    property string description: ""
    property string status: "NotMeasured"
    property string score: "--%"
    property string detail: "not yet measured"
    padding: 14
    background: Rectangle {
        radius: Theme.radius
        color: Theme.panelRaised
        border.width: 1
        border.color: status === "Pass" ? Theme.green : status === "Fail" ? "#ff6b6b" : Theme.amber
    }
    ColumnLayout {
        anchors.fill: parent
        Label { text: root.title; color: Theme.text; font.pixelSize: 16; Layout.fillWidth: true }
        Label { text: root.status + " " + root.score; color: Theme.amber; Layout.fillWidth: true }
        Label { text: root.description; color: Theme.muted; wrapMode: Text.WordWrap; Layout.fillWidth: true }
        Label { text: root.detail; color: Theme.text; wrapMode: Text.WordWrap; Layout.fillWidth: true }
    }
}
```

- [ ] **Step 4: Add scenario strip/page using parsed JSON**

Create `qml/Handrail/pages/ScenarioLabPage.qml` with:

```qml
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import com.handrail.app

Flow {
    id: root
    property var appModel
    property var cards: JSON.parse(appModel.scenarioCardsJson || "[]")
    spacing: Theme.gap

    Repeater {
        model: root.cards
        ScenarioCard {
            width: root.width < 620 ? root.width : 260
            title: modelData.title
            description: modelData.description
            status: modelData.status
            score: modelData.score
            detail: modelData.detail
        }
    }
}
```

Add to `MissionControlPage.qml`:

```qml
ScenarioLabPage {
    appModel: root.appModel
    Layout.fillWidth: true
}
```

- [ ] **Step 5: Run scenario/layout checks**

Run:

```bash
rtk nix develop -c cargo test --features gui --lib gui::scenario_lab::tests
rtk nix develop -c cargo check --features gui --bin handrail-gui
```

Expected: PASS.

- [ ] **Step 6: Manual responsive review checkpoint**

Run the GUI with the daemon already running:

```bash
rtk nix develop -c cargo run --features gui --bin handrail-gui
```

Expected manual review:

- 980x720 desktop: multi-card cockpit is readable and visually Futurist Lab, not generic settings.
- 640x720 medium: controls stack without horizontal clipping.
- 360x640 narrow: touch targets remain usable, text wraps, no fixed-width Iced artifacts remain.
- Animations and previews remain simple; no blur-heavy/shader-heavy effects are introduced.

- [ ] **Step 7: Commit scenario/responsive layout**

Run:

```bash
rtk git add src/gui/state.rs src/gui/qobjects.rs qml/Handrail/Theme.qml qml/Handrail/components/ScenarioCard.qml qml/Handrail/pages/ScenarioLabPage.qml qml/Handrail/pages/MissionControlPage.qml
rtk git commit -m "feat: port scenario lab to qt"
```

## Task 10: Remove Iced And Finish Packaging

**Files:**

- Modify: `Cargo.toml`
- Modify: `Cargo.lock`
- Modify: `flake.nix`
- Delete: `src/bin/gui/mission_control.rs`
- Delete: `src/bin/gui/scenario_lab.rs`
- Modify: `src/bin/gui.rs`
- Modify: `docs/superpowers/README.md`

- [ ] **Step 1: Remove Iced from Cargo**

In `Cargo.toml`, replace the GUI feature with:

```toml
# Build the Qt/QML GUI.
gui = ["dep:cxx", "dep:cxx-qt", "dep:cxx-qt-lib"]
```

Remove the `iced` dependency entirely.

- [ ] **Step 2: Remove legacy Iced files**

Delete:

```bash
src/bin/gui/mission_control.rs
src/bin/gui/scenario_lab.rs
```

Use `apply_patch` for the deletions.

- [ ] **Step 3: Tighten Nix GUI wrapper**

In `flake.nix`, remove any remaining Iced/winit comments and variables such as `guiRuntimeLibs` and `guiLibPath`. Ensure `handrail-gui` wraps the Qt-built binary via `wrapQtAppsHook` and still links the daemon binary into `$out/bin/handrail`.

Keep package outputs:

```nix
packages = {
  default = handrail;
  daemon = handrail;
  gui = handrail-gui;
};
```

- [ ] **Step 4: Run final Rust verification**

Run:

```bash
rtk nix develop -c cargo fmt -- --check
rtk nix develop -c cargo test --lib
rtk nix develop -c cargo test --bin handrail
rtk nix develop -c cargo test --features gui --bin handrail-gui
rtk nix develop -c cargo test --features tui --bin handrail-tui
```

Expected: all pass.

- [ ] **Step 5: Run final Nix verification**

Run:

```bash
rtk nix build .#packages.x86_64-linux.gui
rtk nix build .#checks.x86_64-linux.nixosModule
```

Expected: both pass.

- [ ] **Step 6: Deploy test to `ruin` from the NixOS repo**

From `/home/jean/Sources/nixos`, run:

```bash
rtk nixos-rebuild test --flake .#ruin --target-host ruin --sudo --override-input handrail path:/home/jean/Projects/handrail
```

Expected: rebuild test succeeds. Do not run persistent `switch` unless the user explicitly approves it.

Then verify service health:

```bash
rtk ssh ruin systemctl --user status handrail.service
```

Expected: `handrail.service` is active/running with `NRestarts=0` or no new restart loop.

- [ ] **Step 7: Manual UAT**

Perform these checks with real hardware where available:

- GUI launches as Qt/QML under `handrail-gui`.
- Daemon connection state appears and recovers after daemon restart.
- Disabled/Mouse mode buttons work and daemon confirms mode via telemetry.
- Myo source on/off and Leap source on/off send source commands and autosave.
- Myo pointer controls adjust values, show numeric readouts, and never reset to zero on press/focus/drag.
- Recenter/Capture Roll works.
- Myo diagnostics show gyro, accelerometer, quaternion, gravity, roll, confidence, pre-filter deltas, and roll-captured state.
- Gesture built-in bindings and custom bindings persist.
- Calibration rest/engage/mapping/recommendation flow works and blocks invalid save/continue states.
- Leap preview/primitives/confidence/absence reasons update without requiring proprietary Ultraleap runtime.
- Scenario cards update from live IMU samples.
- 980x720, 640x720, and 360x640 window sizes remain usable.

- [ ] **Step 8: Commit final cleanup**

Run:

```bash
rtk git add Cargo.toml Cargo.lock flake.nix src/bin/gui.rs src/gui qml docs/superpowers/README.md
rtk git add -u src/bin/gui
rtk git commit -m "feat: replace iced gui with qt qml"
```

## Final Verification Command Set

Run this full set before claiming completion:

```bash
rtk nix develop -c cargo fmt -- --check
rtk nix develop -c cargo test --lib
rtk nix develop -c cargo test --bin handrail
rtk nix develop -c cargo test --features gui --bin handrail-gui
rtk nix develop -c cargo test --features tui --bin handrail-tui
rtk nix build .#packages.x86_64-linux.gui
rtk nix build .#checks.x86_64-linux.nixosModule
```

Then deploy from `/home/jean/Sources/nixos` using `nixos-rebuild test` only.

## Self-Review

### Spec Coverage

- Direct Qt/QML replacement under `handrail-gui`: Tasks 2, 3, and 10.
- IPC-only daemon boundary: Tasks 1, 3, and 4 keep all communication as `Command`/`Telemetry` over the existing Unix socket.
- Full current GUI parity: Tasks 4 through 9 cover status/mode/source, Myo controls/diagnostics, Leap diagnostics/preview, gestures/custom bindings, calibration/mapping, and Scenario Lab.
- Futurist Lab UI: Tasks 2, 5, 6, 9 define QML theme, cards, signal-style layout, responsive composition, and conservative motion.
- Tuning lab controls and slider regression protection: Tasks 1 and 5 add `NumericControl` tests and `FineSlider.qml` with numeric readout/fine-step controls.
- Autosave/config preservation: Tasks 1, 4, 5, 7 test command ordering and preserving unrelated config fields.
- Qt 6/CXX-Qt current setup: Task 2 uses current 0.8 docs and `QmlModule`/resource setup.
- GLES 2.0-compatible restraint: Tasks 6 and 9 avoid heavy shaders/blur/particles and use simple QML primitives.
- Nix packaging: Tasks 2 and 10 update source filtering, Qt inputs, wrapping, package checks, and NixOS module check.
- Deployment/UAT: Task 10 includes `nixos-rebuild test`, service health, and hardware/manual review.

### Placeholder Scan

Known deliberate implementation-transfer instruction: Task 8 says to move existing calibration bodies from `src/bin/gui.rs`. This is acceptable because the exact source file, source ranges, and functions exist today, and no placeholder code is left in the plan.

No red-flag placeholder terms or unnamed files remain in the plan.

### Type Consistency

- `GuiState`, `BindingSlot`, `NumericControl`, and all command helper names are introduced before later tasks use them.
- QML property names use CXX-Qt camelCase mapping from snake_case qproperties, for example `connection_status` to `connectionStatus` and `fast_move_responsiveness` to `fastMoveResponsiveness`.
- Existing domain types remain source of truth: `OperatingMode`, `PointingMode`, `ImuConfig`, `GestureConfig`, `PoseAction`, `DeviceKind`, `SourceTarget`, `Telemetry`, and `Command`.
- `require_unlock` remains a legacy local-only field in IPC today. The GUI backend preserves the value it has in memory when writing `GestureConfig`, but the plan does not extend Cap'n Proto unless that becomes an explicit compatibility requirement.
