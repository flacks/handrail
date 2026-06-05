# Responsive Device Status Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make Handrail Mission Control's fixed top band readable and non-overflowing at narrow window widths.

**Architecture:** Keep the existing fixed control band above the scroll region, but split its layout into explicit `Wide`, `Compact`, and `Narrow` profiles. Replace fixed-width clipped IPC/device text with small status-card summaries that preserve complete state messages and stack on narrow windows.

**Tech Stack:** Rust 2024, Iced 0.14 widgets, existing `handrail::spatial::DeviceStatus` telemetry, Nix dev shell verification with `rtk nix develop -c ...`.

---

## File Structure

- Modify `src/bin/gui/mission_control.rs`: add responsive control-band layout helpers, status-card summary helpers, and render the new top-band structure.
- Test `src/bin/gui/mission_control.rs`: extend existing pure tests for layout breakpoints and status text preservation.

No daemon or IPC schema changes are needed for this slice.

## Task 1: Control Band Layout Profiles

**Files:**

- Modify: `src/bin/gui/mission_control.rs`

- [ ] **Step 1: Write failing layout profile tests**

Add these tests to the existing `#[cfg(test)] mod tests` in `src/bin/gui/mission_control.rs`:

```rust
#[test]
fn control_band_layout_stacks_at_narrow_widths() {
    assert_eq!(
        control_band_layout_for(Size::new(420.0, 720.0)),
        ControlBandLayout::Narrow
    );
}

#[test]
fn control_band_layout_uses_compact_between_narrow_and_wide() {
    assert_eq!(
        control_band_layout_for(Size::new(900.0, 700.0)),
        ControlBandLayout::Compact
    );
}

#[test]
fn narrow_control_band_is_tallest() {
    assert!(
        control_band_height(ControlBandLayout::Narrow)
            > control_band_height(ControlBandLayout::Compact)
    );
    assert!(
        control_band_height(ControlBandLayout::Compact)
            > control_band_height(ControlBandLayout::Wide)
    );
}
```

- [ ] **Step 2: Verify RED**

Run:

```bash
rtk nix develop -c cargo test --features gui --bin handrail-gui control_band_layout
```

Expected: compile failure because `ControlBandLayout` and `control_band_layout_for` do not exist, and `control_band_height` still takes `DeckLayout`.

- [ ] **Step 3: Add layout profile helpers**

In `src/bin/gui/mission_control.rs`, replace the old control-band height constants and `control_band_height(DeckLayout)` helper with:

```rust
const WIDE_CONTROL_BAND_HEIGHT: f32 = 168.0;
const COMPACT_CONTROL_BAND_HEIGHT: f32 = 236.0;
const NARROW_CONTROL_BAND_HEIGHT: f32 = 360.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ControlBandLayout {
    Wide,
    Compact,
    Narrow,
}

fn control_band_layout_for(size: Size) -> ControlBandLayout {
    if size.width < 560.0 {
        ControlBandLayout::Narrow
    } else if size.width < 1120.0 {
        ControlBandLayout::Compact
    } else {
        ControlBandLayout::Wide
    }
}

fn control_band_height(layout: ControlBandLayout) -> f32 {
    match layout {
        ControlBandLayout::Wide => WIDE_CONTROL_BAND_HEIGHT,
        ControlBandLayout::Compact => COMPACT_CONTROL_BAND_HEIGHT,
        ControlBandLayout::Narrow => NARROW_CONTROL_BAND_HEIGHT,
    }
}
```

In `instrument_deck`, keep the existing `let layout = deck_layout_for(size);` line and add a second layout value immediately after it:

```rust
let layout = deck_layout_for(size);
let control_layout = control_band_layout_for(size);
```

Then change the top-band call in the final `column![...]` from:

```rust
control_band(app, layout),
```

to:

```rust
control_band(app, control_layout),
```

Change `control_band` signature:

```rust
fn control_band(app: &App, layout: ControlBandLayout) -> Element<'_, Message> {
```

- [ ] **Step 4: Verify GREEN**

Run:

```bash
rtk nix develop -c cargo test --features gui --bin handrail-gui control_band_layout
```

Expected: the three new layout tests pass.

- [ ] **Step 5: Commit**

```bash
rtk git add src/bin/gui/mission_control.rs
rtk git commit -m "gui: classify control band layouts"
```

## Task 2: Readable IPC And Device Summaries

**Files:**

- Modify: `src/bin/gui/mission_control.rs`

- [ ] **Step 1: Write failing status summary tests**

Add these tests to `src/bin/gui/mission_control.rs`:

```rust
#[test]
fn ipc_summary_preserves_full_status_text() {
    let summary = ipc_summary("disconnected (disabled)", Some(72));

    assert_eq!(summary.title, "IPC");
    assert_eq!(summary.primary, "disconnected (disabled)");
    assert_eq!(summary.secondary, "battery 72%");
}

#[test]
fn device_summary_preserves_disabled_message() {
    let devices = vec![handrail::spatial::DeviceStatus {
        kind: DeviceKind::Myo,
        state: DeviceState::Disabled,
        label: "Myo armband".into(),
        message: "disabled".into(),
        battery: None,
        quality: None,
    }];

    let summary = device_summary(&devices, DeviceKind::Myo);

    assert_eq!(summary.title, "Myo");
    assert_eq!(summary.primary, "disabled");
    assert_eq!(summary.secondary, "disabled");
}
```

- [ ] **Step 2: Verify RED**

Run:

```bash
rtk nix develop -c cargo test --features gui --bin handrail-gui summary
```

Expected: compile failure because `StatusSummary`, `ipc_summary`, and `device_summary` do not exist.

- [ ] **Step 3: Add summary helpers**

Add these helpers near `source_buttons` in `src/bin/gui/mission_control.rs`:

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
struct StatusSummary {
    title: &'static str,
    primary: String,
    secondary: String,
}

fn ipc_summary(status: &str, battery: Option<u8>) -> StatusSummary {
    StatusSummary {
        title: "IPC",
        primary: status.to_string(),
        secondary: battery
            .map(|level| format!("battery {level}%"))
            .unwrap_or_else(|| "battery unknown".into()),
    }
}

fn device_summary(devices: &[handrail::spatial::DeviceStatus], kind: DeviceKind) -> StatusSummary {
    let title = match kind {
        DeviceKind::Myo => "Myo",
        DeviceKind::Leap => "Leap",
    };
    match devices.iter().find(|device| device.kind == kind) {
        Some(device) => StatusSummary {
            title,
            primary: device.state.as_str().to_string(),
            secondary: device.message.clone(),
        },
        None => StatusSummary {
            title,
            primary: "waiting".into(),
            secondary: "snapshot pending".into(),
        },
    }
}
```

Remove the old `device_summary` string construction from `control_band`. Keep `fixed_percent` only if other metric cards still use it; otherwise remove it after tests pass.

- [ ] **Step 4: Verify GREEN**

Run:

```bash
rtk nix develop -c cargo test --features gui --bin handrail-gui summary
```

Expected: both summary tests pass.

- [ ] **Step 5: Commit**

```bash
rtk git add src/bin/gui/mission_control.rs
rtk git commit -m "gui: summarize device status without clipping"
```

## Task 3: Render Responsive Status Cards And Button Groups

**Files:**

- Modify: `src/bin/gui/mission_control.rs`

- [ ] **Step 1: Write failing source-code guard tests**

Add these tests to `src/bin/gui/mission_control.rs`:

```rust
#[test]
fn control_band_no_longer_uses_stable_text_clipping() {
    let source = include_str!("mission_control.rs");

    assert!(
        !source.contains("stable_text(&app.status"),
        "IPC status must be rendered as readable card text, not fixed-width clipped text"
    );
    assert!(
        !source.contains("stable_text(&device_summary"),
        "device state must be rendered as cards, not fixed-width clipped summary text"
    );
}

#[test]
fn narrow_controls_use_fill_width_buttons() {
    let source = include_str!("mission_control.rs");

    assert!(source.contains("ControlBandLayout::Narrow"));
    assert!(source.contains(".width(Length::Fill)"));
}
```

- [ ] **Step 2: Verify RED**

Run the two filters separately because Cargo accepts one test filter at a time:

```bash
rtk nix develop -c cargo test --features gui --bin handrail-gui control_band_no_longer_uses_stable_text_clipping
rtk nix develop -c cargo test --features gui --bin handrail-gui narrow_controls_use_fill_width_buttons
```

Expected: at least `control_band_no_longer_uses_stable_text_clipping` fails while the old clipped text remains.

- [ ] **Step 3: Add reusable card and button helpers**

Add these helpers near `source_buttons`:

```rust
fn status_card(summary: StatusSummary) -> Element<'static, Message> {
    container(
        column![
            section_label(summary.title),
            text(summary.primary).size(13),
            text(summary.secondary)
                .size(12)
                .color(Color::from_rgb(0.70, 0.78, 0.80)),
        ]
        .spacing(4),
    )
    .padding(10)
    .width(Length::Fill)
    .into()
}

fn mode_buttons(layout: ControlBandLayout) -> Element<'static, Message> {
    let disabled = button(text("DISABLED")).on_press(Message::SetMode(OperatingMode::Disabled));
    let mouse = button(text("MOUSE")).on_press(Message::SetMode(OperatingMode::Mouse));

    match layout {
        ControlBandLayout::Narrow => column![
            disabled.width(Length::Fill),
            mouse.width(Length::Fill),
        ]
        .spacing(8)
        .into(),
        ControlBandLayout::Compact | ControlBandLayout::Wide => row![
            disabled.width(Length::Fixed(96.0)),
            mouse.width(Length::Fixed(76.0)),
        ]
        .spacing(8)
        .into(),
    }
}

fn source_buttons(app: &App, layout: ControlBandLayout) -> Element<'_, Message> {
    let myo_enabled = source_enabled(app, DeviceKind::Myo);
    let leap_enabled = source_enabled(app, DeviceKind::Leap);
    let myo = button(text(if myo_enabled { "MYO OFF" } else { "MYO ON" }))
        .on_press(Message::ToggleSource(DeviceKind::Myo, !myo_enabled));
    let leap = button(text(if leap_enabled { "LEAP OFF" } else { "LEAP ON" }))
        .on_press(Message::ToggleSource(DeviceKind::Leap, !leap_enabled));

    match layout {
        ControlBandLayout::Narrow => column![
            myo.width(Length::Fill),
            leap.width(Length::Fill),
        ]
        .spacing(8)
        .into(),
        ControlBandLayout::Compact | ControlBandLayout::Wide => row![
            myo.width(Length::Fixed(96.0)),
            leap.width(Length::Fixed(104.0)),
        ]
        .spacing(8)
        .into(),
    }
}

fn action_buttons(layout: ControlBandLayout) -> Element<'static, Message> {
    let recenter = button(text("RECENTER")).on_press(Message::Recenter);
    let save = button(text("SAVE")).on_press(Message::SaveConfig);
    let calibrate = button(text("CALIBRATE")).on_press(Message::StartCalibration);

    match layout {
        ControlBandLayout::Narrow => column![
            recenter.width(Length::Fill),
            save.width(Length::Fill),
            calibrate.width(Length::Fill),
        ]
        .spacing(8)
        .into(),
        ControlBandLayout::Compact | ControlBandLayout::Wide => row![
            recenter.width(Length::Fixed(96.0)),
            save.width(Length::Fixed(72.0)),
            calibrate.width(Length::Fixed(104.0)),
        ]
        .spacing(8)
        .into(),
    }
}
```

- [ ] **Step 4: Rewrite `control_band` rendering**

Replace the status and controls construction inside `control_band` with this structure:

```rust
let ipc = status_card(ipc_summary(&app.status, app.battery));
let myo = status_card(device_summary(&app.devices, DeviceKind::Myo));
let leap = status_card(device_summary(&app.devices, DeviceKind::Leap));

let status_group: Element<'_, Message> = match layout {
    ControlBandLayout::Wide => row![ipc, myo, leap].spacing(8).width(Length::Fill).into(),
    ControlBandLayout::Compact | ControlBandLayout::Narrow => column![ipc, myo, leap]
        .spacing(8)
        .width(Length::Fill)
        .into(),
};

let controls = column![
    text("Controls")
        .size(13)
        .color(Color::from_rgb(0.66, 0.82, 0.84)),
    mode_buttons(layout),
    source_buttons(app, layout),
    action_buttons(layout),
]
.spacing(8)
.width(Length::Fill);

let content: Element<'_, Message> = match layout {
    ControlBandLayout::Wide => row![identity, status_group, controls]
        .spacing(PANEL_GAP)
        .width(Length::Fill)
        .into(),
    ControlBandLayout::Compact => column![row![identity, controls].spacing(PANEL_GAP), status_group]
        .spacing(8)
        .width(Length::Fill)
        .into(),
    ControlBandLayout::Narrow => column![identity, status_group, controls]
        .spacing(8)
        .width(Length::Fill)
        .into(),
};
```

Remove the old `status`, `mode_buttons`, `action_buttons`, and `portrait_controls` local variables from `control_band` after the new helpers are used.

- [ ] **Step 5: Verify GREEN**

Run:

```bash
rtk nix develop -c cargo test --features gui --bin handrail-gui control_band_no_longer_uses_stable_text_clipping
rtk nix develop -c cargo test --features gui --bin handrail-gui narrow_controls_use_fill_width_buttons
rtk nix develop -c cargo check --features gui --bin handrail-gui
```

Expected: both tests pass and the GUI binary checks.

- [ ] **Step 6: Commit**

```bash
rtk git add src/bin/gui/mission_control.rs
rtk git commit -m "gui: make mission controls responsive"
```

## Task 4: Final Verification And Review Deployment

**Files:**

- Modify only if verification finds issues.

- [ ] **Step 1: Run full local verification**

Run:

```bash
rtk nix develop -c cargo fmt -- --check
rtk nix develop -c cargo test --lib
rtk nix develop -c cargo test --bin handrail
rtk nix develop -c cargo test --features gui --bin handrail-gui
rtk nix develop -c cargo check --features gui --bin handrail-gui
rtk nix develop -c cargo check --features tui --bin handrail-tui
```

Expected:

- library tests pass
- daemon tests pass
- GUI tests pass
- GUI check passes
- TUI check passes

- [ ] **Step 2: Inspect diff before deployment**

Run:

```bash
rtk git status --short
rtk git diff -- src/bin/gui/mission_control.rs
rtk git log --oneline -10
```

Expected: only intentional Mission Control changes remain, or the worktree is clean if Task 3 committed all changes.

- [ ] **Step 3: Deploy non-persistent test generation to `ruin`**

From `/home/jean/Sources/nixos`, run:

```bash
rtk nixos-rebuild test --flake .#ruin --target-host ruin --sudo --override-input handrail path:/home/jean/Projects/handrail/.worktrees/device-lifecycle-controls
```

Expected: rebuild succeeds, user `handrail.service` restarts.

- [ ] **Step 4: Check remote service state**

From `/home/jean/Sources/nixos`, run:

```bash
rtk ssh ruin systemctl --user show handrail.service --property=ActiveState,SubState,NRestarts,ExecMainStatus
```

Expected:

```text
ActiveState=active
SubState=running
NRestarts=0
ExecMainStatus=0
```

- [ ] **Step 5: Ask for runtime review**

Ask the user to verify:

- Shrinking the GUI no longer clips top-band buttons horizontally.
- `IPC`, `Myo`, and `Leap` status text is readable and not chopped mid-word.
- Myo/Leap source buttons still work.
- Leap infrared preview overflow behavior remains acceptable.
