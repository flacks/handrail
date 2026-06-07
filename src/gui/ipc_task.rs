use crate::gui::state::GUI_IPC_DISCONNECTED_MESSAGE;
use crate::ipc::{self, Command, StatusTelemetry, Telemetry};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Duration;
use tokio::net::UnixStream;
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio_util::compat::{TokioAsyncReadCompatExt, TokioAsyncWriteCompatExt};

const RECONNECT_DELAY: Duration = Duration::from_secs(2);
const DISCONNECTED_SHUTDOWN_POLL: Duration = Duration::from_millis(50);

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
    let mut pending_commands = VecDeque::new();

    loop {
        if command_rx.is_closed() {
            return;
        }

        match UnixStream::connect(&socket_path).await {
            Ok(stream) => {
                run_connected_ipc(
                    stream,
                    &mut command_rx,
                    &telemetry_tx,
                    &mut pending_commands,
                )
                .await;
            }
            Err(_) => {}
        }

        if !wait_before_reconnect(&command_rx).await {
            return;
        }
    }
}

async fn wait_before_reconnect(command_rx: &mpsc::Receiver<Command>) -> bool {
    let deadline = Instant::now() + RECONNECT_DELAY;

    loop {
        if command_rx.is_closed() {
            return false;
        }

        let now = Instant::now();
        if now >= deadline {
            return true;
        }

        tokio::time::sleep(std::cmp::min(DISCONNECTED_SHUTDOWN_POLL, deadline - now)).await;
    }
}

async fn run_connected_ipc(
    stream: UnixStream,
    command_rx: &mut mpsc::Receiver<Command>,
    telemetry_tx: &mpsc::Sender<Telemetry>,
    pending_commands: &mut VecDeque<Command>,
) {
    let (read_half, write_half) = stream.into_split();
    let mut reader = read_half.compat();
    let mut writer = write_half.compat_write();

    let snapshot = ipc::build_command(&Command::RequestSnapshot);
    if ipc::write_message(&mut writer, snapshot).await.is_err() {
        notify_ipc_disconnected(telemetry_tx).await;
        return;
    }

    let mut snapshot_loaded = false;

    loop {
        while snapshot_loaded {
            let Some(message) = pending_commands.front().map(ipc::build_command) else {
                break;
            };
            if ipc::write_message(&mut writer, message).await.is_err() {
                notify_ipc_disconnected(telemetry_tx).await;
                return;
            }
            pending_commands.pop_front();
        }

        tokio::select! {
            telemetry = ipc::read_telemetry(&mut reader) => {
                match telemetry {
                    Ok(telemetry) => {
                        let is_snapshot = matches!(telemetry, Telemetry::ConfigSnapshot(_));
                        if telemetry_tx.send(telemetry).await.is_err() {
                            return;
                        }
                        if is_snapshot {
                            snapshot_loaded = true;
                        }
                    }
                    Err(_) => {
                        notify_ipc_disconnected(telemetry_tx).await;
                        return;
                    }
                }
            }
            command = command_rx.recv() => {
                match command {
                    Some(command) => {
                        pending_commands.push_back(command);
                    }
                    None => return,
                }
            }
        }
    }
}

async fn notify_ipc_disconnected(telemetry_tx: &mpsc::Sender<Telemetry>) {
    let _ = telemetry_tx
        .send(Telemetry::Status(StatusTelemetry {
            connected: false,
            address: None,
            message: GUI_IPC_DISCONNECTED_MESSAGE.to_string(),
        }))
        .await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{GestureConfig, ImuConfig};
    use crate::ipc::{Command, ConfigSnapshotTelemetry};
    use std::time::{SystemTime, UNIX_EPOCH};
    use tokio::net::UnixListener;
    use tokio::sync::mpsc;
    use tokio_util::compat::{TokioAsyncReadCompatExt, TokioAsyncWriteCompatExt};

    #[tokio::test]
    async fn command_queue_preserves_order() {
        let (tx, mut rx) = mpsc::channel(4);
        enqueue_commands(
            &tx,
            vec![Command::RequestSnapshot, Command::SaveConfig { path: None }],
        )
        .await;

        assert!(matches!(rx.recv().await, Some(Command::RequestSnapshot)));
        assert!(matches!(
            rx.recv().await,
            Some(Command::SaveConfig { path: None })
        ));
    }

    #[tokio::test]
    async fn ipc_loop_exits_when_command_sender_drops_while_disconnected() {
        let socket_path = unique_socket_path();
        let (tx, rx) = mpsc::channel(4);
        let (telemetry_tx, _telemetry_rx) = mpsc::channel(4);
        drop(tx);

        let result = tokio::time::timeout(
            Duration::from_millis(200),
            run_ipc_loop(socket_path, rx, telemetry_tx),
        )
        .await;

        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn ipc_loop_sends_snapshot_before_queued_commands_on_connect() {
        let socket_path = unique_socket_path();
        let listener = UnixListener::bind(&socket_path).expect("bind test socket");
        let (command_tx, command_rx) = mpsc::channel(4);
        let (telemetry_tx, _telemetry_rx) = mpsc::channel(4);
        enqueue_commands(&command_tx, vec![Command::SaveConfig { path: None }]).await;

        let loop_task = tokio::spawn(run_ipc_loop(socket_path.clone(), command_rx, telemetry_tx));
        let (stream, _) = listener.accept().await.expect("accept IPC connection");
        let (read_half, write_half) = stream.into_split();
        let mut reader = read_half.compat();
        let mut writer = write_half.compat_write();

        let first = ipc::read_command(&mut reader)
            .await
            .expect("read snapshot command");
        assert!(matches!(first, Command::RequestSnapshot));

        let snapshot = ipc::build_telemetry(&Telemetry::ConfigSnapshot(ConfigSnapshotTelemetry {
            imu: ImuConfig::default(),
            gestures: GestureConfig::default(),
        }));
        ipc::write_message(&mut writer, snapshot)
            .await
            .expect("write config snapshot");

        let second =
            tokio::time::timeout(Duration::from_millis(200), ipc::read_command(&mut reader))
                .await
                .expect("queued command after snapshot")
                .expect("read queued command");

        assert!(matches!(second, Command::SaveConfig { path: None }));

        loop_task.abort();
        drop(command_tx);
        drop(listener);
        let _ = std::fs::remove_file(socket_path);
    }

    #[tokio::test]
    async fn ipc_loop_holds_queued_commands_until_config_snapshot() {
        let socket_path = unique_socket_path();
        let listener = UnixListener::bind(&socket_path).expect("bind test socket");
        let (command_tx, command_rx) = mpsc::channel(4);
        let (telemetry_tx, _telemetry_rx) = mpsc::channel(4);
        enqueue_commands(&command_tx, vec![Command::SaveConfig { path: None }]).await;

        let loop_task = tokio::spawn(run_ipc_loop(socket_path.clone(), command_rx, telemetry_tx));
        let (stream, _) = listener.accept().await.expect("accept IPC connection");
        let (read_half, write_half) = stream.into_split();
        let mut reader = read_half.compat();
        let mut writer = write_half.compat_write();

        let first = ipc::read_command(&mut reader)
            .await
            .expect("read snapshot command");
        assert!(matches!(first, Command::RequestSnapshot));

        let early =
            tokio::time::timeout(Duration::from_millis(50), ipc::read_command(&mut reader)).await;
        assert!(early.is_err(), "queued command sent before config snapshot");

        let snapshot = ipc::build_telemetry(&Telemetry::ConfigSnapshot(ConfigSnapshotTelemetry {
            imu: ImuConfig::default(),
            gestures: GestureConfig::default(),
        }));
        ipc::write_message(&mut writer, snapshot)
            .await
            .expect("write config snapshot");

        let second =
            tokio::time::timeout(Duration::from_millis(200), ipc::read_command(&mut reader))
                .await
                .expect("queued command after snapshot")
                .expect("read queued command");
        assert!(matches!(second, Command::SaveConfig { path: None }));

        loop_task.abort();
        drop(command_tx);
        drop(listener);
        let _ = std::fs::remove_file(socket_path);
    }

    #[tokio::test]
    async fn ipc_loop_preserves_queued_commands_when_connection_drops_before_snapshot() {
        let socket_path = unique_socket_path();
        let listener = UnixListener::bind(&socket_path).expect("bind test socket");
        let (command_tx, command_rx) = mpsc::channel(1);
        let (telemetry_tx, _telemetry_rx) = mpsc::channel(4);

        let loop_task = tokio::spawn(run_ipc_loop(socket_path.clone(), command_rx, telemetry_tx));
        let (stream, _) = listener
            .accept()
            .await
            .expect("accept first IPC connection");
        let mut reader = stream.compat();

        let first = ipc::read_command(&mut reader)
            .await
            .expect("read first snapshot command");
        assert!(matches!(first, Command::RequestSnapshot));

        command_tx
            .send(Command::SaveConfig { path: None })
            .await
            .expect("queue command before snapshot");
        let command_tx_for_backpressure = command_tx.clone();
        let second_send =
            tokio::spawn(async move { command_tx_for_backpressure.send(Command::Recenter).await });
        tokio::time::timeout(Duration::from_millis(200), second_send)
            .await
            .expect("command receiver consumed first pending command")
            .expect("second send task joined")
            .expect("queue backpressure marker command");

        drop(reader);

        let (stream, _) = tokio::time::timeout(Duration::from_secs(3), listener.accept())
            .await
            .expect("reconnect after first pre-snapshot disconnect")
            .expect("accept second IPC connection");
        let (read_half, write_half) = stream.into_split();
        let mut reader = read_half.compat();
        let mut writer = write_half.compat_write();

        let first = ipc::read_command(&mut reader)
            .await
            .expect("read second snapshot command");
        assert!(matches!(first, Command::RequestSnapshot));

        let snapshot = ipc::build_telemetry(&Telemetry::ConfigSnapshot(ConfigSnapshotTelemetry {
            imu: ImuConfig::default(),
            gestures: GestureConfig::default(),
        }));
        ipc::write_message(&mut writer, snapshot)
            .await
            .expect("write second config snapshot");

        let second =
            tokio::time::timeout(Duration::from_millis(200), ipc::read_command(&mut reader))
                .await
                .expect("preserved command after reconnect snapshot")
                .expect("read preserved command");
        assert!(matches!(second, Command::SaveConfig { path: None }));

        loop_task.abort();
        drop(command_tx);
        drop(listener);
        let _ = std::fs::remove_file(socket_path);
    }

    #[tokio::test]
    async fn ipc_loop_reports_disconnect_to_clear_gui_hydration() {
        let socket_path = unique_socket_path();
        let listener = UnixListener::bind(&socket_path).expect("bind test socket");
        let (command_tx, command_rx) = mpsc::channel(4);
        let (telemetry_tx, mut telemetry_rx) = mpsc::channel(4);

        let loop_task = tokio::spawn(run_ipc_loop(socket_path.clone(), command_rx, telemetry_tx));
        let (stream, _) = listener.accept().await.expect("accept IPC connection");
        drop(stream);

        let telemetry = tokio::time::timeout(Duration::from_millis(200), telemetry_rx.recv())
            .await
            .expect("disconnect telemetry")
            .expect("telemetry channel open");

        assert!(matches!(
            telemetry,
            Telemetry::Status(status)
                if !status.connected && status.message == GUI_IPC_DISCONNECTED_MESSAGE
        ));

        loop_task.abort();
        drop(command_tx);
        drop(listener);
        let _ = std::fs::remove_file(socket_path);
    }

    fn unique_socket_path() -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock after Unix epoch")
            .as_nanos();
        std::env::temp_dir().join(format!("handrail-ipc-task-{nanos}.sock"))
    }
}
