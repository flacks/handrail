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
use anyhow::{Context, Result, anyhow, bail};
use bluer::{Adapter, Address, Device, Session, gatt::remote::Characteristic};
use futures::StreamExt;
use std::time::{Duration, Instant};
use tokio::time::sleep;
#[allow(unused_imports)]
use tracing::debug;
use tracing::{error, info, warn};
use uuid::Uuid;

use crate::protocol::{
    self, ClassifierEvent, ClassifierMode, EmgMode, ImuData, ImuMode, SleepMode, VibrationKind,
    char_battery_level, char_classifier_event, char_command, char_imu_data, myo_service_info_uuid,
    parse_classifier_event, parse_imu,
};
use crate::spatial::DeviceState;
// Timestamp at receipt, before any waiting on the application queue.
pub type TimedEvent = (Instant, MyoEvent);
pub const STALE_AFTER: Duration = Duration::from_millis(200);

/// Events emitted from the BLE layer to the main event loop.
#[derive(Debug)]
pub enum MyoEvent {
    Hunting {
        message: String,
    },
    Streaming(Address),
    Disconnected,
    Imu(ImuData),
    Classifier(ClassifierEvent),
    /// Battery level in percent (0..=100). Emitted once on connect and then
    /// on each notification from the Battery Service.
    Battery(u8),
}

#[derive(Debug, Clone)]
pub struct MyoLifecycleState {
    pub device_state: DeviceState,
    pub address: Option<String>,
    pub message: String,
}

impl Default for MyoLifecycleState {
    fn default() -> Self {
        Self {
            device_state: DeviceState::Disconnected,
            address: None,
            message: "disconnected".into(),
        }
    }
}

impl MyoLifecycleState {
    pub fn on_connecting(&mut self, address: String) {
        self.device_state = DeviceState::Hunting;
        self.message = format!("connecting to {address}");
        self.address = Some(address);
    }

    pub fn on_streaming(&mut self, address: String) {
        self.device_state = DeviceState::Streaming;
        self.message = "streaming".into();
        self.address = Some(address);
    }
}

/// Commands the main loop sends to the BLE task — for things that need a
/// GATT write back to the band (e.g. vibration in response to a state change).
#[derive(Debug)]
pub enum BleCommand {
    Vibrate(VibrationKind),
}

/// Main BLE connection loop. Runs forever, emitting events through the channel.
/// Reconnects automatically on disconnect. `cmd_rx` is drained continuously
/// across connection attempts so vibration requests issued while disconnected
/// don't deadlock the main loop.
pub async fn run(
    device_address: Option<String>,
    tx: tokio::sync::mpsc::Sender<TimedEvent>,
    mut cmd_rx: tokio::sync::mpsc::Receiver<BleCommand>,
) -> Result<()> {
    let session = Session::new()
        .await
        .context("Failed to create BlueZ session — is bluetoothd running?")?;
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
        while cmd_rx.try_recv().is_ok() {}
        if cmd_rx.is_closed() || tx.is_closed() {
            return Ok(());
        }
        match connect_and_run(&adapter, device_address.as_deref(), &tx, &mut cmd_rx).await {
            Ok(()) => {
                info!("BLE session ended cleanly");
            }
            Err(e) => {
                error!("BLE error: {e:#}");
            }
        }

        if cmd_rx.is_closed()
            || tx
                .send((Instant::now(), MyoEvent::Disconnected))
                .await
                .is_err()
        {
            return Ok(());
        }
        info!("Reconnecting in 3s...");
        tokio::select! {
            _ = tx.closed() => return Ok(()),
            _ = sleep(Duration::from_secs(3)) => {}
        }
    }
}

async fn connect_and_run(
    adapter: &Adapter,
    device_address: Option<&str>,
    tx: &tokio::sync::mpsc::Sender<TimedEvent>,
    cmd_rx: &mut tokio::sync::mpsc::Receiver<BleCommand>,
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
            tokio::select! {
                _ = tx.closed() => return Ok(()),
                result = find_myo(adapter) => result?,
            }
        }
    };

    info!("Connecting to Myo at {addr}...");
    let mut lifecycle = MyoLifecycleState::default();
    lifecycle.on_connecting(addr.to_string());
    tx.send((
        Instant::now(),
        MyoEvent::Hunting {
            message: lifecycle.message.clone(),
        },
    ))
    .await
    .context("Event channel closed")?;

    let device = adapter
        .device(addr)
        .context("Failed to get device handle")?;

    // BlueZ keeps pending connects alive if the D-Bus caller simply goes
    // away. Stop explicitly, and never take over an existing client.
    if device.is_connected().await? {
        bail!("Myo already connected. Close its other client first");
    }
    let mut restore = None;
    let result = tokio::select! {
        biased;
        _ = tx.closed() => Ok(()),
        result = tokio::time::timeout(Duration::from_secs(12), device.connect()) => {
            match result {
                Err(_) => Err(anyhow!("Myo connection timed out. Check that it is awake and unplugged")),
                Ok(Err(e)) => return Err(e.into()),
                Ok(Ok(())) => {
                    tokio::select! {
                        biased;
                        _ = tx.closed() => Ok(()),
                        result = stream(&device, tx, cmd_rx, &mut restore, lifecycle) => result,
                    }
                }
            }
        }
    };
    if let Some(cmd_char) = restore
        && device.is_connected().await.unwrap_or(false)
    {
        for command in [
            protocol::cmd_set_mode(EmgMode::None, ImuMode::None, ClassifierMode::Disabled),
            protocol::cmd_unlock(protocol::UnlockType::Lock),
            protocol::cmd_set_sleep_mode(SleepMode::Normal),
        ] {
            if let Err(e) = cmd_char.write(&command).await {
                warn!("Could not restore Myo idle state: {e}");
            }
        }
    }
    if let Err(e) = device.disconnect().await
        && device.is_connected().await.unwrap_or(false)
    {
        warn!("Could not disconnect Myo: {e}");
    }
    result
}

async fn stream(
    device: &Device,
    tx: &tokio::sync::mpsc::Sender<TimedEvent>,
    cmd_rx: &mut tokio::sync::mpsc::Receiver<BleCommand>,
    restore: &mut Option<Characteristic>,
    mut lifecycle: MyoLifecycleState,
) -> Result<()> {
    let addr = device.address();
    info!("Connected to Myo. Discovering services...");

    // Dump full GATT table at debug level so we can see exactly what BlueZ reports
    if tracing::enabled!(tracing::Level::DEBUG) {
        dump_gatt(device).await;
    }

    // Wait for GATT service discovery, then find all characteristics we need
    info!("Discovering GATT characteristics...");
    let cmd_char = find_characteristic_async(device, &char_command())
        .await?
        .ok_or_else(|| anyhow!("Command characteristic not found — is the Myo fully connected?"))?;

    // Find IMU and classifier characteristics
    let imu_char = find_characteristic_async(device, &char_imu_data())
        .await?
        .ok_or_else(|| anyhow!("IMU data characteristic not found"))?;
    let cls_char = find_characteristic_async(device, &char_classifier_event())
        .await?
        .ok_or_else(|| anyhow!("Classifier event characteristic not found"))?;

    // Standard BLE Battery Service. Optional — if the Myo's firmware doesn't
    // expose it for some reason, we just skip battery telemetry rather than
    // failing the whole connection.
    let battery_char = find_characteristic_async(device, &char_battery_level()).await?;

    // Subscribe to notifications FIRST, before set_mode.
    // The Myo starts streaming immediately on set_mode — if CCCD isn't written yet,
    // those early packets are lost and the IMU may go quiet.
    info!("Subscribing to IMU notifications...");
    let imu_stream = imu_char
        .notify()
        .await
        .context("Failed to subscribe to IMU notifications")?;

    info!("Subscribing to classifier indications...");
    let cls_stream = cls_char
        .notify()
        .await
        .context("Failed to subscribe to classifier notifications")?;

    // Read battery once up front so the GUI/TUI doesn't have to wait for the
    // first notification (which can take minutes), then subscribe for updates.
    if let Some(bat) = battery_char.as_ref() {
        match bat.read().await {
            Ok(bytes) if !bytes.is_empty() => {
                let level = bytes[0];
                info!("Battery level: {level}%");
                let _ = tx.send((Instant::now(), MyoEvent::Battery(level))).await;
            }
            Ok(_) => warn!("Battery read returned empty payload"),
            Err(e) => warn!("Battery read failed: {e}"),
        }
    } else {
        warn!("Battery characteristic not found — skipping battery telemetry");
    }

    // Now send init commands — Myo starts streaming into our active subscription
    *restore = Some(cmd_char.clone());
    initialize_myo(&cmd_char).await?;

    // Pin the streams so they can be used in tokio::select! (bluer streams are !Unpin)
    tokio::pin!(imu_stream);
    tokio::pin!(cls_stream);

    // Optional battery notification stream. bluer's notification stream is
    // `!Unpin`, so wrap it in `Box::pin` to keep it in an Option that we can
    // poll inside `tokio::select!` regardless of band capability.
    use std::pin::Pin;
    let mut battery_stream: Option<Pin<Box<dyn futures::Stream<Item = Vec<u8>> + Send>>> =
        match battery_char.as_ref() {
            Some(bat) => match bat.notify().await {
                Ok(s) => Some(Box::pin(s)),
                Err(e) => {
                    warn!("Battery notify subscribe failed (read-only band?): {e}");
                    None
                }
            },
            None => None,
        };

    info!("Subscribed to IMU and classifier streams.");
    lifecycle.on_streaming(addr.to_string());
    tx.send((Instant::now(), MyoEvent::Streaming(addr)))
        .await
        .context("Event channel closed")?;

    // Event loop: receive notifications and forward to channel; drain BleCommands.
    loop {
        tokio::select! {
            data = imu_stream.next() => {
                let Some(data) = data else { break };
                match parse_imu(&data) {
                    Ok(imu) => {
                        if tx.send((Instant::now(), MyoEvent::Imu(imu))).await.is_err() {
                            bail!("Event channel closed");
                        }
                    }
                    Err(e) => {
                        warn!("Failed to parse IMU packet ({} bytes): {e}", data.len());
                    }
                }
            }

            data = cls_stream.next() => {
                let Some(data) = data else { break };
                match parse_classifier_event(&data) {
                    Ok(evt) => {
                        let received = Instant::now();
                        // Re-send set_mode on arm sync — the Myo resets streaming state
                        // after sync and needs to be told to resume IMU data.
                        if matches!(evt, ClassifierEvent::ArmSynced { .. }) {
                            info!("Arm synced — re-sending set_mode to resume IMU stream");
                            if let Err(e) = resend_mode(&cmd_char).await {
                                warn!("Failed to resend mode after arm sync: {e}");
                            }
                        }
                        if tx.send((received, MyoEvent::Classifier(evt))).await.is_err() {
                            bail!("Event channel closed");
                        }
                    }
                    Err(e) => {
                        warn!("Failed to parse classifier event: {e}");
                    }
                }
            }

            cmd = cmd_rx.recv() => {
                let Some(cmd) = cmd else { break };
                match cmd {
                    BleCommand::Vibrate(kind) => {
                        if let Err(e) = cmd_char.write(&protocol::cmd_vibrate(kind)).await {
                            warn!("Vibrate failed: {e}");
                        }
                    }
                }
            }

            // Battery notifications fire infrequently (minutes), so this arm
            // mostly idles. `is_some()` guard keeps it disabled cleanly when
            // the band didn't expose the characteristic.
            Some(data) = async {
                match battery_stream.as_mut() {
                    Some(s) => s.next().await,
                    None => None,
                }
            }, if battery_stream.is_some() => {
                if !data.is_empty() {
                    let level = data[0];
                    info!("Battery update: {level}%");
                    if tx.send((Instant::now(), MyoEvent::Battery(level))).await.is_err() {
                        bail!("Event channel closed");
                    }
                }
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
                if let AdapterEvent::DeviceAdded(addr) = event
                    && let Ok(device) = adapter.device(addr)
                    && is_myo(&device, &target_uuid).await
                {
                    info!("Found Myo at {addr}");
                    return Ok(addr);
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
        return uuids.contains(target) || uuids.contains(&protocol::svc_control());
    }
    // Fallback: check by name
    if let Ok(Some(name)) = device.name().await {
        return name.to_lowercase().contains("myo");
    }
    false
}

/// Dump all discovered GATT services and characteristics at debug level.
/// Call this once after connection to verify the Myo's attribute table.
async fn dump_gatt(device: &Device) {
    match device.services().await {
        Ok(services) => {
            tracing::debug!("GATT service count: {}", services.len());
            for svc in &services {
                let svc_uuid = svc.uuid().await.unwrap_or_default();
                tracing::debug!("  Service: {svc_uuid}");
                if let Ok(chars) = svc.characteristics().await {
                    for c in &chars {
                        let uuid = c.uuid().await.unwrap_or_default();
                        let flags = c.flags().await.unwrap_or_default();
                        tracing::debug!("    Char: {uuid}  flags={flags:?}");
                    }
                }
            }
        }
        Err(e) => tracing::debug!("GATT dump failed: {e}"),
    }
}

/// Find a characteristic by UUID, waiting up to 15s for service discovery.
/// This is the correct async version — never uses block_on inside tokio.
async fn find_characteristic_async(
    device: &Device,
    target: &Uuid,
) -> Result<Option<Characteristic>> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);

    loop {
        let services = device
            .services()
            .await
            .context("Failed to enumerate GATT services")?;

        for service in &services {
            let chars = service
                .characteristics()
                .await
                .context("Failed to enumerate characteristics")?;
            for c in chars {
                let uuid = c
                    .uuid()
                    .await
                    .context("Failed to read characteristic UUID")?;
                tracing::debug!(
                    "  found char: {uuid}  target: {target}  match={}",
                    uuid == *target
                );
                if uuid == *target {
                    return Ok(Some(c));
                }
            }
        }

        if tokio::time::Instant::now() >= deadline {
            return Ok(None); // caller converts this to an error with a nice message
        }

        // Services not fully discovered yet — wait and retry
        sleep(Duration::from_millis(300)).await;
    }
}

/// Send initialization commands to the Myo.
async fn initialize_myo(cmd_char: &Characteristic) -> Result<()> {
    // Prevent auto-sleep (the Myo disconnects after ~30s of inactivity otherwise)
    cmd_char
        .write(&protocol::cmd_set_sleep_mode(SleepMode::NeverSleep))
        .await
        .context("Failed to set sleep mode")?;

    // Unlock the Myo and hold it unlocked (we manage our own lock state)
    cmd_char
        .write(&protocol::cmd_unlock(protocol::UnlockType::Hold))
        .await
        .context("Failed to unlock Myo")?;

    // Enable IMU data + classifier, disable EMG
    cmd_char
        .write(&protocol::cmd_set_mode(
            EmgMode::None,
            ImuMode::SendData,
            ClassifierMode::Enabled,
        ))
        .await
        .context("Failed to set operating mode")?;

    // Short vibration to confirm connection
    cmd_char
        .write(&protocol::cmd_vibrate(VibrationKind::Short))
        .await
        .context("Failed to send vibration")?;

    info!("Myo initialized: IMU+classifier enabled, sleep disabled, unlocked");
    Ok(())
}

/// Re-send set_mode after an arm-sync event.
/// The Myo resets its streaming state when the arm sync gesture is performed.
async fn resend_mode(cmd_char: &Characteristic) -> Result<()> {
    cmd_char
        .write(&protocol::cmd_set_mode(
            EmgMode::None,
            ImuMode::SendData,
            ClassifierMode::Enabled,
        ))
        .await
        .context("Failed to resend set_mode")?;
    cmd_char
        .write(&protocol::cmd_unlock(protocol::UnlockType::Hold))
        .await
        .context("Failed to resend unlock")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spatial::DeviceState;

    #[test]
    fn myo_ready_is_reported_only_after_stream_setup() {
        let mut state = MyoLifecycleState::default();

        state.on_connecting("C3:F0:AD:C4:A7:7E".into());
        assert_eq!(state.device_state, DeviceState::Hunting);

        state.on_streaming("C3:F0:AD:C4:A7:7E".into());
        assert_eq!(state.device_state, DeviceState::Streaming);
    }
}
