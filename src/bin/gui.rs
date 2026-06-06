/// handrail-gui: iced calibration GUI for the handrail daemon.
///
/// Connects to the daemon's Unix capnp socket, streams telemetry, and gives
/// the user explicit control over the daemon's `OperatingMode`. The mouse
/// is **disabled by default** — you must click the "Mouse" button up top to
/// start driving the cursor.
use handrail::{config, ipc};

#[path = "gui/mission_control.rs"]
mod mission_control;
#[path = "gui/scenario_lab.rs"]
mod scenario_lab;

use iced::widget::image::Handle;
use iced::widget::{
    Space, button, canvas, checkbox, column, container, pick_list, progress_bar, row, slider, text,
};
use iced::{
    Color, Element, Length, Point, Rectangle, Renderer, Size, Subscription, Task, Theme,
    futures::{SinkExt, stream::BoxStream},
    keyboard::{self, Key, key::Named},
    mouse, stream,
    widget::{
        canvas::{Frame, Geometry, Path},
        operation::{focus_next, focus_previous},
    },
    window,
};
use std::collections::VecDeque;
use std::path::PathBuf;
use tokio::net::UnixStream;
use tokio::sync::mpsc;
use tokio_util::compat::{TokioAsyncReadCompatExt, TokioAsyncWriteCompatExt};

use config::{
    CustomPoseBinding, GestureConfig, GyroAxis, ImuConfig, OperatingMode, PointingMode, PoseAction,
    PoseBindings,
};
use handrail::myo_mapping::{
    MappingPrompt, MappingQuality, MappingRecommendation, MappingSample,
    recommend_mapping_with_arm_signs,
};
use handrail::spatial::{DeviceKind, DeviceState, DeviceStatus, SourceTarget};
use ipc::{Command, ImuTelemetry, StatusTelemetry, Telemetry};
use scenario_lab::{ImuScenarioSample, ScenarioCard, typing_nearby_card};

pub fn main() -> iced::Result {
    fn dark_theme(_: &App) -> Theme {
        Theme::Dark
    }
    iced::application(App::new, App::update, App::view)
        .title("Handrail Calibration")
        .window(window::Settings {
            size: Size::new(900.0, 720.0),
            min_size: Some(Size::new(360.0, 640.0)),
            ..Default::default()
        })
        .subscription(App::subscription)
        .theme(dark_theme)
        .run()
}

#[derive(Debug, Clone)]
// Mission Control ships before the advanced settings controls are re-homed,
// so retain the message/update paths for that follow-up without rendering them.
#[allow(dead_code)]
pub(crate) enum Message {
    Telemetry(Telemetry),
    IpcReady(mpsc::Sender<Command>),
    IpcDropped,

    SetMode(OperatingMode),
    ToggleSource(DeviceKind, bool),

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
    RetakeMappingPrompt,
    AdvanceMappingPrompt,
    ApplyMappingRecommendation,
    GyroGainX(f32),
    GyroGainY(f32),
    GyroSkewXFromY(f32),
    GyroSkewYFromX(f32),
    /// Manually advance the wizard to the next stage. Used at the end
    /// of the mapping lab which no longer auto-advances.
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

pub(crate) struct App {
    socket_path: PathBuf,
    mode: OperatingMode,
    imu: ImuConfig,
    bindings: PoseBindings,
    pose_hold_ms: u64,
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
    last_leap_preview: Option<handrail::spatial::LeapPreviewTelemetry>,
    last_leap_primitives: Option<handrail::spatial::LeapPrimitiveTelemetry>,
    last_leap_preview_images: Option<LeapPreviewImages>,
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

pub(crate) struct LeapPreviewImages {
    pub frame: u64,
    pub source_width: u32,
    pub source_height: u32,
    pub preview_width: u32,
    pub preview_height: u32,
    pub threshold: u8,
    pub left: Handle,
    pub right: Handle,
}

impl LeapPreviewImages {
    fn from_preview(preview: &handrail::spatial::LeapPreviewTelemetry) -> Self {
        Self {
            frame: preview.frame,
            source_width: preview.source_width,
            source_height: preview.source_height,
            preview_width: preview.preview_width,
            preview_height: preview.preview_height,
            threshold: preview.threshold,
            left: Handle::from_rgba(
                preview.preview_width,
                preview.preview_height,
                preview.left_rgba.clone(),
            ),
            right: Handle::from_rgba(
                preview.preview_width,
                preview.preview_height,
                preview.right_rgba.clone(),
            ),
        }
    }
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
    /// Capture directed gyro samples and build a suggest-only mapping
    /// recommendation after the final prompt.
    MappingLab { lab: MappingLabState },
    /// Calibration finished — summary with re-run / accept buttons.
    Done,
}

const REST_FRAMES: u32 = 50; // ~2 s at 25 Hz telemetry
/// Sustained engagement hold required to advance — 3 s at 25 Hz. Long
/// enough that it's an *intentional* hold, short enough that it doesn't
/// feel like a test of endurance.
const ENGAGE_FRAMES: u32 = 75;
const MOTION_TRAIL_LEN: usize = 120;

#[derive(Debug, Clone)]
struct MappingLabState {
    prompt_index: usize,
    samples: Vec<MappingSample>,
    recommendation: Option<MappingRecommendation>,
    arm_sign_x: f32,
    arm_sign_y: f32,
}

const MAPPING_PROMPTS: [MappingPrompt; 5] = [
    MappingPrompt::MoveRight,
    MappingPrompt::MoveLeft,
    MappingPrompt::MoveUp,
    MappingPrompt::MoveDown,
    MappingPrompt::HoldStill,
];
const MIN_MAPPING_CAPTURE_MAGNITUDE: f32 = 8.0;

impl MappingLabState {
    fn new() -> Self {
        Self {
            prompt_index: 0,
            samples: Vec::new(),
            recommendation: None,
            arm_sign_x: 1.0,
            arm_sign_y: 1.0,
        }
    }

    fn current_prompt(&self) -> MappingPrompt {
        MAPPING_PROMPTS[self.prompt_index.min(MAPPING_PROMPTS.len() - 1)]
    }

    fn record(&mut self, imu: &ImuTelemetry) {
        self.arm_sign_x = imu.arm_sign_x;
        self.arm_sign_y = imu.arm_sign_y;
        if self.recommendation.is_some() {
            return;
        }
        let gyro = [
            imu.gyroscope[0] - imu.bias_gyro[0],
            imu.gyroscope[1] - imu.bias_gyro[1],
            imu.gyroscope[2] - imu.bias_gyro[2],
        ];
        if self.current_prompt() != MappingPrompt::HoldStill
            && (!imu.engaged || imu.at_rest || gyro_magnitude(gyro) < MIN_MAPPING_CAPTURE_MAGNITUDE)
        {
            return;
        }
        self.samples.push(MappingSample {
            prompt: self.current_prompt(),
            gyro,
            at_rest: imu.at_rest,
        });
    }

    fn retake_current(&mut self) {
        let prompt = self.current_prompt();
        self.samples.retain(|sample| sample.prompt != prompt);
        self.recommendation = None;
    }

    fn has_samples_for_all_prompts(&self) -> bool {
        MAPPING_PROMPTS
            .iter()
            .all(|prompt| self.samples.iter().any(|sample| sample.prompt == *prompt))
    }

    fn has_sample_for_current_prompt(&self) -> bool {
        let prompt = self.current_prompt();
        self.samples.iter().any(|sample| sample.prompt == prompt)
    }

    fn can_finish(&self) -> bool {
        self.has_samples_for_all_prompts() && self.recommendation.is_some()
    }

    fn advance_prompt(&mut self, base: &ImuConfig) {
        if !self.has_sample_for_current_prompt() {
            self.recommendation = None;
            return;
        }
        if self.prompt_index + 1 < MAPPING_PROMPTS.len() {
            self.prompt_index += 1;
            self.recommendation = None;
        } else if self.has_samples_for_all_prompts() {
            self.recommendation = Some(recommend_mapping_with_arm_signs(
                &self.samples,
                base,
                self.arm_sign_x,
                self.arm_sign_y,
            ));
        } else {
            self.recommendation = None;
        }
    }
}

fn gyro_magnitude(gyro: [f32; 3]) -> f32 {
    (gyro[0].powi(2) + gyro[1].powi(2) + gyro[2].powi(2)).sqrt()
}

fn source_toggle_command(source: DeviceKind, enabled: bool) -> Command {
    Command::SetSourceTarget {
        source,
        target: if enabled {
            SourceTarget::Enabled
        } else {
            SourceTarget::Disabled
        },
    }
}

fn save_config_command() -> Command {
    Command::SaveConfig { path: None }
}

fn commands_with_optional_save(mut commands: Vec<Command>, autosave: bool) -> Vec<Command> {
    if autosave {
        commands.push(save_config_command());
    }
    commands
}

fn imu_config_commands(imu: ImuConfig, autosave: bool) -> Vec<Command> {
    commands_with_optional_save(vec![Command::SetImuConfig(imu)], autosave)
}

fn gesture_config_commands(gesture: GestureConfig, autosave: bool) -> Vec<Command> {
    commands_with_optional_save(vec![Command::SetGestureConfig(gesture)], autosave)
}

fn source_toggle_commands(source: DeviceKind, enabled: bool, autosave: bool) -> Vec<Command> {
    commands_with_optional_save(vec![source_toggle_command(source, enabled)], autosave)
}

fn reset_defaults_commands(imu: ImuConfig, gesture: GestureConfig, autosave: bool) -> Vec<Command> {
    commands_with_optional_save(
        vec![
            Command::SetImuConfig(imu),
            Command::SetGestureConfig(gesture),
        ],
        autosave,
    )
}

fn mode_commands(mode: OperatingMode) -> Vec<Command> {
    vec![Command::SetMode(mode)]
}

impl CalibrationStage {
    fn label(&self) -> &'static str {
        match self {
            CalibrationStage::Rest { .. } => "1 / 4  ·  Rest",
            CalibrationStage::Engage { .. } => "2 / 4  ·  Engagement",
            CalibrationStage::MappingLab { .. } => "3 / 4  ·  Mapping Lab",
            CalibrationStage::Done => "4 / 4  ·  Done",
        }
    }

    fn progress(&self) -> f32 {
        match self {
            CalibrationStage::Rest { frames } => (*frames as f32 / REST_FRAMES as f32).min(1.0),
            CalibrationStage::Engage { frames } => (*frames as f32 / ENGAGE_FRAMES as f32).min(1.0),
            CalibrationStage::MappingLab { lab } => {
                (lab.prompt_index as f32 / MAPPING_PROMPTS.len() as f32).clamp(0.0, 1.0)
            }
            CalibrationStage::Done => 1.0,
        }
    }
}

impl App {
    fn new() -> (Self, Task<Message>) {
        let default_gestures = GestureConfig::default();
        let app = Self {
            socket_path: ipc::default_socket_path(),
            mode: OperatingMode::Disabled,
            imu: ImuConfig::default(),
            bindings: default_gestures.bindings,
            pose_hold_ms: default_gestures.pose_hold_ms,
            safety_double_tap_disable: default_gestures.safety_double_tap_disable,
            engagement_required: default_gestures.engagement_required,
            show_advanced: false,
            last_pose_hex: None,
            status: "disconnected".into(),
            last_pose: "—".into(),
            last_imu: None,
            battery: None,
            devices: Vec::new(),
            last_interaction: "-".into(),
            last_raw_telemetry: "-".into(),
            last_leap_preview: None,
            last_leap_primitives: None,
            last_leap_preview_images: None,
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
                    Telemetry::ConfigSnapshot(snapshot) => {
                        self.imu = snapshot.imu;
                        self.pose_hold_ms = snapshot.gestures.pose_hold_ms;
                        self.bindings = snapshot.gestures.bindings;
                        self.safety_double_tap_disable =
                            snapshot.gestures.safety_double_tap_disable;
                        self.engagement_required = snapshot.gestures.engagement_required;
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
                        self.last_leap_primitives = Some(primitive);
                    }
                    Telemetry::RawTelemetry(handrail::spatial::RawTelemetry::LeapPreview(
                        preview,
                    )) => {
                        self.last_raw_telemetry = format!(
                            "Leap preview frame {} {}x{} threshold={}",
                            preview.frame,
                            preview.preview_width,
                            preview.preview_height,
                            preview.threshold,
                        );
                        self.last_leap_preview_images =
                            Some(LeapPreviewImages::from_preview(&preview));
                        self.last_leap_preview = Some(preview);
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
                self.send_commands(mode_commands(m))
            }
            Message::ToggleSource(source, enabled) => self.send_commands(source_toggle_commands(
                source,
                enabled,
                self.autosave_allowed(),
            )),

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
                self.clear_mapping_recommendation();
                self.push_imu_config()
            }
            Message::GyroYAxis(a) => {
                self.imu.gyro_y_axis = a;
                self.clear_mapping_recommendation();
                self.push_imu_config()
            }
            Message::ToggleInvertX(v) => {
                self.imu.gyro_invert_x = v;
                self.clear_mapping_recommendation();
                self.push_imu_config()
            }
            Message::ToggleInvertY(v) => {
                self.imu.gyro_invert_y = v;
                self.clear_mapping_recommendation();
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
            Message::SaveConfig => {
                if matches!(
                    self.calibration.as_ref(),
                    Some(CalibrationStage::MappingLab { lab }) if !lab.can_finish()
                ) {
                    Task::none()
                } else {
                    self.send(save_config_command())
                }
            }
            Message::VibrateShort => self.send(Command::Vibrate {
                strength: "short".into(),
            }),
            Message::VibrateMedium => self.send(Command::Vibrate {
                strength: "medium".into(),
            }),

            Message::ResetDefaults => {
                self.clear_mapping_recommendation();
                self.imu = ImuConfig::default();
                let gestures = GestureConfig::default();
                self.pose_hold_ms = gestures.pose_hold_ms;
                self.bindings = gestures.bindings;
                self.safety_double_tap_disable = gestures.safety_double_tap_disable;
                self.engagement_required = gestures.engagement_required;
                self.send_commands(reset_defaults_commands(
                    self.imu.clone(),
                    self.gesture_config(),
                    self.autosave_allowed(),
                ))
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
            Message::RetakeMappingPrompt => {
                if let Some(CalibrationStage::MappingLab { lab }) = self.calibration.as_mut() {
                    lab.retake_current();
                }
                self.motion_trail.clear();
                Task::none()
            }
            Message::AdvanceMappingPrompt => {
                if let Some(CalibrationStage::MappingLab { lab }) = self.calibration.as_mut() {
                    lab.advance_prompt(&self.imu);
                }
                Task::none()
            }
            Message::ApplyMappingRecommendation => {
                let recommendation = match self.calibration.as_ref() {
                    Some(CalibrationStage::MappingLab { lab }) => lab
                        .recommendation
                        .as_ref()
                        .filter(|recommendation| recommendation.quality == MappingQuality::Good)
                        .cloned(),
                    _ => None,
                };
                if let Some(recommendation) = recommendation {
                    self.imu = recommendation.config;
                    self.push_imu_config()
                } else {
                    Task::none()
                }
            }
            Message::GyroGainX(v) => {
                self.imu.gyro_gain_x = v;
                self.clear_mapping_recommendation();
                self.push_imu_config()
            }
            Message::GyroGainY(v) => {
                self.imu.gyro_gain_y = v;
                self.clear_mapping_recommendation();
                self.push_imu_config()
            }
            Message::GyroSkewXFromY(v) => {
                self.imu.gyro_skew_x_from_y = v;
                self.clear_mapping_recommendation();
                self.push_imu_config()
            }
            Message::GyroSkewYFromX(v) => {
                self.imu.gyro_skew_y_from_x = v;
                self.clear_mapping_recommendation();
                self.push_imu_config()
            }
            Message::AdvanceCalibration => {
                self.calibration = match self.calibration.take() {
                    Some(CalibrationStage::Rest { .. }) => {
                        Some(CalibrationStage::Engage { frames: 0 })
                    }
                    Some(CalibrationStage::Engage { .. }) => Some(CalibrationStage::MappingLab {
                        lab: MappingLabState::new(),
                    }),
                    Some(CalibrationStage::MappingLab { lab }) if !lab.can_finish() => {
                        Some(CalibrationStage::MappingLab { lab })
                    }
                    Some(CalibrationStage::MappingLab { .. }) => {
                        // Mapping lab → Done: persist the (possibly tweaked)
                        // axis/invert/gain/skew config to disk so the user's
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
                    PointingMode::CanvasGyro => PointingMode::CanvasGyroAutoLevel,
                    PointingMode::CanvasGyroAutoLevel => PointingMode::AirPointer,
                    PointingMode::AirPointer => PointingMode::ManualGyro,
                    PointingMode::ManualGyro => PointingMode::CanvasGyro,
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
        self.send_commands(imu_config_commands(
            self.imu.clone(),
            self.autosave_allowed(),
        ))
    }

    fn gesture_config(&self) -> GestureConfig {
        GestureConfig {
            pose_hold_ms: self.pose_hold_ms,
            require_unlock: false,
            safety_double_tap_disable: self.safety_double_tap_disable,
            engagement_required: self.engagement_required,
            bindings: self.bindings.clone(),
        }
    }

    fn clear_mapping_recommendation(&mut self) {
        if let Some(CalibrationStage::MappingLab { lab }) = self.calibration.as_mut() {
            lab.recommendation = None;
        }
    }

    fn push_gesture_config(&mut self) -> Task<Message> {
        self.send_commands(gesture_config_commands(
            self.gesture_config(),
            self.autosave_allowed(),
        ))
    }

    fn send_commands(&self, commands: Vec<Command>) -> Task<Message> {
        if let Some(tx) = self.cmd_tx.clone() {
            Task::perform(
                async move {
                    for command in commands {
                        if tx.send(command).await.is_err() {
                            return false;
                        }
                    }
                    true
                },
                |_| Message::Noop,
            )
        } else {
            Task::none()
        }
    }

    fn autosave_allowed(&self) -> bool {
        !matches!(
            self.calibration.as_ref(),
            Some(CalibrationStage::MappingLab { lab }) if !lab.can_finish()
        )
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
                &self.devices,
            );
        }

        mission_control::view(self)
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
/// to the next stage. The mapping lab records directed, bias-corrected
/// gyro samples for its current prompt.
fn advance_calibration(
    stage: &mut CalibrationStage,
    imu: &ImuTelemetry,
    _trail: &mut VecDeque<(f32, f32)>,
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
                *stage = CalibrationStage::MappingLab {
                    lab: MappingLabState::new(),
                };
            }
        }
        CalibrationStage::MappingLab { lab } => {
            lab.record(imu);
        }
        CalibrationStage::Done => {}
    }
}

fn calibration_wait_reason(
    stage: &CalibrationStage,
    imu: Option<&ImuTelemetry>,
    devices: &[DeviceStatus],
) -> Option<&'static str> {
    if matches!(stage, CalibrationStage::Done) {
        return None;
    }

    let myo = devices.iter().find(|device| device.kind == DeviceKind::Myo);
    if myo
        .map(|device| device.state == DeviceState::Disabled)
        .unwrap_or(false)
    {
        return Some("Myo is disabled");
    }
    if !matches!(
        myo.map(|device| device.state),
        Some(DeviceState::Streaming | DeviceState::Connected)
    ) {
        return Some("Waiting for Myo IMU stream");
    }

    let imu = match imu {
        Some(imu) => imu,
        None => return Some("No IMU frames yet"),
    };

    match stage {
        CalibrationStage::Rest { .. } if !imu.at_rest => Some("Hold still until rest is detected"),
        CalibrationStage::Engage { .. } if !imu.engaged => Some("Hold the engagement pose"),
        _ => None,
    }
}

fn prompt_title(prompt: MappingPrompt) -> &'static str {
    match prompt {
        MappingPrompt::MoveRight => "Move Cursor Right",
        MappingPrompt::MoveLeft => "Move Cursor Left",
        MappingPrompt::MoveUp => "Move Cursor Up",
        MappingPrompt::MoveDown => "Move Cursor Down",
        MappingPrompt::HoldStill => "Hold Still",
    }
}

fn prompt_instruction(prompt: MappingPrompt) -> &'static str {
    match prompt {
        MappingPrompt::MoveRight => "Engage, then move as if you want the cursor to travel right.",
        MappingPrompt::MoveLeft => "Engage, then move as if you want the cursor to travel left.",
        MappingPrompt::MoveUp => "Engage, then move as if you want the cursor to travel up.",
        MappingPrompt::MoveDown => "Engage, then move as if you want the cursor to travel down.",
        MappingPrompt::HoldStill => "Relax and hold still so the lab can measure drift.",
    }
}

fn quality_label(quality: MappingQuality) -> &'static str {
    match quality {
        MappingQuality::Good => "good",
        MappingQuality::WeakMovement => "movement too weak",
        MappingQuality::AmbiguousDirection => "ambiguous direction",
        MappingQuality::HighStillnessDrift => "stillness drift high",
    }
}

fn title_axis(axis: GyroAxis) -> &'static str {
    match axis {
        GyroAxis::X => "X",
        GyroAxis::Y => "Y",
        GyroAxis::Z => "Z",
    }
}

fn mapping_baseline_text(cfg: &ImuConfig) -> String {
    let gain_text = if (cfg.gyro_gain_x - 1.0).abs() < 1e-5 && (cfg.gyro_gain_y - 1.0).abs() < 1e-5
    {
        "Neutral Gain".to_string()
    } else {
        format!(
            "Gain X {:.2}, Gain Y {:.2}",
            cfg.gyro_gain_x, cfg.gyro_gain_y
        )
    };
    let skew_text = if cfg.gyro_skew_x_from_y.abs() < 1e-5 && cfg.gyro_skew_y_from_x.abs() < 1e-5 {
        "No Skew".to_string()
    } else {
        format!(
            "Skew X From Y {:+.2}, Skew Y From X {:+.2}",
            cfg.gyro_skew_x_from_y, cfg.gyro_skew_y_from_x
        )
    };

    format!(
        "Current Baseline: Cursor X Uses Gyro {}, Cursor Y Uses Gyro {}; {}; {}",
        title_axis(cfg.gyro_x_axis),
        title_axis(cfg.gyro_y_axis),
        gain_text,
        skew_text,
    )
}

fn recommendation_review_text(
    recommendation: Option<&MappingRecommendation>,
    base: &ImuConfig,
) -> String {
    let Some(recommendation) = recommendation else {
        return "Complete Every Prompt To Compare Against The Current Baseline".into();
    };
    let same_float = |left: f32, right: f32| (left - right).abs() <= 1e-5;
    if recommendation.config.pointing_mode == base.pointing_mode
        && recommendation.config.gyro_x_axis == base.gyro_x_axis
        && recommendation.config.gyro_y_axis == base.gyro_y_axis
        && recommendation.config.gyro_invert_x == base.gyro_invert_x
        && recommendation.config.gyro_invert_y == base.gyro_invert_y
        && same_float(recommendation.config.gyro_gain_x, base.gyro_gain_x)
        && same_float(recommendation.config.gyro_gain_y, base.gyro_gain_y)
        && same_float(
            recommendation.config.gyro_skew_x_from_y,
            base.gyro_skew_x_from_y,
        )
        && same_float(
            recommendation.config.gyro_skew_y_from_x,
            base.gyro_skew_y_from_x,
        )
    {
        "Captured Motion Agrees With The Current Baseline".into()
    } else {
        "Captured Motion Suggests A Different Mapping; Review Before Applying".into()
    }
}

fn metric_text<'a>(label: &'a str, value: String) -> Element<'a, Message> {
    container(column![text(label).size(11), text(value).size(13)].spacing(2))
        .padding(8)
        .width(Length::Fill)
        .into()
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

/// Build the calibration view that replaces the regular settings page
/// while the wizard is active.
fn calibration_view<'a>(
    stage: &CalibrationStage,
    imu: Option<&ImuTelemetry>,
    last_pose: &str,
    _motion_trail: &VecDeque<(f32, f32)>,
    imu_cfg: &ImuConfig,
    devices: &[DeviceStatus],
) -> Element<'a, Message> {
    let mut header_content = column![
        text("Calibrate Handrail").size(28),
        text(stage.label()).size(16),
        text("Adaptive Smoothing / 1€ Filter").size(13),
        progress_bar(0.0..=1.0, stage.progress()).girth(Length::Fixed(12.0)),
    ];
    if let Some(reason) = calibration_wait_reason(stage, imu, devices) {
        header_content = header_content.push(
            text(format!("waiting: {reason}"))
                .size(13)
                .color(Color::from_rgb(0.95, 0.72, 0.36)),
        );
    }
    let header = container(header_content.spacing(8)).padding(16);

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
                    "The driver is estimating gyro bias, gravity, and logo roll so Canvas Gyro can use a stable 2D frame."
                )
                .size(13),
                text("Calibration Targets: Logo Roll Captured · Gravity Stable · Canvas Frame Ready · Auto-Level Confidence").size(13),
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
        CalibrationStage::MappingLab { lab } => {
            let prompt = lab.current_prompt();
            let prompt_samples = lab
                .samples
                .iter()
                .filter(|sample| sample.prompt == prompt)
                .count();
            let axes = vec![GyroAxis::X, GyroAxis::Y, GyroAxis::Z];
            let recommendation = lab.recommendation.as_ref();
            let recommendation_quality = recommendation
                .map(|r| quality_label(r.quality))
                .unwrap_or("pending");
            let recommendation_text = recommendation.map(|r| r.explanation.as_str()).unwrap_or(
                "Complete every directed prompt, then review the suggested orientation mapping.",
            );
            let baseline_text = mapping_baseline_text(imu_cfg);
            let review_text = recommendation_review_text(recommendation, imu_cfg);
            let can_apply = matches!(recommendation, Some(r) if r.quality == MappingQuality::Good);
            let next_button = if lab.has_sample_for_current_prompt() {
                button(text("Next Prompt")).on_press(Message::AdvanceMappingPrompt)
            } else {
                button(text("Next Prompt"))
            };
            let apply_button = if can_apply {
                button(text("Apply Recommended Mapping"))
                    .on_press(Message::ApplyMappingRecommendation)
            } else {
                button(text("Apply Recommended Mapping"))
            };
            let keep_current_button = if lab.can_finish() {
                button(text("Keep Current Mapping")).on_press(Message::AdvanceCalibration)
            } else {
                button(text("Keep Current Mapping"))
            };
            let signal_strength = if prompt_samples == 0 {
                "waiting for movement".into()
            } else {
                format!("{prompt_samples} captured")
            };
            let direction_match = recommendation
                .map(|r| {
                    format!(
                        "cursor X uses gyro {}; cursor Y uses gyro {}",
                        r.dominant_x_axis.as_str(),
                        r.dominant_y_axis.as_str()
                    )
                })
                .unwrap_or_else(|| recommendation_quality.into());
            let cross_axis_leakage = recommendation
                .map(|r| {
                    format!(
                        "x<-y {:+.2}, y<-x {:+.2}",
                        r.config.gyro_skew_x_from_y, r.config.gyro_skew_y_from_x
                    )
                })
                .unwrap_or_else(|| {
                    format!(
                        "x<-y {:+.2}, y<-x {:+.2}",
                        imu_cfg.gyro_skew_x_from_y, imu_cfg.gyro_skew_y_from_x
                    )
                });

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

            let manual_controls = column![
                axis_controls,
                row![
                    text("gain X").width(Length::Fixed(110.0)),
                    slider(0.25..=4.0, imu_cfg.gyro_gain_x, Message::GyroGainX).step(0.05),
                    text(format!("{:.2}", imu_cfg.gyro_gain_x)).width(Length::Fixed(56.0)),
                ]
                .spacing(8)
                .align_y(iced::Alignment::Center),
                row![
                    text("gain Y").width(Length::Fixed(110.0)),
                    slider(0.25..=4.0, imu_cfg.gyro_gain_y, Message::GyroGainY).step(0.05),
                    text(format!("{:.2}", imu_cfg.gyro_gain_y)).width(Length::Fixed(56.0)),
                ]
                .spacing(8)
                .align_y(iced::Alignment::Center),
                row![
                    text("skew X from Y").width(Length::Fixed(110.0)),
                    slider(
                        -1.0..=1.0,
                        imu_cfg.gyro_skew_x_from_y,
                        Message::GyroSkewXFromY
                    )
                    .step(0.05),
                    text(format!("{:+.2}", imu_cfg.gyro_skew_x_from_y)).width(Length::Fixed(56.0)),
                ]
                .spacing(8)
                .align_y(iced::Alignment::Center),
                row![
                    text("skew Y from X").width(Length::Fixed(110.0)),
                    slider(
                        -1.0..=1.0,
                        imu_cfg.gyro_skew_y_from_x,
                        Message::GyroSkewYFromX
                    )
                    .step(0.05),
                    text(format!("{:+.2}", imu_cfg.gyro_skew_y_from_x)).width(Length::Fixed(56.0)),
                ]
                .spacing(8)
                .align_y(iced::Alignment::Center),
            ]
            .spacing(8);

            let movement_action_row = row![
                button(text("Retake Movement")).on_press(Message::RetakeMappingPrompt),
                next_button,
            ]
            .spacing(8);
            let review_action_row = row![keep_current_button, apply_button].spacing(8);

            column![
                text(prompt_title(prompt)).size(20),
                text(prompt_instruction(prompt)).size(13),
                Space::new().height(Length::Fixed(8.0)),
                text(format!(
                    "prompt {} / {} · samples this prompt: {} · total samples: {} · recommendation quality: {}",
                    lab.prompt_index + 1,
                    MAPPING_PROMPTS.len(),
                    prompt_samples,
                    lab.samples.len(),
                    recommendation_quality,
                ))
                .size(14),
                text(baseline_text).size(13),
                text(review_text).size(13),
                text(format!("recommendation: {recommendation_text}")).size(13),
                row![
                    metric_text("signal strength", signal_strength),
                    metric_text("direction match", direction_match),
                    metric_text("cross-axis leakage", cross_axis_leakage),
                ]
                .spacing(8),
                Space::new().height(Length::Fixed(8.0)),
                container(manual_controls).padding(8),
                Space::new().height(Length::Fixed(4.0)),
                movement_action_row,
                review_action_row,
            ]
            .spacing(6)
            .into()
        }
        CalibrationStage::Done => {
            let bias = imu.map(|i| i.bias_gyro).unwrap_or([0.0; 3]);
            column![
                text("Calibration Complete")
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
                text("Engagement Pose Detected").size(14),
                text("Mapping Recommendation Reviewed").size(14),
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

    let cancel_row = container(
        row![
            Space::new().width(Length::Fill),
            button(text("Cancel Calibration")).on_press(Message::CancelCalibration),
        ]
        .spacing(8),
    )
    .padding([0, 16]);

    container(
        column![header, container(body).padding(16), cancel_row,]
            .spacing(0)
            .width(Length::Fill),
    )
    .padding(0)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use handrail::spatial::{LeapPreviewTelemetry, LeapPrimitiveTelemetry, RawTelemetry};

    fn test_imu() -> ImuTelemetry {
        ImuTelemetry {
            frame: 1,
            orientation: [1.0, 0.0, 0.0, 0.0],
            gyroscope: [10.0, 25.0, -5.0],
            accelerometer: [0.0, 0.0, 1.0],
            dx: 0,
            dy: 0,
            mouse_active: false,
            pointer_active: false,
            engaged: true,
            bias_gyro: [1.0, 2.0, 3.0],
            at_rest: false,
            arm_sign_x: 1.0,
            arm_sign_y: 1.0,
            gravity: [0.0, 0.0, 0.0],
            roll_rad: 0.0,
            roll_confidence: 0.0,
            pre_filter_x: 0.0,
            pre_filter_y: 0.0,
            roll_calibrated: false,
        }
    }

    fn weak_imu() -> ImuTelemetry {
        ImuTelemetry {
            gyroscope: [1.0, 2.0, 3.0],
            bias_gyro: [0.0, 0.0, 0.0],
            at_rest: true,
            ..test_imu()
        }
    }

    fn test_recommendation() -> MappingRecommendation {
        MappingRecommendation {
            config: ImuConfig::default(),
            quality: MappingQuality::Good,
            explanation: "test recommendation".into(),
            dominant_x_axis: GyroAxis::Y,
            dominant_y_axis: GyroAxis::Z,
        }
    }

    fn complete_mapping_samples() -> Vec<MappingSample> {
        vec![
            MappingSample {
                prompt: MappingPrompt::MoveRight,
                gyro: [0.0, 10.0, 0.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveLeft,
                gyro: [0.0, -10.0, 0.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveUp,
                gyro: [0.0, 0.0, -10.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::MoveDown,
                gyro: [0.0, 0.0, 10.0],
                at_rest: false,
            },
            MappingSample {
                prompt: MappingPrompt::HoldStill,
                gyro: [0.0, 0.0, 0.0],
                at_rest: true,
            },
        ]
    }

    fn command_names(commands: &[Command]) -> Vec<&'static str> {
        commands
            .iter()
            .map(|command| match command {
                Command::SetMode(_) => "set_mode",
                Command::SetImuConfig(_) => "set_imu",
                Command::SetGestureConfig(_) => "set_gesture",
                Command::SetSourceTarget { .. } => "set_source",
                Command::SaveConfig { .. } => "save",
                Command::Recenter => "recenter",
                Command::Vibrate { .. } => "vibrate",
                Command::RequestSnapshot => "snapshot",
            })
            .collect()
    }

    #[test]
    fn gui_window_has_thin_window_minimum_size() {
        let source = include_str!("gui.rs");
        let min_size = ["min_size: Some(", "Size::new(360.0, 640.0))"].concat();

        assert!(source.contains(&min_size));
    }

    #[test]
    fn imu_updates_autosave_after_live_config_update() {
        let commands = imu_config_commands(ImuConfig::default(), true);

        assert_eq!(command_names(&commands), vec!["set_imu", "save"]);
    }

    #[test]
    fn gesture_updates_autosave_after_live_config_update() {
        let commands = gesture_config_commands(GestureConfig::default(), true);

        assert_eq!(command_names(&commands), vec!["set_gesture", "save"]);
    }

    #[test]
    fn mode_updates_do_not_autosave_startup_mode() {
        let commands = mode_commands(OperatingMode::Mouse);

        assert_eq!(command_names(&commands), vec!["set_mode"]);
    }

    #[test]
    fn incomplete_mapping_lab_blocks_autosave() {
        let (mut app, _) = App::new();
        app.calibration = Some(CalibrationStage::MappingLab {
            lab: MappingLabState::new(),
        });

        assert!(!app.autosave_allowed());
    }

    #[test]
    fn source_toggle_autosaves_when_allowed() {
        let commands = source_toggle_commands(DeviceKind::Leap, false, true);

        assert_eq!(command_names(&commands), vec!["set_source", "save"]);
    }

    #[test]
    fn source_toggle_omits_autosave_during_incomplete_mapping_lab() {
        let commands = source_toggle_commands(DeviceKind::Leap, false, false);

        assert_eq!(command_names(&commands), vec!["set_source"]);
    }

    #[test]
    fn reset_defaults_autosaves_when_allowed() {
        let commands =
            reset_defaults_commands(ImuConfig::default(), GestureConfig::default(), true);

        assert_eq!(
            command_names(&commands),
            vec!["set_imu", "set_gesture", "save"]
        );
    }

    #[test]
    fn reset_defaults_omits_autosave_during_incomplete_mapping_lab() {
        let commands =
            reset_defaults_commands(ImuConfig::default(), GestureConfig::default(), false);

        assert_eq!(command_names(&commands), vec!["set_imu", "set_gesture"]);
    }

    #[test]
    fn calibration_copy_uses_title_case_and_symbol_requirements() {
        let source = include_str!("gui.rs");
        let old_continue = ["continue", " ->"].concat();
        let old_cancel = ["x ", "cancel calibration"].concat();
        let old_filter = ["1 Euro", " filter"].concat();
        let new_filter = ["1€", " Filter"].concat();
        let cancel = ["Cancel", " Calibration"].concat();

        assert!(!source.contains(&old_continue));
        assert!(!source.contains(&old_cancel));
        assert!(!source.contains(&old_filter));
        assert!(source.contains(&new_filter));
        assert!(source.contains(&cancel));
    }

    #[test]
    fn calibration_copy_mentions_roll_capture_and_canvas_frame() {
        let source = include_str!("gui.rs");

        for expected in [
            "Logo Roll Captured",
            "Gravity Stable",
            "Canvas Frame Ready",
            "Auto-Level Confidence",
        ] {
            assert!(source.contains(expected), "missing {expected}");
        }
    }

    #[test]
    fn calibration_rest_stage_mentions_roll_capture_and_canvas_frame() {
        let source = include_str!("gui.rs");
        let body_start = source
            .find("let body: Element<_> = match stage {")
            .expect("calibration view body should exist");
        let start = source[body_start..]
            .find("CalibrationStage::Rest { frames } =>")
            .map(|offset| body_start + offset)
            .expect("rest calibration stage should exist");
        let end = source[start..]
            .find("CalibrationStage::Engage { frames } =>")
            .map(|offset| start + offset)
            .expect("engagement stage should follow rest stage");
        let slice = &source[start..end];

        for expected in [
            "Logo Roll Captured",
            "Gravity Stable",
            "Canvas Frame Ready",
            "Auto-Level Confidence",
        ] {
            assert!(slice.contains(expected), "missing {expected}");
        }
    }

    #[test]
    fn calibration_rest_stage_frames_roll_readiness_as_targets() {
        let source = include_str!("gui.rs");
        let body_start = source
            .find("let body: Element<_> = match stage {")
            .expect("calibration view body should exist");
        let rest_start = source[body_start..]
            .find("CalibrationStage::Rest { frames } =>")
            .map(|offset| body_start + offset)
            .expect("rest calibration stage should exist");
        let rest_end = source[rest_start..]
            .find("CalibrationStage::Engage { frames } =>")
            .map(|offset| rest_start + offset)
            .expect("engagement stage should follow rest stage");
        let slice = &source[rest_start..rest_end];

        assert!(slice.contains("Calibration Targets:"));
    }

    #[test]
    fn mapping_lab_view_contains_directed_prompt_copy() {
        let source = include_str!("gui.rs");
        let move_cursor_right = ["Move Cursor", "Right"].join(" ");
        let apply_recommended_mapping = ["Apply Recommended", "Mapping"].join(" ");
        let retake_movement = ["Retake", "Movement"].join(" ");
        let signal_strength = ["signal", "strength"].join(" ");
        let cross_axis_leakage = ["cross-axis", "leakage"].join(" ");
        let cursor_x_uses_gyro = ["cursor X uses", "gyro"].join(" ");
        let keep_current_mapping = ["Keep Current", "Mapping"].join(" ");

        assert!(source.contains(&move_cursor_right));
        assert!(source.contains(&apply_recommended_mapping));
        assert!(source.contains(&retake_movement));
        assert!(source.contains(&signal_strength));
        assert!(source.contains(&cross_axis_leakage));
        assert!(source.contains(&cursor_x_uses_gyro));
        assert!(source.contains(&keep_current_mapping));
    }

    #[test]
    fn mapping_lab_copy_explains_default_gyro_yz_baseline() {
        let baseline = mapping_baseline_text(&ImuConfig::default());

        assert!(baseline.contains("Cursor X Uses Gyro Y"));
        assert!(baseline.contains("Cursor Y Uses Gyro Z"));
        assert!(baseline.contains("Neutral Gain"));
        assert!(baseline.contains("No Skew"));
    }

    #[test]
    fn recommendation_review_detects_invert_difference_from_baseline() {
        let base = ImuConfig::default();
        let mut recommendation = test_recommendation();
        recommendation.config.gyro_invert_x = !base.gyro_invert_x;

        let review = recommendation_review_text(Some(&recommendation), &base);

        assert_eq!(
            review,
            "Captured Motion Suggests A Different Mapping; Review Before Applying"
        );
    }

    #[test]
    fn recommendation_review_detects_gain_or_skew_difference_from_baseline() {
        let mut base = ImuConfig::default();
        base.gyro_gain_x = 1.25;
        base.gyro_skew_y_from_x = 0.15;
        let recommendation = test_recommendation();

        let review = recommendation_review_text(Some(&recommendation), &base);

        assert_eq!(
            review,
            "Captured Motion Suggests A Different Mapping; Review Before Applying"
        );
    }

    #[test]
    fn recommendation_review_detects_pointing_mode_difference_from_baseline() {
        let mut base = ImuConfig::default();
        base.pointing_mode = PointingMode::Quaternion;
        let mut recommendation = test_recommendation();
        recommendation.config.pointing_mode = PointingMode::Gyro;

        let review = recommendation_review_text(Some(&recommendation), &base);

        assert_eq!(
            review,
            "Captured Motion Suggests A Different Mapping; Review Before Applying"
        );
    }

    #[test]
    fn calibration_view_no_longer_mentions_quadrants_or_trace_circle() {
        let source = include_str!("gui.rs");
        let trace_circle = ["Trace a", "circle"].join(" ");
        let quadrants_reached = ["quadrants", "reached"].join(" ");

        assert_eq!(trace_circle.split_whitespace().count(), 3);
        assert_eq!(quadrants_reached.split_whitespace().count(), 2);
        assert!(!source.contains(&trace_circle));
        assert!(!source.contains(&quadrants_reached));
    }

    #[test]
    fn calibration_motion_stage_uses_directed_mapping_prompts() {
        let source = include_str!("gui.rs");
        let old_quadrant_copy = ["Move your arm slowly through", "all four quadrants"].concat();

        assert!(source.contains("MappingLab"));
        assert!(source.contains("MoveRight"));
        assert!(!source.contains(&old_quadrant_copy));
    }

    #[test]
    fn mapping_lab_records_bias_corrected_gyro_samples() {
        let mut lab = MappingLabState::new();
        let imu = test_imu();

        lab.record(&imu);

        assert_eq!(lab.samples.len(), 1);
        assert_eq!(lab.samples[0].gyro, [9.0, 23.0, -8.0]);
    }

    #[test]
    fn mapping_lab_does_not_advance_without_current_prompt_sample() {
        let mut lab = MappingLabState::new();

        lab.advance_prompt(&ImuConfig::default());

        assert_eq!(lab.current_prompt(), MappingPrompt::MoveRight);
        assert!(lab.recommendation.is_none());
    }

    #[test]
    fn mapping_lab_advances_after_current_prompt_sample() {
        let mut lab = MappingLabState::new();

        lab.record(&test_imu());
        lab.advance_prompt(&ImuConfig::default());

        assert_eq!(lab.current_prompt(), MappingPrompt::MoveLeft);
        assert!(lab.recommendation.is_none());
    }

    #[test]
    fn weak_movement_prompt_frame_is_ignored() {
        let mut lab = MappingLabState::new();

        lab.record(&weak_imu());

        assert!(lab.samples.is_empty());
    }

    #[test]
    fn at_rest_movement_prompt_frame_is_ignored() {
        let mut lab = MappingLabState::new();
        let imu = ImuTelemetry {
            at_rest: true,
            ..test_imu()
        };

        lab.record(&imu);

        assert!(lab.samples.is_empty());
    }

    #[test]
    fn non_engaged_movement_prompt_frame_is_ignored() {
        let mut lab = MappingLabState::new();
        let imu = ImuTelemetry {
            engaged: false,
            ..test_imu()
        };

        lab.record(&imu);

        assert!(lab.samples.is_empty());
    }

    #[test]
    fn weak_hold_still_frame_is_recorded() {
        let mut lab = MappingLabState {
            prompt_index: MAPPING_PROMPTS.len() - 1,
            samples: Vec::new(),
            recommendation: None,
            arm_sign_x: 1.0,
            arm_sign_y: 1.0,
        };

        lab.record(&weak_imu());

        assert_eq!(lab.samples.len(), 1);
        assert_eq!(lab.samples[0].prompt, MappingPrompt::HoldStill);
    }

    #[test]
    fn mapping_lab_stops_recording_after_recommendation_exists() {
        let mut lab = MappingLabState::new();
        lab.recommendation = Some(test_recommendation());

        lab.record(&test_imu());

        assert!(lab.samples.is_empty());
    }

    #[test]
    fn mapping_controls_clear_existing_mapping_recommendation() {
        for message in [
            Message::GyroXAxis(GyroAxis::X),
            Message::GyroYAxis(GyroAxis::Y),
            Message::ToggleInvertX(true),
            Message::ToggleInvertY(true),
            Message::GyroGainX(1.2),
            Message::GyroGainY(0.8),
            Message::GyroSkewXFromY(0.1),
            Message::GyroSkewYFromX(-0.1),
        ] {
            let (mut app, _) = App::new();
            app.calibration = Some(CalibrationStage::MappingLab {
                lab: MappingLabState {
                    prompt_index: MAPPING_PROMPTS.len() - 1,
                    samples: Vec::new(),
                    recommendation: Some(test_recommendation()),
                    arm_sign_x: 1.0,
                    arm_sign_y: 1.0,
                },
            });

            let _ = app.update(message);

            let Some(CalibrationStage::MappingLab { lab }) = app.calibration else {
                panic!("expected app to stay in mapping lab");
            };
            assert!(lab.recommendation.is_none());
        }
    }

    #[test]
    fn apply_mapping_recommendation_ignores_non_good_quality() {
        let (mut app, _) = App::new();
        let (tx, _rx) = mpsc::channel(1);
        app.cmd_tx = Some(tx);
        let original_imu = app.imu.clone();
        let mut recommendation = test_recommendation();
        recommendation.quality = MappingQuality::WeakMovement;
        recommendation.config.gyro_gain_x = original_imu.gyro_gain_x + 1.0;
        app.calibration = Some(CalibrationStage::MappingLab {
            lab: MappingLabState {
                prompt_index: MAPPING_PROMPTS.len() - 1,
                samples: complete_mapping_samples(),
                recommendation: Some(recommendation),
                arm_sign_x: 1.0,
                arm_sign_y: 1.0,
            },
        });

        let task = app.update(Message::ApplyMappingRecommendation);

        assert_eq!(task.units(), 0);
        assert_eq!(app.imu.gyro_gain_x, original_imu.gyro_gain_x);
    }

    #[test]
    fn reset_defaults_clears_existing_mapping_recommendation() {
        let (mut app, _) = App::new();
        app.calibration = Some(CalibrationStage::MappingLab {
            lab: MappingLabState {
                prompt_index: MAPPING_PROMPTS.len() - 1,
                samples: complete_mapping_samples(),
                recommendation: Some(test_recommendation()),
                arm_sign_x: 1.0,
                arm_sign_y: 1.0,
            },
        });

        let _ = app.update(Message::ResetDefaults);

        let Some(CalibrationStage::MappingLab { lab }) = app.calibration else {
            panic!("expected app to stay in mapping lab");
        };
        assert!(lab.recommendation.is_none());
    }

    #[test]
    fn advance_calibration_does_not_continue_without_mapping_recommendation() {
        let (mut app, _) = App::new();
        app.calibration = Some(CalibrationStage::MappingLab {
            lab: MappingLabState::new(),
        });

        let _ = app.update(Message::AdvanceCalibration);

        assert!(matches!(
            app.calibration,
            Some(CalibrationStage::MappingLab { .. })
        ));
    }

    #[test]
    fn complete_mapping_lab_can_continue_without_applying_recommendation() {
        let (mut app, _) = App::new();
        let original_imu = app.imu.clone();
        let mut recommendation = test_recommendation();
        recommendation.config.gyro_x_axis = GyroAxis::X;
        recommendation.config.gyro_y_axis = GyroAxis::Y;
        app.calibration = Some(CalibrationStage::MappingLab {
            lab: MappingLabState {
                prompt_index: MAPPING_PROMPTS.len() - 1,
                samples: complete_mapping_samples(),
                recommendation: Some(recommendation),
                arm_sign_x: 1.0,
                arm_sign_y: 1.0,
            },
        });

        let _ = app.update(Message::AdvanceCalibration);

        assert!(matches!(app.calibration, Some(CalibrationStage::Done)));
        assert_eq!(app.imu.gyro_x_axis, original_imu.gyro_x_axis);
        assert_eq!(app.imu.gyro_y_axis, original_imu.gyro_y_axis);
    }

    #[test]
    fn save_config_is_blocked_for_incomplete_mapping_lab() {
        let (mut app, _) = App::new();
        let (tx, _rx) = mpsc::channel(1);
        app.cmd_tx = Some(tx);
        app.status = "unchanged".into();
        app.calibration = Some(CalibrationStage::MappingLab {
            lab: MappingLabState::new(),
        });

        let task = app.update(Message::SaveConfig);

        assert_eq!(task.units(), 0);
        assert_eq!(app.status, "unchanged");
        assert!(matches!(
            app.calibration,
            Some(CalibrationStage::MappingLab { .. })
        ));
    }

    #[test]
    fn advancing_through_mapping_prompts_without_samples_does_not_recommend() {
        let mut lab = MappingLabState::new();

        for _ in 0..MAPPING_PROMPTS.len() {
            lab.advance_prompt(&ImuConfig::default());
        }

        assert!(lab.recommendation.is_none());
    }

    #[test]
    fn incomplete_mapping_lab_cannot_finish_with_seeded_recommendation() {
        let (mut app, _) = App::new();
        let (tx, _rx) = mpsc::channel(1);
        app.cmd_tx = Some(tx);
        app.calibration = Some(CalibrationStage::MappingLab {
            lab: MappingLabState {
                prompt_index: MAPPING_PROMPTS.len() - 1,
                samples: Vec::new(),
                recommendation: Some(test_recommendation()),
                arm_sign_x: 1.0,
                arm_sign_y: 1.0,
            },
        });

        let save_task = app.update(Message::SaveConfig);
        let continue_task = app.update(Message::AdvanceCalibration);

        assert_eq!(save_task.units(), 0);
        assert_eq!(continue_task.units(), 0);
        assert!(matches!(
            app.calibration,
            Some(CalibrationStage::MappingLab { .. })
        ));
    }

    #[test]
    fn complete_mapping_lab_samples_allow_recommendation_generation() {
        let mut lab = MappingLabState {
            prompt_index: MAPPING_PROMPTS.len() - 1,
            samples: complete_mapping_samples(),
            recommendation: None,
            arm_sign_x: 1.0,
            arm_sign_y: 1.0,
        };

        lab.advance_prompt(&ImuConfig::default());

        assert!(lab.recommendation.is_some());
    }

    #[test]
    fn mapping_lab_recommendation_uses_latest_arm_signs() {
        let mut lab = MappingLabState::new();
        let imu = ImuTelemetry {
            arm_sign_x: -1.0,
            arm_sign_y: 1.0,
            ..test_imu()
        };

        lab.record(&imu);
        lab.prompt_index = MAPPING_PROMPTS.len() - 1;
        lab.samples = complete_mapping_samples();
        lab.advance_prompt(&ImuConfig::default());

        let rec = lab.recommendation.expect("expected good recommendation");
        assert_eq!(rec.quality, MappingQuality::Good);
        assert!(rec.config.gyro_invert_x);
    }

    #[test]
    fn gui_stores_latest_leap_preview() {
        let (mut app, _) = App::new();
        let first_preview = LeapPreviewTelemetry {
            frame: 5,
            source_width: 640,
            source_height: 240,
            preview_width: 2,
            preview_height: 1,
            left_rgba: vec![1, 1, 1, 255, 2, 2, 2, 255],
            right_rgba: vec![3, 3, 3, 255, 4, 4, 4, 255],
            threshold: 44,
        };
        let second_preview = LeapPreviewTelemetry {
            frame: 6,
            source_width: 640,
            source_height: 240,
            preview_width: 3,
            preview_height: 1,
            left_rgba: vec![5, 5, 5, 255, 6, 6, 6, 255, 7, 7, 7, 255],
            right_rgba: vec![8, 8, 8, 255, 9, 9, 9, 255, 10, 10, 10, 255],
            threshold: 55,
        };

        let _ = app.update(Message::Telemetry(Telemetry::RawTelemetry(
            RawTelemetry::LeapPreview(first_preview),
        )));
        let _ = app.update(Message::Telemetry(Telemetry::RawTelemetry(
            RawTelemetry::LeapPreview(second_preview),
        )));

        let stored = app.last_leap_preview.as_ref().unwrap();
        assert_eq!(stored.frame, 6);
        assert_eq!(stored.threshold, 55);
        assert_eq!(stored.left_rgba.len(), 12);
        assert_eq!(stored.right_rgba.len(), 12);
        assert_eq!(
            app.last_raw_telemetry,
            "Leap preview frame 6 3x1 threshold=55"
        );
    }

    #[test]
    fn gui_stores_latest_leap_primitives() {
        let (mut app, _) = App::new();
        let primitive = LeapPrimitiveTelemetry {
            frame: 17,
            width: 640,
            height: 240,
            mean_luma: 12.5,
            max_luma: 220,
            threshold: 38,
            signal_pixels: 1234,
            coverage: 0.08,
            presence: true,
            centroid_x: 0.42,
            centroid_y: 0.57,
            bounding_box: None,
            confidence: 0.73,
            absent_reason: None,
        };

        let _ = app.update(Message::Telemetry(Telemetry::RawTelemetry(
            RawTelemetry::LeapPrimitives(primitive),
        )));

        let stored = app.last_leap_primitives.as_ref().unwrap();
        assert_eq!(stored.frame, 17);
        assert!(stored.presence);
        assert_eq!(stored.signal_pixels, 1234);
    }

    #[test]
    fn pose_hold_ms_hydrates_from_config_snapshot() {
        let (mut app, _) = App::new();
        let mut gestures = GestureConfig::default();
        gestures.pose_hold_ms = 123;
        gestures.safety_double_tap_disable = true;
        gestures.engagement_required = false;
        gestures.bindings.fist = PoseAction::RightClick;

        let _ = app.update(Message::Telemetry(Telemetry::ConfigSnapshot(
            ipc::ConfigSnapshotTelemetry {
                imu: ImuConfig::default(),
                gestures,
            },
        )));

        let hydrated = app.gesture_config();
        assert_eq!(hydrated.pose_hold_ms, 123);
        assert!(hydrated.safety_double_tap_disable);
        assert!(!hydrated.engagement_required);
        assert!(matches!(hydrated.bindings.fist, PoseAction::RightClick));
    }

    #[test]
    fn gui_caches_latest_leap_preview_images() {
        let (mut app, _) = App::new();
        let preview = LeapPreviewTelemetry {
            frame: 8,
            source_width: 640,
            source_height: 240,
            preview_width: 2,
            preview_height: 1,
            left_rgba: vec![1, 1, 1, 255, 2, 2, 2, 255],
            right_rgba: vec![3, 3, 3, 255, 4, 4, 4, 255],
            threshold: 41,
        };

        let _ = app.update(Message::Telemetry(Telemetry::RawTelemetry(
            RawTelemetry::LeapPreview(preview),
        )));

        let images = app.last_leap_preview_images.as_ref().unwrap();
        assert_eq!(images.frame, 8);
        assert_eq!(images.preview_width, 2);
        assert_eq!(images.preview_height, 1);
        assert_eq!(images.threshold, 41);
    }

    #[test]
    fn source_toggle_message_builds_lifecycle_command() {
        let command = source_toggle_command(DeviceKind::Leap, false);

        assert!(matches!(
            command,
            Command::SetSourceTarget {
                source: DeviceKind::Leap,
                target: SourceTarget::Disabled,
            }
        ));
    }

    #[test]
    fn calibration_wait_reason_reports_disabled_myo() {
        let devices = vec![DeviceStatus {
            kind: DeviceKind::Myo,
            state: DeviceState::Disabled,
            label: "Myo".into(),
            message: "disabled".into(),
            battery: None,
            quality: None,
        }];

        assert_eq!(
            calibration_wait_reason(&CalibrationStage::Rest { frames: 0 }, None, &devices),
            Some("Myo is disabled")
        );
    }

    #[test]
    fn calibration_wait_reason_reports_missing_imu_frames_after_streaming() {
        let devices = vec![DeviceStatus {
            kind: DeviceKind::Myo,
            state: DeviceState::Streaming,
            label: "Myo".into(),
            message: "streaming".into(),
            battery: Some(80),
            quality: Some(1.0),
        }];

        assert_eq!(
            calibration_wait_reason(&CalibrationStage::Rest { frames: 0 }, None, &devices),
            Some("No IMU frames yet")
        );
    }
}
