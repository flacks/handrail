# Iced Myo Autosave Bug Fix Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make Handrail's Iced GUI usable in a thin window, restore gesture settings, autosave persistent settings to XDG under the NixOS service sandbox, and keep Myo calibration anchored on the simple gyro Y/Z baseline.

**Architecture:** Add one small IPC config snapshot so the GUI hydrates from daemon state before editing. Keep persistence in the daemon but fix the NixOS sandbox that prevents XDG writes. Rework Mission Control into one scrollable, centered shell with restored settings controls, then make calibration review default-first and copy-clean.

**Tech Stack:** Rust 2024, Iced 0.14, Cap'n Proto IPC, serde/TOML config, Nix flake checks, NixOS user-service module, existing Nix dev shell verification with `rtk nix develop -c <command>`.

---

## File Structure

- Modify `flake.nix`: add a lightweight check that evaluates the Handrail NixOS module and asserts the service keeps runtime writes plus permits user config writes.
- Modify `nixos/module.nix`: allow the user service to create/write the user's XDG config directory while preserving the runtime directory write path and strict system protection.
- Modify `proto/handrail.capnp`: add a config snapshot telemetry payload.
- Modify `src/ipc.rs`: encode/decode the new config snapshot telemetry.
- Modify `src/main.rs`: include current IMU and gesture config in snapshot replies.
- Modify `src/bin/gui.rs`: hydrate config snapshots, add ordered autosave helpers, adjust calibration review semantics, set minimum window size, and clean copy.
- Modify `src/bin/gui/mission_control.rs`: make the shell scrollable/centered, remove the visible Save button, and render gesture settings.
- Modify `src/bin/tui.rs`: add an ignored config-snapshot telemetry branch if its exhaustive match needs one.
- Modify `docs/superpowers/README.md`: link this implementation plan.

No repo-local `config.toml` file should be created.

## Task 1: Fix NixOS XDG Config Write Access

**Files:**

- Modify: `flake.nix`
- Modify: `nixos/module.nix`

- [ ] **Step 1: Write the failing Nix module check**

Add this check under the existing `checks` attribute set in `flake.nix`, next to `clippy` and `fmt`:

```nix
            nixosModule =
              let
                evaluated = lib.nixosSystem {
                  system = pkgs.system;
                  specialArgs = {
                    inputs = inputs // {
                      handrail = self;
                    };
                  };
                  modules = [
                    self.nixosModules.handrail
                    {
                      module.handrail = {
                        enable = true;
                        user = "jean";
                      };
                      users.users.jean = {
                        home = "/home/jean";
                        isNormalUser = true;
                      };
                    }
                  ];
                };
                serviceConfig = evaluated.config.systemd.user.services.handrail.serviceConfig;
                readWritePaths = serviceConfig.ReadWritePaths or [ ];
              in
              assert lib.elem "%t" readWritePaths;
              assert lib.elem "%h/.config" readWritePaths;
              pkgs.runCommand "handrail-nixos-module-check" { } ''
                touch $out
              '';
```

- [ ] **Step 2: Run the Nix check to verify it fails**

Run:

```bash
rtk nix build .#checks.x86_64-linux.nixosModule
```

Expected: FAIL during evaluation because `ReadWritePaths` does not contain `%h/.config` yet.

- [ ] **Step 3: Permit the smallest practical XDG config write path**

Change the service hardening block in `nixos/module.nix` from:

```nix
        ReadWritePaths = [ "%t" ];
```

to:

```nix
        # The daemon persists GUI/TUI settings to $XDG_CONFIG_HOME/handrail.
        # Allow ~/.config so the first save can create the handrail subdir
        # while keeping the rest of home read-only.
        ReadWritePaths = [
          "%t"
          "%h/.config"
        ];
```

- [ ] **Step 4: Run the Nix check to verify it passes**

Run:

```bash
rtk nix build .#checks.x86_64-linux.nixosModule
```

Expected: PASS and build a `handrail-nixos-module-check` derivation.

- [ ] **Step 5: Commit**

Run:

```bash
rtk git add flake.nix nixos/module.nix
rtk git commit -m "nixos: allow handrail xdg config writes"
```

## Task 2: Add IPC Config Snapshots

**Files:**

- Modify: `proto/handrail.capnp`
- Modify: `src/ipc.rs`
- Modify: `src/main.rs`
- Modify: `src/bin/gui.rs`
- Modify: `src/bin/tui.rs`

- [ ] **Step 1: Write the failing IPC round-trip test**

Add this test in the `#[cfg(test)]` module in `src/ipc.rs`:

```rust
#[tokio::test]
async fn config_snapshot_telemetry_round_trips_runtime_config() {
    let mut imu = ImuConfig::default();
    imu.gyro_x_axis = GyroAxis::Z;
    imu.gyro_y_axis = GyroAxis::X;
    imu.gyro_invert_x = true;
    imu.gyro_gain_x = 1.4;
    imu.gyro_skew_y_from_x = -0.25;

    let mut gestures = GestureConfig::default();
    gestures.engagement_required = false;
    gestures.bindings.fist = PoseAction::RightClick;
    gestures.bindings.custom.push(CustomPoseBinding {
        raw_hex: 0x1024,
        name: "Thumb Pinch".into(),
        action: PoseAction::Recenter,
    });

    let original = Telemetry::ConfigSnapshot(ConfigSnapshotTelemetry {
        imu: imu.clone(),
        gestures: gestures.clone(),
    });

    let mut buf: Vec<u8> = Vec::new();
    let mut cursor = Cursor::new(&mut buf);
    write_message(&mut cursor, build_telemetry(&original))
        .await
        .expect("write should succeed");

    let mut read_cursor = Cursor::new(buf.as_slice());
    match read_telemetry(&mut read_cursor).await.expect("read should succeed") {
        Telemetry::ConfigSnapshot(snapshot) => {
            assert_eq!(snapshot.imu.gyro_x_axis, GyroAxis::Z);
            assert_eq!(snapshot.imu.gyro_y_axis, GyroAxis::X);
            assert!(snapshot.imu.gyro_invert_x);
            assert!((snapshot.imu.gyro_gain_x - 1.4).abs() < 1e-5);
            assert!((snapshot.imu.gyro_skew_y_from_x + 0.25).abs() < 1e-5);
            assert!(!snapshot.gestures.engagement_required);
            assert!(matches!(snapshot.gestures.bindings.fist, PoseAction::RightClick));
            assert_eq!(snapshot.gestures.bindings.custom[0].raw_hex, 0x1024);
        }
        other => panic!("expected config snapshot telemetry, got {other:?}"),
    }
}
```

- [ ] **Step 2: Run the IPC test to verify it fails**

Run:

```bash
rtk nix develop -c cargo test --lib config_snapshot_telemetry_round_trips_runtime_config
```

Expected: FAIL to compile because `ConfigSnapshotTelemetry` and `Telemetry::ConfigSnapshot` do not exist.

- [ ] **Step 3: Extend the Cap'n Proto schema**

Add this struct after `RawTelemetryUpdate` in `proto/handrail.capnp`:

```capnp
struct ConfigSnapshotUpdate {
  imu      @0 :ImuConfig;
  gestures @1 :GestureConfig;
}
```

Add this new telemetry union arm after `rawTelemetry @7`:

```capnp
    configSnapshot @8 :ConfigSnapshotUpdate;
```

- [ ] **Step 4: Add the Rust telemetry mirror and codec**

In `src/ipc.rs`, add this struct after `StatusTelemetry`:

```rust
#[derive(Debug, Clone)]
pub struct ConfigSnapshotTelemetry {
    pub imu: ImuConfig,
    pub gestures: GestureConfig,
}
```

Add this variant to `Telemetry`:

```rust
    ConfigSnapshot(ConfigSnapshotTelemetry),
```

Add this branch in `build_telemetry`:

```rust
            Telemetry::ConfigSnapshot(snapshot) => {
                let mut b = root.reborrow().init_config_snapshot();
                fill_imu_config(b.reborrow().init_imu(), &snapshot.imu);
                fill_gesture_config(b.reborrow().init_gestures(), &snapshot.gestures);
            }
```

Add this branch in `decode_telemetry`:

```rust
        Which::ConfigSnapshot(b) => {
            let b = b?;
            Telemetry::ConfigSnapshot(ConfigSnapshotTelemetry {
                imu: read_imu_config(b.get_imu()?)?,
                gestures: read_gesture_config(b.get_gestures()?)?,
            })
        }
```

- [ ] **Step 5: Send config snapshots from the daemon**

Update the IPC import in `src/main.rs`:

```rust
use ipc::{
    Command, ConfigSnapshotTelemetry, ImuTelemetry, PoseTelemetry, StatusTelemetry, Telemetry,
};
```

In `ControlMsg::SendSnapshot`, after sending mode/status/battery and daemon status, add:

```rust
            let cfg = live_config.lock().await.clone();
            let _ = telemetry_tx.send(Telemetry::ConfigSnapshot(ConfigSnapshotTelemetry {
                imu: cfg.imu,
                gestures: cfg.gestures,
            }));
```

- [ ] **Step 6: Hydrate GUI state from config snapshots**

Add this branch in `src/bin/gui.rs` inside `Message::Telemetry(t)`:

```rust
                    Telemetry::ConfigSnapshot(snapshot) => {
                        self.imu = snapshot.imu;
                        self.bindings = snapshot.gestures.bindings;
                        self.safety_double_tap_disable = snapshot.gestures.safety_double_tap_disable;
                        self.engagement_required = snapshot.gestures.engagement_required;
                    }
```

If `src/bin/tui.rs` has an exhaustive telemetry match, add:

```rust
                Telemetry::ConfigSnapshot(_) => {}
```

- [ ] **Step 7: Run the snapshot tests**

Run:

```bash
rtk nix develop -c cargo test --lib config_snapshot_telemetry_round_trips_runtime_config
rtk nix develop -c cargo test --bin handrail daemon_status_from_state_reflects_current_myo_status
rtk nix develop -c cargo test --features gui --bin handrail-gui source_toggle_message_builds_lifecycle_command
```

Expected: PASS.

- [ ] **Step 8: Commit**

Run:

```bash
rtk git add proto/handrail.capnp src/ipc.rs src/main.rs src/bin/gui.rs src/bin/tui.rs
rtk git commit -m "ipc: snapshot runtime config"
```

## Task 3: Autosave Persistent GUI Settings In Order

**Files:**

- Modify: `src/bin/gui.rs`
- Modify: `src/bin/gui/mission_control.rs`

- [ ] **Step 1: Write failing autosave command-order tests**

Add these helpers and tests in the `#[cfg(test)]` module in `src/bin/gui.rs`:

```rust
fn command_names(commands: &[Command]) -> Vec<&'static str> {
    commands
        .iter()
        .map(|command| match command {
            Command::SetMode(_) => "set_mode",
            Command::SetImuConfig(_) => "set_imu",
            Command::SetGestureConfig(_) => "set_gesture",
            Command::SetSourceTarget { .. } => "set_source",
            Command::SaveConfig { .. } => "save",
            Command::Recenter => "recenter",
            Command::Vibrate { .. } => "vibrate",
            Command::RequestSnapshot => "snapshot",
        })
        .collect()
}

#[test]
fn imu_updates_autosave_after_live_config_update() {
    let commands = commands_with_optional_save(
        vec![Command::SetImuConfig(ImuConfig::default())],
        true,
    );

    assert_eq!(command_names(&commands), vec!["set_imu", "save"]);
}

#[test]
fn gesture_updates_autosave_after_live_config_update() {
    let commands = commands_with_optional_save(
        vec![Command::SetGestureConfig(GestureConfig::default())],
        true,
    );

    assert_eq!(command_names(&commands), vec!["set_gesture", "save"]);
}

#[test]
fn mode_updates_do_not_autosave_startup_mode() {
    let commands = mode_commands(OperatingMode::Mouse);

    assert_eq!(command_names(&commands), vec!["set_mode"]);
}

#[test]
fn incomplete_mapping_lab_blocks_autosave() {
    let (mut app, _) = App::new();
    app.calibration = Some(CalibrationStage::MappingLab {
        lab: MappingLabState::new(),
    });

    assert!(!app.autosave_allowed());
}
```

- [ ] **Step 2: Run the GUI tests to verify they fail**

Run:

```bash
rtk nix develop -c cargo test --features gui --bin handrail-gui autosave
rtk nix develop -c cargo test --features gui --bin handrail-gui mode_updates_do_not_autosave_startup_mode
```

Expected: FAIL to compile because the autosave helper functions do not exist.

- [ ] **Step 3: Add ordered command helpers**

Add these helpers near `source_toggle_command` in `src/bin/gui.rs`:

```rust
fn save_config_command() -> Command {
    Command::SaveConfig { path: None }
}

fn commands_with_optional_save(mut commands: Vec<Command>, autosave: bool) -> Vec<Command> {
    if autosave {
        commands.push(save_config_command());
    }
    commands
}

fn mode_commands(mode: OperatingMode) -> Vec<Command> {
    vec![Command::SetMode(mode)]
}
```

Add this method in `impl App`:

```rust
    fn send_commands(&self, commands: Vec<Command>) -> Task<Message> {
        if let Some(tx) = self.cmd_tx.clone() {
            Task::perform(
                async move {
                    for command in commands {
                        if tx.send(command).await.is_err() {
                            return false;
                        }
                    }
                    true
                },
                |_| Message::Noop,
            )
        } else {
            Task::none()
        }
    }

    fn autosave_allowed(&self) -> bool {
        !matches!(
            self.calibration.as_ref(),
            Some(CalibrationStage::MappingLab { lab }) if !lab.can_finish()
        )
    }
```

- [ ] **Step 4: Use autosave helpers for persistent GUI changes**

Change `push_imu_config` to:

```rust
    fn push_imu_config(&mut self) -> Task<Message> {
        self.send_commands(commands_with_optional_save(
            vec![Command::SetImuConfig(self.imu.clone())],
            self.autosave_allowed(),
        ))
    }
```

Change `push_gesture_config` to:

```rust
    fn push_gesture_config(&mut self) -> Task<Message> {
        let g = GestureConfig {
            pose_hold_ms: 80,
            require_unlock: false,
            safety_double_tap_disable: self.safety_double_tap_disable,
            engagement_required: self.engagement_required,
            bindings: self.bindings.clone(),
        };
        self.send_commands(commands_with_optional_save(
            vec![Command::SetGestureConfig(g)],
            self.autosave_allowed(),
        ))
    }
```

Change mode handling to keep it transient:

```rust
            Message::SetMode(m) => {
                self.mode = m;
                self.send_commands(mode_commands(m))
            }
```

Change source toggles to persist:

```rust
            Message::ToggleSource(source, enabled) => {
                self.send_commands(commands_with_optional_save(
                    vec![source_toggle_command(source, enabled)],
                    true,
                ))
            }
```

Change reset defaults to save once after both configs are sent:

```rust
            Message::ResetDefaults => {
                self.clear_mapping_recommendation();
                self.imu = ImuConfig::default();
                self.bindings = PoseBindings::default();
                self.safety_double_tap_disable = false;
                self.engagement_required = true;
                self.send_commands(vec![
                    Command::SetImuConfig(self.imu.clone()),
                    Command::SetGestureConfig(GestureConfig {
                        pose_hold_ms: 80,
                        require_unlock: false,
                        safety_double_tap_disable: self.safety_double_tap_disable,
                        engagement_required: self.engagement_required,
                        bindings: self.bindings.clone(),
                    }),
                    save_config_command(),
                ])
            }
```

- [ ] **Step 5: Remove the visible Mission Control Save button**

In `src/bin/gui/mission_control.rs`, remove the `save` button from `action_buttons`. The narrow layout should become:

```rust
        ControlBandLayout::Narrow => column![
            recenter.width(Length::Fill),
            calibrate.width(Length::Fill),
        ]
```

The compact/wide layout should become:

```rust
        ControlBandLayout::Compact | ControlBandLayout::Wide => row![
            recenter.width(Length::Fixed(104.0)),
            calibrate.width(Length::Fixed(112.0)),
        ]
```

- [ ] **Step 6: Run autosave and source tests**

Run:

```bash
rtk nix develop -c cargo test --features gui --bin handrail-gui autosave
rtk nix develop -c cargo test --features gui --bin handrail-gui mode_updates_do_not_autosave_startup_mode
rtk nix develop -c cargo test --features gui --bin handrail-gui source_toggle_message_builds_lifecycle_command
```

Expected: PASS.

- [ ] **Step 7: Commit**

Run:

```bash
rtk git add src/bin/gui.rs src/bin/gui/mission_control.rs
rtk git commit -m "gui: autosave persistent settings"
```

## Task 4: Make Mission Control Scrollable And Centered

**Files:**

- Modify: `src/bin/gui.rs`
- Modify: `src/bin/gui/mission_control.rs`

- [ ] **Step 1: Write failing layout tests**

Add these tests in `src/bin/gui/mission_control.rs`:

```rust
#[test]
fn three_sixty_by_six_forty_uses_narrow_portrait_layout() {
    let size = Size::new(360.0, 640.0);

    assert_eq!(deck_layout_for(size), DeckLayout::Portrait);
    assert_eq!(control_band_layout_for(size), ControlBandLayout::Narrow);
    assert_eq!(content_max_width_for(size), None);
}

#[test]
fn large_windows_center_a_max_width_shell() {
    assert_eq!(content_max_width_for(Size::new(1600.0, 900.0)), Some(1180.0));
}

#[test]
fn mission_control_uses_one_vertical_scroll_shell() {
    let source = include_str!("mission_control.rs");
    let scroll_shell = ["scrollable(container(", "scroll_content"].concat();
    let centered = ["center_x", "(Length::Fill)"].concat();
    let fixed_control_height = ["height(Length::Fixed(", "control_band_height"].concat();

    assert!(source.contains(&scroll_shell));
    assert!(source.contains(&centered));
    assert!(!source.contains(&fixed_control_height));
}
```

Add this source test in `src/bin/gui.rs`:

```rust
#[test]
fn gui_window_has_thin_window_minimum_size() {
    let source = include_str!("gui.rs");
    let min_size = ["min_size: Some(", "Size::new(360.0, 640.0))"].concat();

    assert!(source.contains(&min_size));
}
```

- [ ] **Step 2: Run layout tests to verify they fail**

Run:

```bash
rtk nix develop -c cargo test --features gui --bin handrail-gui three_sixty_by_six_forty_uses_narrow_portrait_layout
rtk nix develop -c cargo test --features gui --bin handrail-gui gui_window_has_thin_window_minimum_size
```

Expected: FAIL because `content_max_width_for` and the window settings are missing.

- [ ] **Step 3: Set the window minimum size**

Update the top-level imports in `src/bin/gui.rs`:

```rust
use iced::{
    Color, Element, Length, Point, Rectangle, Renderer, Settings, Size, Subscription, Task, Theme,
    window,
    futures::{SinkExt, stream::BoxStream},
    keyboard::{self, Key, key::Named},
    mouse, stream,
    widget::{
        canvas::{Frame, Geometry, Path},
        operation::{focus_next, focus_previous},
    },
};
```

Update the application builder in `main()`:

```rust
    iced::application(App::new, App::update, App::view)
        .title("Handrail Calibration")
        .settings(Settings {
            window: window::Settings {
                size: Size::new(900.0, 720.0),
                min_size: Some(Size::new(360.0, 640.0)),
                ..Default::default()
            },
            ..Default::default()
        })
        .subscription(App::subscription)
        .theme(dark_theme)
        .run()
```

- [ ] **Step 4: Replace fixed-height top band with one scroll shell**

In `src/bin/gui/mission_control.rs`, add:

```rust
const CONTENT_MAX_WIDTH: f32 = 1180.0;

fn content_max_width_for(size: Size) -> Option<f32> {
    if size.width >= CONTENT_MAX_WIDTH + (SHELL_PAD as f32 * 2.0) {
        Some(CONTENT_MAX_WIDTH)
    } else {
        None
    }
}
```

Replace the final shell construction in `instrument_deck` with:

```rust
    let scroll_content = column![
        control_band(app, control_layout),
        deck,
        scenario_strip(app),
    ]
    .spacing(PANEL_GAP)
    .width(Length::Fill);

    let content_width = content_max_width_for(size)
        .map(Length::Fixed)
        .unwrap_or(Length::Fill);

    container(scrollable(container(scroll_content).width(content_width)).height(Length::Fill))
        .padding(SHELL_PAD)
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .into()
```

Remove `control_band_height` and remove this fixed height from `control_band`:

```rust
        .height(Length::Fixed(control_band_height(layout)))
```

- [ ] **Step 5: Run layout tests**

Run:

```bash
rtk nix develop -c cargo test --features gui --bin handrail-gui three_sixty_by_six_forty_uses_narrow_portrait_layout
rtk nix develop -c cargo test --features gui --bin handrail-gui large_windows_center_a_max_width_shell
rtk nix develop -c cargo test --features gui --bin handrail-gui mission_control_uses_one_vertical_scroll_shell
rtk nix develop -c cargo test --features gui --bin handrail-gui gui_window_has_thin_window_minimum_size
```

Expected: PASS.

- [ ] **Step 6: Commit**

Run:

```bash
rtk git add src/bin/gui.rs src/bin/gui/mission_control.rs
rtk git commit -m "gui: make mission control scrollable"
```

## Task 5: Restore Gesture Settings Controls

**Files:**

- Modify: `src/bin/gui/mission_control.rs`

- [ ] **Step 1: Write failing gesture-settings source tests**

Add these tests in `src/bin/gui/mission_control.rs`:

```rust
#[test]
fn mission_control_renders_gesture_settings_controls() {
    let source = include_str!("mission_control.rs");

    for expected in [
        &["Gesture", "Settings"][..],
        &["Fist", "Action"][..],
        &["Fingers-Spread", "Action"][..],
        &["Wave-In", "Action"][..],
        &["Wave-Out", "Action"][..],
        &["Engagement", "Required"][..],
        &["Safety", "Double-Tap", "Disable"][..],
        &["Custom", "Pose", "Bindings"][..],
        &["Use", "Last", "Pose"][..],
        &["Add", "Binding"][..],
    ] {
        let expected = expected.join(" ");
        assert!(source.contains(&expected), "missing {expected}");
    }
}
```

- [ ] **Step 2: Run the gesture-settings test to verify it fails**

Run:

```bash
rtk nix develop -c cargo test --features gui --bin handrail-gui mission_control_renders_gesture_settings_controls
```

Expected: FAIL because Mission Control does not render those controls.

- [ ] **Step 3: Import the needed widgets and config types**

Change the imports at the top of `src/bin/gui/mission_control.rs` to include the widgets and config types:

```rust
use handrail::config::{OperatingMode, PoseAction};
use iced::widget::{
    button, checkbox, column, container, image, pick_list, responsive, row, scrollable, text,
    text_input,
};
```

- [ ] **Step 4: Add gesture settings view helpers**

Add these helpers before `scenario_strip`:

```rust
fn pose_action_options() -> Vec<PoseAction> {
    vec![
        PoseAction::None,
        PoseAction::LeftClick,
        PoseAction::RightClick,
        PoseAction::MiddleClick,
        PoseAction::LeftButtonHold,
        PoseAction::ScrollUp,
        PoseAction::ScrollDown,
        PoseAction::Recenter,
        PoseAction::EngagePointer,
    ]
}

fn built_in_binding_row(
    label: &'static str,
    selected: PoseAction,
    on_pick: fn(PoseAction) -> Message,
) -> Element<'static, Message> {
    row![
        text(label).width(Length::Fixed(172.0)),
        pick_list(pose_action_options(), Some(selected), on_pick).width(Length::Fill),
    ]
    .spacing(8)
    .align_y(iced::Alignment::Center)
    .width(Length::Fill)
    .into()
}

fn gesture_settings_card(app: &App) -> Element<'_, Message> {
    let mut custom_rows = column![].spacing(8).width(Length::Fill);
    for (index, binding) in app.bindings.custom.iter().enumerate() {
        custom_rows = custom_rows.push(
            row![
                text(format!("0x{:04x}", binding.raw_hex)).width(Length::Fixed(74.0)),
                text(binding.name.clone()).width(Length::FillPortion(2)),
                pick_list(pose_action_options(), Some(binding.action), move |action| {
                    Message::CustomActionChange(index, action)
                })
                .width(Length::FillPortion(2)),
                button(text("Remove")).on_press(Message::CustomRemove(index)),
            ]
            .spacing(8)
            .align_y(iced::Alignment::Center),
        );
    }

    container(
        column![
            section_label("Gesture Settings"),
            text("Myo Pose Bindings")
                .size(22)
                .color(Color::from_rgb(0.88, 0.96, 0.94)),
            built_in_binding_row("Fist Action", app.bindings.fist, Message::BindFist),
            built_in_binding_row(
                "Fingers-Spread Action",
                app.bindings.fingers_spread,
                Message::BindFingersSpread,
            ),
            built_in_binding_row("Wave-In Action", app.bindings.wave_in, Message::BindWaveIn),
            built_in_binding_row("Wave-Out Action", app.bindings.wave_out, Message::BindWaveOut),
            checkbox(app.engagement_required)
                .label("Engagement Required")
                .on_toggle(Message::ToggleEngagementRequired),
            checkbox(app.safety_double_tap_disable)
                .label("Safety Double-Tap Disable")
                .on_toggle(Message::ToggleSafetyDoubleTap),
            text("Custom Pose Bindings").size(16),
            custom_rows,
            row![
                text_input("0x0400", &app.new_hex)
                    .on_input(Message::CustomHexEdit)
                    .width(Length::Fixed(104.0)),
                button(text("Use Last Pose")).on_press(Message::UseLastPoseHex),
            ]
            .spacing(8),
            row![
                text_input("Binding Name", &app.new_name)
                    .on_input(Message::CustomNameEdit)
                    .width(Length::FillPortion(2)),
                pick_list(pose_action_options(), Some(app.new_action), Message::CustomActionPick)
                    .width(Length::FillPortion(2)),
                button(text("Add Binding")).on_press(Message::CustomAdd),
            ]
            .spacing(8),
        ]
        .spacing(10),
    )
    .padding(PANEL_PAD)
    .width(Length::Fill)
    .into()
}
```

- [ ] **Step 5: Render gesture settings in the scroll shell**

Update the `scroll_content` in `instrument_deck` so it includes the settings card after the diagnostic deck:

```rust
    let scroll_content = column![
        control_band(app, control_layout),
        deck,
        gesture_settings_card(app),
        scenario_strip(app),
    ]
```

- [ ] **Step 6: Run gesture settings tests**

Run:

```bash
rtk nix develop -c cargo test --features gui --bin handrail-gui mission_control_renders_gesture_settings_controls
rtk nix develop -c cargo check --features gui --bin handrail-gui
```

Expected: PASS.

- [ ] **Step 7: Commit**

Run:

```bash
rtk git add src/bin/gui/mission_control.rs
rtk git commit -m "gui: restore gesture settings"
```

## Task 6: Make Myo Calibration Default-First

**Files:**

- Modify: `src/bin/gui.rs`

- [ ] **Step 1: Write failing mapping semantics tests**

Add these tests in `src/bin/gui.rs`:

```rust
#[test]
fn mapping_lab_copy_explains_default_gyro_yz_baseline() {
    let baseline = mapping_baseline_text(&ImuConfig::default());

    assert!(baseline.contains("Cursor X Uses Gyro Y"));
    assert!(baseline.contains("Cursor Y Uses Gyro Z"));
    assert!(baseline.contains("Neutral Gain"));
    assert!(baseline.contains("No Skew"));
}

#[test]
fn complete_mapping_lab_can_continue_without_applying_recommendation() {
    let (mut app, _) = App::new();
    let original_imu = app.imu.clone();
    let mut recommendation = test_recommendation();
    recommendation.config.gyro_x_axis = GyroAxis::X;
    recommendation.config.gyro_y_axis = GyroAxis::Y;
    app.calibration = Some(CalibrationStage::MappingLab {
        lab: MappingLabState {
            prompt_index: MAPPING_PROMPTS.len() - 1,
            samples: complete_mapping_samples(),
            recommendation: Some(recommendation),
            arm_sign_x: 1.0,
            arm_sign_y: 1.0,
        },
    });

    let _ = app.update(Message::AdvanceCalibration);

    assert!(matches!(app.calibration, Some(CalibrationStage::Done)));
    assert_eq!(app.imu.gyro_x_axis, original_imu.gyro_x_axis);
    assert_eq!(app.imu.gyro_y_axis, original_imu.gyro_y_axis);
}
```

- [ ] **Step 2: Run mapping semantics tests to verify failure**

Run:

```bash
rtk nix develop -c cargo test --features gui --bin handrail-gui mapping_lab_copy_explains_default_gyro_yz_baseline
```

Expected: FAIL to compile because `mapping_baseline_text` does not exist.

- [ ] **Step 3: Add baseline and review helper text**

Add these helpers near `quality_label`:

```rust
fn title_axis(axis: GyroAxis) -> &'static str {
    match axis {
        GyroAxis::X => "X",
        GyroAxis::Y => "Y",
        GyroAxis::Z => "Z",
    }
}

fn mapping_baseline_text(cfg: &ImuConfig) -> String {
    let gain_text = if (cfg.gyro_gain_x - 1.0).abs() < 1e-5
        && (cfg.gyro_gain_y - 1.0).abs() < 1e-5
    {
        "Neutral Gain".to_string()
    } else {
        format!("Gain X {:.2}, Gain Y {:.2}", cfg.gyro_gain_x, cfg.gyro_gain_y)
    };
    let skew_text = if cfg.gyro_skew_x_from_y.abs() < 1e-5
        && cfg.gyro_skew_y_from_x.abs() < 1e-5
    {
        "No Skew".to_string()
    } else {
        format!(
            "Skew X From Y {:+.2}, Skew Y From X {:+.2}",
            cfg.gyro_skew_x_from_y, cfg.gyro_skew_y_from_x
        )
    };

    format!(
        "Current Baseline: Cursor X Uses Gyro {}, Cursor Y Uses Gyro {}; {}; {}",
        title_axis(cfg.gyro_x_axis),
        title_axis(cfg.gyro_y_axis),
        gain_text,
        skew_text,
    )
}

fn recommendation_review_text(recommendation: Option<&MappingRecommendation>, base: &ImuConfig) -> String {
    let Some(recommendation) = recommendation else {
        return "Complete Every Prompt To Compare Against The Current Baseline".into();
    };
    if recommendation.config.gyro_x_axis == base.gyro_x_axis
        && recommendation.config.gyro_y_axis == base.gyro_y_axis
        && recommendation.config.gyro_skew_x_from_y.abs() <= 0.20
        && recommendation.config.gyro_skew_y_from_x.abs() <= 0.20
    {
        "Captured Motion Agrees With The Current Baseline".into()
    } else {
        "Captured Motion Suggests A Different Mapping; Review Before Applying".into()
    }
}
```

- [ ] **Step 4: Rework mapping lab review controls**

In the `CalibrationStage::MappingLab` view branch, add baseline/review strings:

```rust
            let baseline_text = mapping_baseline_text(imu_cfg);
            let review_text = recommendation_review_text(recommendation, imu_cfg);
```

Change the continue/apply controls to keep current mapping first:

```rust
            let keep_current_button = if lab.can_finish() {
                button(text("Keep Current Mapping")).on_press(Message::AdvanceCalibration)
            } else {
                button(text("Keep Current Mapping"))
            };
            let apply_button = if can_apply {
                button(text("Apply Recommended Mapping")).on_press(Message::ApplyMappingRecommendation)
            } else {
                button(text("Apply Recommended Mapping"))
            };
```

Change the review action row to:

```rust
            let review_action_row = row![keep_current_button, apply_button].spacing(8);
```

Add these text rows before the recommendation text:

```rust
                text(baseline_text).size(13),
                text(review_text).size(13),
```

- [ ] **Step 5: Run mapping semantics tests**

Run:

```bash
rtk nix develop -c cargo test --features gui --bin handrail-gui mapping_lab_copy_explains_default_gyro_yz_baseline
rtk nix develop -c cargo test --features gui --bin handrail-gui complete_mapping_lab_can_continue_without_applying_recommendation
rtk nix develop -c cargo test --features gui --bin handrail-gui mapping_lab_recommendation_uses_latest_arm_signs
```

Expected: PASS.

- [ ] **Step 6: Commit**

Run:

```bash
rtk git add src/bin/gui.rs
rtk git commit -m "gui: make myo mapping default-first"
```

## Task 7: Clean GUI Copy And Button Labels

**Files:**

- Modify: `src/bin/gui.rs`
- Modify: `src/bin/gui/mission_control.rs`

- [ ] **Step 1: Write failing copy regression tests**

Add this test in `src/bin/gui.rs`:

```rust
#[test]
fn calibration_copy_uses_title_case_and_symbol_requirements() {
    let source = include_str!("gui.rs");
    let old_continue = ["continue", " ->"].concat();
    let old_cancel = ["x ", "cancel calibration"].concat();
    let old_filter = ["1 Euro", " filter"].concat();
    let new_filter = ["1€", " Filter"].concat();
    let cancel = ["Cancel", " Calibration"].concat();

    assert!(!source.contains(&old_continue));
    assert!(!source.contains(&old_cancel));
    assert!(!source.contains(&old_filter));
    assert!(source.contains(&new_filter));
    assert!(source.contains(&cancel));
}
```

Add this test in `src/bin/gui/mission_control.rs`:

```rust
#[test]
fn mission_control_buttons_use_title_case() {
    let source = include_str!("mission_control.rs");

    for parts in [
        &["DIS", "ABLED"][..],
        &["M", "OUSE"][..],
        &["MYO", " OFF"][..],
        &["MYO", " ON"][..],
        &["LEAP", " OFF"][..],
        &["LEAP", " ON"][..],
        &["RE", "CENTER"][..],
        &["CALI", "BRATE"][..],
        &["SA", "VE"][..],
    ] {
        let forbidden = parts.concat();
        assert!(!source.contains(&forbidden), "forbidden all-caps label {forbidden}");
    }
    for parts in [
        &["Disabled"][..],
        &["Mouse"][..],
        &["Myo", " Off"][..],
        &["Myo", " On"][..],
        &["Leap", " Off"][..],
        &["Leap", " On"][..],
        &["Re", "center"][..],
        &["Cali", "brate"][..],
    ] {
        let expected = parts.concat();
        assert!(source.contains(&expected), "missing Title Case label {expected}");
    }
}
```

- [ ] **Step 2: Run copy tests to verify they fail**

Run:

```bash
rtk nix develop -c cargo test --features gui --bin handrail-gui calibration_copy_uses_title_case_and_symbol_requirements
rtk nix develop -c cargo test --features gui --bin handrail-gui mission_control_buttons_use_title_case
```

Expected: FAIL because current copy still has lowercase labels, `continue ->`, `x cancel calibration`, and all-caps controls.

- [ ] **Step 3: Update Mission Control labels**

In `src/bin/gui/mission_control.rs`, update labels as follows:

```rust
let disabled = button(text("Disabled")).on_press(Message::SetMode(OperatingMode::Disabled));
let mouse = button(text("Mouse")).on_press(Message::SetMode(OperatingMode::Mouse));
```

```rust
let myo = button(text(if myo_enabled { "Myo Off" } else { "Myo On" }))
    .on_press(Message::ToggleSource(DeviceKind::Myo, !myo_enabled));
let leap = button(text(if leap_enabled { "Leap Off" } else { "Leap On" }))
    .on_press(Message::ToggleSource(DeviceKind::Leap, !leap_enabled));
```

```rust
let recenter = button(text("Recenter")).on_press(Message::Recenter);
let calibrate = button(text("Calibrate")).on_press(Message::StartCalibration);
```

Change `section_label` so it no longer uppercases supplied labels:

```rust
fn section_label(label: &str) -> iced::widget::Text<'_> {
    text(label)
        .size(12)
        .color(Color::from_rgb(0.95, 0.65, 0.35))
}
```

Update explanatory copy:

```rust
text("Adaptive Smoothing / 1€ Filter")
```

- [ ] **Step 4: Update calibration labels**

In `src/bin/gui.rs`, update stage labels:

```rust
            CalibrationStage::Rest { .. } => "1 / 4  ·  Rest",
            CalibrationStage::Engage { .. } => "2 / 4  ·  Engagement",
            CalibrationStage::MappingLab { .. } => "3 / 4  ·  Mapping Lab",
            CalibrationStage::Done => "4 / 4  ·  Done",
```

Update prompt titles:

```rust
        MappingPrompt::MoveRight => "Move Cursor Right",
        MappingPrompt::MoveLeft => "Move Cursor Left",
        MappingPrompt::MoveUp => "Move Cursor Up",
        MappingPrompt::MoveDown => "Move Cursor Down",
        MappingPrompt::HoldStill => "Hold Still",
```

Update calibration header and buttons:

```rust
text("Calibrate Handrail").size(28),
```

```rust
button(text("Next Prompt"))
button(text("Retake Movement")).on_press(Message::RetakeMappingPrompt)
button(text("Cancel Calibration")).on_press(Message::CancelCalibration)
```

Change the done copy to Title Case where visible:

```rust
text("Calibration Complete")
text("Engagement Pose Detected").size(14)
text("Mapping Recommendation Reviewed").size(14)
```

- [ ] **Step 5: Run copy tests**

Run:

```bash
rtk nix develop -c cargo test --features gui --bin handrail-gui calibration_copy_uses_title_case_and_symbol_requirements
rtk nix develop -c cargo test --features gui --bin handrail-gui mission_control_buttons_use_title_case
```

Expected: PASS.

- [ ] **Step 6: Commit**

Run:

```bash
rtk git add src/bin/gui.rs src/bin/gui/mission_control.rs
rtk git commit -m "gui: clean visible copy"
```

## Task 8: Full Verification And Runtime Deployment

**Files:**

- No source edits unless verification finds a failure.

- [ ] **Step 1: Run formatting and Rust tests**

Run:

```bash
rtk nix develop -c cargo fmt -- --check
rtk nix develop -c cargo test --lib
rtk nix develop -c cargo test --bin handrail
rtk nix develop -c cargo test --features gui --bin handrail-gui
rtk nix develop -c cargo check --features gui --bin handrail-gui
rtk nix develop -c cargo check --features tui --bin handrail-tui
```

Expected: all commands PASS.

- [ ] **Step 2: Run the Nix module check**

Run:

```bash
rtk nix build .#checks.x86_64-linux.nixosModule
```

Expected: PASS.

- [ ] **Step 3: Deploy non-persistent test generation to ruin**

From `/home/jean/Sources/nixos`, run:

```bash
rtk nixos-rebuild test --flake .#ruin --target-host ruin --sudo --override-input handrail path:/home/jean/Projects/handrail/.worktrees/device-lifecycle-controls
```

Expected: deployment succeeds.

- [ ] **Step 4: Verify the live user service and config write path**

Run:

```bash
rtk ssh ruin "systemctl --user show handrail.service -p ActiveState -p SubState -p NRestarts -p ReadWritePaths -p ProtectHome"
```

Expected: `ActiveState=active`, `SubState=running`, `NRestarts=0`, `ProtectHome=read-only`, and `ReadWritePaths` includes both the runtime directory and `/home/jean/.config` or `%h/.config` as rendered by systemd.

After changing one GUI setting, run:

```bash
rtk ssh ruin "test -f ~/.config/handrail/config.toml"
```

Expected: PASS with exit code 0.

- [ ] **Step 5: Ask for runtime review**

Ask Jean to review these flows on `ruin`:

- Open the GUI at a thin window and confirm every control is reachable by scrolling.
- Change sensitivity or a gesture binding and confirm it persists after daemon restart.
- Confirm the Save button is gone.
- Confirm gesture settings are visible and editable.
- Run calibration and confirm it can finish while keeping the current gyro Y/Z mapping.
- Switch to Mouse mode, engage, and confirm the cursor starts from the simple default mapping.

- [ ] **Step 6: Commit any verification-only fixes separately**

If verification exposes a concrete bug, fix it with a failing test first and commit it with a focused message. Do not bundle unrelated cleanup into this task.

## Self-Review Notes

- Spec coverage: persistence, autosave, thin-window layout, gesture settings, Myo default-first calibration, copy cleanup, verification, and runtime acceptance are each covered by at least one task.
- Gap scan: every task has concrete snippets and exact commands.
- Type consistency: helper names used by tests are introduced in the same task before implementation verification.
- Scope check: Leap tracking remains out of scope except for preserving existing diagnostics in the scroll shell.
