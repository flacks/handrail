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
    use tokio::sync::mpsc;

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
}
