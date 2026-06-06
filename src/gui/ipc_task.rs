use crate::ipc::{self, Command, Telemetry};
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
    loop {
        if command_rx.is_closed() {
            return;
        }

        match UnixStream::connect(&socket_path).await {
            Ok(stream) => {
                run_connected_ipc(stream, &mut command_rx, &telemetry_tx).await;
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
) {
    let (read_half, write_half) = stream.into_split();
    let mut reader = read_half.compat();
    let mut writer = write_half.compat_write();

    let snapshot = ipc::build_command(&Command::RequestSnapshot);
    if ipc::write_message(&mut writer, snapshot).await.is_err() {
        return;
    }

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::Command;
    use std::time::{SystemTime, UNIX_EPOCH};
    use tokio::net::UnixListener;
    use tokio::sync::mpsc;
    use tokio_util::compat::TokioAsyncReadCompatExt;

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
        let mut reader = stream.compat();

        let first = ipc::read_command(&mut reader)
            .await
            .expect("read snapshot command");
        let second = ipc::read_command(&mut reader)
            .await
            .expect("read queued command");

        assert!(matches!(first, Command::RequestSnapshot));
        assert!(matches!(second, Command::SaveConfig { path: None }));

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
