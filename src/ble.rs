/// BLE layer: scan, connect, subscribe to Myo GATT notifications.
///
/// Uses the `bluer` crate (official BlueZ Rust bindings via D-Bus).
///
/// Connection lifecycle:
///   1. Scan for a device advertising the Myo service info UUID
///   2. Connect and discover services/characteristics
///   3. Send initialization commands (set_mode, set_sleep_mode)
///   4. Subscribe to IMU and classifier notifications
///   5. On disconnect, reconnect automatically with backoff
use anyhow::{anyhow, bail, Context, Result};
use bluer::{
    gatt::remote::{Characteristic, Service},
    Adapter, Address, Device, Session,
};
use futures::StreamExt;
use std::time::Duration;
use tokio::time::sleep;
use tracing::{error, info, warn};
use uuid::Uuid;

use crate::protocol::{
    self, char_classifier_event, char_command, char_imu_data, myo_service_info_uuid,
    parse_classifier_event, parse_imu, ClassifierEvent, ClassifierMode, EmgMode, ImuData, ImuMode,
    SleepMode, VibrationKind,
};

/// Events emitted from the BLE layer to the main event loop.
#[derive(Debug)]
pub enum MyoEvent {
    Connected(Address),
    Disconnected,
    Imu(ImuData),
    Classifier(ClassifierEvent),
}

/// Main BLE connection loop. Runs forever, emitting events through the channel.
/// Reconnects automatically on disconnect.
pub async fn run(
    device_address: Option<String>,
    tx: tokio::sync::mpsc::Sender<MyoEvent>,
) -> Result<()> {
    let session = Session::new().await.context("Failed to create BlueZ session — is bluetoothd running?")?;
    let adapter = session
        .default_adapter()
        .await
        .context("No Bluetooth adapter found")?;
    adapter
        .set_powered(true)
        .await
        .context("Failed to power on Bluetooth adapter")?;

    info!("Bluetooth adapter: {}", adapter.name());

    loop {
        match connect_and_run(&adapter, device_address.as_deref(), &tx).await {
            Ok(()) => {
                info!("BLE session ended cleanly");
            }
            Err(e) => {
                error!("BLE error: {e:#}");
            }
        }

        let _ = tx.send(MyoEvent::Disconnected).await;
        info!("Reconnecting in 3s...");
        sleep(Duration::from_secs(3)).await;
    }
}

async fn connect_and_run(
    adapter: &Adapter,
    device_address: Option<&str>,
    tx: &tokio::sync::mpsc::Sender<MyoEvent>,
) -> Result<()> {
    let addr = match device_address {
        Some(addr_str) => {
            let addr: Address = addr_str
                .parse()
                .with_context(|| format!("Invalid Bluetooth address: {addr_str}"))?;
            info!("Connecting to specified device: {addr}");
            addr
        }
        None => {
            info!("Scanning for Myo armband...");
            find_myo(adapter).await?
        }
    };

    info!("Connecting to Myo at {addr}...");
    let device = adapter
        .device(addr)
        .context("Failed to get device handle")?;

    // Connect (retry a couple of times)
    for attempt in 1..=3 {
        match device.connect().await {
            Ok(()) => break,
            Err(e) if attempt < 3 => {
                warn!("Connect attempt {attempt} failed: {e}; retrying...");
                sleep(Duration::from_secs(2)).await;
            }
            Err(e) => return Err(e.into()),
        }
    }

    info!("Connected to Myo. Discovering services...");
    tx.send(MyoEvent::Connected(addr))
        .await
        .context("Event channel closed")?;

    // Wait for GATT service discovery
    let services = wait_for_services(&device).await?;

    // Find command characteristic and send init commands
    let cmd_char = find_characteristic(&services, &char_command())
        .ok_or_else(|| anyhow!("Command characteristic not found"))?;

    initialize_myo(&device, &cmd_char).await?;

    // Subscribe to IMU notifications
    let imu_char = find_characteristic(&services, &char_imu_data())
        .ok_or_else(|| anyhow!("IMU characteristic not found"))?;

    // Subscribe to classifier event indications
    let cls_char = find_characteristic(&services, &char_classifier_event())
        .ok_or_else(|| anyhow!("Classifier characteristic not found"))?;

    let imu_stream = imu_char
        .notify()
        .await
        .context("Failed to subscribe to IMU notifications")?;

    let cls_stream = cls_char
        .notify()
        .await
        .context("Failed to subscribe to classifier notifications")?;

    // Pin the streams so they can be used in tokio::select! (bluer streams are !Unpin)
    tokio::pin!(imu_stream);
    tokio::pin!(cls_stream);

    info!("Subscribed to IMU and classifier streams. Myo is ready.");

    // Event loop: receive notifications and forward to channel
    loop {
        tokio::select! {
            Some(data) = imu_stream.next() => {
                match parse_imu(&data) {
                    Ok(imu) => {
                        if tx.send(MyoEvent::Imu(imu)).await.is_err() {
                            bail!("Event channel closed");
                        }
                    }
                    Err(e) => {
                        warn!("Failed to parse IMU packet: {e}");
                    }
                }
            }

            Some(data) = cls_stream.next() => {
                match parse_classifier_event(&data) {
                    Ok(evt) => {
                        if tx.send(MyoEvent::Classifier(evt)).await.is_err() {
                            bail!("Event channel closed");
                        }
                    }
                    Err(e) => {
                        warn!("Failed to parse classifier event: {e}");
                    }
                }
            }

            else => {
                // Both streams ended — device disconnected
                info!("BLE notification streams ended (device disconnected)");
                break;
            }
        }
    }

    Ok(())
}

/// Scan for a Myo armband by its service info UUID.
async fn find_myo(adapter: &Adapter) -> Result<Address> {
    let target_uuid = myo_service_info_uuid();

    // Start discovery
    let discover = adapter
        .discover_devices()
        .await
        .context("Failed to start device discovery")?;
    tokio::pin!(discover);

    info!("Scanning for Myo... (wear the armband and make sure it's awake)");

    // Scan for up to 30 seconds
    let timeout = tokio::time::sleep(Duration::from_secs(30));
    tokio::pin!(timeout);

    loop {
        tokio::select! {
            Some(event) = discover.next() => {
                use bluer::AdapterEvent;
                if let AdapterEvent::DeviceAdded(addr) = event {
                    if let Ok(device) = adapter.device(addr) {
                        if is_myo(&device, &target_uuid).await {
                            info!("Found Myo at {addr}");
                            return Ok(addr);
                        }
                    }
                }
            }
            _ = &mut timeout => {
                bail!("Timed out scanning for Myo after 30s. Is the armband awake and in range?");
            }
        }
    }
}

/// Check if a device is a Myo by inspecting its advertised UUIDs.
async fn is_myo(device: &Device, target: &Uuid) -> bool {
    if let Ok(Some(uuids)) = device.uuids().await {
        return uuids.contains(target);
    }
    // Fallback: check by name
    if let Ok(Some(name)) = device.name().await {
        return name.to_lowercase().contains("myo");
    }
    false
}

/// Wait for GATT service discovery to complete (up to 10s).
async fn wait_for_services(device: &Device) -> Result<Vec<Service>> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let services = device
            .services()
            .await
            .context("Failed to enumerate GATT services")?;
        if !services.is_empty() {
            return Ok(services);
        }
        if tokio::time::Instant::now() >= deadline {
            bail!("Timed out waiting for GATT services");
        }
        sleep(Duration::from_millis(200)).await;
    }
}

/// Find a characteristic by UUID across all services.
fn find_characteristic(services: &[Service], target: &Uuid) -> Option<Characteristic> {
    for service in services {
        // We use a blocking call here — in a real production path we'd make this async,
        // but during init it's fine to block briefly.
        if let Ok(chars) = futures::executor::block_on(service.characteristics()) {
            for c in chars {
                if futures::executor::block_on(c.uuid()) == Ok(*target) {
                    return Some(c);
                }
            }
        }
    }
    None
}

/// Send initialization commands to the Myo.
async fn initialize_myo(device: &Device, cmd_char: &Characteristic) -> Result<()> {
    // Prevent auto-sleep (the Myo disconnects after ~30s of inactivity otherwise)
    cmd_char
        .write(&protocol::cmd_set_sleep_mode(SleepMode::NeverSleep))
        .await
        .context("Failed to set sleep mode")?;

    // Enable IMU data + classifier, disable EMG (we don't need raw EMG for mouse control)
    cmd_char
        .write(&protocol::cmd_set_mode(
            EmgMode::None,
            ImuMode::SendData,
            ClassifierMode::Enabled,
        ))
        .await
        .context("Failed to set operating mode")?;

    // Unlock the Myo and hold it unlocked (we manage our own lock state)
    cmd_char
        .write(&protocol::cmd_unlock(protocol::UnlockType::Hold))
        .await
        .context("Failed to unlock Myo")?;

    // Short vibration to confirm connection
    cmd_char
        .write(&protocol::cmd_vibrate(VibrationKind::Short))
        .await
        .context("Failed to send vibration")?;

    info!("Myo initialized: IMU+classifier enabled, sleep disabled, unlocked");
    Ok(())
}

/// Send a vibrate command to the device. Convenience wrapper for use from main.
pub async fn vibrate(device: &Device, services: &[Service], kind: VibrationKind) -> Result<()> {
    if let Some(cmd_char) = find_characteristic(services, &char_command()) {
        cmd_char
            .write(&protocol::cmd_vibrate(kind))
            .await
            .context("Failed to send vibrate command")?;
    }
    Ok(())
}
