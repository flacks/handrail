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
        #[qproperty(f32, sensitivity)]
        #[qproperty(f32, deadzone)]
        #[qproperty(f32, sharpness)]
        #[qproperty(f32, smoothness)]
        #[qproperty(f32, fast_move_responsiveness)]
        #[qproperty(i32, max_step)]
        #[qproperty(QString, pointing_mode)]
        #[qproperty(QString, gyro_text)]
        #[qproperty(QString, accel_text)]
        #[qproperty(QString, quaternion_text)]
        #[qproperty(QString, gravity_text)]
        #[qproperty(QString, roll_text)]
        #[qproperty(QString, roll_confidence_text)]
        #[qproperty(QString, pre_filter_text)]
        #[qproperty(bool, roll_captured)]
        #[qproperty(bool, config_loaded)]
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

        #[qinvokable]
        #[cxx_name = "commitSensitivity"]
        fn update_sensitivity(self: Pin<&mut HandrailAppModel>, value: f32);

        #[qinvokable]
        #[cxx_name = "commitDeadzone"]
        fn update_deadzone(self: Pin<&mut HandrailAppModel>, value: f32);

        #[qinvokable]
        #[cxx_name = "commitSharpness"]
        fn update_sharpness(self: Pin<&mut HandrailAppModel>, value: f32);

        #[qinvokable]
        #[cxx_name = "commitSmoothness"]
        fn update_smoothness(self: Pin<&mut HandrailAppModel>, value: f32);

        #[qinvokable]
        #[cxx_name = "commitFastMoveResponsiveness"]
        fn update_fast_move_responsiveness(self: Pin<&mut HandrailAppModel>, value: f32);

        #[qinvokable]
        #[cxx_name = "commitMaxStep"]
        fn update_max_step(self: Pin<&mut HandrailAppModel>, value: f32);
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
    sensitivity: f32,
    deadzone: f32,
    sharpness: f32,
    smoothness: f32,
    fast_move_responsiveness: f32,
    max_step: i32,
    pointing_mode: QString,
    gyro_text: QString,
    accel_text: QString,
    quaternion_text: QString,
    gravity_text: QString,
    roll_text: QString,
    roll_confidence_text: QString,
    pre_filter_text: QString,
    roll_captured: bool,
    config_loaded: bool,
    myo_enabled: bool,
    leap_enabled: bool,
    connected: bool,
    command_tx: Option<mpsc::Sender<Command>>,
    state: GuiState,
}

impl Default for HandrailAppModelRust {
    fn default() -> Self {
        let state = GuiState::new();

        Self {
            connection_status: QString::from("booting"),
            active_mode: QString::from(OperatingMode::Disabled.as_str()),
            myo_state: QString::from("unknown"),
            leap_state: QString::from("unknown"),
            myo_message: QString::from("waiting for daemon"),
            leap_message: QString::from("waiting for daemon"),
            battery_text: QString::from("--"),
            sensitivity: state.imu.sensitivity,
            deadzone: state.imu.deadzone_deg_s,
            sharpness: state.imu.curve_exponent,
            smoothness: state.imu.one_euro_min_cutoff,
            fast_move_responsiveness: state.imu.one_euro_beta,
            max_step: state.imu.max_delta,
            pointing_mode: QString::from(state.imu.pointing_mode.as_str()),
            gyro_text: QString::from("--.-, --.-, --.-"),
            accel_text: QString::from("--.--, --.--, --.--"),
            quaternion_text: QString::from("--.--, --.--, --.--, --.--"),
            gravity_text: QString::from("--.--, --.--, --.--"),
            roll_text: QString::from("--.- deg"),
            roll_confidence_text: QString::from("---%"),
            pre_filter_text: QString::from("--.-, --.-"),
            roll_captured: false,
            config_loaded: state.config_loaded,
            myo_enabled: true,
            leap_enabled: false,
            connected: false,
            command_tx: None,
            state,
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

    pub fn update_sensitivity(mut self: Pin<&mut Self>, value: f32) {
        if !self.as_mut().can_commit_pointer_tuning() {
            return;
        }

        let commands = self.as_mut().rust_mut().state.set_sensitivity(value);
        self.as_mut().sync_myo_pointer_properties();
        self.send_commands(commands);
    }

    pub fn update_deadzone(mut self: Pin<&mut Self>, value: f32) {
        if !self.as_mut().can_commit_pointer_tuning() {
            return;
        }

        let commands = self.as_mut().rust_mut().state.set_deadzone(value);
        self.as_mut().sync_myo_pointer_properties();
        self.send_commands(commands);
    }

    pub fn update_sharpness(mut self: Pin<&mut Self>, value: f32) {
        if !self.as_mut().can_commit_pointer_tuning() {
            return;
        }

        let commands = self.as_mut().rust_mut().state.set_curve_exponent(value);
        self.as_mut().sync_myo_pointer_properties();
        self.send_commands(commands);
    }

    pub fn update_smoothness(mut self: Pin<&mut Self>, value: f32) {
        if !self.as_mut().can_commit_pointer_tuning() {
            return;
        }

        let commands = self
            .as_mut()
            .rust_mut()
            .state
            .set_one_euro_min_cutoff(value);
        self.as_mut().sync_myo_pointer_properties();
        self.send_commands(commands);
    }

    pub fn update_fast_move_responsiveness(mut self: Pin<&mut Self>, value: f32) {
        if !self.as_mut().can_commit_pointer_tuning() {
            return;
        }

        let commands = self.as_mut().rust_mut().state.set_one_euro_beta(value);
        self.as_mut().sync_myo_pointer_properties();
        self.send_commands(commands);
    }

    pub fn update_max_step(mut self: Pin<&mut Self>, value: f32) {
        if !self.as_mut().can_commit_pointer_tuning() {
            return;
        }

        let commands = self.as_mut().rust_mut().state.set_max_delta(value);
        self.as_mut().sync_myo_pointer_properties();
        self.send_commands(commands);
    }

    fn apply_telemetry(mut self: Pin<&mut Self>, telemetry: Telemetry) {
        self.as_mut().rust_mut().state.apply_telemetry(telemetry);
        self.as_mut().sync_task4_properties();
        self.as_mut().sync_myo_pointer_properties();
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

    fn sync_myo_pointer_properties(mut self: Pin<&mut Self>) {
        let (
            sensitivity,
            deadzone,
            sharpness,
            smoothness,
            fast_move_responsiveness,
            max_step,
            pointing_mode,
            gyro_text,
            accel_text,
            quaternion_text,
            gravity_text,
            roll_text,
            roll_confidence_text,
            pre_filter_text,
            roll_captured,
            config_loaded,
        ) = {
            let this = self.as_ref();
            let state = &this.rust().state;
            let imu = &state.imu;
            let telemetry = state.last_imu.as_ref();

            (
                imu.sensitivity,
                imu.deadzone_deg_s,
                imu.curve_exponent,
                imu.one_euro_min_cutoff,
                imu.one_euro_beta,
                imu.max_delta,
                QString::from(imu.pointing_mode.as_str()),
                QString::from(format_vec3(telemetry.map(|i| i.gyroscope)).as_str()),
                QString::from(format_vec3(telemetry.map(|i| i.accelerometer)).as_str()),
                QString::from(format_vec4(telemetry.map(|i| i.orientation)).as_str()),
                QString::from(format_vec3(telemetry.map(|i| i.gravity)).as_str()),
                QString::from(
                    telemetry
                        .map(|i| format!("{:.1} deg", i.roll_rad.to_degrees()))
                        .unwrap_or_else(|| "--.- deg".to_string())
                        .as_str(),
                ),
                QString::from(
                    telemetry
                        .map(|i| format!("{:.0}%", i.roll_confidence * 100.0))
                        .unwrap_or_else(|| "---%".to_string())
                        .as_str(),
                ),
                QString::from(
                    telemetry
                        .map(|i| format!("{:.1}, {:.1}", i.pre_filter_x, i.pre_filter_y))
                        .unwrap_or_else(|| "--.-, --.-".to_string())
                        .as_str(),
                ),
                telemetry.is_some_and(|i| i.roll_calibrated),
                state.config_loaded,
            )
        };

        self.as_mut().set_sensitivity(sensitivity);
        self.as_mut().set_deadzone(deadzone);
        self.as_mut().set_sharpness(sharpness);
        self.as_mut().set_smoothness(smoothness);
        self.as_mut()
            .set_fast_move_responsiveness(fast_move_responsiveness);
        self.as_mut().set_max_step(max_step);
        self.as_mut().set_pointing_mode(pointing_mode);
        self.as_mut().set_gyro_text(gyro_text);
        self.as_mut().set_accel_text(accel_text);
        self.as_mut().set_quaternion_text(quaternion_text);
        self.as_mut().set_gravity_text(gravity_text);
        self.as_mut().set_roll_text(roll_text);
        self.as_mut().set_roll_confidence_text(roll_confidence_text);
        self.as_mut().set_pre_filter_text(pre_filter_text);
        self.as_mut().set_roll_captured(roll_captured);
        self.as_mut().set_config_loaded(config_loaded);
    }

    fn can_commit_pointer_tuning(mut self: Pin<&mut Self>) -> bool {
        if self.as_ref().rust().state.config_loaded {
            return true;
        }

        self.as_mut()
            .set_connection_status(QString::from("waiting for daemon config"));
        false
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
        self.as_mut().sync_myo_pointer_properties();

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

fn format_vec3(value: Option<[f32; 3]>) -> String {
    value
        .map(|v| format!("{:.2}, {:.2}, {:.2}", v[0], v[1], v[2]))
        .unwrap_or_else(|| "--.--, --.--, --.--".to_string())
}

fn format_vec4(value: Option<[f32; 4]>) -> String {
    value
        .map(|v| format!("{:.2}, {:.2}, {:.2}, {:.2}", v[0], v[1], v[2], v[3]))
        .unwrap_or_else(|| "--.--, --.--, --.--, --.--".to_string())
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
