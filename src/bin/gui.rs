/// myo-mouse-gui: iced calibration GUI for the myo-mouse daemon.
///
/// Connects to the daemon's Unix capnp socket, streams telemetry, and gives
/// the user explicit control over the daemon's `OperatingMode`. The mouse
/// is **disabled by default** — you must click the "Mouse" button up top to
/// start driving the cursor.
use myo_mouse::{config, ipc};

use iced::widget::{
    Space, button, checkbox, column, container, pick_list, row, scrollable, slider, text,
    text_input,
};
use iced::{
    Color, Element, Length, Subscription, Task, Theme,
    futures::{SinkExt, stream::BoxStream},
    keyboard::{self, Key, key::Named},
    stream,
    widget::{
        Id as WidgetId,
        operation::{focus_next, focus_previous},
    },
};
use std::path::PathBuf;
use std::sync::LazyLock;
use tokio::net::UnixStream;
use tokio::sync::mpsc;
use tokio_util::compat::{TokioAsyncReadCompatExt, TokioAsyncWriteCompatExt};

use config::{
    CustomPoseBinding, GestureConfig, GyroAxis, ImuConfig, OperatingMode, PointingMode, PoseAction,
    PoseBindings,
};
use ipc::{Command, ImuTelemetry, StatusTelemetry, Telemetry};

pub fn main() -> iced::Result {
    fn dark_theme(_: &App) -> Theme {
        Theme::Dark
    }
    iced::application(App::new, App::update, App::view)
        .title("myo-mouse calibration")
        .subscription(App::subscription)
        .theme(dark_theme)
        .run()
}

#[derive(Debug, Clone)]
enum Message {
    Telemetry(Telemetry),
    IpcReady(mpsc::Sender<Command>),
    IpcDropped,

    SetMode(OperatingMode),

    Sensitivity(f32),
    Deadzone(f32),
    CurveExponent(f32),
    OneEuroMinCutoff(f32),
    OneEuroBeta(f32),
    MaxDelta(f32),
    PointingMode(PointingMode),

    BindFist(PoseAction),
    BindFingersSpread(PoseAction),
    BindWaveIn(PoseAction),
    BindWaveOut(PoseAction),
    ToggleSafetyDoubleTap(bool),
    ToggleEngagementRequired(bool),

    // Gyro axis remap.
    GyroXAxis(GyroAxis),
    GyroYAxis(GyroAxis),
    ToggleInvertX(bool),
    ToggleInvertY(bool),

    // Custom pose binding editor.
    CustomHexEdit(String),
    CustomNameEdit(String),
    CustomActionPick(PoseAction),
    CustomAdd,
    CustomRemove(usize),
    CustomActionChange(usize, PoseAction),

    Recenter,
    SaveConfig,
    VibrateShort,
    VibrateMedium,
    ResetDefaults,
    ToggleAdvanced,

    // Keyboard accessibility.
    FocusNext,
    FocusPrevious,
    CycleEngagement,
    CyclePointingMode,
    /// Pre-fill the new-binding hex input from the most recently observed
    /// firmware pose code (so users don't have to retype what they see).
    UseLastPoseHex,

    Noop,
}

struct App {
    socket_path: PathBuf,
    mode: OperatingMode,
    imu: ImuConfig,
    bindings: PoseBindings,
    safety_double_tap_disable: bool,
    /// When true, cursor only moves while an EngagePointer-bound pose is held.
    engagement_required: bool,
    /// Hide the dial-it-yourself knobs (deadzone, curve, 1€ params, max
    /// delta, gyro axis remap) by default. The user-facing primaries are
    /// sensitivity and engagement-required; everything else is for power
    /// users. Toggle with the "advanced" button or Ctrl+A.
    show_advanced: bool,
    status: String,
    last_pose: String,
    /// Latest pose hex value the firmware reported. Used to pre-fill the
    /// custom-binding hex input so users can verify the wire format matches
    /// what they're trying to bind (e.g. firmware reports 0x2410 but user
    /// typed 0x1024 → no match).
    last_pose_hex: Option<u16>,
    last_imu: Option<ImuTelemetry>,
    /// Latest battery level percent (0..=100). None = not yet reported.
    battery: Option<u8>,
    cmd_tx: Option<mpsc::Sender<Command>>,
    /// Draft fields for "add custom pose" — hex like "0x0400", a name, action.
    new_hex: String,
    new_name: String,
    new_action: PoseAction,
}

// IDs let `focus_next` / `focus_previous` cycle Tab between text inputs.
static NEW_HEX_ID: LazyLock<WidgetId> = LazyLock::new(|| WidgetId::new("new-hex"));
static NEW_NAME_ID: LazyLock<WidgetId> = LazyLock::new(|| WidgetId::new("new-name"));

impl App {
    fn new() -> (Self, Task<Message>) {
        let app = Self {
            socket_path: ipc::default_socket_path(),
            mode: OperatingMode::Disabled,
            imu: ImuConfig::default(),
            bindings: PoseBindings::default(),
            safety_double_tap_disable: false,
            engagement_required: true,
            show_advanced: false,
            last_pose_hex: None,
            status: "disconnected".into(),
            last_pose: "—".into(),
            last_imu: None,
            battery: None,
            cmd_tx: None,
            new_hex: "0x0400".into(),
            new_name: String::new(),
            new_action: PoseAction::None,
        };
        (app, Task::none())
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Telemetry(t) => {
                match t {
                    Telemetry::Imu(i) => self.last_imu = Some(i),
                    Telemetry::Pose(p) => {
                        // Look for "pose_0xNNNN" anywhere in the label and
                        // remember the hex so the user can copy it into a
                        // custom-binding row with one keystroke.
                        if let Some(hex_str) = p.pose.split("0x").nth(1)
                            && let Ok(v) = u16::from_str_radix(
                                hex_str.trim_end_matches(|c: char| !c.is_ascii_hexdigit()),
                                16,
                            )
                        {
                            self.last_pose_hex = Some(v);
                        }
                        self.last_pose = p.pose;
                    }
                    Telemetry::Status(StatusTelemetry {
                        connected,
                        address,
                        message,
                    }) => {
                        self.status = match (connected, address) {
                            (true, Some(addr)) => format!("Myo {addr} ({message})"),
                            (false, _) => format!("disconnected ({message})"),
                            (true, None) => format!("connected ({message})"),
                        };
                    }
                    Telemetry::Mode(m) => self.mode = m,
                    Telemetry::Battery(level) => self.battery = Some(level),
                }
                Task::none()
            }
            Message::IpcReady(tx) => {
                self.cmd_tx = Some(tx);
                self.status = "ipc ready".into();
                // Ask the daemon for its current snapshot so the UI hydrates.
                self.send(Command::RequestSnapshot)
            }
            Message::IpcDropped => {
                self.cmd_tx = None;
                self.status = "ipc disconnected".into();
                Task::none()
            }

            Message::SetMode(m) => {
                self.mode = m; // optimistic; daemon will confirm via Telemetry::Mode
                self.send(Command::SetMode(m))
            }

            Message::Sensitivity(v) => {
                self.imu.sensitivity = v;
                self.push_imu_config()
            }
            Message::Deadzone(v) => {
                self.imu.deadzone_deg_s = v;
                self.push_imu_config()
            }
            Message::CurveExponent(v) => {
                self.imu.curve_exponent = v;
                self.push_imu_config()
            }
            Message::OneEuroMinCutoff(v) => {
                self.imu.one_euro_min_cutoff = v;
                self.push_imu_config()
            }
            Message::OneEuroBeta(v) => {
                self.imu.one_euro_beta = v;
                self.push_imu_config()
            }
            Message::MaxDelta(v) => {
                self.imu.max_delta = v as i32;
                self.push_imu_config()
            }
            Message::PointingMode(m) => {
                self.imu.pointing_mode = m;
                self.push_imu_config()
            }

            Message::BindFist(a) => {
                self.bindings.fist = a;
                self.push_gesture_config()
            }
            Message::BindFingersSpread(a) => {
                self.bindings.fingers_spread = a;
                self.push_gesture_config()
            }
            Message::BindWaveIn(a) => {
                self.bindings.wave_in = a;
                self.push_gesture_config()
            }
            Message::BindWaveOut(a) => {
                self.bindings.wave_out = a;
                self.push_gesture_config()
            }
            Message::ToggleSafetyDoubleTap(v) => {
                self.safety_double_tap_disable = v;
                self.push_gesture_config()
            }
            Message::ToggleEngagementRequired(v) => {
                self.engagement_required = v;
                self.push_gesture_config()
            }

            Message::GyroXAxis(a) => {
                self.imu.gyro_x_axis = a;
                self.push_imu_config()
            }
            Message::GyroYAxis(a) => {
                self.imu.gyro_y_axis = a;
                self.push_imu_config()
            }
            Message::ToggleInvertX(v) => {
                self.imu.gyro_invert_x = v;
                self.push_imu_config()
            }
            Message::ToggleInvertY(v) => {
                self.imu.gyro_invert_y = v;
                self.push_imu_config()
            }

            Message::CustomHexEdit(s) => {
                self.new_hex = s;
                Task::none()
            }
            Message::CustomNameEdit(s) => {
                self.new_name = s;
                Task::none()
            }
            Message::CustomActionPick(a) => {
                self.new_action = a;
                Task::none()
            }
            Message::CustomAdd => {
                if let Some(raw) = parse_hex_u16(&self.new_hex) {
                    let name = if self.new_name.is_empty() {
                        format!("pose_{:#06x}", raw)
                    } else {
                        self.new_name.clone()
                    };
                    self.bindings.custom.push(CustomPoseBinding {
                        raw_hex: raw,
                        name,
                        action: self.new_action,
                    });
                    self.new_hex.clear();
                    self.new_name.clear();
                    self.push_gesture_config()
                } else {
                    Task::none()
                }
            }
            Message::CustomRemove(i) => {
                if i < self.bindings.custom.len() {
                    self.bindings.custom.remove(i);
                    self.push_gesture_config()
                } else {
                    Task::none()
                }
            }
            Message::CustomActionChange(i, a) => {
                if let Some(b) = self.bindings.custom.get_mut(i) {
                    b.action = a;
                    self.push_gesture_config()
                } else {
                    Task::none()
                }
            }

            Message::Recenter => self.send(Command::Recenter),
            Message::SaveConfig => self.send(Command::SaveConfig { path: None }),
            Message::VibrateShort => self.send(Command::Vibrate {
                strength: "short".into(),
            }),
            Message::VibrateMedium => self.send(Command::Vibrate {
                strength: "medium".into(),
            }),

            Message::ResetDefaults => {
                self.imu = ImuConfig::default();
                self.bindings = PoseBindings::default();
                self.safety_double_tap_disable = false;
                self.engagement_required = true;
                Task::batch([self.push_imu_config(), self.push_gesture_config()])
            }
            Message::ToggleAdvanced => {
                self.show_advanced = !self.show_advanced;
                Task::none()
            }
            Message::FocusNext => focus_next(),
            Message::FocusPrevious => focus_previous(),
            Message::CycleEngagement => {
                self.engagement_required = !self.engagement_required;
                self.push_gesture_config()
            }
            Message::CyclePointingMode => {
                self.imu.pointing_mode = match self.imu.pointing_mode {
                    PointingMode::Quaternion => PointingMode::Gyro,
                    PointingMode::Gyro => PointingMode::Quaternion,
                };
                self.push_imu_config()
            }
            Message::UseLastPoseHex => {
                if let Some(hex) = self.last_pose_hex {
                    self.new_hex = format!("{:#06x}", hex);
                }
                Task::none()
            }

            Message::Noop => Task::none(),
        }
    }

    fn push_imu_config(&mut self) -> Task<Message> {
        self.send(Command::SetImuConfig(self.imu.clone()))
    }

    fn push_gesture_config(&mut self) -> Task<Message> {
        let g = GestureConfig {
            pose_hold_ms: 80,
            require_unlock: false,
            safety_double_tap_disable: self.safety_double_tap_disable,
            engagement_required: self.engagement_required,
            bindings: self.bindings.clone(),
        };
        self.send(Command::SetGestureConfig(g))
    }

    fn send(&self, cmd: Command) -> Task<Message> {
        if let Some(tx) = self.cmd_tx.clone() {
            Task::perform(async move { tx.send(cmd).await.is_ok() }, |_| Message::Noop)
        } else {
            Task::none()
        }
    }

    fn view(&self) -> Element<'_, Message> {
        let battery_str = match self.battery {
            Some(level) => {
                // Bucket into a quick visual indicator + percentage.
                let bar = match level {
                    91..=100 => "▮▮▮▮▮",
                    71..=90 => "▮▮▮▮▯",
                    51..=70 => "▮▮▮▯▯",
                    31..=50 => "▮▮▯▯▯",
                    11..=30 => "▮▯▯▯▯",
                    _ => "▯▯▯▯▯",
                };
                format!("{bar}  {level}%")
            }
            None => "(no battery info)".into(),
        };
        let header = container(
            column![
                text("myo-mouse calibration").size(28),
                text(format!("status: {}", self.status)).size(14),
                text(format!("battery: {battery_str}")).size(14),
                text(format!("last pose: {}", self.last_pose)).size(14),
            ]
            .spacing(4),
        )
        .padding(12);

        let mode_label = container(
            text(format!("MODE: {}", self.mode.as_str().to_uppercase()))
                .size(20)
                .color(if self.mode == OperatingMode::Mouse {
                    Color::from_rgb(0.5, 0.9, 0.5)
                } else {
                    Color::from_rgb(0.9, 0.6, 0.4)
                }),
        )
        .padding(8);

        let mode_buttons = row![
            button(text("Disabled (kill switch)"))
                .on_press(Message::SetMode(OperatingMode::Disabled)),
            button(text("Mouse mode")).on_press(Message::SetMode(OperatingMode::Mouse)),
        ]
        .spacing(8);

        let telemetry = match &self.last_imu {
            Some(i) => format!(
                "gyro [{:>6.1}, {:>6.1}, {:>6.1}] deg/s   |   cursor Δ ({:>3}, {:>3}) px   |   {}   |   {}",
                i.gyroscope[0],
                i.gyroscope[1],
                i.gyroscope[2],
                i.dx,
                i.dy,
                if i.mouse_active { "ACTIVE" } else { "inactive" },
                if i.engaged { "ENGAGED" } else { "idle" },
            ),
            None => "(waiting for IMU frames)".into(),
        };

        // The primary tunable. Most users only need this slider.
        let primary_slider = labeled_slider(
            "sensitivity",
            self.imu.sensitivity,
            0.005..=1.0,
            0.005,
            Message::Sensitivity,
        );

        let advanced_button = button(text(if self.show_advanced {
            "▾ hide advanced"
        } else {
            "▸ show advanced (deadzone / curve / 1€ filter / axis remap)"
        }))
        .on_press(Message::ToggleAdvanced);

        let advanced_block: Element<_> = if self.show_advanced {
            let mode_picker = row![
                text("pointing:").width(Length::Fixed(160.0)),
                pick_list(
                    vec![PointingMode::Gyro, PointingMode::Quaternion],
                    Some(self.imu.pointing_mode),
                    Message::PointingMode,
                )
            ]
            .spacing(8);

            column![
                mode_picker,
                labeled_slider(
                    "deadzone (deg/s)",
                    self.imu.deadzone_deg_s,
                    0.0..=50.0,
                    0.5,
                    Message::Deadzone,
                ),
                labeled_slider(
                    "curve exponent",
                    self.imu.curve_exponent,
                    0.8..=2.5,
                    0.05,
                    Message::CurveExponent,
                ),
                labeled_slider(
                    "1€ min_cutoff",
                    self.imu.one_euro_min_cutoff,
                    0.1..=10.0,
                    0.1,
                    Message::OneEuroMinCutoff,
                ),
                labeled_slider(
                    "1€ beta",
                    self.imu.one_euro_beta,
                    0.0..=0.5,
                    0.005,
                    Message::OneEuroBeta,
                ),
                labeled_slider(
                    "max Δpx / frame",
                    self.imu.max_delta as f32,
                    5.0..=200.0,
                    1.0,
                    Message::MaxDelta,
                ),
            ]
            .spacing(8)
            .into()
        } else {
            Space::new().height(Length::Fixed(0.0)).into()
        };

        let imu_sliders = column![primary_slider, advanced_button, advanced_block].spacing(8);

        let gyro_axis_row: Element<_> = if self.show_advanced {
            let axes = vec![GyroAxis::X, GyroAxis::Y, GyroAxis::Z];
            column![
                text("gyro axis remap (gyro mode only)").size(16),
                row![
                    text("cursor X ←").width(Length::Fixed(120.0)),
                    pick_list(axes.clone(), Some(self.imu.gyro_x_axis), Message::GyroXAxis),
                    checkbox(self.imu.gyro_invert_x)
                        .label("invert")
                        .on_toggle(Message::ToggleInvertX),
                ]
                .spacing(8)
                .align_y(iced::Alignment::Center),
                row![
                    text("cursor Y ←").width(Length::Fixed(120.0)),
                    pick_list(axes, Some(self.imu.gyro_y_axis), Message::GyroYAxis),
                    checkbox(self.imu.gyro_invert_y)
                        .label("invert")
                        .on_toggle(Message::ToggleInvertY),
                ]
                .spacing(8)
                .align_y(iced::Alignment::Center),
            ]
            .spacing(4)
            .into()
        } else {
            Space::new().height(Length::Fixed(0.0)).into()
        };

        let mut custom_rows =
            column![text("custom pose bindings (hex → action)").size(16)].spacing(4);
        for (i, b) in self.bindings.custom.iter().enumerate() {
            custom_rows = custom_rows.push(
                row![
                    text(format!("{:#06x}", b.raw_hex)).width(Length::Fixed(80.0)),
                    text(b.name.clone()).width(Length::Fixed(160.0)),
                    pick_list(pose_action_options(), Some(b.action), move |a| {
                        Message::CustomActionChange(i, a)
                    }),
                    button(text("✕")).on_press(Message::CustomRemove(i)),
                ]
                .spacing(8)
                .align_y(iced::Alignment::Center),
            );
        }
        custom_rows = custom_rows.push(
            row![
                text_input("0x0400", &self.new_hex)
                    .id(NEW_HEX_ID.clone())
                    .on_input(Message::CustomHexEdit)
                    .on_submit(Message::CustomAdd)
                    .width(Length::Fixed(90.0)),
                text_input("name (optional)", &self.new_name)
                    .id(NEW_NAME_ID.clone())
                    .on_input(Message::CustomNameEdit)
                    .on_submit(Message::CustomAdd)
                    .width(Length::Fixed(200.0)),
                pick_list(
                    pose_action_options(),
                    Some(self.new_action),
                    Message::CustomActionPick
                ),
                button(text("add")).on_press(Message::CustomAdd),
                button(text(match self.last_pose_hex {
                    Some(h) => format!("use seen ({:#06x})", h),
                    None => "use seen (—)".to_string(),
                }))
                .on_press_maybe(self.last_pose_hex.map(|_| Message::UseLastPoseHex)),
            ]
            .spacing(8)
            .align_y(iced::Alignment::Center),
        );

        // Sanity check: if engagement is required but no binding is set to
        // EngagePointer, the cursor will never move. Surface this loudly.
        let no_engage_binding = self.engagement_required
            && !std::iter::once(self.bindings.fist)
                .chain(std::iter::once(self.bindings.fingers_spread))
                .chain(std::iter::once(self.bindings.wave_in))
                .chain(std::iter::once(self.bindings.wave_out))
                .chain(self.bindings.custom.iter().map(|c| c.action))
                .any(|a| matches!(a, PoseAction::EngagePointer));
        let engagement_warning: Element<_> = if no_engage_binding {
            container(
                text(
                    "⚠  engagement is required but no pose is bound to EngagePointer — cursor will not move. Bind one of the four named poses or a custom hex to EngagePointer."
                )
                .style(|_: &Theme| iced::widget::text::Style {
                    color: Some(Color::from_rgb(0.95, 0.55, 0.25)),
                }),
            )
            .padding(8)
            .into()
        } else {
            Space::new().height(Length::Fixed(0.0)).into()
        };

        let bindings = column![
            text("pose bindings").size(18),
            binding_row("fist", self.bindings.fist, Message::BindFist),
            binding_row(
                "fingers spread",
                self.bindings.fingers_spread,
                Message::BindFingersSpread
            ),
            binding_row("wave in", self.bindings.wave_in, Message::BindWaveIn),
            binding_row("wave out", self.bindings.wave_out, Message::BindWaveOut),
            row![
                text("safety double-tap → disabled").width(Length::Fixed(280.0)),
                button(text(if self.safety_double_tap_disable {
                    "ON"
                } else {
                    "OFF"
                }))
                .on_press(Message::ToggleSafetyDoubleTap(
                    !self.safety_double_tap_disable
                ))
            ]
            .spacing(8)
            .align_y(iced::Alignment::Center),
            row![
                text("engagement required (typing-safe)").width(Length::Fixed(280.0)),
                button(text(if self.engagement_required {
                    "ON"
                } else {
                    "OFF"
                }))
                .on_press(Message::ToggleEngagementRequired(!self.engagement_required))
            ]
            .spacing(8)
            .align_y(iced::Alignment::Center),
            Space::new().height(Length::Fixed(8.0)),
            custom_rows,
        ]
        .spacing(6);

        let buttons = row![
            button(text("recenter")).on_press(Message::Recenter),
            button(text("save config")).on_press(Message::SaveConfig),
            button(text("reset to defaults")).on_press(Message::ResetDefaults),
            button(text("vibrate short")).on_press(Message::VibrateShort),
            button(text("vibrate medium")).on_press(Message::VibrateMedium),
        ]
        .spacing(8);

        let shortcuts_help = text(
            "keys:  Tab/Shift+Tab cycle text inputs · Enter submits · Ctrl+M Mouse · Ctrl+D Disabled · Ctrl+R recenter · Ctrl+S save · Ctrl+V vibrate · Ctrl+E toggle engagement · Ctrl+P pointing mode · Ctrl+A toggle advanced · Ctrl+0 reset defaults",
        )
        .size(11);

        let body = column![
            header,
            container(column![mode_label, mode_buttons].spacing(8)).padding(12),
            container(text(telemetry).size(13)).padding(8),
            engagement_warning,
            container(imu_sliders).padding(12),
            container(gyro_axis_row).padding(12),
            container(bindings).padding(12),
            container(buttons).padding(12),
            Space::new().height(Length::Fixed(8.0)),
            container(shortcuts_help).padding(8),
            container(text(format!("socket: {}", self.socket_path.display())).size(11)).padding(8),
        ]
        .spacing(0);

        scrollable(container(body).padding(0)).into()
    }

    fn subscription(&self) -> Subscription<Message> {
        // iced 0.14's `Subscription::run_with` requires a function pointer
        // (not a closure that captures), so we hand the socket path through
        // a `SocketPathKey` and use the free `ipc_stream` fn as the builder.
        // The return type is boxed so the fn signature matches as a regular
        // function pointer rather than a unique `impl Stream` per call.
        let ipc = Subscription::run_with(SocketPathKey(self.socket_path.clone()), ipc_stream);

        // Tab cycles between text inputs; Shift+Tab reverses. Ctrl+letter
        // shortcuts mirror the TUI key map. iced 0.14 replaced the per-key
        // helper with `keyboard::listen() -> Subscription<keyboard::Event>`,
        // so we filter_map down to our Messages.
        let keys = keyboard::listen().filter_map(|event| match event {
            keyboard::Event::KeyPressed { key, modifiers, .. } => match (key.as_ref(), modifiers) {
                (Key::Named(Named::Tab), m) if m.shift() => Some(Message::FocusPrevious),
                (Key::Named(Named::Tab), _) => Some(Message::FocusNext),
                (Key::Character(c), m) if m.control() => match c {
                    "m" => Some(Message::SetMode(OperatingMode::Mouse)),
                    "d" => Some(Message::SetMode(OperatingMode::Disabled)),
                    "r" => Some(Message::Recenter),
                    "s" => Some(Message::SaveConfig),
                    "v" => Some(Message::VibrateShort),
                    "e" => Some(Message::CycleEngagement),
                    "p" => Some(Message::CyclePointingMode),
                    "a" => Some(Message::ToggleAdvanced),
                    "0" => Some(Message::ResetDefaults),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        });

        Subscription::batch([ipc, keys])
    }
}

/// Hashable key for the IPC subscription so iced de-duplicates by socket path.
#[derive(Hash)]
struct SocketPathKey(PathBuf);

/// Reconnecting IPC stream. Sends Message::IpcReady on connection, fans
/// out Message::Telemetry per frame, sends Message::IpcDropped on
/// disconnect, then retries.
fn ipc_stream(key: &SocketPathKey) -> BoxStream<'static, Message> {
    use iced::futures::StreamExt as _;
    let path = key.0.clone();
    let s = stream::channel(
        64,
        move |mut output: iced::futures::channel::mpsc::Sender<Message>| async move {
            loop {
                match UnixStream::connect(&path).await {
                    Ok(stream) => {
                        let (cmd_tx, cmd_rx) = mpsc::channel::<Command>(32);
                        let _ = output.send(Message::IpcReady(cmd_tx)).await;
                        run_ipc_pump(stream, &mut output, cmd_rx).await;
                        let _ = output.send(Message::IpcDropped).await;
                    }
                    Err(_) => {
                        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                    }
                }
            }
        },
    );
    s.boxed()
}

async fn run_ipc_pump(
    stream: UnixStream,
    output: &mut iced::futures::channel::mpsc::Sender<Message>,
    mut cmd_rx: mpsc::Receiver<Command>,
) {
    let (read_half, write_half) = stream.into_split();
    let mut reader = read_half.compat();
    let mut writer = write_half.compat_write();

    loop {
        tokio::select! {
            t = ipc::read_telemetry(&mut reader) => {
                match t {
                    Ok(t) => {
                        if output.send(Message::Telemetry(t)).await.is_err() {
                            return;
                        }
                    }
                    Err(_) => return,
                }
            }
            cmd = cmd_rx.recv() => {
                match cmd {
                    Some(c) => {
                        let msg = ipc::build_command(&c);
                        if ipc::write_message(&mut writer, msg).await.is_err() {
                            return;
                        }
                    }
                    None => return,
                }
            }
        }
    }
}

fn labeled_slider<'a>(
    label: &'a str,
    value: f32,
    range: std::ops::RangeInclusive<f32>,
    step: f32,
    on_change: impl Fn(f32) -> Message + 'a,
) -> Element<'a, Message> {
    row![
        text(label).width(Length::Fixed(160.0)),
        slider(range, value, on_change).step(step),
        text(format!("{value:.3}"))
            .width(Length::Fixed(80.0))
            .size(13),
    ]
    .spacing(8)
    .align_y(iced::Alignment::Center)
    .into()
}

fn binding_row<'a>(
    label: &'a str,
    value: PoseAction,
    on_change: impl Fn(PoseAction) -> Message + 'a,
) -> Element<'a, Message> {
    row![
        text(label).width(Length::Fixed(160.0)),
        pick_list(pose_action_options(), Some(value), on_change),
    ]
    .spacing(8)
    .align_y(iced::Alignment::Center)
    .into()
}

fn pose_action_options() -> Vec<PoseAction> {
    vec![
        PoseAction::None,
        PoseAction::LeftClick,
        PoseAction::RightClick,
        PoseAction::MiddleClick,
        PoseAction::LeftButtonHold,
        PoseAction::ScrollUp,
        PoseAction::ScrollDown,
        PoseAction::Recenter,
        PoseAction::EngagePointer,
    ]
}

/// Parse hex strings like "0x0400", "0400", "1024" into a u16. Accepts plain
/// decimals so users can paste any reasonable representation.
fn parse_hex_u16(s: &str) -> Option<u16> {
    let trimmed = s.trim();
    if let Some(stripped) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        u16::from_str_radix(stripped, 16).ok()
    } else if trimmed.chars().all(|c| c.is_ascii_hexdigit()) && trimmed.len() <= 4 {
        u16::from_str_radix(trimmed, 16).ok()
    } else {
        trimmed.parse().ok()
    }
}
