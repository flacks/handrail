/// myo-mouse: Myo armband → Linux virtual mouse
///
/// Connects to a Myo armband via BLE GATT and drives a Linux uinput virtual
/// mouse from its IMU (gyroscope) and gesture classifier data.
///
/// Usage:
///   myo-mouse [--config config.toml] [--device AA:BB:CC:DD:EE:FF]
///
/// One-time NixOS setup required:
///   hardware.uinput.enable = true
///   users.users.<you>.extraGroups = [ "uinput" "bluetooth" ]
mod ble;
mod config;
mod gestures;
mod imu;
mod input;
mod protocol;

use anyhow::Result;
use clap::Parser;
use gestures::{Action, ButtonState, GestureProcessor};
use imu::ImuProcessor;
use input::VirtualMouse;
use std::path::PathBuf;
use tokio::sync::mpsc;
use tracing::{error, info, warn};
use tracing_subscriber::{fmt, prelude::*, EnvFilter};

#[derive(Parser, Debug)]
#[command(
    name = "myo-mouse",
    about = "Myo armband → Linux virtual mouse via BLE GATT + uinput",
    version
)]
struct Cli {
    /// Path to TOML config file. Uses built-in defaults if not provided.
    #[arg(short, long, value_name = "FILE")]
    config: Option<PathBuf>,

    /// Bluetooth address of your Myo (e.g. C1:A1:02:AB:CD:EF).
    /// If not set, auto-discovers the first Myo in range.
    #[arg(short, long, value_name = "ADDR")]
    device: Option<String>,

    /// Log verbosity. Set to debug/trace for more output.
    /// Can also be set via RUST_LOG env var.
    #[arg(short, long, default_value = "info")]
    log_level: String,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    // Set up structured logging
    tracing_subscriber::registry()
        .with(fmt::layer())
        .with(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new(&cli.log_level)),
        )
        .init();

    info!("myo-mouse starting");

    // Load config
    let mut cfg = match &cli.config {
        Some(path) => {
            info!("Loading config from {}", path.display());
            config::Config::load(path)?
        }
        None => {
            info!("No config file specified, using defaults");
            config::Config::default()
        }
    };

    // CLI --device overrides config file
    if let Some(addr) = cli.device {
        cfg.device_address = Some(addr);
    }

    info!("Config: {:?}", cfg);

    // Create virtual mouse (fails fast if /dev/uinput is not accessible)
    let mut mouse = VirtualMouse::new()?;

    // Create IMU and gesture processors
    let mut imu_proc = ImuProcessor::new(cfg.imu.clone());
    let mut gesture_proc = GestureProcessor::new(cfg.gestures.clone());

    // BLE event channel
    let (tx, mut rx) = mpsc::channel::<ble::MyoEvent>(64);

    // Spawn BLE task
    let device_address = cfg.device_address.clone();
    tokio::spawn(async move {
        if let Err(e) = ble::run(device_address, tx).await {
            error!("BLE task fatal error: {e:#}");
        }
    });

    info!("Waiting for Myo connection...");

    // Main event loop
    loop {
        // Drain BLE events
        while let Ok(event) = rx.try_recv() {
            match event {
                ble::MyoEvent::Connected(addr) => {
                    info!("Myo connected: {addr}");
                    imu_proc.reset();
                }

                ble::MyoEvent::Disconnected => {
                    warn!("Myo disconnected. Waiting for reconnect...");
                    imu_proc.reset();
                }

                ble::MyoEvent::Imu(imu) => {
                    // Tick the gesture hold timer every IMU frame (50 Hz)
                    let hold_actions = gesture_proc.poll();
                    handle_actions(&mut mouse, hold_actions);

                    // Only process IMU movement when mouse is active
                    if gesture_proc.mouse_active() {
                        let (dx, dy) = imu_proc.process(imu.gyroscope);
                        if let Err(e) = mouse.move_cursor(dx, dy) {
                            error!("Failed to move cursor: {e:#}");
                        }
                    }
                }

                ble::MyoEvent::Classifier(evt) => {
                    info!("Classifier event: {:?}", evt);
                    let actions = gesture_proc.handle_event(&evt);
                    handle_actions(&mut mouse, actions);
                }
            }
        }

        // Yield to let the BLE task make progress
        tokio::task::yield_now().await;
    }
}

fn handle_actions(mouse: &mut VirtualMouse, actions: Vec<Action>) {
    for action in actions {
        let result = match action {
            Action::LeftButton(ButtonState::Pressed) => mouse.left_button(true),
            Action::LeftButton(ButtonState::Released) => mouse.left_button(false),
            Action::RightButton(ButtonState::Pressed) => mouse.right_button(true),
            Action::RightButton(ButtonState::Released) => mouse.right_button(false),
            Action::Scroll(delta) => mouse.scroll(delta),
            Action::Vibrate(kind) => {
                // Vibration commands are sent back through BLE — we log them here
                // but actual BLE writes happen via the ble module.
                // TODO: plumb a command channel back to ble::run for vibration.
                info!("Vibrate: {:?}", kind);
                Ok(())
            }
            Action::MouseModeChanged(active) => {
                info!(
                    "Mouse mode: {}",
                    if active { "ACTIVE" } else { "LOCKED" }
                );
                Ok(())
            }
        };
        if let Err(e) = result {
            error!("Input action failed: {e:#}");
        }
    }
}
