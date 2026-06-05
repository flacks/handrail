# Device Lifecycle Controls Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add runtime Myo/Leap enable-disable controls, truthful readiness status, writable config save behavior, and frequent remote `ruin` test deployments.

**Architecture:** Add a small source-control IPC command and keep desired source state separate from observed source state. Myo and Leap runtime tasks become controllable instead of startup-only; disabling releases or stops their hardware loop, while re-enabling resumes hunting/streaming. GUI controls use existing daemon status snapshots and prompt user review at visible checkpoints.

**Tech Stack:** Rust 2024, Tokio, Cap'n Proto IPC, bluer/BlueZ, v4l, Iced GUI, Nix flakes/crane, NixOS remote deployment.

---

## File Structure

- Modify `proto/handrail.capnp`: add additive source-control command fields.
- Modify `src/spatial.rs`: add source target parsing and richer device states.
- Modify `src/ipc.rs`: encode/decode source-control commands and roundtrip tests.
- Modify `src/main.rs`: track desired/observed Myo and Leap states, route source commands, prevent save-to-store, supervise runtime tasks.
- Modify `src/ble.rs`: stop reporting Myo connected before streams are ready and support clean disabled behavior.
- Modify `src/leap.rs`: add persistent capture session helper for stable preview iteration.
- Modify `src/bin/gui.rs`: add messages and commands for source toggles; surface calibration wait reasons.
- Modify `src/bin/gui/mission_control.rs`: render Myo/Leap source controls in the fixed top band or source cards.
- Modify `nixos/module.nix` only if deployment workflow needs a service env/config path change.

## Task 1: Source-Control IPC Contract

**Files:**

- Modify: `proto/handrail.capnp`
- Modify: `src/spatial.rs`
- Modify: `src/ipc.rs`

- [ ] **Step 1: Write the failing IPC roundtrip test**

Add to `src/ipc.rs` tests:

```rust
#[test]
fn source_control_command_round_trips() {
    let original = Command::SetSourceTarget {
        source: DeviceKind::Leap,
        target: SourceTarget::Disabled,
    };

    let decoded = round_trip_command(&original);

    assert!(matches!(
        decoded,
        Command::SetSourceTarget {
            source: DeviceKind::Leap,
            target: SourceTarget::Disabled,
        }
    ));
}
```

- [ ] **Step 2: Verify RED**

Run:

```bash
rtk nix develop -c cargo test --lib source_control_command_round_trips
```

Expected: compile failure because `SetSourceTarget` and `SourceTarget` do not exist.

- [ ] **Step 3: Add source target type**

Add to `src/spatial.rs` near `DeviceKind`/`DeviceState`:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceTarget {
    Enabled,
    Disabled,
}

impl SourceTarget {
    pub fn as_str(&self) -> &'static str {
        match self {
            SourceTarget::Enabled => "enabled",
            SourceTarget::Disabled => "disabled",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "enabled" | "enable" | "on" | "resume" => Some(SourceTarget::Enabled),
            "disabled" | "disable" | "off" | "pause" => Some(SourceTarget::Disabled),
            _ => None,
        }
    }

    pub fn enabled(self) -> bool {
        matches!(self, SourceTarget::Enabled)
    }
}
```

Extend `DeviceState`:

```rust
pub enum DeviceState {
    Disabled,
    Disconnected,
    Connecting,
    Hunting,
    Connected,
    Streaming,
    Paused,
    Error,
}
```

Update `as_str()` and `parse()` with `"hunting"` and `"paused"`.

- [ ] **Step 4: Add additive Cap'n Proto command**

Add to `proto/handrail.capnp` before `struct Command`:

```capnp
struct SourceControlCommand {
  source @0 :Text;  # "myo" | "leap"
  target @1 :Text;  # "enabled" | "disabled"
}
```

Add to `Command` union:

```capnp
sourceControl @7 :SourceControlCommand;
```

- [ ] **Step 5: Encode/decode command**

In `src/ipc.rs`, import `SourceTarget`:

```rust
use crate::spatial::{
    CoordinateSpace, DaemonStatus, DeviceKind, DeviceState, DeviceStatus, InteractionEvent,
    InteractionKind, LeapAbsentReason, LeapBoundingBox, LeapFrameTelemetry, LeapPreviewTelemetry,
    LeapPrimitiveTelemetry, RawTelemetry, SourceTarget,
};
```

Extend `Command`:

```rust
SetSourceTarget { source: DeviceKind, target: SourceTarget },
```

Encode in `build_command`:

```rust
Command::SetSourceTarget { source, target } => {
    let mut b = root.reborrow().init_source_control();
    b.set_source(source.as_str());
    b.set_target(target.as_str());
}
```

Decode in `read_command` command match:

```rust
schema::command::SourceControl(Ok(source_control)) => {
    let source = DeviceKind::parse(source_control.get_source()?.to_str()?)
        .ok_or_else(|| anyhow!("unknown source"))?;
    let target = SourceTarget::parse(source_control.get_target()?.to_str()?)
        .ok_or_else(|| anyhow!("unknown source target"))?;
    Command::SetSourceTarget { source, target }
}
```

- [ ] **Step 6: Verify GREEN**

Run:

```bash
rtk nix develop -c cargo test --lib source_control_command_round_trips
```

Expected: test passes.

- [ ] **Step 7: Commit**

```bash
rtk git add proto/handrail.capnp src/spatial.rs src/ipc.rs
rtk git commit -m "ipc: add source lifecycle command"
```

## Task 2: Truthful Status And Writable Save Target

**Files:**

- Modify: `src/main.rs`
- Test: existing daemon tests in `src/main.rs`

- [ ] **Step 1: Write failing tests for source status and save target**

Add to `src/main.rs` tests:

```rust
#[test]
fn daemon_status_reports_disabled_source_without_stale_connection() {
    let snap = SharedState {
        mode: OperatingMode::Disabled,
        myo_enabled: false,
        myo_state: DeviceState::Disabled,
        myo_message: "disabled".into(),
        leap_enabled: false,
        last_status: StatusTelemetry {
            connected: true,
            address: Some("C3:F0:AD:C4:A7:7E".into()),
            message: "stale".into(),
        },
        last_battery: None,
        leap_state: DeviceState::Disabled,
        leap_message: "disabled".into(),
        last_raw_telemetry: None,
        last_leap_primitives: None,
    };

    let status = daemon_status_from_state(&snap);
    let myo = status.devices.iter().find(|d| d.kind == DeviceKind::Myo).unwrap();

    assert_eq!(myo.state, DeviceState::Disabled);
    assert_eq!(myo.message, "disabled");
}

#[test]
fn immutable_config_path_falls_back_to_default_save_path() {
    let store_path = PathBuf::from("/nix/store/example-handrail-ruin.toml");
    let default_path = PathBuf::from("/home/jean/.config/handrail/config.toml");

    assert_eq!(choose_save_path(Some(store_path), Some(default_path.clone())), default_path);
}
```

- [ ] **Step 2: Verify RED**

Run:

```bash
rtk nix develop -c cargo test --bin handrail daemon_status_reports_disabled_source_without_stale_connection immutable_config_path_falls_back_to_default_save_path
```

Expected: compile failure because `myo_state`, `myo_message`, `leap_enabled`, and `choose_save_path` do not exist.

- [ ] **Step 3: Extend shared state**

Change `SharedState` in `src/main.rs`:

```rust
struct SharedState {
    mode: OperatingMode,
    myo_enabled: bool,
    myo_state: DeviceState,
    myo_message: String,
    leap_enabled: bool,
    last_status: StatusTelemetry,
    last_battery: Option<u8>,
    leap_state: DeviceState,
    leap_message: String,
    last_raw_telemetry: Option<RawTelemetry>,
    last_leap_primitives: Option<LeapPrimitiveTelemetry>,
}
```

Initialize Myo as `Hunting` when enabled and `Disabled` when disabled. Initialize Leap from `cfg.sources.leap.enabled` similarly.

- [ ] **Step 4: Use state fields in daemon status**

Update `daemon_status_from_state` Myo device construction:

```rust
devices.push(DeviceStatus {
    kind: DeviceKind::Myo,
    state: snap.myo_state,
    label: "Myo".into(),
    message: snap.myo_message.clone(),
    battery: snap.last_battery,
    quality: if matches!(snap.myo_state, DeviceState::Streaming | DeviceState::Connected) {
        Some(1.0)
    } else {
        None
    },
});
```

Update Leap to use `snap.leap_enabled` and `snap.leap_state` without stale primitive confidence when disabled.

- [ ] **Step 5: Add save path chooser**

Add near config loading helpers in `src/main.rs`:

```rust
fn choose_save_path(resolved_config_path: Option<PathBuf>, default_path: Option<PathBuf>) -> PathBuf {
    match resolved_config_path {
        Some(path) if !path.starts_with("/nix/store") => path,
        _ => default_path.unwrap_or_else(|| PathBuf::from("config.toml")),
    }
}
```

Use it in `ControlMsg::SaveConfig`:

```rust
let target = path.unwrap_or_else(|| {
    choose_save_path(saved_config_path.clone(), config::default_config_path())
});
```

- [ ] **Step 6: Verify GREEN**

Run:

```bash
rtk nix develop -c cargo test --bin handrail daemon_status_reports_disabled_source_without_stale_connection immutable_config_path_falls_back_to_default_save_path
```

Expected: both tests pass.

- [ ] **Step 7: Commit**

```bash
rtk git add src/main.rs
rtk git commit -m "daemon: track source status explicitly"
```

## Task 3: Myo Enable/Disable And Readiness

**Files:**

- Modify: `src/ble.rs`
- Modify: `src/main.rs`

- [ ] **Step 1: Write failing BLE readiness test**

Add a pure unit test in `src/ble.rs` tests for the state reducer introduced in Step 3:

```rust
#[test]
fn myo_ready_is_reported_only_after_stream_setup() {
    let mut state = MyoLifecycleState::default();

    state.on_connecting("C3:F0:AD:C4:A7:7E".into());
    assert_eq!(state.device_state, DeviceState::Hunting);

    state.on_streaming("C3:F0:AD:C4:A7:7E".into());
    assert_eq!(state.device_state, DeviceState::Streaming);
}
```

- [ ] **Step 2: Verify RED**

Run:

```bash
rtk nix develop -c cargo test --bin handrail myo_ready_is_reported_only_after_stream_setup
```

Expected: compile failure because `MyoLifecycleState` does not exist.

- [ ] **Step 3: Add lifecycle events**

In `src/ble.rs`, extend `MyoEvent`:

```rust
Hunting { message: String },
Streaming(Address),
Disabled,
```

Move `tx.send(MyoEvent::Connected(addr))` from immediately after `device.connect()` to after `initialize_myo(&cmd_char).await?` and stream setup. Prefer sending `MyoEvent::Streaming(addr)` at that point.

- [ ] **Step 4: Add source enable control path**

In `src/main.rs`, add `ControlMsg::SetSourceTarget(DeviceKind, SourceTarget)` and route `Command::SetSourceTarget` to it in `handle_ipc_client`.

For the first implementation, disabling Myo should abort the running BLE task and publish disabled status. Re-enabling should spawn a new BLE task with the existing device address.

Use this shape in `main`:

```rust
struct MyoTaskHandle {
    join: tokio::task::JoinHandle<()>,
    command_tx: mpsc::Sender<BleCommand>,
}
```

Store it as `Option<MyoTaskHandle>` in the main loop and pass mutable access to `handle_control`.

- [ ] **Step 5: Update Myo status handling**

In `handle_ble_event`:

```rust
ble::MyoEvent::Hunting { message } => {
    let daemon_status = {
        let mut guard = state.lock().await;
        guard.myo_state = DeviceState::Hunting;
        guard.myo_message = message;
        daemon_status_from_state(&guard)
    };
    let _ = telemetry_tx.send(Telemetry::DaemonStatus(daemon_status));
}

ble::MyoEvent::Streaming(addr) => {
    let status = StatusTelemetry {
        connected: true,
        address: Some(addr.to_string()),
        message: "streaming".to_string(),
    };
    let daemon_status = {
        let mut guard = state.lock().await;
        guard.myo_state = DeviceState::Streaming;
        guard.myo_message = "streaming".into();
        guard.last_status = status.clone();
        daemon_status_from_state(&guard)
    };
    let _ = telemetry_tx.send(Telemetry::Status(status));
    let _ = telemetry_tx.send(Telemetry::DaemonStatus(daemon_status));
}
```

- [ ] **Step 6: Verify Myo tests**

Run:

```bash
rtk nix develop -c cargo test --bin handrail myo
```

Expected: Myo-related daemon tests pass.

- [ ] **Step 7: Commit and deploy checkpoint**

```bash
rtk git add src/ble.rs src/main.rs
rtk git commit -m "daemon: control myo lifecycle"
```

Deploy for review:

```bash
rtk nixos-rebuild test --flake .#ruin --target-host ruin --sudo --override-input handrail path:/home/jean/Projects/handrail/.worktrees/device-lifecycle-controls
```

Ask the user to verify: Myo disable stops hunting, Myo enable resumes, calibration shows IMU stats only after streaming.

## Task 4: Leap Enable/Disable And Persistent Capture

**Files:**

- Modify: `src/leap.rs`
- Modify: `src/main.rs`

- [ ] **Step 1: Write failing Leap capture-session test**

Add to `src/leap.rs` tests:

```rust
#[test]
fn leap_retry_delay_backs_off_after_failures() {
    let mut backoff = LeapRetryBackoff::default();

    assert_eq!(backoff.next_delay_ms(), 250);
    backoff.record_failure();
    assert_eq!(backoff.next_delay_ms(), 500);
    backoff.record_failure();
    assert_eq!(backoff.next_delay_ms(), 1000);
    backoff.record_success();
    assert_eq!(backoff.next_delay_ms(), 250);
}
```

- [ ] **Step 2: Verify RED**

Run:

```bash
rtk nix develop -c cargo test --lib leap_retry_delay_backs_off_after_failures
```

Expected: compile failure because `LeapRetryBackoff` does not exist.

- [ ] **Step 3: Add persistent capture helper**

In `src/leap.rs`, add:

```rust
pub struct LeapCapture {
    config: LeapConfig,
    frame: u64,
}

impl LeapCapture {
    pub fn open(config: LeapConfig) -> Result<Self> {
        Ok(Self { config, frame: 0 })
    }

    pub fn next_frame(&mut self) -> Result<LeapFrame> {
        self.frame = self.frame.saturating_add(1);
        capture_once(&self.config)
    }
}
```

If the first implementation keeps `capture_once` internally, still centralize future persistent-stream ownership behind `LeapCapture` so callers stop depending on reopen-per-frame semantics.

Add:

```rust
#[derive(Debug, Clone, Copy)]
pub struct LeapRetryBackoff {
    failures: u8,
}

impl Default for LeapRetryBackoff {
    fn default() -> Self {
        Self { failures: 0 }
    }
}

impl LeapRetryBackoff {
    pub fn record_failure(&mut self) {
        self.failures = self.failures.saturating_add(1).min(4);
    }

    pub fn record_success(&mut self) {
        self.failures = 0;
    }

    pub fn next_delay_ms(&self) -> u64 {
        250_u64.saturating_mul(1_u64 << self.failures.min(3))
    }
}
```

- [ ] **Step 4: Add Leap cancellation flag**

In `src/main.rs`, replace startup-only Leap spawn with a restartable `LeapTaskHandle`:

```rust
struct LeapTaskHandle {
    cancel: Arc<AtomicBool>,
    join: tokio::task::JoinHandle<()>,
}
```

The Leap loop exits when `cancel.load(Ordering::Relaxed)` is true. Disabling sets cancel, clears stale preview/primitives, and publishes disabled status. Re-enabling spawns a fresh loop.

- [ ] **Step 5: Bound capture failure logs**

Use `LeapRetryBackoff` so repeated failures update status but do not error-log every 250ms forever. Log the first failure at `error`, subsequent repeated failures at `warn` or only on delay changes.

- [ ] **Step 6: Verify Leap tests**

Run:

```bash
rtk nix develop -c cargo test --lib leap_retry_delay_backs_off_after_failures
rtk nix develop -c cargo test --bin handrail daemon_status_from_state_reflects_current_leap_quality
```

Expected: tests pass.

- [ ] **Step 7: Commit and deploy checkpoint**

```bash
rtk git add src/leap.rs src/main.rs
rtk git commit -m "daemon: control leap lifecycle"
```

Deploy for review:

```bash
rtk nixos-rebuild test --flake .#ruin --target-host ruin --sudo --override-input handrail path:/home/jean/Projects/handrail/.worktrees/device-lifecycle-controls
```

Ask the user to verify: Leap disable cools/stops capture, Leap enable resumes preview attempts, repeated capture errors no longer flood logs.

## Task 5: GUI Source Controls And Calibration Wait Reasons

**Files:**

- Modify: `src/bin/gui.rs`
- Modify: `src/bin/gui/mission_control.rs`

- [ ] **Step 1: Write failing GUI command test**

Add to `src/bin/gui.rs` tests:

```rust
#[test]
fn source_toggle_message_builds_lifecycle_command() {
    let command = source_toggle_command(DeviceKind::Leap, false);

    assert!(matches!(
        command,
        Command::SetSourceTarget {
            source: DeviceKind::Leap,
            target: SourceTarget::Disabled,
        }
    ));
}
```

- [ ] **Step 2: Verify RED**

Run:

```bash
rtk nix develop -c cargo test --features gui --bin handrail-gui source_toggle_message_builds_lifecycle_command
```

Expected: compile failure because helper/message does not exist.

- [ ] **Step 3: Add GUI messages and helper**

In `src/bin/gui.rs`, add:

```rust
ToggleSource(DeviceKind, bool),
```

Add helper:

```rust
fn source_toggle_command(source: DeviceKind, enabled: bool) -> Command {
    Command::SetSourceTarget {
        source,
        target: if enabled { SourceTarget::Enabled } else { SourceTarget::Disabled },
    }
}
```

Handle message:

```rust
Message::ToggleSource(source, enabled) => self.send(source_toggle_command(source, enabled)),
```

- [ ] **Step 4: Render source controls**

In `src/bin/gui/mission_control.rs`, render stable-width buttons in the existing fixed control band or a top source row:

```rust
button(text(if myo_enabled { "MYO OFF" } else { "MYO ON" }))
    .width(Length::Fixed(96.0))
    .on_press(Message::ToggleSource(DeviceKind::Myo, !myo_enabled));

button(text(if leap_enabled { "LEAP OFF" } else { "LEAP ON" }))
    .width(Length::Fixed(104.0))
    .on_press(Message::ToggleSource(DeviceKind::Leap, !leap_enabled));
```

Compute `myo_enabled` and `leap_enabled` from `app.devices` states: disabled means off; all other states mean on.

- [ ] **Step 5: Add calibration wait reason**

Add a pure helper in `src/bin/gui.rs`:

```rust
fn calibration_wait_reason(
    stage: &CalibrationStage,
    imu: Option<&ImuTelemetry>,
    devices: &[DeviceStatus],
) -> Option<&'static str> {
    let myo = devices.iter().find(|d| d.kind == DeviceKind::Myo);
    if myo.map(|d| d.state == DeviceState::Disabled).unwrap_or(false) {
        return Some("Myo is disabled");
    }
    if !matches!(myo.map(|d| d.state), Some(DeviceState::Streaming | DeviceState::Connected)) {
        return Some("Waiting for Myo IMU stream");
    }
    if imu.is_none() {
        return Some("No IMU frames yet");
    }
    match stage {
        CalibrationStage::Rest { .. } if !imu.unwrap().at_rest => Some("Hold still until rest is detected"),
        CalibrationStage::Engage { .. } if !imu.unwrap().engaged => Some("Hold the engagement pose"),
        _ => None,
    }
}
```

Render this in `calibration_view`.

- [ ] **Step 6: Verify GUI tests/check**

Run:

```bash
rtk nix develop -c cargo test --features gui --bin handrail-gui
rtk nix develop -c cargo check --features gui --bin handrail-gui
```

Expected: GUI tests pass and GUI binary checks.

- [ ] **Step 7: Commit and visual-review checkpoint**

```bash
rtk git add src/bin/gui.rs src/bin/gui/mission_control.rs
rtk git commit -m "gui: add source lifecycle controls"
```

Use the visual companion if layout review is needed. Then deploy:

```bash
rtk nixos-rebuild test --flake .#ruin --target-host ruin --sudo --override-input handrail path:/home/jean/Projects/handrail/.worktrees/device-lifecycle-controls
```

Ask the user to verify GUI source toggles and calibration wait reasons.

## Task 6: Full Verification And Final Deployment Decision

**Files:**

- Modify only if verification finds issues.

- [ ] **Step 1: Run full local verification**

```bash
rtk nix develop -c cargo fmt -- --check
rtk nix develop -c cargo test --lib
rtk nix develop -c cargo test --bin handrail
rtk nix develop -c cargo test --features gui --bin handrail-gui
rtk nix develop -c cargo check --features gui --bin handrail-gui
rtk nix develop -c cargo check --features tui --bin handrail-tui
rtk nix develop -c cargo clippy --release --locked --all-targets -- -D warnings
rtk git diff --check
```

Expected: all commands pass.

- [ ] **Step 2: Deploy a remote test generation**

From `/home/jean/Sources/nixos`:

```bash
rtk nixos-rebuild test --flake .#ruin --target-host ruin --sudo --override-input handrail path:/home/jean/Projects/handrail/.worktrees/device-lifecycle-controls
```

Expected: remote test generation activates and `handrail.service` restarts.

- [ ] **Step 3: Verify remote service signals**

```bash
rtk ssh ruin 'systemctl --user show handrail.service -p ActiveState -p SubState -p MainPID -p NRestarts'
rtk ssh ruin 'journalctl --user -u handrail.service -n 120 --no-pager'
```

Expected: service active/running, no restart loop, source states reflect GUI toggles.

- [ ] **Step 4: Prompt user review**

Ask the user to review on `ruin`:

- Myo OFF stops hunting and allows charging/put-away.
- Myo ON resumes hunting/streaming and calibration stats appear only when streaming.
- Leap OFF stops capture/log spam and the device cools.
- Leap ON resumes preview attempts.
- GUI state labels remain stable and understandable.

- [ ] **Step 5: Finalize after approval**

Only after user approval, push Handrail branch/main and update NixOS lock for a persistent `switch` deployment.
