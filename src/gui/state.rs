use crate::config::{
    CustomPoseBinding, GestureConfig, GyroAxis, ImuConfig, OperatingMode, PointingMode, PoseAction,
};
use crate::gui::calibration::{
    CalibrationStage, advance_calibration, mapping_baseline_text, recommendation_review_text,
};
use crate::gui::scenario_lab::{
    ImuScenarioSample, MOTION_TRAIL_LEN, ScenarioCard, ScenarioStatus, default_scenarios,
    typing_nearby_card,
};
use crate::ipc::{Command, ImuTelemetry, StatusTelemetry, Telemetry};
use crate::leap_calibration::LeapCalibrationCommand;
use crate::spatial::{
    DeviceKind, DeviceStatus, LeapPreviewTelemetry, LeapPrimitiveTelemetry, LeapTrackingTelemetry,
    RawTelemetry, SourceTarget,
};
use std::collections::VecDeque;

pub const GUI_IPC_DISCONNECTED_MESSAGE: &str = "daemon ipc disconnected";

fn save_config_command() -> Command {
    Command::SaveConfig { path: None }
}

pub fn commands_with_optional_save(mut commands: Vec<Command>, autosave: bool) -> Vec<Command> {
    if autosave {
        commands.push(save_config_command());
    }
    commands
}

pub fn imu_config_commands(imu: ImuConfig, autosave: bool) -> Vec<Command> {
    commands_with_optional_save(vec![Command::SetImuConfig(imu)], autosave)
}

pub fn gesture_config_commands(gesture: GestureConfig, autosave: bool) -> Vec<Command> {
    commands_with_optional_save(vec![Command::SetGestureConfig(gesture)], autosave)
}

pub fn source_toggle_command(source: DeviceKind, enabled: bool) -> Command {
    Command::SetSourceTarget {
        source,
        target: if enabled {
            SourceTarget::Enabled
        } else {
            SourceTarget::Disabled
        },
    }
}

pub fn source_toggle_commands(source: DeviceKind, enabled: bool, autosave: bool) -> Vec<Command> {
    commands_with_optional_save(vec![source_toggle_command(source, enabled)], autosave)
}

pub fn reset_defaults_commands(
    imu: ImuConfig,
    gesture: GestureConfig,
    autosave: bool,
) -> Vec<Command> {
    commands_with_optional_save(
        vec![
            Command::SetImuConfig(imu),
            Command::SetGestureConfig(gesture),
        ],
        autosave,
    )
}

pub fn mode_commands(mode: OperatingMode) -> Vec<Command> {
    vec![Command::SetMode(mode)]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindingSlot {
    Fist,
    FingersSpread,
    WaveIn,
    WaveOut,
    Custom(usize),
}

#[derive(Debug, Clone)]
pub struct GuiState {
    pub mode: OperatingMode,
    pub imu: ImuConfig,
    pub gestures: GestureConfig,
    pub status: String,
    pub last_pose: String,
    pub last_pose_hex: Option<u16>,
    pub last_imu: Option<ImuTelemetry>,
    pub battery: Option<u8>,
    pub devices: Vec<DeviceStatus>,
    pub last_interaction: String,
    pub last_raw_telemetry: String,
    pub last_leap_preview: Option<LeapPreviewTelemetry>,
    pub leap_preview_generation: u64,
    pub last_leap_primitives: Option<LeapPrimitiveTelemetry>,
    pub last_leap_tracking: Option<LeapTrackingTelemetry>,
    pub config_loaded: bool,
    pub autosave_enabled: bool,
    pub new_binding_hex: String,
    pub new_binding_name: String,
    pub new_binding_action: PoseAction,
    pub scenario_samples: VecDeque<ImuScenarioSample>,
    pub scenario_cards: Vec<ScenarioCard>,
    pub calibration_stage: Option<CalibrationStage>,
}

impl GuiState {
    pub fn new() -> Self {
        Self {
            mode: OperatingMode::Disabled,
            imu: ImuConfig::default(),
            gestures: GestureConfig::default(),
            status: "disconnected".into(),
            last_pose: "-".into(),
            last_pose_hex: None,
            last_imu: None,
            battery: None,
            devices: Vec::new(),
            last_interaction: "-".into(),
            last_raw_telemetry: "-".into(),
            last_leap_preview: None,
            leap_preview_generation: 0,
            last_leap_primitives: None,
            last_leap_tracking: None,
            config_loaded: false,
            autosave_enabled: true,
            new_binding_hex: "0x0400".into(),
            new_binding_name: String::new(),
            new_binding_action: PoseAction::None,
            scenario_samples: VecDeque::with_capacity(MOTION_TRAIL_LEN),
            scenario_cards: default_scenarios(),
            calibration_stage: None,
        }
    }

    pub fn apply_telemetry(&mut self, telemetry: Telemetry) {
        match telemetry {
            Telemetry::Imu(imu) => {
                if self.scenario_samples.len() == MOTION_TRAIL_LEN {
                    self.scenario_samples.pop_front();
                }
                self.scenario_samples
                    .push_back(ImuScenarioSample::from(&imu));
                if let Some(card) = self
                    .scenario_cards
                    .iter_mut()
                    .find(|card| card.title == "Typing nearby")
                {
                    *card = typing_nearby_card(&self.scenario_samples);
                }
                if let Some(stage) = self.calibration_stage.take() {
                    self.calibration_stage = Some(advance_calibration(stage, &imu));
                }
                self.last_imu = Some(imu);
            }
            Telemetry::Pose(pose) => {
                if let Some(hex_str) = pose.pose.split("0x").nth(1)
                    && let Ok(value) = u16::from_str_radix(
                        hex_str.trim_end_matches(|c: char| !c.is_ascii_hexdigit()),
                        16,
                    )
                {
                    self.last_pose_hex = Some(value);
                }
                self.last_pose = pose.pose;
            }
            Telemetry::Status(StatusTelemetry {
                connected,
                address,
                message,
            }) => {
                if message == GUI_IPC_DISCONNECTED_MESSAGE {
                    self.config_loaded = false;
                }
                self.status = match (connected, address) {
                    (true, Some(addr)) => format!("Myo {addr} ({message})"),
                    (false, _) => format!("disconnected ({message})"),
                    (true, None) => format!("connected ({message})"),
                };
            }
            Telemetry::Mode(mode) => self.mode = mode,
            Telemetry::Battery(level) => self.battery = Some(level),
            Telemetry::DaemonStatus(status) => self.devices = status.devices,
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
            Telemetry::ConfigSnapshot(snapshot) => {
                self.imu = snapshot.imu;
                self.gestures = snapshot.gestures;
                self.config_loaded = true;
            }
            Telemetry::RawTelemetry(raw) => self.apply_raw_telemetry(raw),
        }
    }

    pub fn scenario_cards_json(&self) -> String {
        let mut out = String::from("[");
        for (index, card) in self.scenario_cards.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            out.push_str("{\"title\":\"");
            out.push_str(escape_json_string(card.title).as_str());
            out.push_str("\",\"description\":\"");
            out.push_str(escape_json_string(card.description).as_str());
            out.push_str("\",\"status\":\"");
            out.push_str(scenario_status_text(card.status));
            out.push_str("\",\"score\":\"");
            out.push_str(format_scenario_score(card.score).as_str());
            out.push_str("\",\"detail\":\"");
            out.push_str(escape_json_string(card.detail.as_str()).as_str());
            out.push_str("\"}");
        }
        out.push(']');
        out
    }

    pub fn set_engagement_required(&mut self, enabled: bool) -> Vec<Command> {
        if !self.config_writes_ready() {
            return Vec::new();
        }
        self.gestures.engagement_required = enabled;
        self.gesture_commands()
    }

    pub fn set_safety_double_tap_disable(&mut self, enabled: bool) -> Vec<Command> {
        if !self.config_writes_ready() {
            return Vec::new();
        }
        self.gestures.safety_double_tap_disable = enabled;
        self.gesture_commands()
    }

    pub fn set_pose_hold_ms(&mut self, value: f32) -> Vec<Command> {
        if !self.config_writes_ready() {
            return Vec::new();
        }
        self.gestures.pose_hold_ms = value.clamp(50.0, 2000.0).round() as u64;
        self.gesture_commands()
    }

    pub fn set_mode(&mut self, mode: OperatingMode) -> Vec<Command> {
        self.mode = mode;
        mode_commands(mode)
    }

    pub fn set_source(&mut self, source: DeviceKind, enabled: bool) -> Vec<Command> {
        if !self.config_writes_ready() {
            return Vec::new();
        }
        source_toggle_commands(source, enabled, self.autosave_enabled)
    }

    pub fn save_config_commands(&self) -> Vec<Command> {
        if self.config_loaded {
            vec![save_config_command()]
        } else {
            Vec::new()
        }
    }

    pub fn config_writes_ready(&self) -> bool {
        self.config_loaded
    }

    pub fn set_sensitivity(&mut self, value: f32) -> Vec<Command> {
        if !self.config_writes_ready() {
            return Vec::new();
        }
        self.imu.sensitivity = value.clamp(0.02, 0.60);
        imu_config_commands(self.imu.clone(), self.autosave_enabled)
    }

    pub fn set_deadzone(&mut self, value: f32) -> Vec<Command> {
        if !self.config_writes_ready() {
            return Vec::new();
        }
        self.imu.deadzone_deg_s = value.clamp(0.0, 80.0);
        imu_config_commands(self.imu.clone(), self.autosave_enabled)
    }

    pub fn set_curve_exponent(&mut self, value: f32) -> Vec<Command> {
        if !self.config_writes_ready() {
            return Vec::new();
        }
        self.imu.curve_exponent = value.clamp(1.0, 2.2);
        imu_config_commands(self.imu.clone(), self.autosave_enabled)
    }

    pub fn set_one_euro_min_cutoff(&mut self, value: f32) -> Vec<Command> {
        if !self.config_writes_ready() {
            return Vec::new();
        }
        self.imu.one_euro_min_cutoff = value.clamp(0.05, 3.0);
        imu_config_commands(self.imu.clone(), self.autosave_enabled)
    }

    pub fn set_one_euro_beta(&mut self, value: f32) -> Vec<Command> {
        if !self.config_writes_ready() {
            return Vec::new();
        }
        self.imu.one_euro_beta = value.clamp(0.0, 0.40);
        imu_config_commands(self.imu.clone(), self.autosave_enabled)
    }

    pub fn set_max_delta(&mut self, value: f32) -> Vec<Command> {
        if !self.config_writes_ready() {
            return Vec::new();
        }
        self.imu.max_delta = value.clamp(10.0, 180.0).round() as i32;
        imu_config_commands(self.imu.clone(), self.autosave_enabled)
    }

    pub fn set_pointing_mode(&mut self, mode: PointingMode) -> Vec<Command> {
        if !self.config_writes_ready() {
            return Vec::new();
        }
        self.imu.pointing_mode = mode;
        imu_config_commands(self.imu.clone(), self.autosave_enabled)
    }

    pub fn set_gyro_x_axis(&mut self, axis: GyroAxis) -> Vec<Command> {
        if !self.config_writes_ready() {
            return Vec::new();
        }
        self.imu.gyro_x_axis = axis;
        imu_config_commands(self.imu.clone(), self.autosave_enabled)
    }

    pub fn set_gyro_y_axis(&mut self, axis: GyroAxis) -> Vec<Command> {
        if !self.config_writes_ready() {
            return Vec::new();
        }
        self.imu.gyro_y_axis = axis;
        imu_config_commands(self.imu.clone(), self.autosave_enabled)
    }

    pub fn set_gyro_invert_x(&mut self, inverted: bool) -> Vec<Command> {
        if !self.config_writes_ready() {
            return Vec::new();
        }
        self.imu.gyro_invert_x = inverted;
        imu_config_commands(self.imu.clone(), self.autosave_enabled)
    }

    pub fn set_gyro_invert_y(&mut self, inverted: bool) -> Vec<Command> {
        if !self.config_writes_ready() {
            return Vec::new();
        }
        self.imu.gyro_invert_y = inverted;
        imu_config_commands(self.imu.clone(), self.autosave_enabled)
    }

    pub fn set_gyro_gain_x(&mut self, value: f32) -> Vec<Command> {
        if !self.config_writes_ready() {
            return Vec::new();
        }
        self.imu.gyro_gain_x = value.clamp(0.25, 4.0);
        imu_config_commands(self.imu.clone(), self.autosave_enabled)
    }

    pub fn set_gyro_gain_y(&mut self, value: f32) -> Vec<Command> {
        if !self.config_writes_ready() {
            return Vec::new();
        }
        self.imu.gyro_gain_y = value.clamp(0.25, 4.0);
        imu_config_commands(self.imu.clone(), self.autosave_enabled)
    }

    pub fn set_gyro_skew_x_from_y(&mut self, value: f32) -> Vec<Command> {
        if !self.config_writes_ready() {
            return Vec::new();
        }
        self.imu.gyro_skew_x_from_y = value.clamp(-1.0, 1.0);
        imu_config_commands(self.imu.clone(), self.autosave_enabled)
    }

    pub fn set_gyro_skew_y_from_x(&mut self, value: f32) -> Vec<Command> {
        if !self.config_writes_ready() {
            return Vec::new();
        }
        self.imu.gyro_skew_y_from_x = value.clamp(-1.0, 1.0);
        imu_config_commands(self.imu.clone(), self.autosave_enabled)
    }

    pub fn reset_defaults(&mut self) -> Vec<Command> {
        if !self.config_writes_ready() {
            return Vec::new();
        }
        self.imu = ImuConfig::default();
        self.gestures = GestureConfig::default();
        reset_defaults_commands(
            self.imu.clone(),
            self.gestures.clone(),
            self.autosave_enabled,
        )
    }

    pub fn start_calibration(&mut self) -> bool {
        if !self.config_loaded {
            return false;
        }
        self.calibration_stage = Some(CalibrationStage::Rest { frames: 0 });
        true
    }

    pub fn cancel_calibration(&mut self) {
        self.calibration_stage = None;
    }

    pub fn start_leap_calibration(&self) -> Vec<Command> {
        vec![Command::LeapCalibration {
            action: LeapCalibrationCommand::Start,
        }]
    }

    pub fn cancel_leap_calibration(&self) -> Vec<Command> {
        vec![Command::LeapCalibration {
            action: LeapCalibrationCommand::Cancel,
        }]
    }

    pub fn capture_leap_calibration_step(&self) -> Vec<Command> {
        vec![Command::LeapCalibration {
            action: LeapCalibrationCommand::CaptureStep,
        }]
    }

    pub fn reset_leap_calibration(&self) -> Vec<Command> {
        vec![Command::LeapCalibration {
            action: LeapCalibrationCommand::Reset,
        }]
    }

    pub fn advance_mapping_prompt(&mut self) {
        if !self.config_loaded {
            return;
        }
        if let Some(CalibrationStage::MappingLab { lab }) = self.calibration_stage.as_mut() {
            lab.advance_prompt(&self.imu);
        }
    }

    pub fn retake_mapping_prompt(&mut self) {
        if let Some(CalibrationStage::MappingLab { lab }) = self.calibration_stage.as_mut() {
            lab.retake_prompt();
        }
    }

    pub fn apply_mapping_recommendation(&mut self) -> Vec<Command> {
        if !self.config_loaded {
            return Vec::new();
        }
        let Some(CalibrationStage::MappingLab { lab }) = self.calibration_stage.as_ref() else {
            return Vec::new();
        };
        let Some(recommendation) = lab.recommendation.as_ref() else {
            return Vec::new();
        };
        if !lab.can_apply() {
            return Vec::new();
        }

        self.imu = recommendation.config.clone();
        self.calibration_stage = Some(CalibrationStage::Done);
        imu_config_commands(self.imu.clone(), self.autosave_enabled)
    }

    pub fn keep_current_mapping(&mut self) -> bool {
        let Some(CalibrationStage::MappingLab { lab }) = self.calibration_stage.as_ref() else {
            return false;
        };
        if lab.recommendation.is_none() {
            return false;
        }
        self.calibration_stage = Some(CalibrationStage::Done);
        true
    }

    pub fn mapping_review_text(&self) -> String {
        match self.calibration_stage.as_ref() {
            Some(CalibrationStage::MappingLab { lab }) => {
                recommendation_review_text(lab.recommendation.as_ref())
            }
            _ => mapping_baseline_text(&self.imu),
        }
    }

    pub fn add_custom_binding(
        &mut self,
        raw_hex: u16,
        name: String,
        action: PoseAction,
    ) -> Vec<Command> {
        if !self.config_writes_ready() {
            return Vec::new();
        }
        let name = if name.is_empty() {
            format!("pose_{:#06x}", raw_hex)
        } else {
            name
        };
        self.gestures.bindings.custom.push(CustomPoseBinding {
            raw_hex,
            name,
            action,
        });
        self.new_binding_hex.clear();
        self.new_binding_name.clear();
        self.gesture_commands()
    }

    pub fn add_new_custom_binding(&mut self) -> Vec<Command> {
        if !self.config_writes_ready() {
            return Vec::new();
        }
        let Some(raw_hex) = parse_hex_u16(&self.new_binding_hex) else {
            return Vec::new();
        };
        self.add_custom_binding(
            raw_hex,
            self.new_binding_name.clone(),
            self.new_binding_action,
        )
    }

    pub fn remove_custom_binding(&mut self, index: usize) -> Vec<Command> {
        if !self.config_writes_ready() {
            return Vec::new();
        }
        if index >= self.gestures.bindings.custom.len() {
            return Vec::new();
        }
        self.gestures.bindings.custom.remove(index);
        self.gesture_commands()
    }

    pub fn set_binding_action(&mut self, slot: BindingSlot, action: PoseAction) -> Vec<Command> {
        if !self.config_writes_ready() {
            return Vec::new();
        }
        match slot {
            BindingSlot::Fist => self.gestures.bindings.fist = action,
            BindingSlot::FingersSpread => self.gestures.bindings.fingers_spread = action,
            BindingSlot::WaveIn => self.gestures.bindings.wave_in = action,
            BindingSlot::WaveOut => self.gestures.bindings.wave_out = action,
            BindingSlot::Custom(index) => {
                let Some(binding) = self.gestures.bindings.custom.get_mut(index) else {
                    return Vec::new();
                };
                binding.action = action;
            }
        }
        self.gesture_commands()
    }

    fn gesture_commands(&self) -> Vec<Command> {
        gesture_config_commands(self.gestures.clone(), self.autosave_enabled)
    }

    fn apply_raw_telemetry(&mut self, raw: RawTelemetry) {
        match raw {
            RawTelemetry::LeapFrame(frame) => {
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
            RawTelemetry::LeapPrimitives(primitive) => {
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
            RawTelemetry::LeapPreview(preview) => {
                self.last_raw_telemetry = format!(
                    "Leap preview frame {} {}x{} threshold={}",
                    preview.frame, preview.preview_width, preview.preview_height, preview.threshold,
                );
                self.leap_preview_generation = self.leap_preview_generation.wrapping_add(1);
                self.last_leap_preview = Some(preview);
            }
            RawTelemetry::LeapTracking(tracking) => {
                self.last_raw_telemetry = format!(
                    "Leap {} {:.0}% · {}",
                    tracking.state.label(),
                    tracking.confidence * 100.0,
                    tracking.reason.as_str(),
                );
                self.last_leap_tracking = Some(tracking);
            }
            RawTelemetry::Myo { label } => self.last_raw_telemetry = label,
        }
    }
}

fn scenario_status_text(status: ScenarioStatus) -> &'static str {
    match status {
        ScenarioStatus::NotMeasured => "not measured",
        ScenarioStatus::Pass => "pass",
        ScenarioStatus::Watch => "watch",
        ScenarioStatus::Fail => "fail",
    }
}

fn format_scenario_score(score: Option<f32>) -> String {
    score
        .map(|score| format!("{:.0}%", score.clamp(0.0, 1.0) * 100.0))
        .unwrap_or_else(|| "--%".to_string())
}

fn escape_json_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if ch.is_control() => out.push_str(format!("\\u{:04x}", ch as u32).as_str()),
            ch => out.push(ch),
        }
    }
    out
}

impl Default for GuiState {
    fn default() -> Self {
        Self::new()
    }
}

fn parse_hex_u16(value: &str) -> Option<u16> {
    let trimmed = value.trim();
    let hex = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    u16::from_str_radix(hex, 16).ok()
}

pub fn parse_pose_hex(value: &str) -> Option<u16> {
    parse_hex_u16(value)
}

pub fn parse_pose_action(value: &str) -> PoseAction {
    match value {
        "none" => PoseAction::None,
        "left_click" => PoseAction::LeftClick,
        "right_click" => PoseAction::RightClick,
        "middle_click" => PoseAction::MiddleClick,
        "left_button_hold" => PoseAction::LeftButtonHold,
        "scroll_up" => PoseAction::ScrollUp,
        "scroll_down" => PoseAction::ScrollDown,
        "recenter" => PoseAction::Recenter,
        "engage_pointer" => PoseAction::EngagePointer,
        _ => PoseAction::None,
    }
}

pub fn format_pose_action(action: PoseAction) -> &'static str {
    match action {
        PoseAction::None => "none",
        PoseAction::LeftClick => "left_click",
        PoseAction::RightClick => "right_click",
        PoseAction::MiddleClick => "middle_click",
        PoseAction::LeftButtonHold => "left_button_hold",
        PoseAction::ScrollUp => "scroll_up",
        PoseAction::ScrollDown => "scroll_down",
        PoseAction::Recenter => "recenter",
        PoseAction::EngagePointer => "engage_pointer",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command_names(commands: &[Command]) -> Vec<&'static str> {
        commands
            .iter()
            .map(|command| match command {
                Command::SetMode(_) => "set_mode",
                Command::SetImuConfig(_) => "set_imu",
                Command::SetGestureConfig(_) => "set_gesture",
                Command::Recenter => "recenter",
                Command::SaveConfig { .. } => "save",
                Command::Vibrate { .. } => "vibrate",
                Command::RequestSnapshot => "snapshot",
                Command::SetSourceTarget { .. } => "set_source",
                Command::LeapCalibration { .. } => "leap_calibration",
            })
            .collect()
    }

    fn hydrate_default_config(state: &mut GuiState) {
        use crate::ipc::ConfigSnapshotTelemetry;

        state.apply_telemetry(Telemetry::ConfigSnapshot(ConfigSnapshotTelemetry {
            imu: ImuConfig::default(),
            gestures: GestureConfig::default(),
        }));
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
    fn source_toggle_autosaves_when_allowed() {
        let commands = source_toggle_commands(DeviceKind::Leap, false, true);
        assert_eq!(command_names(&commands), vec!["set_source", "save"]);
        assert!(matches!(
            commands[0],
            Command::SetSourceTarget {
                source: DeviceKind::Leap,
                target: SourceTarget::Disabled,
            }
        ));
    }

    #[test]
    fn mode_and_source_controls_generate_daemon_commands() {
        let mut state = GuiState::new();

        let mode = state.set_mode(OperatingMode::Mouse);
        hydrate_default_config(&mut state);
        let source = state.set_source(DeviceKind::Myo, false);

        assert!(matches!(mode[0], Command::SetMode(OperatingMode::Mouse)));
        assert!(matches!(
            source[0],
            Command::SetSourceTarget {
                source: DeviceKind::Myo,
                target: SourceTarget::Disabled,
            }
        ));
    }

    #[test]
    fn reset_defaults_autosaves_after_both_configs() {
        let commands =
            reset_defaults_commands(ImuConfig::default(), GestureConfig::default(), true);
        assert_eq!(
            command_names(&commands),
            vec!["set_imu", "set_gesture", "save"]
        );
    }

    #[test]
    fn config_snapshot_hydrates_imu_and_gestures() {
        use crate::config::{PoseAction, PoseBindings};
        use crate::ipc::{ConfigSnapshotTelemetry, Telemetry};

        let mut state = GuiState::new();
        let imu = ImuConfig {
            sensitivity: 0.31,
            ..ImuConfig::default()
        };

        let gestures = GestureConfig {
            pose_hold_ms: 123,
            require_unlock: true,
            safety_double_tap_disable: true,
            engagement_required: false,
            bindings: PoseBindings {
                fist: PoseAction::RightClick,
                ..PoseBindings::default()
            },
        };

        state.apply_telemetry(Telemetry::ConfigSnapshot(ConfigSnapshotTelemetry {
            imu: imu.clone(),
            gestures: gestures.clone(),
        }));

        assert_eq!(state.imu.sensitivity, 0.31);
        assert_eq!(state.gestures.pose_hold_ms, 123);
        assert!(state.gestures.require_unlock);
        assert!(state.gestures.safety_double_tap_disable);
        assert!(!state.gestures.engagement_required);
        assert!(matches!(
            state.gestures.bindings.fist,
            PoseAction::RightClick
        ));
    }

    #[test]
    fn gesture_mutation_preserves_legacy_require_unlock_value() {
        let mut state = GuiState::new();
        hydrate_default_config(&mut state);
        state.gestures.require_unlock = true;

        let commands = state.set_engagement_required(false);

        let Command::SetGestureConfig(sent) = &commands[0] else {
            panic!("expected first command to set gesture config");
        };
        assert!(sent.require_unlock);
        assert!(!sent.engagement_required);
    }

    #[test]
    fn pose_hold_mutation_sends_gesture_config_and_autosave() {
        let mut state = GuiState::new();
        hydrate_default_config(&mut state);
        state.gestures.require_unlock = true;

        let commands = state.set_pose_hold_ms(240.0);

        let Command::SetGestureConfig(sent) = &commands[0] else {
            panic!("expected first command to set gesture config");
        };
        assert_eq!(sent.pose_hold_ms, 240);
        assert!(sent.require_unlock);
        assert!(matches!(commands[1], Command::SaveConfig { path: None }));
    }

    #[test]
    fn custom_pose_binding_defaults_empty_name_from_hex() {
        let mut state = GuiState::new();
        hydrate_default_config(&mut state);

        let commands = state.add_custom_binding(0x1024, String::new(), PoseAction::LeftClick);

        let Command::SetGestureConfig(sent) = &commands[0] else {
            panic!("expected gesture command");
        };
        assert_eq!(sent.bindings.custom[0].raw_hex, 0x1024);
        assert_eq!(sent.bindings.custom[0].name, "pose_0x1024");
        assert!(matches!(
            sent.bindings.custom[0].action,
            PoseAction::LeftClick
        ));
    }

    #[test]
    fn custom_pose_binding_can_change_action_and_remove_existing_binding() {
        let mut state = GuiState::new();
        hydrate_default_config(&mut state);
        state.add_custom_binding(0x1024, "Thumb pinch".into(), PoseAction::LeftClick);

        let change = state.set_binding_action(BindingSlot::Custom(0), PoseAction::RightClick);
        let Command::SetGestureConfig(changed) = &change[0] else {
            panic!("expected gesture command");
        };
        assert!(matches!(
            changed.bindings.custom[0].action,
            PoseAction::RightClick
        ));

        let remove = state.remove_custom_binding(0);
        let Command::SetGestureConfig(removed) = &remove[0] else {
            panic!("expected gesture command");
        };
        assert!(removed.bindings.custom.is_empty());
        assert!(matches!(remove[1], Command::SaveConfig { path: None }));
    }

    #[test]
    fn manual_mapping_controls_update_imu_and_autosave() {
        use crate::config::{GyroAxis, PointingMode};

        let mut state = GuiState::new();
        hydrate_default_config(&mut state);

        let mode = state.set_pointing_mode(PointingMode::ManualGyro);
        let axis = state.set_gyro_x_axis(GyroAxis::X);
        let invert = state.set_gyro_invert_y(true);
        let gain = state.set_gyro_gain_x(1.75);
        let skew = state.set_gyro_skew_y_from_x(-0.35);

        assert_eq!(command_names(&mode), vec!["set_imu", "save"]);
        assert_eq!(command_names(&axis), vec!["set_imu", "save"]);
        assert_eq!(command_names(&invert), vec!["set_imu", "save"]);
        assert_eq!(command_names(&gain), vec!["set_imu", "save"]);
        assert_eq!(command_names(&skew), vec!["set_imu", "save"]);

        let Command::SetImuConfig(sent) = &skew[0] else {
            panic!("expected imu config command");
        };
        assert_eq!(sent.pointing_mode, PointingMode::ManualGyro);
        assert_eq!(sent.gyro_x_axis, GyroAxis::X);
        assert!(sent.gyro_invert_y);
        assert_eq!(sent.gyro_gain_x, 1.75);
        assert_eq!(sent.gyro_skew_y_from_x, -0.35);
    }

    #[test]
    fn myo_pointer_tuning_preserves_other_imu_fields_and_autosaves() {
        let mut state = GuiState::new();
        hydrate_default_config(&mut state);
        state.imu.roll_calibration_valid = true;
        state.imu.roll_calibration_rad = 1.25;

        let commands = state.set_sensitivity(0.33);

        let Command::SetImuConfig(sent) = &commands[0] else {
            panic!("expected imu config command");
        };
        assert_eq!(sent.sensitivity, 0.33);
        assert!(sent.roll_calibration_valid);
        assert_eq!(sent.roll_calibration_rad, 1.25);
        assert!(matches!(commands[1], Command::SaveConfig { path: None }));
    }

    #[test]
    fn max_step_rounds_to_integer_without_zero_reset() {
        let mut state = GuiState::new();
        hydrate_default_config(&mut state);

        let commands = state.set_max_delta(42.7);

        let Command::SetImuConfig(sent) = &commands[0] else {
            panic!("expected imu config command");
        };
        assert_eq!(sent.max_delta, 43);
    }

    #[test]
    fn config_snapshot_marks_pointer_tuning_ready() {
        use crate::ipc::ConfigSnapshotTelemetry;

        let mut state = GuiState::new();
        assert!(!state.config_loaded);

        state.apply_telemetry(Telemetry::ConfigSnapshot(ConfigSnapshotTelemetry {
            imu: ImuConfig::default(),
            gestures: GestureConfig::default(),
        }));

        assert!(state.config_loaded);
    }

    #[test]
    fn config_writes_wait_for_config_snapshot() {
        use crate::ipc::ConfigSnapshotTelemetry;

        let mut state = GuiState::new();
        assert!(!state.config_writes_ready());

        state.apply_telemetry(Telemetry::ConfigSnapshot(ConfigSnapshotTelemetry {
            imu: ImuConfig::default(),
            gestures: GestureConfig::default(),
        }));

        assert!(state.config_writes_ready());
    }

    #[test]
    fn config_write_methods_emit_nothing_before_config_snapshot() {
        use crate::config::{GyroAxis, PointingMode};

        let mut state = GuiState::new();

        assert!(state.set_source(DeviceKind::Myo, false).is_empty());
        assert!(state.set_sensitivity(0.33).is_empty());
        assert!(state.set_deadzone(20.0).is_empty());
        assert!(state.set_curve_exponent(1.4).is_empty());
        assert!(state.set_one_euro_min_cutoff(0.8).is_empty());
        assert!(state.set_one_euro_beta(0.2).is_empty());
        assert!(state.set_max_delta(42.0).is_empty());
        assert!(state.set_pointing_mode(PointingMode::ManualGyro).is_empty());
        assert!(state.set_gyro_x_axis(GyroAxis::X).is_empty());
        assert!(state.set_gyro_y_axis(GyroAxis::Z).is_empty());
        assert!(state.set_gyro_invert_x(true).is_empty());
        assert!(state.set_gyro_invert_y(true).is_empty());
        assert!(state.set_gyro_gain_x(1.5).is_empty());
        assert!(state.set_gyro_gain_y(1.5).is_empty());
        assert!(state.set_gyro_skew_x_from_y(0.2).is_empty());
        assert!(state.set_gyro_skew_y_from_x(0.2).is_empty());
        assert!(state.reset_defaults().is_empty());
        assert!(state.set_engagement_required(false).is_empty());
        assert!(state.set_safety_double_tap_disable(true).is_empty());
        assert!(
            state
                .add_custom_binding(0x1024, String::new(), PoseAction::LeftClick)
                .is_empty()
        );
        assert!(state.remove_custom_binding(0).is_empty());
        assert!(
            state
                .set_binding_action(BindingSlot::Fist, PoseAction::RightClick)
                .is_empty()
        );

        assert_eq!(state.gestures.bindings.custom.len(), 0);
        assert!(matches!(
            state.gestures.bindings.fist,
            PoseAction::LeftButtonHold
        ));
    }

    #[test]
    fn mapping_recommendation_waits_for_config_snapshot() {
        use crate::config::GyroAxis;
        use crate::gui::calibration::MappingLabState;
        use crate::myo_mapping::{MappingQuality, MappingRecommendation};

        let mut state = GuiState::new();
        let recommended = ImuConfig {
            sensitivity: 0.42,
            ..ImuConfig::default()
        };
        state.calibration_stage = Some(CalibrationStage::MappingLab {
            lab: MappingLabState {
                prompt_index: 0,
                samples: Vec::new(),
                recommendation: Some(MappingRecommendation {
                    config: recommended,
                    quality: MappingQuality::Good,
                    explanation: "ok".into(),
                    dominant_x_axis: GyroAxis::Y,
                    dominant_y_axis: GyroAxis::Z,
                }),
                arm_sign_x: 1.0,
                arm_sign_y: 1.0,
            },
        });

        let commands = state.apply_mapping_recommendation();

        assert!(commands.is_empty());
        assert!(matches!(
            state.calibration_stage,
            Some(CalibrationStage::MappingLab { .. })
        ));
    }

    #[test]
    fn weak_mapping_recommendation_does_not_apply() {
        use crate::config::GyroAxis;
        use crate::gui::calibration::MappingLabState;
        use crate::myo_mapping::{MappingQuality, MappingRecommendation};

        let mut state = GuiState::new();
        hydrate_default_config(&mut state);
        let original_imu = state.imu.clone();
        let mut recommended = original_imu.clone();
        recommended.sensitivity = 0.42;
        state.calibration_stage = Some(CalibrationStage::MappingLab {
            lab: MappingLabState {
                prompt_index: 0,
                samples: Vec::new(),
                recommendation: Some(MappingRecommendation {
                    config: recommended,
                    quality: MappingQuality::WeakMovement,
                    explanation: "movement too weak".into(),
                    dominant_x_axis: GyroAxis::Y,
                    dominant_y_axis: GyroAxis::Z,
                }),
                arm_sign_x: 1.0,
                arm_sign_y: 1.0,
            },
        });

        let commands = state.apply_mapping_recommendation();

        assert!(commands.is_empty());
        assert_eq!(state.imu.sensitivity, original_imu.sensitivity);
        assert!(matches!(
            state.calibration_stage,
            Some(CalibrationStage::MappingLab { .. })
        ));
    }

    #[test]
    fn qml_surfaces_custom_binding_and_manual_mapping_controls() {
        let gestures = include_str!("../../qml/Handrail/components/GestureBindings.qml");
        let mission = include_str!("../../qml/Handrail/pages/MissionControlPage.qml");
        let calibration = include_str!("../../qml/Handrail/pages/CalibrationPage.qml");

        for expected in [
            "setCustomBindingAction",
            "removeCustomBinding",
            "Custom Pose Bindings",
            "Use Last Pose",
            "Pose Hold",
            "pose_hold_ms",
            "commitPoseHoldMs",
        ] {
            assert!(gestures.contains(expected), "missing {expected}");
        }
        for expected in [
            "setPointingMode",
            "setGyroXAxis",
            "setGyroYAxis",
            "setGyroInvertX",
            "commitGyroGainX",
            "commitGyroSkewYFromX",
            "resetDefaults",
            "pointer_output_text",
            "bias_text",
            "rest_text",
            "arm_sign_text",
            "last_interaction_text",
            "raw_channel_text",
            "quaternion_text",
            "Recenter / Capture Roll",
        ] {
            assert!(mission.contains(expected), "missing {expected}");
        }
        assert!(calibration.contains("keepCurrentMapping"));
        assert!(calibration.contains("mapping_can_keep_current"));
        assert!(calibration.contains("Keep Current Mapping"));
        assert!(calibration.contains("restartCalibration"));
        assert!(calibration.contains("Done"));
        assert!(calibration.contains("Restart"));
        assert!(calibration.contains("mappingActive"));
        for expected in [
            "gyro_text",
            "accel_text",
            "bias_text",
            "rest_text",
            "last_pose_hex_text",
            "raw_channel_text",
        ] {
            assert!(calibration.contains(expected), "missing {expected}");
        }
    }

    #[test]
    fn qml_surfaces_leap_guided_calibration_controls() {
        let calibration = include_str!("../../qml/Handrail/pages/CalibrationPage.qml");
        let mission = include_str!("../../qml/Handrail/pages/MissionControlPage.qml");
        let leap = include_str!("../../qml/Handrail/components/LeapPreview.qml");

        for expected in [
            "Leap Calibration",
            "startLeapCalibration",
            "captureLeapCalibrationStep",
            "cancelLeapCalibration",
            "resetLeapCalibration",
            "leap_calibration_step",
            "leap_tracking_state",
            "leap_mouse_lock_text",
            "leap_shape_score_text",
            "leap_stereo_score_text",
        ] {
            assert!(calibration.contains(expected), "missing {expected}");
        }

        for expected in [
            "trackingState",
            "shapeScoreText",
            "stereoScoreText",
            "temporalScoreText",
            "fpsText",
            "Mouse Locked",
        ] {
            assert!(leap.contains(expected), "missing {expected}");
        }

        assert!(
            leap.contains(
                r#"text: root.presenceText.indexOf("present") >= 0 ? "Streaming" : "Idle""#
            )
        );
        assert!(leap.contains(
            r#"accent: root.presenceText.indexOf("present") >= 0 ? Theme.green : Theme.amber"#
        ));
        assert!(leap.contains(r#"if (state === "Uncertain" || state === "Tracking Lost")"#));
        assert!(leap.contains("Layout.minimumWidth: 0"));
        assert!(leap.contains("elide: Text.ElideRight"));
        assert!(leap.contains("root.detectorSummary + \" · \" + root.absenceReason"));
        assert!(leap.contains("trackingAccent"));
        assert!(calibration.contains("leapTrackingAccent"));
        assert!(calibration.contains("Tracking Lost"));
        assert!(mission.contains(
            "presenceText: root.appModel.leap_presence_text + \" \" + root.appModel.leap_confidence_text"
        ));
        for expected in [
            "trackingState: root.appModel.leap_tracking_state",
            "trackingReason: root.appModel.leap_tracking_reason",
            "shapeScoreText: root.appModel.leap_shape_score_text",
            "stereoScoreText: root.appModel.leap_stereo_score_text",
            "temporalScoreText: root.appModel.leap_temporal_score_text",
            "fingertipText: root.appModel.leap_fingertip_text",
            "mouseLockText: root.appModel.leap_mouse_lock_text",
            "fpsText: root.appModel.leap_fps_text",
        ] {
            assert!(mission.contains(expected), "mission missing {expected}");
        }

        for expected in [
            "Start Leap Calibration",
            "captureLeapCalibrationStep",
            "cancelLeapCalibration",
            "resetLeapCalibration",
        ] {
            assert!(mission.contains(expected), "mission missing {expected}");
        }
    }

    #[test]
    fn qml_surfaces_compact_lab_polish_and_safe_source_controls() {
        let main = include_str!("../../qml/Handrail/Main.qml");
        let theme = include_str!("../../qml/Handrail/Theme.qml");
        let metric = include_str!("../../qml/Handrail/components/MetricCard.qml");
        let status_chip = include_str!("../../qml/Handrail/components/StatusChip.qml");
        let scenario_card = include_str!("../../qml/Handrail/components/ScenarioCard.qml");
        let gestures = include_str!("../../qml/Handrail/components/GestureBindings.qml");
        let mission = include_str!("../../qml/Handrail/pages/MissionControlPage.qml");
        let scenario = include_str!("../../qml/Handrail/pages/ScenarioLabPage.qml");
        let leap = include_str!("../../qml/Handrail/components/LeapPreview.qml");

        assert!(main.contains("title: \"Handrail Lab\""));
        assert!(!main.contains("Handrail Futurist Lab"));
        assert!(main.contains("id: flickable"));
        assert!(main.contains("Spatial Input Telemetry And Calibration Shell"));
        assert!(!main.contains("implicitHeight: 180"));

        assert!(theme.contains("function titleCase"));
        assert!(metric.contains("leftPadding: 36"));
        assert!(status_chip.contains("Theme.titleCase"));
        assert!(!status_chip.contains("toUpperCase()"));
        assert!(!scenario_card.contains("toUpperCase()"));

        for expected in [
            "Gesture Bindings",
            "Custom Pose Bindings",
            "Add Custom Pose",
        ] {
            assert!(gestures.contains(expected), "missing {expected}");
        }
        assert!(!gestures.contains("GESTURE BINDINGS"));
        assert!(!gestures.contains("ADD CUSTOM POSE"));

        assert!(mission.contains("readonly property bool hasAppModel"));
        assert!(mission.contains("readonly property string myoSourceText"));
        assert!(mission.contains("readonly property string leapSourceText"));
        assert!(mission.contains("function toggleSource"));
        assert!(mission.contains("Myo Pointer Lab"));
        assert!(!mission.contains("MYO POINTER LAB"));

        assert!(scenario.contains("Scenario Lab"));
        assert!(!scenario.contains("SCENARIO LAB"));
        assert!(leap.contains("Leap Infrared Preview"));
        assert!(!leap.contains("LEAP INFRARED PREVIEW"));
    }

    #[test]
    fn scenario_lab_spacing_and_score_text_are_constrained() {
        let lab = include_str!("../../qml/Handrail/pages/ScenarioLabPage.qml");
        let card = include_str!("../../qml/Handrail/components/ScenarioCard.qml");

        assert!(lab.contains("topInsetClearance"));
        assert!(lab.contains("anchors.topMargin: root.topInsetClearance"));
        assert!(card.contains("scoreBubble"));
        assert!(card.contains("font.pixelSize: 11"));
        assert!(card.contains("Layout.maximumWidth"));
    }

    #[test]
    fn qml_does_not_introduce_hardcoded_black_foregrounds() {
        let qml_files = [
            include_str!("../../qml/Handrail/Main.qml"),
            include_str!("../../qml/Handrail/pages/CalibrationPage.qml"),
            include_str!("../../qml/Handrail/pages/MissionControlPage.qml"),
            include_str!("../../qml/Handrail/pages/ScenarioLabPage.qml"),
            include_str!("../../qml/Handrail/components/LeapPreview.qml"),
            include_str!("../../qml/Handrail/components/ScenarioCard.qml"),
            include_str!("../../qml/Handrail/components/MetricCard.qml"),
            include_str!("../../qml/Handrail/components/StatusChip.qml"),
        ];

        for qml in qml_files {
            assert!(!qml.contains("color: \"black\""));
            assert!(!qml.contains("color: \"#000\""));
            assert!(!qml.contains("color: \"#000000\""));
        }
    }

    #[test]
    fn qml_surfaces_runtime_uat_regressions() {
        let main = include_str!("../../qml/Handrail/Main.qml");
        let gestures = include_str!("../../qml/Handrail/components/GestureBindings.qml");

        assert!(main.contains("id: handrailModel"));
        assert!(main.contains("handrailModel.calibration_active"));
        assert!(main.contains("appModel: handrailModel"));
        assert!(!main.contains("appModel: appModel"));

        assert!(main.contains("pixelMultiplier"));
        assert!(main.contains("event.pixelDelta.y"));
        assert!(main.contains("angleStepPixels"));
        assert!(main.contains("boundsBehavior: Flickable.StopAtBounds"));

        assert!(gestures.contains("id: separatorBlock"));
        assert!(gestures.contains("Layout.topMargin: Theme.separatorMargin"));
        assert!(gestures.contains("Layout.bottomMargin: Theme.separatorMargin"));
    }

    #[test]
    fn marquee_text_component_exists_and_carousels() {
        let marquee = include_str!("../../qml/Handrail/components/MarqueeText.qml");
        assert!(marquee.contains("id: root"));
        assert!(marquee.contains("property string text:"));
        assert!(marquee.contains("overflowing"));
        assert!(marquee.contains("contentX"));
    }

    #[test]
    fn telemetry_row_component_exists_with_fixed_width() {
        let row = include_str!("../../qml/Handrail/components/TelemetryRow.qml");
        assert!(row.contains("property string label:"));
        assert!(row.contains("property string value:"));
        assert!(row.contains("implicitWidth"));
        assert!(row.contains("monospace"));
    }

    #[test]
    fn theme_exposes_separator_margin_constant() {
        let theme = include_str!("../../qml/Handrail/Theme.qml");
        assert!(theme.contains("separatorMargin"));
    }

    #[test]
    fn scroll_behavior_uses_input_aware_multipliers() {
        let main = include_str!("../../qml/Handrail/Main.qml");
        assert!(main.contains("angleStepPixels"));
        assert!(main.contains("pixelMultiplier"));
        assert!(main.contains("minimumPixelStep"));
        assert!(main.contains("maximumFlickVelocity"));
        assert!(main.contains("flickDeceleration"));
        assert!(main.contains("boundsBehavior: Flickable.StopAtBounds"));
    }

    #[test]
    fn sentence_text_does_not_use_title_case_wrapping() {
        let mission = include_str!("../../qml/Handrail/pages/MissionControlPage.qml");
        let leap = include_str!("../../qml/Handrail/components/LeapPreview.qml");
        let scenario = include_str!("../../qml/Handrail/components/ScenarioCard.qml");
        let gestures = include_str!("../../qml/Handrail/components/GestureBindings.qml");
        let lab = include_str!("../../qml/Handrail/pages/ScenarioLabPage.qml");

        assert!(!mission.contains("Theme.titleCase(\"Myo: \""));
        assert!(!mission.contains("Theme.titleCase(\"Leap: \""));
        assert!(!leap.contains("Theme.titleCase(root.detectorSummary)"));
        assert!(!leap.contains("Theme.titleCase(root.absenceReason)"));
        assert!(!scenario.contains("Theme.titleCase(root.description)"));
        assert!(!gestures.contains("Theme.titleCase(\"Waiting"));
        assert!(!lab.contains("Theme.titleCase(\"Responsive"));
    }

    #[test]
    fn separators_use_theme_separator_margin() {
        let gestures = include_str!("../../qml/Handrail/components/GestureBindings.qml");
        let lab = include_str!("../../qml/Handrail/pages/ScenarioLabPage.qml");

        assert!(gestures.contains("Theme.separatorMargin"));
        assert!(lab.contains("Theme.separatorMargin"));
    }

    #[test]
    fn leap_preview_uses_instrument_panel_layout() {
        let leap = include_str!("../../qml/Handrail/components/LeapPreview.qml");

        assert!(leap.contains("TelemetryRow"));
        assert!(leap.contains("coverageBar"));
        assert!(leap.contains("confidenceBar"));
        assert!(!leap.contains("columns: 3"));
    }

    #[test]
    fn leap_preview_buffers_frame_sources_to_avoid_flashy_refresh() {
        let leap = include_str!("../../qml/Handrail/components/LeapPreview.qml");

        assert!(leap.contains("displayedSource"));
        assert!(leap.contains("pendingSource"));
        assert!(leap.contains("onStatusChanged"));
        assert!(leap.contains("Image.Ready"));
        assert!(leap.contains("asynchronous: true"));
        assert!(leap.contains("source: parent.displayedSource"));
        assert!(!leap.contains("source: parent.imageSource"));
    }

    #[test]
    fn qml_helper_components_are_registered_for_packaging() {
        let build = include_str!("../../build.rs");

        assert!(build.contains("qml/Handrail/components/MarqueeText.qml"));
        assert!(build.contains("qml/Handrail/components/TelemetryRow.qml"));
    }

    #[test]
    fn leap_preview_layout_hints_do_not_depend_on_parent_width() {
        let leap = include_str!("../../qml/Handrail/components/LeapPreview.qml");

        assert!(!leap.contains("Layout.preferredWidth: parent.width"));
    }

    #[test]
    fn metric_card_uses_fixed_width_value() {
        let card = include_str!("../../qml/Handrail/components/MetricCard.qml");
        assert!(card.contains("Layout.preferredWidth") || card.contains("implicitWidth"));
        assert!(card.contains("monospace"));
    }

    #[test]
    fn ipc_disconnect_clears_config_write_hydration() {
        use crate::ipc::ConfigSnapshotTelemetry;

        let mut state = GuiState::new();
        state.apply_telemetry(Telemetry::ConfigSnapshot(ConfigSnapshotTelemetry {
            imu: ImuConfig::default(),
            gestures: GestureConfig::default(),
        }));

        assert!(state.config_writes_ready());

        state.apply_telemetry(Telemetry::Status(StatusTelemetry {
            connected: false,
            address: None,
            message: GUI_IPC_DISCONNECTED_MESSAGE.to_string(),
        }));

        assert!(!state.config_writes_ready());
    }

    #[test]
    fn start_calibration_waits_for_config_snapshot() {
        use crate::ipc::ConfigSnapshotTelemetry;

        let mut state = GuiState::new();

        assert!(!state.start_calibration());
        assert!(state.calibration_stage.is_none());

        state.apply_telemetry(Telemetry::ConfigSnapshot(ConfigSnapshotTelemetry {
            imu: ImuConfig::default(),
            gestures: GestureConfig::default(),
        }));

        assert!(state.start_calibration());
        assert!(matches!(
            state.calibration_stage,
            Some(CalibrationStage::Rest { frames: 0 })
        ));
    }

    #[test]
    fn leap_calibration_commands_are_daemon_commands() {
        use crate::leap_calibration::LeapCalibrationCommand;

        let state = GuiState::new();

        let start = state.start_leap_calibration();
        let cancel = state.cancel_leap_calibration();
        let capture = state.capture_leap_calibration_step();
        let reset = state.reset_leap_calibration();

        assert!(matches!(
            start.as_slice(),
            [Command::LeapCalibration {
                action: LeapCalibrationCommand::Start,
            }]
        ));
        assert!(matches!(
            cancel.as_slice(),
            [Command::LeapCalibration {
                action: LeapCalibrationCommand::Cancel,
            }]
        ));
        assert!(matches!(
            capture.as_slice(),
            [Command::LeapCalibration {
                action: LeapCalibrationCommand::CaptureStep,
            }]
        ));
        assert!(matches!(
            reset.as_slice(),
            [Command::LeapCalibration {
                action: LeapCalibrationCommand::Reset,
            }]
        ));
    }

    #[test]
    fn leap_tracking_telemetry_hydrates_gui_state() {
        use crate::spatial::{
            LeapCalibrationStep, LeapFingerTarget, LeapTrackingState, LeapTrackingTelemetry,
            RawTelemetry,
        };

        let mut state = GuiState::new();
        let tracking = LeapTrackingTelemetry {
            frame: 42,
            state: LeapTrackingState::Pointing,
            reason: "calibrated fingertip".into(),
            shape_score: 0.91,
            stereo_score: 0.82,
            temporal_score: 0.73,
            confidence: 0.82,
            fingertip: Some(LeapFingerTarget { x: 0.34, y: 0.56 }),
            calibration_step: LeapCalibrationStep::PointFinger,
            calibration_progress: 0.75,
            mouse_locked: false,
            capture_fps: 60.0,
            tracking_fps: 59.5,
            preview_fps: 30.0,
        };

        state.apply_telemetry(Telemetry::RawTelemetry(RawTelemetry::LeapTracking(
            tracking.clone(),
        )));

        assert_eq!(
            state.last_raw_telemetry,
            "Leap Pointing 82% · calibrated fingertip"
        );
        let stored = state
            .last_leap_tracking
            .as_ref()
            .expect("tracking telemetry stored");
        assert_eq!(stored.frame, tracking.frame);
        assert_eq!(stored.state, LeapTrackingState::Pointing);
        assert_eq!(stored.reason, "calibrated fingertip");
    }

    #[test]
    fn save_config_waits_for_config_snapshot() {
        use crate::ipc::ConfigSnapshotTelemetry;

        let mut state = GuiState::new();

        assert!(state.save_config_commands().is_empty());

        state.apply_telemetry(Telemetry::ConfigSnapshot(ConfigSnapshotTelemetry {
            imu: ImuConfig::default(),
            gestures: GestureConfig::default(),
        }));

        assert_eq!(command_names(&state.save_config_commands()), vec!["save"]);
    }

    #[test]
    fn scenario_cards_json_escapes_strings_and_formats_scores() {
        use crate::gui::scenario_lab::{ScenarioCard, ScenarioStatus};

        let mut state = GuiState::new();
        state.scenario_cards = vec![
            ScenarioCard {
                title: "Quote \" lane",
                description: "Backslash \\ corridor",
                status: ScenarioStatus::Pass,
                score: Some(1.0),
                detail: "stable \"ok\"".into(),
            },
            ScenarioCard {
                title: "Half score",
                description: "needs tuning",
                status: ScenarioStatus::Watch,
                score: Some(0.5),
                detail: "watch drift".into(),
            },
            ScenarioCard {
                title: "Missing score",
                description: "unmeasured",
                status: ScenarioStatus::NotMeasured,
                score: None,
                detail: "not ready".into(),
            },
        ];

        assert_eq!(
            state.scenario_cards_json(),
            r#"[{"title":"Quote \" lane","description":"Backslash \\ corridor","status":"pass","score":"100%","detail":"stable \"ok\""},{"title":"Half score","description":"needs tuning","status":"watch","score":"50%","detail":"watch drift"},{"title":"Missing score","description":"unmeasured","status":"not measured","score":"--%","detail":"not ready"}]"#
        );
    }

    #[test]
    fn leap_preview_hydrates_latest_frame_metadata() {
        use crate::spatial::{LeapPreviewTelemetry, RawTelemetry};

        let mut state = GuiState::new();
        state.apply_telemetry(Telemetry::RawTelemetry(RawTelemetry::LeapPreview(
            LeapPreviewTelemetry {
                frame: 6,
                source_width: 640,
                source_height: 240,
                preview_width: 3,
                preview_height: 1,
                left_rgba: vec![5, 5, 5, 255, 6, 6, 6, 255, 7, 7, 7, 255],
                right_rgba: vec![8, 8, 8, 255, 9, 9, 9, 255, 10, 10, 10, 255],
                threshold: 55,
            },
        )));

        let preview = state.last_leap_preview.as_ref().expect("preview stored");
        assert_eq!(preview.frame, 6);
        assert_eq!(preview.threshold, 55);
        assert_eq!(
            state.last_raw_telemetry,
            "Leap preview frame 6 3x1 threshold=55"
        );
    }

    #[test]
    fn leap_preview_generation_changes_only_for_preview_frames() {
        use crate::ipc::StatusTelemetry;
        use crate::spatial::{LeapPreviewTelemetry, RawTelemetry};

        let mut state = GuiState::new();
        assert_eq!(state.leap_preview_generation, 0);

        state.apply_telemetry(Telemetry::RawTelemetry(RawTelemetry::LeapPreview(
            LeapPreviewTelemetry {
                frame: 6,
                source_width: 640,
                source_height: 240,
                preview_width: 1,
                preview_height: 1,
                left_rgba: vec![5, 5, 5, 255],
                right_rgba: vec![8, 8, 8, 255],
                threshold: 55,
            },
        )));
        assert_eq!(state.leap_preview_generation, 1);

        state.apply_telemetry(Telemetry::Status(StatusTelemetry {
            connected: true,
            address: None,
            message: "heartbeat".into(),
        }));
        assert_eq!(state.leap_preview_generation, 1);
    }
}
