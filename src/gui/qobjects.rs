use crate::config::OperatingMode;
use crate::gui::state::GuiState;
use crate::ipc::{Command, Telemetry};
use crate::spatial::{DeviceKind, DeviceState};
use core::pin::Pin;
use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use tokio::sync::mpsc;

#[cxx_qt::bridge(namespace = "handrail")]
pub mod ffi {
    impl cxx_qt::Threading for HandrailAppModel {}

    #[namespace = ""]
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    unsafe extern "RustQt" {
        #[qobject]
        #[qproperty(QString, connection_status)]
        #[qproperty(QString, active_mode)]
        #[qproperty(QString, myo_state)]
        #[qproperty(QString, leap_state)]
        #[qproperty(QString, myo_message)]
        #[qproperty(QString, leap_message)]
        #[qproperty(QString, battery_text)]
        #[qproperty(bool, myo_enabled)]
        #[qproperty(bool, leap_enabled)]
        #[qproperty(bool, connected)]
        type HandrailAppModel = super::HandrailAppModelRust;

        #[qinvokable]
        #[cxx_name = "setMode"]
        fn set_mode(self: Pin<&mut HandrailAppModel>, mode: &QString);

        #[qinvokable]
        #[cxx_name = "setSourceEnabled"]
        fn set_source_enabled(self: Pin<&mut HandrailAppModel>, source: &QString, enabled: bool);

        #[qinvokable]
        #[cxx_name = "recenter"]
        fn recenter(self: Pin<&mut HandrailAppModel>);

        #[qinvokable]
        #[cxx_name = "saveConfig"]
        fn save_config(self: Pin<&mut HandrailAppModel>);
    }

    impl cxx_qt::Initialize for HandrailAppModel {}
}

pub struct HandrailAppModelRust {
    connection_status: QString,
    active_mode: QString,
    myo_state: QString,
    leap_state: QString,
    myo_message: QString,
    leap_message: QString,
    battery_text: QString,
    myo_enabled: bool,
    leap_enabled: bool,
    connected: bool,
    command_tx: Option<mpsc::Sender<Command>>,
    state: GuiState,
}

impl Default for HandrailAppModelRust {
    fn default() -> Self {
        Self {
            connection_status: QString::from("booting"),
            active_mode: QString::from(OperatingMode::Disabled.as_str()),
            myo_state: QString::from("unknown"),
            leap_state: QString::from("unknown"),
            myo_message: QString::from("waiting for daemon"),
            leap_message: QString::from("waiting for daemon"),
            battery_text: QString::from("--"),
            myo_enabled: true,
            leap_enabled: false,
            connected: false,
            command_tx: None,
            state: GuiState::new(),
        }
    }
}

impl ffi::HandrailAppModel {
    pub fn set_mode(mut self: Pin<&mut Self>, mode: &QString) {
        let Some(mode) = OperatingMode::parse(&mode.to_string()) else {
            self.as_mut()
                .set_connection_status(QString::from("invalid mode command"));
            return;
        };

        let commands = self.as_mut().rust_mut().state.set_mode(mode);
        self.as_mut().set_active_mode(QString::from(mode.as_str()));
        self.send_commands(commands);
    }

    pub fn set_source_enabled(mut self: Pin<&mut Self>, source: &QString, enabled: bool) {
        let Some(source) = DeviceKind::parse(&source.to_string()) else {
            self.as_mut()
                .set_connection_status(QString::from("invalid source command"));
            return;
        };

        let commands = self.as_mut().rust_mut().state.set_source(source, enabled);
        match source {
            DeviceKind::Myo => self.as_mut().set_myo_enabled(enabled),
            DeviceKind::Leap => self.as_mut().set_leap_enabled(enabled),
        }
        self.send_commands(commands);
    }

    pub fn recenter(self: Pin<&mut Self>) {
        self.send_commands(vec![Command::Recenter]);
    }

    pub fn save_config(self: Pin<&mut Self>) {
        self.send_commands(vec![Command::SaveConfig { path: None }]);
    }

    fn apply_telemetry(mut self: Pin<&mut Self>, telemetry: Telemetry) {
        self.as_mut().rust_mut().state.apply_telemetry(telemetry);
        self.sync_task4_properties();
    }

    fn sync_task4_properties(mut self: Pin<&mut Self>) {
        let (connection_status, active_mode, connected, myo, leap, battery_text) = {
            let this = self.as_ref();
            let rust = this.rust();
            let state = &rust.state;
            let myo = state
                .devices
                .iter()
                .find(|device| device.kind == DeviceKind::Myo);
            let leap = state
                .devices
                .iter()
                .find(|device| device.kind == DeviceKind::Leap);
            let myo_battery = myo.and_then(|device| device.battery).or(state.battery);

            (
                QString::from(state.status.as_str()),
                QString::from(state.mode.as_str()),
                !state.status.starts_with("disconnected"),
                device_summary(myo, true),
                device_summary(leap, false),
                QString::from(
                    myo_battery
                        .map(|battery| format!("{battery}%"))
                        .unwrap_or_else(|| "--".to_string())
                        .as_str(),
                ),
            )
        };

        self.as_mut().set_connection_status(connection_status);
        self.as_mut().set_active_mode(active_mode);
        self.as_mut().set_connected(connected);
        self.as_mut().set_myo_state(myo.state);
        self.as_mut().set_myo_message(myo.message);
        self.as_mut().set_myo_enabled(myo.enabled);
        self.as_mut().set_leap_state(leap.state);
        self.as_mut().set_leap_message(leap.message);
        self.as_mut().set_leap_enabled(leap.enabled);
        self.as_mut().set_battery_text(battery_text);
    }

    fn send_commands(mut self: Pin<&mut Self>, commands: Vec<Command>) {
        let Some(command_tx) = self.as_ref().rust().command_tx.clone() else {
            self.as_mut()
                .set_connection_status(QString::from("ipc command channel not ready"));
            return;
        };

        for command in commands {
            if command_tx.try_send(command).is_err() {
                self.as_mut()
                    .set_connection_status(QString::from("ipc command queue full"));
                return;
            }
        }
    }
}

impl cxx_qt::Initialize for ffi::HandrailAppModel {
    fn initialize(mut self: Pin<&mut Self>) {
        let (command_tx, command_rx) = mpsc::channel(32);
        let (telemetry_tx, mut telemetry_rx) = mpsc::channel(32);
        self.as_mut().rust_mut().command_tx = Some(command_tx);
        self.as_mut().sync_task4_properties();

        let qt_thread = self.qt_thread();
        std::thread::spawn(move || {
            let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                let _ = qt_thread.queue(|mut this| {
                    this.as_mut()
                        .set_connection_status(QString::from("failed to start ipc runtime"));
                });
                return;
            };

            runtime.block_on(async move {
                let ipc_task = tokio::spawn(crate::gui::ipc_task::run_ipc_loop(
                    crate::ipc::default_socket_path(),
                    command_rx,
                    telemetry_tx,
                ));

                while let Some(telemetry) = telemetry_rx.recv().await {
                    if qt_thread
                        .queue(move |mut this| {
                            this.as_mut().apply_telemetry(telemetry);
                        })
                        .is_err()
                    {
                        break;
                    }
                }

                ipc_task.abort();
            });
        });
    }
}

struct DeviceSummary {
    state: QString,
    message: QString,
    enabled: bool,
}

fn device_summary(
    device: Option<&crate::spatial::DeviceStatus>,
    default_enabled: bool,
) -> DeviceSummary {
    match device {
        Some(device) => DeviceSummary {
            state: QString::from(device.state.as_str()),
            message: QString::from(device.message.as_str()),
            enabled: !matches!(device.state, DeviceState::Disabled),
        },
        None => DeviceSummary {
            state: QString::from("unknown"),
            message: QString::from("waiting for daemon"),
            enabled: default_enabled,
        },
    }
}
