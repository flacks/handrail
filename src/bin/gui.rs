/// handrail-gui: iced calibration GUI for the handrail daemon.
///
/// Connects to the daemon's Unix capnp socket, streams telemetry, and gives
/// the user explicit control over the daemon's `OperatingMode`. The mouse
/// is **disabled by default** — you must click the "Mouse" button up top to
/// start driving the cursor.
use handrail::{config, ipc};

#[path = "gui/scenario_lab.rs"]
mod scenario_lab;

use iced::widget::{
    Space, button, canvas, checkbox, column, container, pick_list, progress_bar, row, scrollable,
    slider, text, text_input,
};
use iced::{
    Color, Element, Length, Point, Rectangle, Renderer, Subscription, Task, Theme,
    futures::{SinkExt, stream::BoxStream},
    keyboard::{self, Key, key::Named},
    mouse, stream,
    widget::{
        Id as WidgetId,
        canvas::{Frame, Geometry, Path, Stroke},
        operation::{focus_next, focus_previous},
    },
};
use std::collections::VecDeque;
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
use scenario_lab::{ImuScenarioSample, ScenarioCard, typing_nearby_card};

pub fn main() -> iced::Result {
    fn dark_theme(_: &App) -> Theme {
        Theme::Dark
    }
    iced::application(App::new, App::update, App::view)
        .title("handrail calibration")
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

    // Calibration wizard.
    StartCalibration,
    CancelCalibration,
    RestartCalibration,
    /// Clear quadrants + trail so the user can retry the motion test
    /// (e.g. after toggling an invert flag during stage 3).
    ResetMotionQuadrants,
    /// Manually advance the wizard to the next stage. Used at the end
    /// of the Motion stage which no longer auto-advances.
    AdvanceCalibration,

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
    devices: Vec<handrail::spatial::DeviceStatus>,
    last_interaction: String,
    last_raw_telemetry: String,
    cmd_tx: Option<mpsc::Sender<Command>>,
    /// Draft fields for "add custom pose" — hex like "0x0400", a name, action.
    new_hex: String,
    new_name: String,
    new_action: PoseAction,
    /// Active calibration wizard state. `None` means the regular settings
    /// view is shown; `Some` swaps in the calibration UI.
    calibration: Option<CalibrationStage>,
    /// Recent (dx, dy) cursor-delta samples used by the motion-test
    /// canvas. Capped to ~5 seconds @ 25 Hz so the trail is short enough
    /// to render cheaply.
    motion_trail: VecDeque<(f32, f32)>,
    scenario_samples: VecDeque<ImuScenarioSample>,
    scenario_cards: Vec<ScenarioCard>,
}

/// Stages of the calibration wizard. Each one accumulates frames toward
/// its completion threshold; the threshold is exposed via `progress()`.
#[derive(Debug, Clone)]
enum CalibrationStage {
    /// Hold the arm still while the daemon converges on a gyro-bias
    /// estimate. Auto-advances after `REST_FRAMES` consecutive at_rest
    /// frames are observed.
    Rest { frames: u32 },
    /// Make the engagement pose. Auto-advances after `ENGAGE_FRAMES`
    /// consecutive engaged frames.
    Engage { frames: u32 },
    /// Move the cursor through all four quadrants. Auto-advances when
    /// every quadrant has seen at least one sample (or the user clicks
    /// Done — useful if any axis is inverted and they want to reset).
    Motion { quadrants: [bool; 4] },
    /// Calibration finished — summary with re-run / accept buttons.
    Done,
}

const REST_FRAMES: u32 = 50; // ~2 s at 25 Hz telemetry
/// Sustained engagement hold required to advance — 3 s at 25 Hz. Long
/// enough that it's an *intentional* hold, short enough that it doesn't
/// feel like a test of endurance.
const ENGAGE_FRAMES: u32 = 75;
const MOTION_TRAIL_LEN: usize = 120;
const MOTION_QUADRANT_THRESHOLD: f32 = 3.0; // px/frame

impl CalibrationStage {
    fn label(&self) -> &'static str {
        match self {
            CalibrationStage::Rest { .. } => "1 / 4  ·  rest",
            CalibrationStage::Engage { .. } => "2 / 4  ·  engagement",
            CalibrationStage::Motion { .. } => "3 / 4  ·  motion",
            CalibrationStage::Done => "4 / 4  ·  done",
        }
    }

    fn progress(&self) -> f32 {
        match self {
            CalibrationStage::Rest { frames } => (*frames as f32 / REST_FRAMES as f32).min(1.0),
            CalibrationStage::Engage { frames } => (*frames as f32 / ENGAGE_FRAMES as f32).min(1.0),
            CalibrationStage::Motion { quadrants } => {
                quadrants.iter().filter(|q| **q).count() as f32 / 4.0
            }
            CalibrationStage::Done => 1.0,
        }
    }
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
            devices: Vec::new(),
            last_interaction: "-".into(),
            last_raw_telemetry: "-".into(),
            cmd_tx: None,
            new_hex: "0x0400".into(),
            new_name: String::new(),
            new_action: PoseAction::None,
            calibration: None,
            motion_trail: VecDeque::with_capacity(MOTION_TRAIL_LEN),
            scenario_samples: VecDeque::with_capacity(MOTION_TRAIL_LEN),
            scenario_cards: scenario_lab::default_scenarios(),
        };
        (app, Task::none())
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Telemetry(t) => {
                match t {
                    Telemetry::Imu(i) => {
                        // Advance calibration stage based on this frame.
                        if let Some(stage) = self.calibration.as_mut() {
                            advance_calibration(stage, &i, &mut self.motion_trail);
                        }
                        if self.scenario_samples.len() == MOTION_TRAIL_LEN {
                            self.scenario_samples.pop_front();
                        }
                        self.scenario_samples.push_back(ImuScenarioSample::from(&i));
                        if let Some(card) = self
                            .scenario_cards
                            .iter_mut()
                            .find(|card| card.title == "Typing nearby")
                        {
                            *card = typing_nearby_card(&self.scenario_samples);
                        }
                        self.last_imu = Some(i);
                    }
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
                    Telemetry::DaemonStatus(status) => {
                        self.devices = status.devices;
                    }
                    Telemetry::Interaction(event) => {
                        self.last_interaction = format!(
                            "{} from {} ({:.0}%): {} dx={} dy={}",
                            event.kind.as_str(),
                            event.source.as_str(),
                            event.confidence * 100.0,
                            event.label,
                            event.dx,
                            event.dy
                        );
                    }
                    Telemetry::RawTelemetry(handrail::spatial::RawTelemetry::LeapFrame(frame)) => {
                        self.last_raw_telemetry = format!(
                            "frame {} {}x{} bytes={} mean={:.1} max={}",
                            frame.frame,
                            frame.width,
                            frame.height,
                            frame.bytes_used,
                            frame.mean_luma,
                            frame.max_luma
                        );
                    }
                    Telemetry::RawTelemetry(handrail::spatial::RawTelemetry::LeapPrimitives(
                        primitive,
                    )) => {
                        self.last_raw_telemetry = if primitive.presence {
                            format!(
                                "Leap hand {:.0}% centroid=({:.2}, {:.2}) signal={} mean={:.1} max={}",
                                primitive.confidence * 100.0,
                                primitive.centroid_x,
                                primitive.centroid_y,
                                primitive.signal_pixels,
                                primitive.mean_luma,
                                primitive.max_luma,
                            )
                        } else {
                            format!(
                                "Leap no hand signal={} mean={:.1} max={}",
                                primitive.signal_pixels, primitive.mean_luma, primitive.max_luma,
                            )
                        };
                    }
                    Telemetry::RawTelemetry(handrail::spatial::RawTelemetry::Myo { label }) => {
                        self.last_raw_telemetry = label;
                    }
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

            Message::StartCalibration => {
                self.calibration = Some(CalibrationStage::Rest { frames: 0 });
                self.motion_trail.clear();
                // Drop into Disabled mode so cursor doesn't fly during
                // calibration; the IMU pipeline still runs and converges.
                self.mode = OperatingMode::Disabled;
                Task::batch([self.send(Command::SetMode(OperatingMode::Disabled))])
            }
            Message::CancelCalibration => {
                self.calibration = None;
                Task::none()
            }
            Message::RestartCalibration => {
                self.calibration = Some(CalibrationStage::Rest { frames: 0 });
                self.motion_trail.clear();
                Task::none()
            }
            Message::ResetMotionQuadrants => {
                if let Some(CalibrationStage::Motion { quadrants }) = self.calibration.as_mut() {
                    *quadrants = [false; 4];
                }
                self.motion_trail.clear();
                Task::none()
            }
            Message::AdvanceCalibration => {
                self.calibration = match self.calibration.take() {
                    Some(CalibrationStage::Rest { .. }) => {
                        Some(CalibrationStage::Engage { frames: 0 })
                    }
                    Some(CalibrationStage::Engage { .. }) => Some(CalibrationStage::Motion {
                        quadrants: [false; 4],
                    }),
                    Some(CalibrationStage::Motion { .. }) => {
                        // Motion → Done: persist the (possibly tweaked)
                        // axis/invert config to disk so the user's
                        // calibration outcome survives daemon restart.
                        let save = self.send(Command::SaveConfig { path: None });
                        let next = Some(CalibrationStage::Done);
                        self.calibration = next;
                        return save;
                    }
                    other => other,
                };
                Task::none()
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
        // When the calibration wizard is active, take over the whole view.
        if let Some(stage) = &self.calibration {
            return calibration_view(
                stage,
                self.last_imu.as_ref(),
                &self.last_pose,
                &self.motion_trail,
                &self.imu,
            );
        }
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
                text("handrail calibration").size(28),
                text(format!("status: {}", self.status)).size(14),
                text(format!("battery: {battery_str}")).size(14),
                text(format!("last pose: {}", self.last_pose)).size(14),
                text(format!("last interaction: {}", self.last_interaction)).size(14),
                text(format!("last raw telemetry: {}", self.last_raw_telemetry)).size(14),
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

        let device_summary = if self.devices.is_empty() {
            column![text("devices: waiting for daemon snapshot").size(14)].spacing(4)
        } else {
            self.devices
                .iter()
                .fold(column![].spacing(4), |col, device| {
                    col.push(
                        text(format!(
                            "{}: {} - {}",
                            device.kind.as_str(),
                            device.state.as_str(),
                            device.message
                        ))
                        .size(14),
                    )
                })
        };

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
            button(text("▶ calibrate")).on_press(Message::StartCalibration),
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
            container(device_summary).padding(12),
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

// ──────────────────────────── calibration ─────────────────────────────────

/// Push the IMU frame through the active calibration stage. Mutates the
/// stage in place; once a stage's auto-advance condition is met it flips
/// to the next stage. Also feeds the motion-trail buffer so the canvas
/// has data to render during the Motion stage.
fn advance_calibration(
    stage: &mut CalibrationStage,
    imu: &ImuTelemetry,
    trail: &mut VecDeque<(f32, f32)>,
) {
    match stage {
        CalibrationStage::Rest { frames } => {
            if imu.at_rest {
                *frames = frames.saturating_add(1);
            } else {
                // Reset to zero on any motion — calibration requires a
                // sustained still period, not a cumulative one.
                *frames = 0;
            }
            if *frames >= REST_FRAMES {
                *stage = CalibrationStage::Engage { frames: 0 };
            }
        }
        CalibrationStage::Engage { frames } => {
            if imu.engaged {
                *frames = frames.saturating_add(1);
            } else {
                *frames = 0;
            }
            if *frames >= ENGAGE_FRAMES {
                *stage = CalibrationStage::Motion {
                    quadrants: [false; 4],
                };
            }
        }
        CalibrationStage::Motion { quadrants } => {
            // Keep a fixed-size FIFO of recent deltas for the canvas trail.
            if trail.len() == MOTION_TRAIL_LEN {
                trail.pop_front();
            }
            trail.push_back((imu.dx as f32, imu.dy as f32));
            // Mark the quadrant whenever a sample exceeds the threshold.
            // The Motion stage no longer auto-advances — the user clicks
            // Continue once they're satisfied (and has flipped any axes
            // that were inverted along the way). This lets the wizard
            // double as a live diagnostic for the axis/invert config.
            let dx = imu.dx as f32;
            let dy = imu.dy as f32;
            if dx.abs() > MOTION_QUADRANT_THRESHOLD || dy.abs() > MOTION_QUADRANT_THRESHOLD {
                let idx = match (dx >= 0.0, dy >= 0.0) {
                    (true, true) => 0,
                    (false, true) => 1,
                    (false, false) => 2,
                    (true, false) => 3,
                };
                quadrants[idx] = true;
            }
        }
        CalibrationStage::Done => {}
    }
}

/// Canvas widget for the engagement stage: an actual filled circle that
/// pulses green while engaged and fills clockwise from the top as the
/// hold approaches the required 3 seconds. Resets visibly to zero when
/// the user releases the pose.
struct EngagementCircle {
    engaged: bool,
    /// 0.0 = empty, 1.0 = fully held for the required duration.
    fill: f32,
}

impl<Message> canvas::Program<Message, Theme, Renderer> for EngagementCircle {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry<Renderer>> {
        let mut frame = Frame::new(renderer, bounds.size());
        let center = Point::new(bounds.width / 2.0, bounds.height / 2.0);
        let outer = bounds.width.min(bounds.height) / 2.0 - 8.0;
        let inner = outer - 18.0;

        // Background disc — dim grey when idle, dim green when engaged
        // (so the user gets immediate feedback that the pose registered
        // even before the fill ring catches up).
        let bg_color = if self.engaged {
            Color::from_rgba(0.30, 0.55, 0.30, 1.0)
        } else {
            Color::from_rgba(0.30, 0.30, 0.30, 1.0)
        };
        let bg = Path::circle(center, outer);
        frame.fill(&bg, bg_color);

        // Fill ring drawn as a wedge from the top, sweeping clockwise
        // proportional to `fill`. Draw once as a polygon approximation —
        // 64 segments is plenty smooth for this size.
        if self.fill > 0.0 {
            let segments = 64;
            let total = (self.fill.clamp(0.0, 1.0) * segments as f32) as usize;
            if total > 0 {
                let wedge = Path::new(|p| {
                    p.move_to(center);
                    for i in 0..=total {
                        // Start at top (-π/2), sweep clockwise.
                        let t = -std::f32::consts::FRAC_PI_2
                            + (i as f32 / segments as f32) * std::f32::consts::TAU;
                        p.line_to(Point::new(
                            center.x + outer * t.cos(),
                            center.y + outer * t.sin(),
                        ));
                    }
                    p.line_to(center);
                });
                frame.fill(&wedge, Color::from_rgb(0.45, 0.95, 0.45));
            }
        }

        // Inner solid disc, recreating a "ring" appearance.
        let inner_disc = Path::circle(center, inner);
        let inner_color = if self.engaged {
            Color::from_rgb(0.10, 0.20, 0.10)
        } else {
            Color::from_rgb(0.16, 0.16, 0.16)
        };
        frame.fill(&inner_disc, inner_color);

        // Centred status word.
        let label = if self.engaged { "ENGAGED" } else { "idle" };
        let label_color = if self.engaged {
            Color::from_rgb(0.95, 1.0, 0.95)
        } else {
            Color::from_rgb(0.75, 0.75, 0.75)
        };
        frame.fill_text(canvas::Text {
            content: label.to_string(),
            position: center,
            color: label_color,
            size: 24.0.into(),
            align_x: iced::widget::text::Alignment::Center,
            align_y: iced::alignment::Vertical::Center,
            ..Default::default()
        });

        vec![frame.into_geometry()]
    }
}

/// Canvas widget that renders the motion-test stage: a center cross,
/// four quadrant indicators that light up as the user reaches each, and
/// a fading trail of recent cursor deltas.
struct MotionPlot {
    samples: Vec<(f32, f32)>,
    quadrants: [bool; 4],
}

impl<Message> canvas::Program<Message, Theme, Renderer> for MotionPlot {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry<Renderer>> {
        let mut frame = Frame::new(renderer, bounds.size());
        let center = Point::new(bounds.width / 2.0, bounds.height / 2.0);
        let radius = bounds.width.min(bounds.height) / 2.0 - 12.0;

        // Quadrant fills — green when satisfied, dim grey when not.
        // Drawn first so axes overlay them.
        for (idx, &done) in self.quadrants.iter().enumerate() {
            let (x_sign, y_sign) = match idx {
                0 => (1.0, 1.0),
                1 => (-1.0, 1.0),
                2 => (-1.0, -1.0),
                3 => (1.0, -1.0),
                _ => unreachable!(),
            };
            let q = Path::new(|p| {
                p.move_to(center);
                p.line_to(Point::new(center.x + x_sign * radius, center.y));
                let arc_pts = 16;
                for i in 0..=arc_pts {
                    let t = (i as f32 / arc_pts as f32) * std::f32::consts::FRAC_PI_2;
                    let cos = t.cos();
                    let sin = t.sin();
                    p.line_to(Point::new(
                        center.x + x_sign * radius * cos,
                        center.y - y_sign * radius * sin,
                    ));
                }
                p.line_to(center);
            });
            let color = if done {
                Color::from_rgba(0.40, 0.80, 0.40, 0.30)
            } else {
                Color::from_rgba(0.30, 0.30, 0.30, 0.30)
            };
            frame.fill(&q, color);
        }

        // Crosshair axes.
        let axis_color = Color::from_rgb(0.5, 0.5, 0.5);
        let h_axis = Path::line(
            Point::new(center.x - radius, center.y),
            Point::new(center.x + radius, center.y),
        );
        let v_axis = Path::line(
            Point::new(center.x, center.y - radius),
            Point::new(center.x, center.y + radius),
        );
        frame.stroke(&h_axis, Stroke::default().with_color(axis_color));
        frame.stroke(&v_axis, Stroke::default().with_color(axis_color));

        // Motion trail — older samples fade out. We accumulate cursor
        // deltas because telemetry only sends per-frame Δ; map onto the
        // canvas by integrating from the center, capped to the radius.
        let n = self.samples.len();
        let scale = 4.0; // px-per-px-of-cursor — keeps trail visible
        let mut accum_x = 0.0;
        let mut accum_y = 0.0;
        for (i, (dx, dy)) in self.samples.iter().enumerate() {
            accum_x = (accum_x + dx * scale).clamp(-radius, radius);
            accum_y = (accum_y + dy * scale).clamp(-radius, radius);
            let alpha = 0.2 + 0.8 * (i as f32 / n.max(1) as f32);
            let dot = Path::circle(Point::new(center.x + accum_x, center.y + accum_y), 3.0);
            frame.fill(&dot, Color::from_rgba(0.4, 0.8, 1.0, alpha));
        }

        // Center marker on top.
        let center_dot = Path::circle(center, 4.0);
        frame.fill(&center_dot, Color::from_rgb(0.95, 0.95, 0.95));

        vec![frame.into_geometry()]
    }
}

/// Build the calibration view that replaces the regular settings page
/// while the wizard is active.
fn calibration_view<'a>(
    stage: &CalibrationStage,
    imu: Option<&ImuTelemetry>,
    last_pose: &str,
    motion_trail: &VecDeque<(f32, f32)>,
    imu_cfg: &ImuConfig,
) -> Element<'a, Message> {
    let header = container(
        column![
            text("calibrate handrail").size(28),
            text(stage.label()).size(16),
            progress_bar(0.0..=1.0, stage.progress()).girth(Length::Fixed(12.0)),
        ]
        .spacing(8),
    )
    .padding(16);

    let body: Element<_> = match stage {
        CalibrationStage::Rest { frames } => {
            let bias = imu.map(|i| i.bias_gyro).unwrap_or([0.0; 3]);
            let gyro_raw = imu.map(|i| i.gyroscope).unwrap_or([0.0; 3]);
            let accel_raw = imu.map(|i| i.accelerometer).unwrap_or([0.0; 3]);
            let mag = imu
                .map(|i| {
                    let g = [
                        i.gyroscope[0] - i.bias_gyro[0],
                        i.gyroscope[1] - i.bias_gyro[1],
                        i.gyroscope[2] - i.bias_gyro[2],
                    ];
                    (g[0].powi(2) + g[1].powi(2) + g[2].powi(2)).sqrt()
                })
                .unwrap_or(0.0);
            let accel_mag =
                (accel_raw[0].powi(2) + accel_raw[1].powi(2) + accel_raw[2].powi(2)).sqrt();
            // Stillness scale: empty bar at |gyro| ≥ 200 deg/s, full bar at 0.
            // Wider range than before to keep the bar legible even when
            // the band is genuinely producing big readings.
            let stillness = (1.0 - (mag / 200.0).min(1.0)).max(0.0);
            let bias_color = |v: f32| {
                if v.abs() < 0.5 {
                    Color::from_rgb(0.4, 0.85, 0.4)
                } else if v.abs() < 1.5 {
                    Color::from_rgb(0.9, 0.85, 0.4)
                } else {
                    Color::from_rgb(0.95, 0.55, 0.25)
                }
            };
            // Accel-magnitude check: at rest the band should read ~1.0 g
            // (gravity). Anything wildly off means the byte / scale parse
            // is wrong, not the gyro algorithm.
            let accel_ok = (accel_mag - 1.0).abs() < 0.25;
            let accel_label_color = if accel_ok {
                Color::from_rgb(0.4, 0.85, 0.4)
            } else {
                Color::from_rgb(0.95, 0.55, 0.25)
            };
            column![
                text("Wear the band and hold your arm completely still.").size(20),
                text(
                    "The driver is estimating gyro bias. We auto-advance once it detects ~2s of rest."
                )
                .size(13),
                Space::new().height(Length::Fixed(12.0)),
                row![
                    text("|gyro| (still)").width(Length::Fixed(150.0)),
                    progress_bar(0.0..=1.0, stillness),
                    text(format!("{mag:.1} °/s")).width(Length::Fixed(90.0)),
                ]
                .spacing(8),
                Space::new().height(Length::Fixed(8.0)),
                text("raw gyro per axis (deg/s) — should each be near zero at rest").size(13),
                row![
                    text("gx").width(Length::Fixed(40.0)),
                    text(format!("{:>8.1}", gyro_raw[0])).width(Length::Fixed(90.0)),
                    text("gy").width(Length::Fixed(40.0)),
                    text(format!("{:>8.1}", gyro_raw[1])).width(Length::Fixed(90.0)),
                    text("gz").width(Length::Fixed(40.0)),
                    text(format!("{:>8.1}", gyro_raw[2])).width(Length::Fixed(90.0)),
                ]
                .spacing(8),
                Space::new().height(Length::Fixed(8.0)),
                text("gyro bias estimate (deg/s)").size(13),
                row![
                    text("X").width(Length::Fixed(40.0)),
                    text(format!("{:>8.2}", bias[0]))
                        .style(move |_: &Theme| iced::widget::text::Style {
                            color: Some(bias_color(bias[0])),
                        })
                        .width(Length::Fixed(90.0)),
                    text("Y").width(Length::Fixed(40.0)),
                    text(format!("{:>8.2}", bias[1]))
                        .style(move |_: &Theme| iced::widget::text::Style {
                            color: Some(bias_color(bias[1])),
                        })
                        .width(Length::Fixed(90.0)),
                    text("Z").width(Length::Fixed(40.0)),
                    text(format!("{:>8.2}", bias[2]))
                        .style(move |_: &Theme| iced::widget::text::Style {
                            color: Some(bias_color(bias[2])),
                        })
                        .width(Length::Fixed(90.0)),
                ]
                .spacing(8),
                Space::new().height(Length::Fixed(8.0)),
                row![
                    text("|accel|").width(Length::Fixed(80.0)),
                    text(format!("{:.3} g", accel_mag))
                        .style(move |_: &Theme| iced::widget::text::Style {
                            color: Some(accel_label_color),
                        })
                        .width(Length::Fixed(120.0)),
                    text(if accel_ok {
                        "✓ ≈1g (gravity) — IMU parse OK"
                    } else {
                        "⚠  not ≈1g — IMU byte order / scale is wrong; report this!"
                    })
                    .size(12),
                ]
                .spacing(8),
                Space::new().height(Length::Fixed(8.0)),
                text(format!("rest frames: {} / {}", frames, REST_FRAMES)).size(12),
            ]
            .spacing(6)
            .into()
        }
        CalibrationStage::Engage { frames } => {
            let engaged = imu.map(|i| i.engaged).unwrap_or(false);
            let seconds_remaining = if engaged {
                let frames_left = ENGAGE_FRAMES.saturating_sub(*frames);
                (frames_left as f32 / 25.0).max(0.0)
            } else {
                ENGAGE_FRAMES as f32 / 25.0
            };
            let countdown_text = if engaged {
                format!("hold for {:.1}s more…", seconds_remaining)
            } else {
                format!("hold engagement pose for {:.1}s", seconds_remaining)
            };
            let plot = EngagementCircle {
                engaged,
                fill: (*frames as f32 / ENGAGE_FRAMES as f32).clamp(0.0, 1.0),
            };
            column![
                text("Make your engagement pose and hold it for 3 seconds.").size(20),
                text(
                    "Default is fingers-spread. The disc below fills clockwise as you hold; releasing the pose resets it to zero."
                )
                .size(13),
                Space::new().height(Length::Fixed(12.0)),
                container(
                    canvas(plot)
                        .width(Length::Fixed(220.0))
                        .height(Length::Fixed(220.0))
                )
                .center_x(Length::Fill)
                .padding(8),
                text(countdown_text).size(16),
                Space::new().height(Length::Fixed(4.0)),
                text(format!("last pose: {}", last_pose)).size(14),
                text(format!(
                    "engaged frames: {} / {}",
                    frames, ENGAGE_FRAMES
                ))
                .size(12),
            ]
            .spacing(6)
            .into()
        }
        CalibrationStage::Motion { quadrants } => {
            let plot = MotionPlot {
                samples: motion_trail.iter().copied().collect(),
                quadrants: *quadrants,
            };
            let n_done = quadrants.iter().filter(|q| **q).count();
            let axes = vec![GyroAxis::X, GyroAxis::Y, GyroAxis::Z];

            // Live axis-mapping controls. Toggling these pushes a fresh
            // ImuConfig to the daemon immediately, so the user sees the
            // effect on the trail in real time. They persist on the next
            // SaveConfig (which Continue triggers).
            let axis_controls = column![
                text("axis mapping (changes apply immediately)").size(14),
                row![
                    text("cursor X ←").width(Length::Fixed(110.0)),
                    pick_list(axes.clone(), Some(imu_cfg.gyro_x_axis), Message::GyroXAxis),
                    checkbox(imu_cfg.gyro_invert_x)
                        .label("invert X")
                        .on_toggle(Message::ToggleInvertX),
                ]
                .spacing(8)
                .align_y(iced::Alignment::Center),
                row![
                    text("cursor Y ←").width(Length::Fixed(110.0)),
                    pick_list(axes, Some(imu_cfg.gyro_y_axis), Message::GyroYAxis),
                    checkbox(imu_cfg.gyro_invert_y)
                        .label("invert Y")
                        .on_toggle(Message::ToggleInvertY),
                ]
                .spacing(8)
                .align_y(iced::Alignment::Center),
            ]
            .spacing(6);

            let action_row = row![
                button(text("↻ reset quadrants")).on_press(Message::ResetMotionQuadrants),
                button(text("continue →")).on_press(Message::AdvanceCalibration),
            ]
            .spacing(8);

            column![
                text("Move your arm slowly through all four quadrants.").size(20),
                text(
                    "Trace a circle. Each quadrant lights up green as the cursor reaches it. If your arm goes one way and the cursor goes the other, flip the matching invert toggle below — the change applies live. When the trail tracks your motion the way you expect, click continue."
                )
                .size(13),
                Space::new().height(Length::Fixed(8.0)),
                container(
                    canvas(plot)
                        .width(Length::Fixed(320.0))
                        .height(Length::Fixed(320.0)),
                )
                .center_x(Length::Fill)
                .padding(8),
                text(format!("quadrants reached: {} / 4", n_done)).size(14),
                Space::new().height(Length::Fixed(8.0)),
                container(axis_controls).padding(8),
                Space::new().height(Length::Fixed(4.0)),
                action_row,
            ]
            .spacing(6)
            .into()
        }
        CalibrationStage::Done => {
            let bias = imu.map(|i| i.bias_gyro).unwrap_or([0.0; 3]);
            column![
                text("Calibration complete ✓")
                    .size(28)
                    .style(|_: &Theme| iced::widget::text::Style {
                        color: Some(Color::from_rgb(0.4, 0.85, 0.4)),
                    }),
                Space::new().height(Length::Fixed(8.0)),
                text(format!(
                    "gyro bias dialled in: [{:.2}, {:.2}, {:.2}] deg/s",
                    bias[0], bias[1], bias[2]
                ))
                .size(14),
                text("engagement pose detected ✓").size(14),
                text("motion responded in all four quadrants ✓").size(14),
                Space::new().height(Length::Fixed(16.0)),
                text(
                    "You're calibrated. Click Done to return to the main view, then switch to Mouse mode and engage to drive the cursor."
                )
                .size(13),
                Space::new().height(Length::Fixed(8.0)),
                row![
                    button(text("Done")).on_press(Message::CancelCalibration),
                    button(text("Restart")).on_press(Message::RestartCalibration),
                ]
                .spacing(8),
            ]
            .spacing(6)
            .into()
        }
    };

    let cancel_row = row![
        Space::new().width(Length::Fill),
        button(text("✕ cancel calibration")).on_press(Message::CancelCalibration),
    ]
    .spacing(8);

    container(
        column![header, container(body).padding(16), cancel_row,]
            .spacing(0)
            .width(Length::Fill),
    )
    .padding(0)
    .into()
}
