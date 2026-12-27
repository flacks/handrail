/// handrail: Unified Myo and Leap spatial input daemon
///
/// Connects to a Myo armband via BLE GATT and drives a Linux uinput virtual
/// mouse from its IMU + classifier data. The daemon runs as a backgrounded
/// service and is controlled by the GUI (`handrail-gui`) or TUI
/// (`handrail-tui`) over a Cap'n Proto IPC socket.
///
/// Mouse mode is **disabled by default**. The cursor only moves once the
/// active client switches the daemon's `OperatingMode` to `Mouse`. Pair with
/// libinput tap-to-click on the touchpad for fast L/R/M clicks.
// The generated capnp module is included at the crate root so the codegen's
// absolute `crate::handrail_capnp::...` paths resolve. Both the daemon
// binary and the library declare their own copy because they are separate
// crates that happen to share source files.
#[allow(clippy::all)]
#[allow(dead_code)]
#[allow(non_snake_case)]
#[allow(non_camel_case_types)]
#[allow(unused_imports)]
mod handrail_capnp {
    include!(concat!(env!("OUT_DIR"), "/handrail_capnp.rs"));
}

mod ble;
// The following modules are also exported via lib.rs for consumption by the
// GUI/TUI client bins. The daemon only uses a subset, so allow dead_code on
// the bin's duplicated copies (the lib analysis still flags real dead code).
#[allow(dead_code)]
mod config;
#[allow(dead_code)]
mod filters;
// Fusion policy is pure and tested, but the first Mission Control milestone
// keeps Leap click actions diagnostic-only until Scenario Lab shows stable intent.
#[allow(dead_code)]
mod fusion;
#[allow(dead_code)]
mod gestures;
#[allow(dead_code)]
mod imu;
mod input;
#[allow(dead_code)]
mod ipc;
mod leap;
#[allow(dead_code)]
mod leap_calibration;
mod leap_probe;
mod leap_tracker;
#[allow(dead_code)]
mod myo_orientation;
mod myo_probe;
mod output;
#[allow(dead_code)]
mod protocol;
#[allow(dead_code)]
mod spatial;
mod workspace_output;
mod workspaces;

use anyhow::{Context, Result};
use ble::BleCommand;
use clap::Parser;
use config::OperatingMode;
use fusion::{FusionAction, FusionConfig, FusionState};
use gestures::{Action, ButtonState, GestureProcessor};
use imu::{ArmOrientation, ImuProcessor};
use ipc::{
    Command, ConfigSnapshotTelemetry, ImuTelemetry, PoseTelemetry, StatusTelemetry, Telemetry,
};
use leap_calibration::{LeapCalibratedTracker, LeapCalibrationCommand, LeapFpsSnapshot};
use output::{PointerOutput, PointerOutputDevice};
use spatial::{
    DeviceKind, DeviceState, DeviceStatus, LeapPrimitiveTelemetry, RawTelemetry, SourceTarget,
};
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc as std_mpsc,
};
use std::time::{Duration, Instant};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{Mutex, broadcast, mpsc};
use tokio_util::compat::{TokioAsyncReadCompatExt, TokioAsyncWriteCompatExt};
use tracing::{error, info, warn};
use tracing_subscriber::{EnvFilter, fmt, prelude::*};

#[derive(Parser, Debug)]
#[command(
    name = "handrail",
    about = "Unified Myo and Leap spatial input daemon",
    version
)]
struct Cli {
    #[arg(short, long, value_name = "FILE")]
    config: Option<PathBuf>,

    #[arg(short, long, value_name = "ADDR")]
    device: Option<String>,

    #[arg(short, long, default_value = "info")]
    log_level: String,

    /// Override the IPC socket path (defaults to $XDG_RUNTIME_DIR/handrail.sock).
    /// Pass "none" to disable IPC entirely.
    #[arg(long)]
    ipc_socket: Option<String>,

    /// Force the initial operating mode to `mouse` (debug aid). By default
    /// the daemon starts in `disabled`.
    #[arg(long)]
    enable_mouse: bool,

    /// Run just the Myo workspace controller. Preview logs actions without creating input devices.
    #[arg(long, value_enum, conflicts_with_all = ["enable_mouse", "ipc_socket"])]
    workspaces: Option<workspaces::Mode>,

    /// Use calibrated Leap motion exclusively. With Myo enabled, it supplies poses only.
    #[arg(long, conflicts_with = "workspaces")]
    leap_pointer: bool,

    /// Measure incoming stereo frames for up to 5 s. No images are saved or input emitted.
    #[arg(long, conflicts_with_all = ["myo_probe", "myo_compare", "workspaces", "enable_mouse", "ipc_socket", "leap_pointer"])]
    leap_probe: bool,

    /// Count raw EMG, IMU and classifier packets for five seconds without desktop input.
    #[arg(long, conflicts_with_all = ["workspaces", "enable_mouse", "ipc_socket", "leap_pointer"])]
    myo_probe: bool,

    /// Compare raw muscle activity with the onboard poses for 30 seconds without desktop input.
    #[arg(long, conflicts_with_all = ["myo_probe", "workspaces", "enable_mouse", "ipc_socket", "leap_pointer"])]
    myo_compare: bool,
}

/// Internal control messages handled by the main event loop.
enum ControlMsg {
    SetMode(OperatingMode),
    SetImuConfig(config::ImuConfig),
    SetGestureConfig(config::GestureConfig),
    SetSourceTarget(DeviceKind, SourceTarget),
    LeapCalibration(LeapCalibrationCommand),
    Recenter,
    SaveConfig(Option<PathBuf>),
    Vibrate(protocol::VibrationKind),
    /// A client just connected — push a status + mode snapshot to telemetry.
    SendSnapshot,
}

/// Shared daemon state surfaced to the IPC layer for snapshots.
struct SharedState {
    mode: OperatingMode,
    myo_enabled: bool,
    myo_state: DeviceState,
    myo_message: String,
    leap_enabled: bool,
    last_status: StatusTelemetry,
    /// Last battery level we heard from the band (None = never read).
    last_battery: Option<u8>,
    leap_state: DeviceState,
    leap_message: String,
    last_raw_telemetry: Option<RawTelemetry>,
    last_leap_primitives: Option<LeapPrimitiveTelemetry>,
}

struct MyoTaskHandle {
    join: tokio::task::JoinHandle<()>,
    command_tx: mpsc::Sender<BleCommand>,
}

impl MyoTaskHandle {
    async fn stop(mut self, rx: &mut mpsc::Receiver<ble::TimedEvent>) {
        drop(self.command_tx);
        // Cancels pending discovery, connect and event sends as well as streaming.
        rx.close();
        if tokio::time::timeout(Duration::from_secs(4), &mut self.join)
            .await
            .is_err()
        {
            self.join.abort();
            let _ = self.join.await;
            warn!("Timed out waiting for BLE shutdown");
        }
    }
}

type TimedTracking = (Instant, spatial::LeapTrackingTelemetry);

struct LeapTaskHandle {
    cancel: Arc<AtomicBool>,
    command_tx: std_mpsc::Sender<LeapCalibrationCommand>,
    join: tokio::task::JoinHandle<()>,
}

fn daemon_status_from_state(snap: &SharedState) -> spatial::DaemonStatus {
    let mut devices = Vec::new();
    devices.push(DeviceStatus {
        kind: DeviceKind::Myo,
        state: snap.myo_state,
        label: snap
            .last_status
            .address
            .clone()
            .unwrap_or_else(|| "Myo armband".into()),
        message: snap.myo_message.clone(),
        battery: snap.last_battery,
        quality: if matches!(
            snap.myo_state,
            DeviceState::Connected | DeviceState::Streaming
        ) {
            Some(1.0)
        } else {
            None
        },
    });
    devices.push(DeviceStatus {
        kind: DeviceKind::Leap,
        state: snap.leap_state,
        label: "Leap Motion Controller".into(),
        message: snap.leap_message.clone(),
        battery: None,
        quality: if snap.leap_enabled {
            snap.last_leap_primitives.as_ref().map(|p| p.confidence)
        } else {
            None
        },
    });
    spatial::DaemonStatus {
        mode: snap.mode.as_str().into(),
        devices,
        warnings: Vec::new(),
    }
}

fn choose_save_path(
    resolved_config_path: Option<PathBuf>,
    default_path: Option<PathBuf>,
) -> PathBuf {
    match resolved_config_path {
        Some(path) if !path.starts_with("/nix/store") => path,
        _ => default_path.unwrap_or_else(|| PathBuf::from("config.toml")),
    }
}

fn merge_client_imu_config_preserving_processor_roll(
    current_processor_cfg: &config::ImuConfig,
    incoming_client_cfg: config::ImuConfig,
) -> config::ImuConfig {
    let mut merged = incoming_client_cfg;
    merged.roll_calibration_rad = current_processor_cfg.roll_calibration_rad;
    merged.roll_calibration_valid = current_processor_cfg.roll_calibration_valid;
    merged
}

fn spawn_myo_task(
    device_address: Option<String>,
    event_tx: mpsc::Sender<ble::TimedEvent>,
) -> MyoTaskHandle {
    let (command_tx, command_rx) = mpsc::channel::<BleCommand>(16);
    let join = tokio::spawn(async move {
        if let Err(e) = ble::run(device_address, event_tx, command_rx).await {
            error!("BLE task fatal error: {e:#}");
        }
    });
    MyoTaskHandle { join, command_tx }
}

struct LeapCaptureLoop {
    device_path: Option<String>,
    width: u32,
    height: u32,
    telemetry_tx: broadcast::Sender<Telemetry>,
    state: Arc<Mutex<SharedState>>,
    cancel: Arc<AtomicBool>,
    command_rx: std_mpsc::Receiver<LeapCalibrationCommand>,
    tracking_tx: mpsc::Sender<TimedTracking>,
}

fn spawn_leap_task(
    leap_device_path: Option<String>,
    leap_width: u32,
    leap_height: u32,
    telemetry_tx: broadcast::Sender<Telemetry>,
    state: Arc<Mutex<SharedState>>,
    leap_tracking_tx: mpsc::Sender<TimedTracking>,
) -> LeapTaskHandle {
    let cancel = Arc::new(AtomicBool::new(false));
    let task_cancel = cancel.clone();
    let (command_tx, command_rx) = std_mpsc::channel::<LeapCalibrationCommand>();
    let join = tokio::task::spawn_blocking(move || {
        run_leap_capture_loop(LeapCaptureLoop {
            device_path: leap_device_path,
            width: leap_width,
            height: leap_height,
            telemetry_tx,
            state,
            cancel: task_cancel,
            command_rx,
            tracking_tx: leap_tracking_tx,
        });
    });
    LeapTaskHandle {
        cancel,
        command_tx,
        join,
    }
}

fn run_leap_capture_loop(loop_state: LeapCaptureLoop) {
    let LeapCaptureLoop {
        device_path: leap_device_path,
        width: leap_width,
        height: leap_height,
        telemetry_tx,
        state,
        cancel,
        command_rx,
        tracking_tx: leap_tracking_tx,
    } = loop_state;
    if cancel.load(Ordering::Relaxed) {
        return;
    }

    let leap_cfg = match leap::resolve_device_path(leap_device_path.as_deref()) {
        Ok(device_path) => {
            let device_path = device_path.to_string_lossy().into_owned();
            info!(device_path = %device_path, "Leap V4L2 device resolved");
            leap::LeapConfig {
                device_path,
                width: leap_width,
                height: leap_height,
            }
        }
        Err(e) => {
            error!(error = %e, "Leap discovery failed");
            let label = format!("{e:#}");
            let raw = RawTelemetry::Myo {
                label: label.clone(),
            };
            let status = {
                let mut guard = state.blocking_lock();
                guard.leap_state = DeviceState::Error;
                guard.leap_message = label;
                guard.last_raw_telemetry = Some(raw.clone());
                guard.last_leap_primitives = None;
                daemon_status_from_state(&guard)
            };
            let _ = telemetry_tx.send(Telemetry::DaemonStatus(status));
            let _ = telemetry_tx.send(Telemetry::RawTelemetry(raw));
            return;
        }
    };

    let mut capture = match leap::LeapCapture::open(leap_cfg.clone()) {
        Ok(capture) => capture,
        Err(e) => {
            error!(error = %e, device_path = %leap_cfg.device_path, "Leap capture open failed");
            return;
        }
    };
    let mut backoff = leap::LeapRetryBackoff::default();
    let mut first_failure = true;
    let mut last_failure_delay_ms = 0;
    let mut tracker = LeapCalibratedTracker::new();
    let mut capture_rate = RateMeter::new();
    let mut tracking_rate = RateMeter::new();
    let mut preview_rate = RateMeter::new();

    loop {
        if cancel.load(Ordering::Relaxed) {
            break;
        }

        match capture.next_frame() {
            Ok(frame) => {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let captured_at = Instant::now();
                if !frame.complete_stereo() {
                    tracing::debug!(
                        seq = frame.frame,
                        bytes = frame.bytes.len(),
                        "Skipping incomplete stereo frame"
                    );
                    continue;
                }
                backoff.record_success();
                first_failure = true;
                last_failure_delay_ms = 0;
                while let Ok(command) = command_rx.try_recv() {
                    tracker.handle_command(command);
                }
                let t = leap::frame_telemetry(frame.frame, frame.width, frame.height, &frame.bytes);
                let primitives = leap_tracker::detect_primitives(
                    frame.frame,
                    frame.width,
                    frame.height,
                    &frame.bytes,
                );
                let capture_fps = capture_rate.mark(Instant::now());
                let tracking_fps = tracking_rate.mark(Instant::now());
                let mut tracking = tracker.process_frame(
                    frame.frame,
                    frame.width,
                    frame.height,
                    &frame.bytes,
                    LeapFpsSnapshot {
                        capture_fps,
                        tracking_fps,
                        preview_fps: preview_rate.fps,
                    },
                );
                let _ = leap_tracking_tx.try_send((captured_at, tracking.clone()));
                let preview = leap::stereo_preview(
                    frame.frame,
                    frame.width,
                    frame.height,
                    &frame.bytes,
                    160,
                    120,
                    primitives.threshold,
                );
                tracking.preview_fps = preview_rate.mark(Instant::now());
                let raw_frame = RawTelemetry::LeapFrame(t.clone());
                let raw_primitives = RawTelemetry::LeapPrimitives(primitives.clone());
                let raw_preview = RawTelemetry::LeapPreview(preview);
                let raw_tracking = RawTelemetry::LeapTracking(tracking.clone());
                let status = {
                    let mut guard = state.blocking_lock();
                    guard.leap_state = DeviceState::Streaming;
                    guard.leap_message = if primitives.presence {
                        format!(
                            "hand present {:.0}% at ({:.2}, {:.2})",
                            primitives.confidence * 100.0,
                            primitives.centroid_x,
                            primitives.centroid_y,
                        )
                    } else {
                        format!("captured frame {} from {}", t.frame, leap_cfg.device_path)
                    };
                    guard.last_raw_telemetry = Some(raw_primitives.clone());
                    guard.last_leap_primitives = Some(primitives.clone());
                    daemon_status_from_state(&guard)
                };
                let _ = telemetry_tx.send(Telemetry::DaemonStatus(status));
                let _ = telemetry_tx.send(Telemetry::RawTelemetry(raw_frame));
                let _ = telemetry_tx.send(Telemetry::RawTelemetry(raw_primitives));
                let _ = telemetry_tx.send(Telemetry::RawTelemetry(raw_preview));
                let _ = telemetry_tx.send(Telemetry::RawTelemetry(raw_tracking));
                let _ = telemetry_tx.send(Telemetry::Interaction(spatial::leap_presence_event(
                    &primitives,
                )));
                let _ = telemetry_tx.send(Telemetry::Interaction(spatial::leap_tracking_event(
                    &tracking,
                )));
                std::thread::yield_now();
            }
            Err(e) => {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let delay_ms = backoff.next_delay_ms();
                if first_failure {
                    error!(
                        error = %e,
                        device_path = %leap_cfg.device_path,
                        retry_delay_ms = delay_ms,
                        "Leap capture failed"
                    );
                    first_failure = false;
                } else if delay_ms != last_failure_delay_ms {
                    warn!(
                        error = %e,
                        device_path = %leap_cfg.device_path,
                        retry_delay_ms = delay_ms,
                        "Leap capture still failing"
                    );
                }
                last_failure_delay_ms = delay_ms;
                let label = format!("leap capture failed: {e:#}");
                let raw = RawTelemetry::Myo {
                    label: label.clone(),
                };
                let status = {
                    let mut guard = state.blocking_lock();
                    guard.leap_state = DeviceState::Error;
                    guard.leap_message = label;
                    guard.last_raw_telemetry = Some(raw.clone());
                    guard.last_leap_primitives = None;
                    daemon_status_from_state(&guard)
                };
                let _ = telemetry_tx.send(Telemetry::DaemonStatus(status));
                let _ = telemetry_tx.send(Telemetry::RawTelemetry(raw));
                backoff.record_failure();
                sleep_with_cancel(&cancel, Duration::from_millis(delay_ms));
            }
        }
    }

    info!("Leap capture task stopped");
}

struct RateMeter {
    last: Option<Instant>,
    fps: f32,
}

impl RateMeter {
    fn new() -> Self {
        Self {
            last: None,
            fps: 0.0,
        }
    }

    fn mark(&mut self, now: Instant) -> f32 {
        if let Some(last) = self.last.replace(now) {
            let dt = now.saturating_duration_since(last).as_secs_f32();
            if dt > 0.0 {
                let sample = 1.0 / dt;
                self.fps = if self.fps == 0.0 {
                    sample
                } else {
                    self.fps * 0.80 + sample * 0.20
                };
            }
        } else {
            self.last = Some(now);
        }
        self.fps
    }
}

fn sleep_with_cancel(cancel: &AtomicBool, duration: Duration) {
    let mut slept = Duration::ZERO;
    let step = Duration::from_millis(50);
    while slept < duration && !cancel.load(Ordering::Relaxed) {
        let chunk = duration.saturating_sub(slept).min(step);
        if chunk.is_zero() {
            break;
        }
        std::thread::sleep(chunk);
        slept += chunk;
    }
}

// One controller per login user. Hold the descriptor through BLE shutdown.
fn acquire_controller_lock() -> Result<std::fs::File> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .or_else(|| std::env::var_os("HOME"))
        .context("No user runtime or home directory for controller lock")?;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(PathBuf::from(dir).join(".handrail.lock"))?;
    file.try_lock()
        .context("Cannot acquire Handrail lock. Stop any running controller first")?;
    Ok(file)
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    tracing_subscriber::registry()
        .with(fmt::layer())
        .with(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(&cli.log_level)))
        .init();

    let _instance = acquire_controller_lock()?;
    info!("handrail starting");

    // Resolve the config path: explicit --config wins, otherwise fall back
    // to $XDG_CONFIG_HOME/handrail/config.toml. We persist any GUI/TUI
    // edits back to whichever path resolved, so calibration tweaks survive
    // a daemon restart without the user having to think about file paths.
    let resolved_config_path: Option<PathBuf> =
        cli.config.clone().or_else(config::default_config_path);

    let mut cfg = match &resolved_config_path {
        Some(path) if path.exists() => {
            info!("Loading config from {}", path.display());
            config::Config::load(path)?
        }
        Some(path) => {
            info!(
                "No config at {}, using defaults (will be created on save)",
                path.display()
            );
            config::Config::default()
        }
        None => {
            info!("No config-path resolvable; using defaults");
            config::Config::default()
        }
    };

    if let Some(addr) = cli.device {
        cfg.device_address = Some(addr);
    }
    if cli.leap_probe {
        return leap_probe::run(&cfg.sources.leap);
    }
    if cli.myo_probe || cli.myo_compare {
        let address = cfg.device_address.as_deref().context(
            "Pass --device or set device_address in your Handrail config for diagnostics",
        )?;
        return if cli.myo_compare {
            myo_probe::compare(address).await
        } else {
            myo_probe::run(address).await
        };
    }
    if let Some(mode) = cli.workspaces {
        return workspaces::run(mode, cfg).await;
    }
    if let Some(socket) = cli.ipc_socket {
        cfg.ipc_socket = if socket == "none" {
            None
        } else {
            Some(PathBuf::from(socket))
        };
    }
    if cli.enable_mouse {
        cfg.initial_mode = OperatingMode::Mouse;
    }
    let saved_config_path = resolved_config_path.clone();

    info!(
        "Initial mode: {} (use the GUI/TUI to change at runtime)",
        cfg.initial_mode
    );

    let myo_enabled = cfg.sources.myo.enabled;
    let optical_pointer = cli.leap_pointer || (cfg.sources.leap.enabled && !myo_enabled);
    if cli.leap_pointer {
        cfg.sources.leap.enabled = true;
    }
    info!(optical_pointer, "Pointer motion source fixed for this run");
    let mouse = Arc::new(Mutex::new(PointerOutputDevice::new(
        cfg.initial_mode == OperatingMode::Mouse,
    )?));
    let imu_proc = Arc::new(Mutex::new(ImuProcessor::new(cfg.imu.clone())));
    let gesture_proc = Arc::new(Mutex::new(GestureProcessor::new(
        cfg.gestures.clone(),
        cfg.initial_mode,
    )));
    let live_config = Arc::new(Mutex::new(cfg.clone()));
    let leap_enabled = cfg.sources.leap.enabled;
    let state = Arc::new(Mutex::new(SharedState {
        mode: cfg.initial_mode,
        myo_enabled,
        myo_state: if myo_enabled {
            DeviceState::Hunting
        } else {
            DeviceState::Disabled
        },
        myo_message: if myo_enabled {
            "hunting".into()
        } else {
            "disabled".into()
        },
        leap_enabled,
        last_status: StatusTelemetry {
            connected: false,
            address: None,
            message: if myo_enabled {
                "starting".into()
            } else {
                "disabled".into()
            },
        },
        last_battery: None,
        leap_state: if leap_enabled {
            DeviceState::Connecting
        } else {
            DeviceState::Disabled
        },
        leap_message: if leap_enabled {
            "starting".into()
        } else {
            "disabled".into()
        },
        last_raw_telemetry: None,
        last_leap_primitives: None,
    }));

    let (telemetry_tx, _) = broadcast::channel::<Telemetry>(256);
    let (control_tx, mut control_rx) = mpsc::channel::<ControlMsg>(64);
    let (mut ble_evt_tx, mut ble_evt_rx) = mpsc::channel::<ble::TimedEvent>(64);
    let (mut leap_tracking_tx, mut leap_tracking_rx) = mpsc::channel::<TimedTracking>(64);
    let fusion_state = Arc::new(Mutex::new(FusionState::new(FusionConfig::default())));
    let leap_device_path = cfg.sources.leap.device_path.clone();
    let leap_width = cfg.sources.leap.width;
    let leap_height = cfg.sources.leap.height;

    // Once requested, Myo engagement stays mandatory through loss or disable.
    let mut require_myo = myo_enabled;
    let mut accept_after = Instant::now();
    let mut myo_task = if myo_enabled {
        Some(spawn_myo_task(
            cfg.device_address.clone(),
            ble_evt_tx.clone(),
        ))
    } else {
        info!("Myo source disabled; BLE task not started");
        None
    };

    let mut leap_task = if leap_enabled {
        Some(spawn_leap_task(
            leap_device_path.clone(),
            leap_width,
            leap_height,
            telemetry_tx.clone(),
            state.clone(),
            leap_tracking_tx.clone(),
        ))
    } else {
        info!("Leap source disabled; capture task not started");
        None
    };

    if let Some(socket_path) = cfg.ipc_socket.clone() {
        let telemetry_tx = telemetry_tx.clone();
        let control_tx = control_tx.clone();
        tokio::spawn(async move {
            if let Err(e) = run_ipc_server(socket_path, telemetry_tx, control_tx).await {
                error!("IPC server error: {e:#}");
            }
        });
    }

    if myo_enabled {
        info!("Waiting for Myo connection...");
    }
    let mut imu_frame_count: u64 = 0;
    let mut last_imu: Option<Instant> = None;
    let mut last_leap: Option<Instant> = None;
    let mut watchdog = tokio::time::interval(Duration::from_millis(50));
    watchdog.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    use tokio::signal::unix::{SignalKind, signal};
    let mut term = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut hangup = signal(SignalKind::hangup())?;

    loop {
        tokio::select! {
            _ = term.recv() => break,
            _ = interrupt.recv() => break,
            _ = hangup.recv() => break,
            _ = watchdog.tick() => {
                if last_imu.is_some_and(|at| at.elapsed() >= ble::STALE_AFTER) {
                    last_imu = None;
                    reset_pointer(&mouse, &gesture_proc, &fusion_state).await;
                    imu_proc.lock().await.reset();
                }
                if last_leap.is_some_and(|at| at.elapsed() >= ble::STALE_AFTER) {
                    last_leap = None;
                    reset_pointer(&mouse, &gesture_proc, &fusion_state).await;
                }
            }
            event = ble_evt_rx.recv() => {
                match event {
                    Some((at,e)) => {
                        if myo_task.is_none() { continue; }
                        if matches!(e, ble::MyoEvent::Imu(_) | ble::MyoEvent::Classifier(_))
                            && !matches!(e,ble::MyoEvent::Classifier(protocol::ClassifierEvent::Pose(protocol::Pose::DoubleTap)))
                            && (at < accept_after || at.elapsed() >= ble::STALE_AFTER) {
                            reset_pointer(&mouse, &gesture_proc, &fusion_state).await;
                            imu_proc.lock().await.reset();
                            last_imu = None;
                            continue;
                        }
                        match e {
                            ble::MyoEvent::Imu(_) => last_imu = Some(at),
                            ble::MyoEvent::Hunting { .. } | ble::MyoEvent::Disconnected | ble::MyoEvent::Streaming(_) => last_imu = None,
                            _ => {}
                        }
                        let ble_cmd_tx = myo_task.as_ref().map(|task| task.command_tx.clone());
                        handle_ble_event(
                            e,
                            &mouse,
                            &imu_proc,
                            &gesture_proc,
                            &fusion_state,
                            &state,
                            &telemetry_tx,
                            ble_cmd_tx.as_ref(),
                            &live_config,
                            &mut imu_frame_count,
                            optical_pointer,
                        ).await;
                    }
                    None => {
                        error!("BLE event channel closed unexpectedly");
                        break;
                    }
                }
            }

            tracking = leap_tracking_rx.recv() => {
                if let Some((at,tracking)) = tracking {
                    if !optical_pointer || leap_task.is_none() { continue; }
                    if at < accept_after || at.elapsed() >= ble::STALE_AFTER {
                        reset_pointer(&mouse, &gesture_proc, &fusion_state).await;
                        last_leap = None;
                        continue;
                    }
                    last_leap = Some(at);
                    if (require_myo && (myo_task.is_none() || last_imu.is_none_or(|t| t.elapsed() >= ble::STALE_AFTER)))
                        || !allow_leap_motion(&*gesture_proc.lock().await, require_myo) {
                        fusion_state.lock().await.reset();
                        continue;
                    }
                    let decision = fusion_state.lock().await.handle_leap_tracking(&tracking);
                    if let Some(decision) = decision
                        && matches!(decision.action, FusionAction::LeapPointerMove) {
                        if let Err(e) = mouse.lock().await.move_cursor(decision.dx, decision.dy) {
                            error!("Failed to move cursor from Leap pointer: {e:#}");
                        }
                        let _ = telemetry_tx.send(Telemetry::Interaction(spatial::fusion_pointer_event(
                            decision.dx,
                            decision.dy,
                            decision.confidence,
                            decision.label,
                        )));
                    }
                }
            }

            ctl = control_rx.recv() => {
                if let Some(ctl) = ctl {
                    if matches!(ctl, ControlMsg::SetSourceTarget(..) | ControlMsg::SetGestureConfig(..)
                        | ControlMsg::LeapCalibration(..) | ControlMsg::SetMode(..)) {
                        reset_pointer(&mouse, &gesture_proc, &fusion_state).await;
                        if matches!(ctl, ControlMsg::SetSourceTarget(DeviceKind::Myo, SourceTarget::Enabled)) {
                            require_myo = true;
                        }
                        if matches!(ctl, ControlMsg::SetSourceTarget(DeviceKind::Myo, SourceTarget::Disabled))
                            && let Some(task) = myo_task.take() {
                            task.stop(&mut ble_evt_rx).await;
                            (ble_evt_tx, ble_evt_rx) = mpsc::channel(64);
                        }
                        if matches!(ctl, ControlMsg::SetSourceTarget(DeviceKind::Leap, SourceTarget::Disabled)) {
                            (leap_tracking_tx, leap_tracking_rx) = mpsc::channel(64);
                        }
                        accept_after = Instant::now();
                        last_imu = None;
                        last_leap = None;
                    }
                    handle_control(
                        ctl,
                        &mouse,
                        &imu_proc,
                        &gesture_proc,
                        &live_config,
                        &state,
                        &saved_config_path,
                        &mut myo_task,
                        &ble_evt_tx,
                        &cfg.device_address,
                        &mut leap_task,
                        &leap_device_path,
                        leap_width,
                        leap_height,
                        &telemetry_tx,
                        &leap_tracking_tx,
                    ).await;
                }
            }
        }
    }
    reset_pointer(&mouse, &gesture_proc, &fusion_state).await;
    if let Some(task) = leap_task {
        task.cancel.store(true, Ordering::Relaxed);
    }
    if let Some(task) = myo_task {
        task.stop(&mut ble_evt_rx).await;
    }
    Ok(())
}

fn allow_leap_motion(gp: &GestureProcessor, myo_enabled: bool) -> bool {
    gp.mouse_active() && (!myo_enabled || gp.pointer_active())
}

#[allow(clippy::too_many_arguments)]
async fn handle_ble_event(
    event: ble::MyoEvent,
    mouse: &Arc<Mutex<PointerOutputDevice>>,
    imu_proc: &Arc<Mutex<ImuProcessor>>,
    gesture_proc: &Arc<Mutex<GestureProcessor>>,
    fusion_state: &Arc<Mutex<FusionState>>,
    state: &Arc<Mutex<SharedState>>,
    telemetry_tx: &broadcast::Sender<Telemetry>,
    ble_cmd_tx: Option<&mpsc::Sender<BleCommand>>,
    live_config: &Arc<Mutex<config::Config>>,
    imu_frame_count: &mut u64,
    optical_pointer: bool,
) {
    if matches!(
        event,
        ble::MyoEvent::Disconnected | ble::MyoEvent::Streaming(_)
    ) {
        reset_pointer(mouse, gesture_proc, fusion_state).await;
    }
    match event {
        ble::MyoEvent::Hunting { message } => {
            info!("Myo hunting: {message}");
            let daemon_status = {
                let mut guard = state.lock().await;
                guard.myo_state = DeviceState::Hunting;
                guard.myo_message = message.clone();
                guard.last_status = StatusTelemetry {
                    connected: false,
                    address: None,
                    message,
                };
                daemon_status_from_state(&guard)
            };
            let _ = telemetry_tx.send(Telemetry::DaemonStatus(daemon_status));
        }

        ble::MyoEvent::Streaming(addr) => {
            info!("Myo streaming: {addr}");
            imu_proc.lock().await.reset();
            *imu_frame_count = 0;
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

        ble::MyoEvent::Disconnected => {
            warn!("Myo disconnected. Waiting for reconnect...");
            imu_proc.lock().await.reset();
            *imu_frame_count = 0;
            let status = StatusTelemetry {
                connected: false,
                address: None,
                message: "disconnected".to_string(),
            };
            let daemon_status = {
                let mut guard = state.lock().await;
                guard.myo_state = if guard.myo_enabled {
                    DeviceState::Disconnected
                } else {
                    DeviceState::Disabled
                };
                guard.myo_message = guard.myo_state.as_str().into();
                guard.last_status = status.clone();
                daemon_status_from_state(&guard)
            };
            let _ = telemetry_tx.send(Telemetry::Status(status));
            let _ = telemetry_tx.send(Telemetry::DaemonStatus(daemon_status));
        }

        ble::MyoEvent::Imu(imu) => {
            *imu_frame_count += 1;

            let hold_actions = gesture_proc.lock().await.poll();
            apply_actions(mouse, imu_proc, ble_cmd_tx, hold_actions).await;

            let (mouse_active, pointer_active, engaged) = {
                let gp = gesture_proc.lock().await;
                (gp.mouse_active(), gp.pointer_active(), gp.engaged())
            };
            // Always run the IMU pipeline and surface its (dx, dy) through
            // telemetry — calibration's motion stage reads these to verify
            // axis mapping in Disabled mode. Only the actual uinput cursor
            // write is gated on pointer_active, so the cursor doesn't move
            // unless we're in Mouse mode AND engagement-required is met.
            // An optical pointer never falls back to gyro motion mid-drag.
            let (dx, dy, bias_gyro, at_rest, arm_sign_x, arm_sign_y, imu_diag) = {
                let mut ip = imu_proc.lock().await;
                let (raw_dx, raw_dy) =
                    ip.process(imu.orientation, imu.gyroscope, imu.accelerometer);
                let bias = ip.bias();
                let at_rest = ip.is_at_rest();
                let (arm_sign_x, arm_sign_y) = ip.arm_axis_signs();
                let imu_diag = ip.diagnostics();
                drop(ip);

                if !optical_pointer
                    && pointer_active
                    && let Err(e) = mouse.lock().await.move_cursor(raw_dx, raw_dy)
                {
                    error!("Failed to move cursor: {e:#}");
                }
                (
                    raw_dx, raw_dy, bias, at_rest, arm_sign_x, arm_sign_y, imu_diag,
                )
            };

            // Stream telemetry every 2nd frame (~25 Hz) to keep IPC light.
            if (*imu_frame_count).is_multiple_of(2) {
                let _ = telemetry_tx.send(Telemetry::Imu(ImuTelemetry {
                    frame: *imu_frame_count,
                    orientation: imu.orientation,
                    gyroscope: imu.gyroscope,
                    accelerometer: imu.accelerometer,
                    dx,
                    dy,
                    mouse_active,
                    pointer_active,
                    engaged,
                    bias_gyro,
                    at_rest,
                    arm_sign_x,
                    arm_sign_y,
                    gravity: imu_diag.gravity,
                    roll_rad: imu_diag.roll_rad,
                    roll_confidence: imu_diag.roll_confidence,
                    pre_filter_x: imu_diag.pre_filter_x,
                    pre_filter_y: imu_diag.pre_filter_y,
                    roll_calibrated: imu_diag.roll_calibrated,
                }));
                let _ = telemetry_tx.send(Telemetry::Interaction(spatial::myo_motion_event(
                    dx,
                    dy,
                    mouse_active,
                    engaged,
                )));
            }
        }

        ble::MyoEvent::Classifier(evt) => {
            // Format poses with their hex literal (e.g. pose_0x0400) so the
            // daemon log uses the same wire format the user types in the
            // binding editor — rust's default Debug for Pose::Custom(v)
            // prints decimal, which is unhelpful when the user is staring
            // at hex values in the GUI.
            let evt_str = match &evt {
                protocol::ClassifierEvent::Pose(p) => format!("Pose({})", p.default_name()),
                other => format!("{:?}", other),
            };
            info!("Classifier event: {}", evt_str);
            if matches!(evt, protocol::ClassifierEvent::ArmSynced { .. }) {
                info!("Arm synced — resetting IMU (500ms settle)");
                imu_proc.lock().await.reset();
            }
            let actions = gesture_proc.lock().await.handle_event(&evt);

            let pose_label = match &evt {
                // Use default_name so custom poses render as their hex literal
                // (e.g. "pose_0x1024") — this matches the format the user
                // types when binding a custom pose, so what they see in
                // telemetry is exactly what they should paste into the editor.
                protocol::ClassifierEvent::Pose(p) => p.default_name(),
                protocol::ClassifierEvent::ArmSynced { arm, x_direction } => {
                    format!("ArmSynced({:?}/{:?})", arm, x_direction)
                }
                protocol::ClassifierEvent::ArmUnsynced => "ArmUnsynced".to_string(),
                other => format!("{:?}", other),
            };
            let mouse_active = gesture_proc.lock().await.mouse_active();
            let _ = telemetry_tx.send(Telemetry::Pose(PoseTelemetry {
                pose: pose_label.clone(),
                mouse_active,
            }));
            let _ = telemetry_tx.send(Telemetry::Interaction(spatial::myo_pose_event(
                pose_label,
                mouse_active,
            )));

            if let Some(mode) = apply_actions(mouse, imu_proc, ble_cmd_tx, actions).await {
                // Handle the safety stop inline. Sending to our own bounded
                // control queue could block forever if it was already full.
                reset_pointer(mouse, gesture_proc, fusion_state).await;
                change_mode(mode, mouse, gesture_proc, live_config, state, telemetry_tx).await;
            }
        }

        ble::MyoEvent::Battery(level) => {
            info!("Battery: {level}%");
            let daemon_status = {
                let mut guard = state.lock().await;
                guard.last_battery = Some(level);
                daemon_status_from_state(&guard)
            };
            let _ = telemetry_tx.send(Telemetry::Battery(level));
            let _ = telemetry_tx.send(Telemetry::DaemonStatus(daemon_status));
        }
    }
}

// This path must also work when the BLE command channel is dead or full.
async fn reset_pointer(
    mouse: &Arc<Mutex<PointerOutputDevice>>,
    gesture: &Arc<Mutex<GestureProcessor>>,
    fusion: &Arc<Mutex<FusionState>>,
) {
    fusion.lock().await.reset();
    let actions = gesture.lock().await.reset_input();
    release_buttons(mouse, actions).await;
}

async fn release_buttons(mouse: &Arc<Mutex<PointerOutputDevice>>, actions: Vec<Action>) {
    let mut out = mouse.lock().await;
    for action in actions {
        let result = match action {
            Action::LeftButton(ButtonState::Released) => out.left_button(false),
            Action::RightButton(ButtonState::Released) => out.right_button(false),
            Action::MiddleButton(ButtonState::Released) => out.middle_button(false),
            _ => continue,
        };
        if let Err(e) = result {
            error!("Could not release pointer button: {e:#}");
        }
    }
}

async fn apply_actions(
    mouse: &Arc<Mutex<PointerOutputDevice>>,
    imu_proc: &Arc<Mutex<ImuProcessor>>,
    ble_cmd_tx: Option<&mpsc::Sender<BleCommand>>,
    actions: Vec<Action>,
) -> Option<OperatingMode> {
    let mut mode = None;
    for action in actions {
        let result = match action {
            Action::LeftButton(ButtonState::Pressed) => mouse.lock().await.left_button(true),
            Action::LeftButton(ButtonState::Released) => mouse.lock().await.left_button(false),
            Action::RightButton(ButtonState::Pressed) => mouse.lock().await.right_button(true),
            Action::RightButton(ButtonState::Released) => mouse.lock().await.right_button(false),
            Action::MiddleButton(ButtonState::Pressed) => mouse.lock().await.middle_button(true),
            Action::MiddleButton(ButtonState::Released) => mouse.lock().await.middle_button(false),
            Action::Scroll(delta) => mouse.lock().await.scroll(delta),
            Action::Vibrate(kind) => {
                if let Some(ble_cmd_tx) = ble_cmd_tx {
                    let _ = ble_cmd_tx.try_send(BleCommand::Vibrate(kind));
                }
                Ok(())
            }
            Action::ArmDetected { arm, x_direction } => {
                imu_proc
                    .lock()
                    .await
                    .set_arm(ArmOrientation { arm, x_direction });
                Ok(())
            }
            Action::Recenter => {
                imu_proc.lock().await.recenter();
                Ok(())
            }
            Action::RequestMode(target) => {
                mode = Some(target);
                Ok(())
            }
        };
        if let Err(e) = result {
            error!("Input action failed: {e:#}");
        }
    }
    mode
}

async fn change_mode(
    target: OperatingMode,
    mouse: &Arc<Mutex<PointerOutputDevice>>,
    gesture_proc: &Arc<Mutex<GestureProcessor>>,
    live_config: &Arc<Mutex<config::Config>>,
    state: &Arc<Mutex<SharedState>>,
    telemetry_tx: &broadcast::Sender<Telemetry>,
) {
    if target == OperatingMode::Mouse {
        let mut output = mouse.lock().await;
        if matches!(*output, PointerOutputDevice::Noop(_)) {
            match PointerOutputDevice::new(true) {
                Ok(device) => *output = device,
                Err(e) => {
                    error!("Cannot enable virtual pointer: {e:#}");
                    return;
                }
            }
        }
    }
    let release_actions = gesture_proc.lock().await.set_mode(target);
    release_buttons(mouse, release_actions).await;
    let daemon_status = {
        let mut guard = state.lock().await;
        guard.mode = target;
        daemon_status_from_state(&guard)
    };
    live_config.lock().await.initial_mode = target;
    info!("Mode → {}", target);
    let _ = telemetry_tx.send(Telemetry::Mode(target));
    let _ = telemetry_tx.send(Telemetry::DaemonStatus(daemon_status));
}

#[allow(clippy::too_many_arguments)]
async fn handle_control(
    ctl: ControlMsg,
    mouse: &Arc<Mutex<PointerOutputDevice>>,
    imu_proc: &Arc<Mutex<ImuProcessor>>,
    gesture_proc: &Arc<Mutex<GestureProcessor>>,
    live_config: &Arc<Mutex<config::Config>>,
    state: &Arc<Mutex<SharedState>>,
    saved_config_path: &Option<PathBuf>,
    myo_task: &mut Option<MyoTaskHandle>,
    ble_evt_tx: &mpsc::Sender<ble::TimedEvent>,
    myo_device_address: &Option<String>,
    leap_task: &mut Option<LeapTaskHandle>,
    leap_device_path: &Option<String>,
    leap_width: u32,
    leap_height: u32,
    telemetry_tx: &broadcast::Sender<Telemetry>,
    leap_tracking_tx: &mpsc::Sender<TimedTracking>,
) {
    match ctl {
        ControlMsg::SetMode(target) => {
            change_mode(
                target,
                mouse,
                gesture_proc,
                live_config,
                state,
                telemetry_tx,
            )
            .await
        }
        ControlMsg::SetImuConfig(c) => {
            let merged = {
                let mut imu_proc = imu_proc.lock().await;
                let merged =
                    merge_client_imu_config_preserving_processor_roll(&imu_proc.config(), c);
                imu_proc.set_config(merged.clone());
                merged
            };
            live_config.lock().await.imu = merged;
            info!("IMU config updated live");
        }
        ControlMsg::SetGestureConfig(c) => {
            gesture_proc.lock().await.set_config(c.clone());
            live_config.lock().await.gestures = c;
            info!("Gesture config updated live");
        }
        ControlMsg::SetSourceTarget(source, target) => {
            let enabled = target.enabled();
            {
                let mut config = live_config.lock().await;
                match source {
                    DeviceKind::Myo => config.sources.myo.enabled = enabled,
                    DeviceKind::Leap => config.sources.leap.enabled = enabled,
                }
            }
            if matches!(source, DeviceKind::Myo) {
                match target {
                    SourceTarget::Enabled => {
                        if myo_task.is_none() {
                            *myo_task = Some(spawn_myo_task(
                                myo_device_address.clone(),
                                ble_evt_tx.clone(),
                            ));
                        }
                    }
                    SourceTarget::Disabled => {
                        // The main loop drains and stops the producer before this update.
                        debug_assert!(myo_task.is_none());
                        imu_proc.lock().await.reset();
                    }
                }
            }
            if matches!(source, DeviceKind::Leap) {
                match target {
                    SourceTarget::Enabled => {
                        let should_spawn = leap_task
                            .as_ref()
                            .map(|task| task.join.is_finished())
                            .unwrap_or(true);
                        if should_spawn {
                            *leap_task = Some(spawn_leap_task(
                                leap_device_path.clone(),
                                leap_width,
                                leap_height,
                                telemetry_tx.clone(),
                                state.clone(),
                                leap_tracking_tx.clone(),
                            ));
                        }
                    }
                    SourceTarget::Disabled => {
                        if let Some(task) = leap_task.take() {
                            task.cancel.store(true, Ordering::Relaxed);
                            task.join.abort();
                        }
                    }
                }
            }
            let daemon_status = {
                let mut guard = state.lock().await;
                match source {
                    DeviceKind::Myo => {
                        guard.myo_enabled = enabled;
                        guard.myo_state = if enabled {
                            DeviceState::Hunting
                        } else {
                            DeviceState::Disabled
                        };
                        guard.myo_message = guard.myo_state.as_str().into();
                        guard.last_status = StatusTelemetry {
                            connected: false,
                            address: None,
                            message: guard.myo_message.clone(),
                        };
                        guard.last_battery = None;
                    }
                    DeviceKind::Leap => {
                        guard.leap_enabled = enabled;
                        guard.leap_state = if enabled {
                            DeviceState::Hunting
                        } else {
                            DeviceState::Disabled
                        };
                        guard.leap_message = guard.leap_state.as_str().into();
                        if !enabled {
                            guard.last_raw_telemetry = None;
                            guard.last_leap_primitives = None;
                        }
                    }
                }
                daemon_status_from_state(&guard)
            };
            info!(
                source = source.as_str(),
                target = target.as_str(),
                "Source target updated"
            );
            let _ = telemetry_tx.send(Telemetry::DaemonStatus(daemon_status));
        }
        ControlMsg::LeapCalibration(action) => {
            if let Some(task) = leap_task.as_ref() {
                if let Err(e) = task.command_tx.send(action) {
                    warn!(?action, error = %e, "Leap calibration command could not be sent to Leap task");
                }
            } else {
                warn!(
                    ?action,
                    "Leap calibration command ignored because Leap task is not running"
                );
            }
        }
        ControlMsg::Recenter => {
            imu_proc.lock().await.recenter();
            info!("Recenter triggered via IPC");
        }
        ControlMsg::SaveConfig(path) => {
            let target = path.unwrap_or_else(|| {
                choose_save_path(saved_config_path.clone(), config::default_config_path())
            });
            let mut cfg = live_config.lock().await.clone();
            cfg.imu = imu_proc.lock().await.config();
            match cfg.save(&target) {
                Ok(()) => info!("Saved config to {}", target.display()),
                Err(e) => error!("Failed to save config to {}: {e:#}", target.display()),
            }
        }
        ControlMsg::Vibrate(kind) => {
            if let Some(task) = myo_task.as_ref() {
                let _ = task.command_tx.try_send(BleCommand::Vibrate(kind));
            }
        }
        ControlMsg::SendSnapshot => {
            let snap = state.lock().await;
            let _ = telemetry_tx.send(Telemetry::Status(snap.last_status.clone()));
            let _ = telemetry_tx.send(Telemetry::Mode(snap.mode));
            if let Some(level) = snap.last_battery {
                let _ = telemetry_tx.send(Telemetry::Battery(level));
            }
            let daemon_status = daemon_status_from_state(&snap);
            let _ = telemetry_tx.send(Telemetry::DaemonStatus(daemon_status));
            let last_raw_telemetry = snap.last_raw_telemetry.clone();
            drop(snap);
            let cfg = live_config.lock().await.clone();
            let imu = imu_proc.lock().await.config();
            let _ = telemetry_tx.send(Telemetry::ConfigSnapshot(ConfigSnapshotTelemetry {
                imu,
                gestures: cfg.gestures,
            }));
            if let Some(raw) = last_raw_telemetry {
                let _ = telemetry_tx.send(Telemetry::RawTelemetry(raw));
            }
        }
    }
}

async fn run_ipc_server(
    socket_path: PathBuf,
    telemetry_tx: broadcast::Sender<Telemetry>,
    control_tx: mpsc::Sender<ControlMsg>,
) -> Result<()> {
    if let Ok(meta) = std::fs::metadata(&socket_path) {
        use std::os::unix::fs::FileTypeExt;
        if meta.file_type().is_socket() {
            let _ = std::fs::remove_file(&socket_path);
        }
    }
    let listener = UnixListener::bind(&socket_path)
        .with_context(|| format!("Failed to bind IPC socket {}", socket_path.display()))?;
    info!("IPC socket listening at {}", socket_path.display());

    loop {
        let (stream, _addr) = match listener.accept().await {
            Ok(s) => s,
            Err(e) => {
                error!("IPC accept failed: {e}");
                continue;
            }
        };
        let telemetry_rx = telemetry_tx.subscribe();
        let control_tx = control_tx.clone();
        tokio::spawn(async move {
            if let Err(e) = handle_ipc_client(stream, telemetry_rx, control_tx).await {
                tracing::debug!("IPC client task ended: {e:#}");
            }
        });
    }
}

async fn handle_ipc_client(
    stream: UnixStream,
    mut telemetry_rx: broadcast::Receiver<Telemetry>,
    control_tx: mpsc::Sender<ControlMsg>,
) -> Result<()> {
    info!("IPC client connected");
    let (read_half, write_half) = stream.into_split();
    let mut reader = read_half.compat();
    let mut writer = write_half.compat_write();

    // Push an initial snapshot to the new client.
    let _ = control_tx.send(ControlMsg::SendSnapshot).await;
    let command_control_tx = control_tx.clone();
    let mut command_reader = tokio::spawn(async move {
        loop {
            match ipc::read_command(&mut reader).await {
                Ok(c) => dispatch_ipc_command(c, &command_control_tx).await,
                Err(e) => {
                    tracing::debug!("IPC read ended: {e:#}");
                    break;
                }
            }
        }
    });
    let mut reader_finished = false;

    loop {
        tokio::select! {
            t = telemetry_rx.recv() => {
                match t {
                    Ok(t) => {
                        let msg = ipc::build_telemetry(&t);
                        if ipc::write_message(&mut writer, msg).await.is_err() {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        warn!("IPC client lagged {n} telemetry frames");
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }

            result = &mut command_reader => {
                reader_finished = true;
                if let Err(e) = result {
                    tracing::debug!("IPC command reader task ended: {e:#}");
                }
                break;
            }
        }
    }
    if !reader_finished {
        command_reader.abort();
        let _ = command_reader.await;
    }
    info!("IPC client disconnected");
    Ok(())
}

async fn dispatch_ipc_command(cmd: Command, control_tx: &mpsc::Sender<ControlMsg>) {
    let msg = match cmd {
        Command::SetMode(m) => ControlMsg::SetMode(m),
        Command::SetImuConfig(c) => ControlMsg::SetImuConfig(c),
        Command::SetGestureConfig(c) => ControlMsg::SetGestureConfig(c),
        Command::SetSourceTarget { source, target } => ControlMsg::SetSourceTarget(source, target),
        Command::LeapCalibration { action } => ControlMsg::LeapCalibration(action),
        Command::Recenter => ControlMsg::Recenter,
        Command::SaveConfig { path } => ControlMsg::SaveConfig(path),
        Command::Vibrate { strength } => {
            let k = match strength.to_lowercase().as_str() {
                "short" => protocol::VibrationKind::Short,
                "medium" => protocol::VibrationKind::Medium,
                "long" => protocol::VibrationKind::Long,
                _ => protocol::VibrationKind::None,
            };
            ControlMsg::Vibrate(k)
        }
        Command::RequestSnapshot => ControlMsg::SendSnapshot,
    };
    let _ = control_tx.send(msg).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration as StdDuration, Instant, SystemTime, UNIX_EPOCH};

    type ControlTestContext = (
        Arc<Mutex<PointerOutputDevice>>,
        Arc<Mutex<ImuProcessor>>,
        Arc<Mutex<GestureProcessor>>,
        Arc<Mutex<config::Config>>,
        Arc<Mutex<SharedState>>,
        mpsc::Sender<ble::TimedEvent>,
        broadcast::Sender<Telemetry>,
    );

    fn control_test_context(
        live_cfg: config::Config,
        processor_imu: config::ImuConfig,
    ) -> ControlTestContext {
        let (ble_evt_tx, _ble_evt_rx) = mpsc::channel(1);
        let (telemetry_tx, _telemetry_rx) = broadcast::channel(16);
        (
            Arc::new(Mutex::new(PointerOutputDevice::new(false).unwrap())),
            Arc::new(Mutex::new(ImuProcessor::new(processor_imu))),
            Arc::new(Mutex::new(GestureProcessor::new(
                live_cfg.gestures.clone(),
                live_cfg.initial_mode,
            ))),
            Arc::new(Mutex::new(live_cfg)),
            Arc::new(Mutex::new(shared_state_with_primitives(None))),
            ble_evt_tx,
            telemetry_tx,
        )
    }

    async fn handle_control_for_test(
        ctl: ControlMsg,
        live_cfg: config::Config,
        processor_imu: config::ImuConfig,
    ) -> broadcast::Receiver<Telemetry> {
        let (mouse, imu_proc, gesture_proc, live_config, state, ble_evt_tx, telemetry_tx) =
            control_test_context(live_cfg, processor_imu);
        let mut myo_task = None;
        let mut leap_task = None;
        let telemetry_rx = telemetry_tx.subscribe();
        let (leap_tracking_tx, _leap_intent_rx) = mpsc::channel(1);

        handle_control(
            ctl,
            &mouse,
            &imu_proc,
            &gesture_proc,
            &live_config,
            &state,
            &None,
            &mut myo_task,
            &ble_evt_tx,
            &None,
            &mut leap_task,
            &None,
            640,
            240,
            &telemetry_tx,
            &leap_tracking_tx,
        )
        .await;

        telemetry_rx
    }

    #[tokio::test]
    async fn handle_control_forwards_leap_calibration_to_running_task() {
        let live_cfg = config::Config::default();
        let processor_imu = live_cfg.imu.clone();
        let (mouse, imu_proc, gesture_proc, live_config, state, ble_evt_tx, telemetry_tx) =
            control_test_context(live_cfg, processor_imu);
        let (command_tx, command_rx) = std::sync::mpsc::channel();
        let mut myo_task = None;
        let mut leap_task = Some(LeapTaskHandle {
            cancel: Arc::new(AtomicBool::new(false)),
            command_tx,
            join: tokio::spawn(async {}),
        });
        let (leap_tracking_tx, _leap_intent_rx) = mpsc::channel(1);

        handle_control(
            ControlMsg::LeapCalibration(LeapCalibrationCommand::Start),
            &mouse,
            &imu_proc,
            &gesture_proc,
            &live_config,
            &state,
            &None,
            &mut myo_task,
            &ble_evt_tx,
            &None,
            &mut leap_task,
            &None,
            640,
            240,
            &telemetry_tx,
            &leap_tracking_tx,
        )
        .await;

        assert_eq!(
            command_rx.try_recv().unwrap(),
            LeapCalibrationCommand::Start
        );
    }

    #[tokio::test]
    async fn dispatch_maps_leap_calibration_command_to_control() {
        let (control_tx, mut control_rx) = mpsc::channel(1);

        dispatch_ipc_command(
            Command::LeapCalibration {
                action: LeapCalibrationCommand::Start,
            },
            &control_tx,
        )
        .await;

        let received = control_rx.recv().await.expect("control message");
        assert!(matches!(
            received,
            ControlMsg::LeapCalibration(LeapCalibrationCommand::Start)
        ));
    }

    #[test]
    fn rate_meter_uses_elapsed_time_and_smooths_samples() {
        let mut meter = RateMeter::new();
        let start = Instant::now();

        assert_eq!(meter.mark(start), 0.0);
        assert!((meter.mark(start + StdDuration::from_millis(100)) - 10.0).abs() < 0.01);

        let smoothed = meter.mark(start + StdDuration::from_millis(150));
        assert!(smoothed > 10.0);
        assert!(smoothed < 20.0);
        assert!((smoothed - 12.0).abs() < 0.01);
    }

    #[tokio::test]
    async fn ipc_client_reads_commands_while_telemetry_write_is_backpressured() {
        let (server_stream, client_stream) = UnixStream::pair().unwrap();
        let (telemetry_tx, telemetry_rx) = broadcast::channel(16);
        let (control_tx, mut control_rx) = mpsc::channel(8);
        let server_task = tokio::spawn(handle_ipc_client(server_stream, telemetry_rx, control_tx));

        assert!(matches!(
            control_rx.recv().await,
            Some(ControlMsg::SendSnapshot)
        ));

        let (_client_read_half, client_write_half) = client_stream.into_split();
        let mut client_writer = client_write_half.compat_write();
        let large_eye = vec![0x80; 8 * 1024 * 1024];
        telemetry_tx
            .send(Telemetry::RawTelemetry(RawTelemetry::LeapPreview(
                spatial::LeapPreviewTelemetry {
                    frame: 1,
                    source_width: 2048,
                    source_height: 1024,
                    preview_width: 2048,
                    preview_height: 1024,
                    left_rgba: large_eye.clone(),
                    right_rgba: large_eye,
                    threshold: 42,
                },
            )))
            .unwrap();

        tokio::time::sleep(StdDuration::from_millis(50)).await;
        ipc::write_message(
            &mut client_writer,
            ipc::build_command(&Command::LeapCalibration {
                action: LeapCalibrationCommand::CaptureStep,
            }),
        )
        .await
        .unwrap();

        let received = tokio::time::timeout(StdDuration::from_millis(250), control_rx.recv()).await;
        server_task.abort();
        let _ = server_task.await;

        match received {
            Ok(Some(ControlMsg::LeapCalibration(LeapCalibrationCommand::CaptureStep))) => {}
            Ok(Some(_)) => panic!("received a different control message"),
            Ok(None) => panic!("control channel closed before calibration command arrived"),
            Err(_) => panic!(
                "timed out waiting for Leap calibration command while telemetry write was backpressured"
            ),
        }
    }

    fn unique_temp_config_path(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("handrail-{name}-{nanos}.toml"))
    }

    fn shared_state_with_primitives(
        last_leap_primitives: Option<LeapPrimitiveTelemetry>,
    ) -> SharedState {
        SharedState {
            mode: OperatingMode::Disabled,
            myo_enabled: true,
            myo_state: DeviceState::Disconnected,
            myo_message: "disconnected".into(),
            leap_enabled: true,
            last_status: StatusTelemetry {
                connected: false,
                address: None,
                message: "disconnected".into(),
            },
            last_battery: None,
            leap_state: DeviceState::Streaming,
            leap_message: "streaming".into(),
            last_raw_telemetry: None,
            last_leap_primitives,
        }
    }

    fn leap_quality_from_status(status: &spatial::DaemonStatus) -> Option<f32> {
        status
            .devices
            .iter()
            .find(|device| device.kind == DeviceKind::Leap)
            .and_then(|device| device.quality)
    }

    fn myo_status_from_status(status: &spatial::DaemonStatus) -> Option<&DeviceStatus> {
        status
            .devices
            .iter()
            .find(|device| device.kind == DeviceKind::Myo)
    }

    #[test]
    fn daemon_status_from_state_reflects_current_leap_quality() {
        let without_primitives = daemon_status_from_state(&shared_state_with_primitives(None));
        assert_eq!(leap_quality_from_status(&without_primitives), None);

        let with_primitives = daemon_status_from_state(&shared_state_with_primitives(Some(
            LeapPrimitiveTelemetry {
                frame: 1,
                width: 640,
                height: 240,
                mean_luma: 12.0,
                max_luma: 200,
                threshold: 36,
                signal_pixels: 42,
                coverage: 0.01,
                presence: true,
                centroid_x: 0.25,
                centroid_y: 0.75,
                bounding_box: None,
                confidence: 0.8,
                absent_reason: None,
            },
        )));
        assert_eq!(leap_quality_from_status(&with_primitives), Some(0.8));
    }

    #[tokio::test]
    async fn save_config_uses_processor_owned_imu_roll_calibration() {
        let mut live_cfg = config::Config::default();
        live_cfg.imu.roll_calibration_rad = 0.0;
        live_cfg.imu.roll_calibration_valid = false;
        let mut processor_imu = live_cfg.imu.clone();
        processor_imu.roll_calibration_rad = 0.42;
        processor_imu.roll_calibration_valid = true;
        let path = unique_temp_config_path("save-processor-roll");

        let _ = handle_control_for_test(
            ControlMsg::SaveConfig(Some(path.clone())),
            live_cfg,
            processor_imu,
        )
        .await;

        let saved = config::Config::load(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(saved.imu.roll_calibration_rad, 0.42);
        assert!(saved.imu.roll_calibration_valid);
    }

    #[tokio::test]
    async fn set_imu_config_preserves_processor_owned_roll_fields() {
        let live_cfg = config::Config::default();
        let mut processor_imu = live_cfg.imu.clone();
        processor_imu.roll_calibration_rad = 0.42;
        processor_imu.roll_calibration_valid = true;
        processor_imu.sensitivity = 0.18;
        let incoming = config::ImuConfig {
            roll_calibration_rad: 0.0,
            roll_calibration_valid: false,
            sensitivity: 0.33,
            pointing_mode: config::PointingMode::ManualGyro,
            ..config::ImuConfig::default()
        };
        let (mouse, imu_proc, gesture_proc, live_config, state, ble_evt_tx, telemetry_tx) =
            control_test_context(live_cfg, processor_imu);
        let mut myo_task = None;
        let mut leap_task = None;
        let (leap_tracking_tx, _leap_intent_rx) = mpsc::channel(1);

        handle_control(
            ControlMsg::SetImuConfig(incoming),
            &mouse,
            &imu_proc,
            &gesture_proc,
            &live_config,
            &state,
            &None,
            &mut myo_task,
            &ble_evt_tx,
            &None,
            &mut leap_task,
            &None,
            640,
            240,
            &telemetry_tx,
            &leap_tracking_tx,
        )
        .await;

        let processor_cfg = imu_proc.lock().await.config();
        let live_cfg = live_config.lock().await.imu.clone();
        assert_eq!(processor_cfg.roll_calibration_rad, 0.42);
        assert!(processor_cfg.roll_calibration_valid);
        assert_eq!(processor_cfg.sensitivity, 0.33);
        assert!(matches!(
            processor_cfg.pointing_mode,
            config::PointingMode::ManualGyro
        ));
        assert_eq!(live_cfg.roll_calibration_rad, 0.42);
        assert!(live_cfg.roll_calibration_valid);
        assert_eq!(live_cfg.sensitivity, 0.33);
    }

    #[tokio::test]
    async fn config_snapshot_uses_processor_owned_imu_and_live_gestures() {
        let mut live_cfg = config::Config::default();
        live_cfg.imu.roll_calibration_rad = 0.0;
        live_cfg.imu.roll_calibration_valid = false;
        live_cfg.gestures.bindings.fist = config::PoseAction::Recenter;
        let mut processor_imu = live_cfg.imu.clone();
        processor_imu.roll_calibration_rad = 0.73;
        processor_imu.roll_calibration_valid = true;

        let mut telemetry_rx =
            handle_control_for_test(ControlMsg::SendSnapshot, live_cfg, processor_imu).await;

        for _ in 0..8 {
            if let Telemetry::ConfigSnapshot(snapshot) = telemetry_rx.recv().await.unwrap() {
                assert_eq!(snapshot.imu.roll_calibration_rad, 0.73);
                assert!(snapshot.imu.roll_calibration_valid);
                assert!(matches!(
                    snapshot.gestures.bindings.fist,
                    config::PoseAction::Recenter
                ));
                return;
            }
        }

        panic!("expected config snapshot telemetry");
    }

    #[test]
    fn daemon_status_uses_extended_leap_confidence() {
        let snap = SharedState {
            mode: OperatingMode::Disabled,
            myo_enabled: true,
            myo_state: DeviceState::Disconnected,
            myo_message: "disconnected".into(),
            leap_enabled: true,
            last_status: StatusTelemetry {
                connected: false,
                address: None,
                message: "disconnected".into(),
            },
            last_battery: None,
            leap_state: DeviceState::Streaming,
            leap_message: "hand present 87% at (0.33, 0.66)".into(),
            last_raw_telemetry: None,
            last_leap_primitives: Some(LeapPrimitiveTelemetry {
                frame: 1,
                width: 640,
                height: 240,
                mean_luma: 18.5,
                max_luma: 242,
                threshold: 42,
                signal_pixels: 777,
                coverage: 0.005,
                presence: true,
                centroid_x: 0.33,
                centroid_y: 0.66,
                bounding_box: None,
                confidence: 0.87,
                absent_reason: None,
            }),
        };

        let status = daemon_status_from_state(&snap);
        let leap = status
            .devices
            .iter()
            .find(|d| d.kind == DeviceKind::Leap)
            .unwrap();
        assert_eq!(leap.quality, Some(0.87));
    }

    #[test]
    fn daemon_status_from_state_reflects_current_myo_status() {
        let mut state = shared_state_with_primitives(None);
        state.mode = OperatingMode::Mouse;
        state.last_status = StatusTelemetry {
            connected: true,
            address: Some("AA:BB:CC:DD:EE:FF".into()),
            message: "connected".into(),
        };
        state.myo_state = DeviceState::Connected;
        state.myo_message = "connected".into();
        state.last_battery = Some(72);

        let status = daemon_status_from_state(&state);
        let myo = myo_status_from_status(&status).expect("Myo device should be present");

        assert_eq!(status.mode, "mouse");
        assert_eq!(myo.state, DeviceState::Connected);
        assert_eq!(myo.label, "AA:BB:CC:DD:EE:FF");
        assert_eq!(myo.message, "connected");
        assert_eq!(myo.battery, Some(72));
    }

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
        let myo = myo_status_from_status(&status).expect("Myo device should be present");

        assert_eq!(myo.state, DeviceState::Disabled);
        assert_eq!(myo.message, "disabled");
    }

    #[test]
    fn immutable_config_path_falls_back_to_default_save_path() {
        let store_path = PathBuf::from("/nix/store/example-handrail-ruin.toml");
        let default_path = PathBuf::from("/home/jean/.config/handrail/config.toml");

        assert_eq!(
            choose_save_path(Some(store_path), Some(default_path.clone())),
            default_path
        );
    }

    #[tokio::test]
    async fn myo_loss_clears_left_button_state() {
        use protocol::{ClassifierEvent::Pose as P, Pose::*};
        {
            let event = ble::MyoEvent::Disconnected;
            let cfg = config::Config {
                initial_mode: OperatingMode::Mouse,
                ..Default::default()
            };
            let (mouse, imu, gesture, control, state, _, tx) =
                control_test_context(cfg.clone(), cfg.imu);
            state.lock().await.mode = OperatingMode::Mouse;
            state.lock().await.myo_state = DeviceState::Streaming;
            let fusion = Arc::new(Mutex::new(FusionState::new(FusionConfig::default())));
            let mut count = 0;
            let mut gp = gesture.lock().await;
            gp.handle_event(&P(FingersSpread));
            assert!(gp.pointer_active());
            gp.handle_event(&P(Fist));
            tokio::time::sleep(StdDuration::from_millis(85)).await;
            let held = gp.poll();
            assert!(held.contains(&Action::LeftButton(ButtonState::Pressed)));
            drop(gp);
            apply_actions(&mouse, &imu, None, held).await;
            handle_ble_event(
                event, &mouse, &imu, &gesture, &fusion, &state, &tx, None, &control, &mut count,
                false,
            )
            .await;
            let mut gp = gesture.lock().await;
            let later_release = gp.set_mode(OperatingMode::Disabled);
            assert!(
                later_release.is_empty(),
                "a later mode change must not have to clean up a lost source"
            );
        }
    }

    #[tokio::test]
    async fn myo_loss_clears_engagement() {
        let cfg = config::Config {
            initial_mode: OperatingMode::Mouse,
            ..Default::default()
        };
        let (mouse, imu, gesture, control, state, _, tx) =
            control_test_context(cfg.clone(), cfg.imu);
        state.lock().await.mode = OperatingMode::Mouse;
        state.lock().await.myo_state = DeviceState::Streaming;
        let fusion = Arc::new(Mutex::new(FusionState::new(FusionConfig::default())));
        let mut count = 0;
        gesture
            .lock()
            .await
            .handle_event(&protocol::ClassifierEvent::Pose(
                protocol::Pose::FingersSpread,
            ));
        assert!(gesture.lock().await.pointer_active());
        handle_ble_event(
            ble::MyoEvent::Disconnected,
            &mouse,
            &imu,
            &gesture,
            &fusion,
            &state,
            &tx,
            None,
            &control,
            &mut count,
            false,
        )
        .await;
        assert!(
            !gesture.lock().await.engaged(),
            "source loss must clear the previous engagement"
        );
    }

    #[test]
    fn workspace_cli_is_explicit_and_excludes_pointer_output() {
        assert!(Cli::try_parse_from(["handrail", "--workspaces", "preview"]).is_ok());
        assert!(Cli::try_parse_from(["handrail", "--workspaces", "live"]).is_ok());
        assert!(Cli::try_parse_from(["handrail", "--leap-pointer"]).is_ok());
        assert!(Cli::try_parse_from(["handrail", "--leap-probe"]).is_ok());
        for option in [
            "--leap-pointer",
            "--enable-mouse",
            "--myo-probe",
            "--myo-compare",
        ] {
            assert!(Cli::try_parse_from(["handrail", "--leap-probe", option]).is_err());
        }
        assert!(Cli::try_parse_from(["handrail", "--leap-probe", "--workspaces", "live"]).is_err());
        assert!(
            Cli::try_parse_from(["handrail", "--workspaces", "preview", "--leap-pointer"]).is_err()
        );
        for option in ["--myo-probe", "--myo-compare"] {
            assert!(Cli::try_parse_from(["handrail", option]).is_ok());
            assert!(Cli::try_parse_from(["handrail", option, "--workspaces", "preview"]).is_err());
            for flag in ["--enable-mouse", "--leap-pointer"] {
                assert!(Cli::try_parse_from(["handrail", option, flag]).is_err());
            }
        }
        assert!(Cli::try_parse_from(["handrail", "--myo-compare", "--myo-probe"]).is_err());
        assert!(Cli::try_parse_from(["handrail", "--myo-probe", "--device", "A"]).is_ok());
        assert!(
            Cli::try_parse_from([
                "handrail",
                "--myo-probe",
                "--device",
                "A",
                "--workspaces",
                "live"
            ])
            .is_err()
        );
        assert!(Cli::try_parse_from(["handrail", "--workspaces"]).is_err());
        for option in ["preview", "live"] {
            assert!(
                Cli::try_parse_from(["handrail", "--workspaces", option, "--enable-mouse"])
                    .is_err()
            );
        }
    }

    #[test]
    fn leap_only_requires_explicit_mouse_mode_but_not_a_myo_pose() {
        let mut gp =
            GestureProcessor::new(config::GestureConfig::default(), OperatingMode::Disabled);
        assert!(!allow_leap_motion(&gp, false));
        gp.set_mode(OperatingMode::Mouse);
        assert!(allow_leap_motion(&gp, false));
        assert!(!allow_leap_motion(&gp, true));
    }

    #[tokio::test]
    async fn stopping_during_connect_signals_the_producer_even_with_a_full_queue() {
        let (command_tx, _command_rx) = mpsc::channel(1);
        let (tx, mut rx) = mpsc::channel(1);
        tx.try_send((Instant::now(), ble::MyoEvent::Disconnected))
            .unwrap();
        let join = tokio::spawn(async move {
            tx.closed().await;
        });
        let task = MyoTaskHandle { join, command_tx };
        tokio::time::timeout(Duration::from_millis(300), task.stop(&mut rx))
            .await
            .expect("stop must interrupt discovery and pending connections");
        assert!(rx.is_closed());
    }
}
