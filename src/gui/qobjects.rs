use crate::config::{GyroAxis, OperatingMode, PointingMode};
use crate::gui::calibration::{
    CalibrationStage, calibration_wait_reason, prompt_instruction, prompt_title,
};
use crate::gui::state::{
    BindingSlot, GuiState, format_pose_action, parse_pose_action, parse_pose_hex,
};
use crate::ipc::{Command, Telemetry};
use crate::spatial::{
    DeviceKind, DeviceState, LeapPreviewTelemetry, LeapPrimitiveTelemetry, LeapTrackingTelemetry,
};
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
        #[qproperty(QString, leap_preview_source_left)]
        #[qproperty(QString, leap_preview_source_right)]
        #[qproperty(QString, leap_frame_text)]
        #[qproperty(QString, leap_presence_text)]
        #[qproperty(QString, leap_centroid_text)]
        #[qproperty(QString, leap_confidence_text)]
        #[qproperty(QString, leap_absence_reason)]
        #[qproperty(QString, leap_signal_text)]
        #[qproperty(QString, leap_coverage_text)]
        #[qproperty(QString, leap_threshold_text)]
        #[qproperty(QString, leap_detector_summary)]
        #[qproperty(QString, leap_tracking_state)]
        #[qproperty(QString, leap_tracking_reason)]
        #[qproperty(QString, leap_shape_score_text)]
        #[qproperty(QString, leap_stereo_score_text)]
        #[qproperty(QString, leap_temporal_score_text)]
        #[qproperty(QString, leap_fingertip_text)]
        #[qproperty(QString, leap_calibration_step)]
        #[qproperty(f32, leap_calibration_progress)]
        #[qproperty(QString, leap_mouse_lock_text)]
        #[qproperty(QString, leap_fps_text)]
        #[qproperty(QString, battery_text)]
        #[qproperty(f32, sensitivity)]
        #[qproperty(f32, deadzone)]
        #[qproperty(f32, sharpness)]
        #[qproperty(f32, smoothness)]
        #[qproperty(f32, fast_move_responsiveness)]
        #[qproperty(i32, max_step)]
        #[qproperty(QString, pointing_mode)]
        #[qproperty(QString, gyro_x_axis)]
        #[qproperty(QString, gyro_y_axis)]
        #[qproperty(bool, gyro_invert_x)]
        #[qproperty(bool, gyro_invert_y)]
        #[qproperty(f32, gyro_gain_x)]
        #[qproperty(f32, gyro_gain_y)]
        #[qproperty(f32, gyro_skew_x_from_y)]
        #[qproperty(f32, gyro_skew_y_from_x)]
        #[qproperty(QString, gyro_text)]
        #[qproperty(QString, accel_text)]
        #[qproperty(QString, quaternion_text)]
        #[qproperty(QString, gravity_text)]
        #[qproperty(QString, roll_text)]
        #[qproperty(QString, roll_confidence_text)]
        #[qproperty(QString, pre_filter_text)]
        #[qproperty(QString, pointer_output_text)]
        #[qproperty(QString, bias_text)]
        #[qproperty(QString, rest_text)]
        #[qproperty(QString, arm_sign_text)]
        #[qproperty(QString, last_interaction_text)]
        #[qproperty(QString, raw_channel_text)]
        #[qproperty(bool, roll_captured)]
        #[qproperty(bool, config_loaded)]
        #[qproperty(bool, myo_enabled)]
        #[qproperty(bool, leap_enabled)]
        #[qproperty(bool, connected)]
        #[qproperty(bool, engagement_required)]
        #[qproperty(bool, safety_double_tap_disable)]
        #[qproperty(i32, pose_hold_ms)]
        #[qproperty(QString, fist_action)]
        #[qproperty(QString, fingers_spread_action)]
        #[qproperty(QString, wave_in_action)]
        #[qproperty(QString, wave_out_action)]
        #[qproperty(QString, last_pose_hex_text)]
        #[qproperty(QString, custom_bindings_json)]
        #[qproperty(QString, scenario_cards_json)]
        #[qproperty(bool, calibration_active)]
        #[qproperty(QString, calibration_stage)]
        #[qproperty(f32, calibration_progress)]
        #[qproperty(QString, calibration_wait_reason)]
        #[qproperty(QString, mapping_prompt_title)]
        #[qproperty(QString, mapping_prompt_instruction)]
        #[qproperty(QString, mapping_review_text)]
        #[qproperty(bool, mapping_can_apply)]
        #[qproperty(bool, mapping_can_continue)]
        #[qproperty(bool, mapping_can_keep_current)]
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
        #[cxx_name = "resetDefaults"]
        fn reset_defaults(self: Pin<&mut HandrailAppModel>);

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

        #[qinvokable]
        #[cxx_name = "setPointingMode"]
        fn update_pointing_mode(self: Pin<&mut HandrailAppModel>, mode: &QString);

        #[qinvokable]
        #[cxx_name = "setGyroXAxis"]
        fn update_gyro_x_axis(self: Pin<&mut HandrailAppModel>, axis: &QString);

        #[qinvokable]
        #[cxx_name = "setGyroYAxis"]
        fn update_gyro_y_axis(self: Pin<&mut HandrailAppModel>, axis: &QString);

        #[qinvokable]
        #[cxx_name = "setGyroInvertX"]
        fn update_gyro_invert_x(self: Pin<&mut HandrailAppModel>, inverted: bool);

        #[qinvokable]
        #[cxx_name = "setGyroInvertY"]
        fn update_gyro_invert_y(self: Pin<&mut HandrailAppModel>, inverted: bool);

        #[qinvokable]
        #[cxx_name = "commitGyroGainX"]
        fn update_gyro_gain_x(self: Pin<&mut HandrailAppModel>, value: f32);

        #[qinvokable]
        #[cxx_name = "commitGyroGainY"]
        fn update_gyro_gain_y(self: Pin<&mut HandrailAppModel>, value: f32);

        #[qinvokable]
        #[cxx_name = "commitGyroSkewXFromY"]
        fn update_gyro_skew_x_from_y(self: Pin<&mut HandrailAppModel>, value: f32);

        #[qinvokable]
        #[cxx_name = "commitGyroSkewYFromX"]
        fn update_gyro_skew_y_from_x(self: Pin<&mut HandrailAppModel>, value: f32);

        #[qinvokable]
        #[cxx_name = "setEngagementRequired"]
        fn update_engagement_required(self: Pin<&mut HandrailAppModel>, required: bool);

        #[qinvokable]
        #[cxx_name = "setSafetyDoubleTapDisable"]
        fn update_safety_double_tap_disable(self: Pin<&mut HandrailAppModel>, enabled: bool);

        #[qinvokable]
        #[cxx_name = "commitPoseHoldMs"]
        fn update_pose_hold_ms(self: Pin<&mut HandrailAppModel>, value: f32);

        #[qinvokable]
        #[cxx_name = "setBuiltInBinding"]
        fn set_built_in_binding(self: Pin<&mut HandrailAppModel>, slot: &QString, action: &QString);

        #[qinvokable]
        #[cxx_name = "addCustomBinding"]
        fn add_custom_binding(
            self: Pin<&mut HandrailAppModel>,
            raw_hex: &QString,
            name: &QString,
            action: &QString,
        );

        #[qinvokable]
        #[cxx_name = "setCustomBindingAction"]
        fn set_custom_binding_action(
            self: Pin<&mut HandrailAppModel>,
            index: i32,
            action: &QString,
        );

        #[qinvokable]
        #[cxx_name = "removeCustomBinding"]
        fn remove_custom_binding(self: Pin<&mut HandrailAppModel>, index: i32);

        #[qinvokable]
        #[cxx_name = "startCalibration"]
        fn start_calibration(self: Pin<&mut HandrailAppModel>);

        #[qinvokable]
        #[cxx_name = "cancelCalibration"]
        fn cancel_calibration(self: Pin<&mut HandrailAppModel>);

        #[qinvokable]
        #[cxx_name = "restartCalibration"]
        fn restart_calibration(self: Pin<&mut HandrailAppModel>);

        #[qinvokable]
        #[cxx_name = "startLeapCalibration"]
        fn start_leap_calibration(self: Pin<&mut HandrailAppModel>);

        #[qinvokable]
        #[cxx_name = "cancelLeapCalibration"]
        fn cancel_leap_calibration(self: Pin<&mut HandrailAppModel>);

        #[qinvokable]
        #[cxx_name = "captureLeapCalibrationStep"]
        fn capture_leap_calibration_step(self: Pin<&mut HandrailAppModel>);

        #[qinvokable]
        #[cxx_name = "resetLeapCalibration"]
        fn reset_leap_calibration(self: Pin<&mut HandrailAppModel>);

        #[qinvokable]
        #[cxx_name = "advanceMappingPrompt"]
        fn advance_mapping_prompt(self: Pin<&mut HandrailAppModel>);

        #[qinvokable]
        #[cxx_name = "retakeMappingPrompt"]
        fn retake_mapping_prompt(self: Pin<&mut HandrailAppModel>);

        #[qinvokable]
        #[cxx_name = "applyMappingRecommendation"]
        fn apply_mapping_recommendation(self: Pin<&mut HandrailAppModel>);

        #[qinvokable]
        #[cxx_name = "keepCurrentMapping"]
        fn keep_current_mapping(self: Pin<&mut HandrailAppModel>);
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
    leap_preview_source_left: QString,
    leap_preview_source_right: QString,
    leap_frame_text: QString,
    leap_presence_text: QString,
    leap_centroid_text: QString,
    leap_confidence_text: QString,
    leap_absence_reason: QString,
    leap_signal_text: QString,
    leap_coverage_text: QString,
    leap_threshold_text: QString,
    leap_detector_summary: QString,
    leap_tracking_state: QString,
    leap_tracking_reason: QString,
    leap_shape_score_text: QString,
    leap_stereo_score_text: QString,
    leap_temporal_score_text: QString,
    leap_fingertip_text: QString,
    leap_calibration_step: QString,
    leap_calibration_progress: f32,
    leap_mouse_lock_text: QString,
    leap_fps_text: QString,
    battery_text: QString,
    sensitivity: f32,
    deadzone: f32,
    sharpness: f32,
    smoothness: f32,
    fast_move_responsiveness: f32,
    max_step: i32,
    pointing_mode: QString,
    gyro_x_axis: QString,
    gyro_y_axis: QString,
    gyro_invert_x: bool,
    gyro_invert_y: bool,
    gyro_gain_x: f32,
    gyro_gain_y: f32,
    gyro_skew_x_from_y: f32,
    gyro_skew_y_from_x: f32,
    gyro_text: QString,
    accel_text: QString,
    quaternion_text: QString,
    gravity_text: QString,
    roll_text: QString,
    roll_confidence_text: QString,
    pre_filter_text: QString,
    pointer_output_text: QString,
    bias_text: QString,
    rest_text: QString,
    arm_sign_text: QString,
    last_interaction_text: QString,
    raw_channel_text: QString,
    roll_captured: bool,
    config_loaded: bool,
    myo_enabled: bool,
    leap_enabled: bool,
    connected: bool,
    engagement_required: bool,
    safety_double_tap_disable: bool,
    pose_hold_ms: i32,
    fist_action: QString,
    fingers_spread_action: QString,
    wave_in_action: QString,
    wave_out_action: QString,
    last_pose_hex_text: QString,
    custom_bindings_json: QString,
    scenario_cards_json: QString,
    calibration_active: bool,
    calibration_stage: QString,
    calibration_progress: f32,
    calibration_wait_reason: QString,
    mapping_prompt_title: QString,
    mapping_prompt_instruction: QString,
    mapping_review_text: QString,
    mapping_can_apply: bool,
    mapping_can_continue: bool,
    mapping_can_keep_current: bool,
    leap_preview_source_generation: u64,
    command_tx: Option<mpsc::Sender<Command>>,
    state: GuiState,
}

impl Default for HandrailAppModelRust {
    fn default() -> Self {
        let state = GuiState::new();

        Self {
            connection_status: QString::from("booting"),
            active_mode: QString::from(OperatingMode::Disabled.as_str()),
            myo_state: QString::from("waiting"),
            leap_state: QString::from("waiting"),
            myo_message: QString::from("waiting for daemon device status"),
            leap_message: QString::from("waiting for daemon device status"),
            leap_preview_source_left: QString::from(""),
            leap_preview_source_right: QString::from(""),
            leap_frame_text: QString::from(
                "FRAME ------  SRC ----x----  PREVIEW ---x---  THRESH ---",
            ),
            leap_presence_text: QString::from("unknown"),
            leap_centroid_text: QString::from("--,--"),
            leap_confidence_text: QString::from("---%"),
            leap_absence_reason: QString::from("no Leap primitive detector frame yet"),
            leap_signal_text: QString::from("------"),
            leap_coverage_text: QString::from("---%"),
            leap_threshold_text: QString::from("---"),
            leap_detector_summary: QString::from("no Leap primitive detector frame yet"),
            leap_tracking_state: QString::from("No Hand"),
            leap_tracking_reason: QString::from("No calibrated Leap tracking frame yet"),
            leap_shape_score_text: QString::from("---%"),
            leap_stereo_score_text: QString::from("---%"),
            leap_temporal_score_text: QString::from("---%"),
            leap_fingertip_text: QString::from("--,--"),
            leap_calibration_step: QString::from("Idle"),
            leap_calibration_progress: 0.0,
            leap_mouse_lock_text: QString::from("Mouse Locked"),
            leap_fps_text: QString::from("capture -- · tracking -- · preview --"),
            battery_text: QString::from("--"),
            sensitivity: state.imu.sensitivity,
            deadzone: state.imu.deadzone_deg_s,
            sharpness: state.imu.curve_exponent,
            smoothness: state.imu.one_euro_min_cutoff,
            fast_move_responsiveness: state.imu.one_euro_beta,
            max_step: state.imu.max_delta,
            pointing_mode: QString::from(state.imu.pointing_mode.as_str()),
            gyro_x_axis: QString::from(state.imu.gyro_x_axis.as_str()),
            gyro_y_axis: QString::from(state.imu.gyro_y_axis.as_str()),
            gyro_invert_x: state.imu.gyro_invert_x,
            gyro_invert_y: state.imu.gyro_invert_y,
            gyro_gain_x: state.imu.gyro_gain_x,
            gyro_gain_y: state.imu.gyro_gain_y,
            gyro_skew_x_from_y: state.imu.gyro_skew_x_from_y,
            gyro_skew_y_from_x: state.imu.gyro_skew_y_from_x,
            gyro_text: QString::from("--.-, --.-, --.-"),
            accel_text: QString::from("--.--, --.--, --.--"),
            quaternion_text: QString::from("--.--, --.--, --.--, --.--"),
            gravity_text: QString::from("--.--, --.--, --.--"),
            roll_text: QString::from("--.- deg"),
            roll_confidence_text: QString::from("---%"),
            pre_filter_text: QString::from("--.-, --.-"),
            pointer_output_text: QString::from("dx --, dy -- · mouse --- · pointer --- · ---"),
            bias_text: QString::from("--.--, --.--, --.--"),
            rest_text: QString::from("unknown"),
            arm_sign_text: QString::from("x --, y --"),
            last_interaction_text: QString::from(state.last_interaction.as_str()),
            raw_channel_text: QString::from(state.last_raw_telemetry.as_str()),
            roll_captured: false,
            config_loaded: state.config_loaded,
            myo_enabled: true,
            leap_enabled: false,
            connected: false,
            engagement_required: state.gestures.engagement_required,
            safety_double_tap_disable: state.gestures.safety_double_tap_disable,
            pose_hold_ms: state.gestures.pose_hold_ms as i32,
            fist_action: QString::from(format_pose_action(state.gestures.bindings.fist)),
            fingers_spread_action: QString::from(format_pose_action(
                state.gestures.bindings.fingers_spread,
            )),
            wave_in_action: QString::from(format_pose_action(state.gestures.bindings.wave_in)),
            wave_out_action: QString::from(format_pose_action(state.gestures.bindings.wave_out)),
            last_pose_hex_text: QString::from(state.new_binding_hex.as_str()),
            custom_bindings_json: QString::from("[]"),
            scenario_cards_json: QString::from(state.scenario_cards_json().as_str()),
            calibration_active: false,
            calibration_stage: QString::from("Not Started"),
            calibration_progress: 0.0,
            calibration_wait_reason: QString::from(calibration_wait_reason(None).as_str()),
            mapping_prompt_title: QString::from("Baseline"),
            mapping_prompt_instruction: QString::from(
                "Start calibration to capture mapping prompts.",
            ),
            mapping_review_text: QString::from(state.mapping_review_text().as_str()),
            mapping_can_apply: false,
            mapping_can_continue: false,
            mapping_can_keep_current: false,
            leap_preview_source_generation: 0,
            command_tx: None,
            state,
        }
    }
}

impl HandrailAppModelRust {
    fn refresh_leap_preview_sources(&mut self) -> Option<LeapPreviewSources> {
        leap_preview_sources_for_generation(
            self.state.last_leap_preview.as_ref(),
            self.state.leap_preview_generation,
            &mut self.leap_preview_source_generation,
        )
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
        if !self.as_mut().can_commit_config_change() {
            return;
        }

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

    pub fn save_config(mut self: Pin<&mut Self>) {
        if !self.as_mut().can_commit_config_change() {
            return;
        }
        let commands = self.as_ref().rust().state.save_config_commands();
        self.send_commands(commands);
    }

    pub fn reset_defaults(mut self: Pin<&mut Self>) {
        if !self.as_mut().can_commit_config_change() {
            return;
        }

        let commands = self.as_mut().rust_mut().state.reset_defaults();
        self.as_mut().sync_myo_pointer_properties();
        self.as_mut().sync_gesture_properties();
        self.send_commands(commands);
    }

    pub fn update_sensitivity(mut self: Pin<&mut Self>, value: f32) {
        if !self.as_mut().can_commit_config_change() {
            return;
        }

        let commands = self.as_mut().rust_mut().state.set_sensitivity(value);
        self.as_mut().sync_myo_pointer_properties();
        self.send_commands(commands);
    }

    pub fn update_deadzone(mut self: Pin<&mut Self>, value: f32) {
        if !self.as_mut().can_commit_config_change() {
            return;
        }

        let commands = self.as_mut().rust_mut().state.set_deadzone(value);
        self.as_mut().sync_myo_pointer_properties();
        self.send_commands(commands);
    }

    pub fn update_sharpness(mut self: Pin<&mut Self>, value: f32) {
        if !self.as_mut().can_commit_config_change() {
            return;
        }

        let commands = self.as_mut().rust_mut().state.set_curve_exponent(value);
        self.as_mut().sync_myo_pointer_properties();
        self.send_commands(commands);
    }

    pub fn update_smoothness(mut self: Pin<&mut Self>, value: f32) {
        if !self.as_mut().can_commit_config_change() {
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
        if !self.as_mut().can_commit_config_change() {
            return;
        }

        let commands = self.as_mut().rust_mut().state.set_one_euro_beta(value);
        self.as_mut().sync_myo_pointer_properties();
        self.send_commands(commands);
    }

    pub fn update_max_step(mut self: Pin<&mut Self>, value: f32) {
        if !self.as_mut().can_commit_config_change() {
            return;
        }

        let commands = self.as_mut().rust_mut().state.set_max_delta(value);
        self.as_mut().sync_myo_pointer_properties();
        self.send_commands(commands);
    }

    pub fn update_pointing_mode(mut self: Pin<&mut Self>, mode: &QString) {
        let Some(mode) = PointingMode::parse(&mode.to_string()) else {
            self.as_mut()
                .set_connection_status(QString::from("invalid pointing mode"));
            return;
        };
        if !self.as_mut().can_commit_config_change() {
            return;
        }

        let commands = self.as_mut().rust_mut().state.set_pointing_mode(mode);
        self.as_mut().sync_myo_pointer_properties();
        self.send_commands(commands);
    }

    pub fn update_gyro_x_axis(mut self: Pin<&mut Self>, axis: &QString) {
        let Some(axis) = GyroAxis::parse(&axis.to_string()) else {
            self.as_mut()
                .set_connection_status(QString::from("invalid gyro X axis"));
            return;
        };
        if !self.as_mut().can_commit_config_change() {
            return;
        }

        let commands = self.as_mut().rust_mut().state.set_gyro_x_axis(axis);
        self.as_mut().sync_myo_pointer_properties();
        self.send_commands(commands);
    }

    pub fn update_gyro_y_axis(mut self: Pin<&mut Self>, axis: &QString) {
        let Some(axis) = GyroAxis::parse(&axis.to_string()) else {
            self.as_mut()
                .set_connection_status(QString::from("invalid gyro Y axis"));
            return;
        };
        if !self.as_mut().can_commit_config_change() {
            return;
        }

        let commands = self.as_mut().rust_mut().state.set_gyro_y_axis(axis);
        self.as_mut().sync_myo_pointer_properties();
        self.send_commands(commands);
    }

    pub fn update_gyro_invert_x(mut self: Pin<&mut Self>, inverted: bool) {
        if !self.as_mut().can_commit_config_change() {
            return;
        }

        let commands = self.as_mut().rust_mut().state.set_gyro_invert_x(inverted);
        self.as_mut().sync_myo_pointer_properties();
        self.send_commands(commands);
    }

    pub fn update_gyro_invert_y(mut self: Pin<&mut Self>, inverted: bool) {
        if !self.as_mut().can_commit_config_change() {
            return;
        }

        let commands = self.as_mut().rust_mut().state.set_gyro_invert_y(inverted);
        self.as_mut().sync_myo_pointer_properties();
        self.send_commands(commands);
    }

    pub fn update_gyro_gain_x(mut self: Pin<&mut Self>, value: f32) {
        if !self.as_mut().can_commit_config_change() {
            return;
        }

        let commands = self.as_mut().rust_mut().state.set_gyro_gain_x(value);
        self.as_mut().sync_myo_pointer_properties();
        self.send_commands(commands);
    }

    pub fn update_gyro_gain_y(mut self: Pin<&mut Self>, value: f32) {
        if !self.as_mut().can_commit_config_change() {
            return;
        }

        let commands = self.as_mut().rust_mut().state.set_gyro_gain_y(value);
        self.as_mut().sync_myo_pointer_properties();
        self.send_commands(commands);
    }

    pub fn update_gyro_skew_x_from_y(mut self: Pin<&mut Self>, value: f32) {
        if !self.as_mut().can_commit_config_change() {
            return;
        }

        let commands = self.as_mut().rust_mut().state.set_gyro_skew_x_from_y(value);
        self.as_mut().sync_myo_pointer_properties();
        self.send_commands(commands);
    }

    pub fn update_gyro_skew_y_from_x(mut self: Pin<&mut Self>, value: f32) {
        if !self.as_mut().can_commit_config_change() {
            return;
        }

        let commands = self.as_mut().rust_mut().state.set_gyro_skew_y_from_x(value);
        self.as_mut().sync_myo_pointer_properties();
        self.send_commands(commands);
    }

    pub fn update_engagement_required(mut self: Pin<&mut Self>, required: bool) {
        if !self.as_mut().can_commit_config_change() {
            return;
        }

        let commands = self
            .as_mut()
            .rust_mut()
            .state
            .set_engagement_required(required);
        self.as_mut().sync_gesture_properties();
        self.send_commands(commands);
    }

    pub fn update_safety_double_tap_disable(mut self: Pin<&mut Self>, enabled: bool) {
        if !self.as_mut().can_commit_config_change() {
            return;
        }

        let commands = self
            .as_mut()
            .rust_mut()
            .state
            .set_safety_double_tap_disable(enabled);
        self.as_mut().sync_gesture_properties();
        self.send_commands(commands);
    }

    pub fn update_pose_hold_ms(mut self: Pin<&mut Self>, value: f32) {
        if !self.as_mut().can_commit_config_change() {
            return;
        }

        let commands = self.as_mut().rust_mut().state.set_pose_hold_ms(value);
        self.as_mut().sync_gesture_properties();
        self.send_commands(commands);
    }

    pub fn set_built_in_binding(mut self: Pin<&mut Self>, slot: &QString, action: &QString) {
        let slot = match slot.to_string().as_str() {
            "fist" => BindingSlot::Fist,
            "fingers_spread" => BindingSlot::FingersSpread,
            "wave_in" => BindingSlot::WaveIn,
            "wave_out" => BindingSlot::WaveOut,
            _ => {
                self.as_mut()
                    .set_connection_status(QString::from("invalid gesture slot"));
                return;
            }
        };
        if !self.as_mut().can_commit_config_change() {
            return;
        }

        let commands = self
            .as_mut()
            .rust_mut()
            .state
            .set_binding_action(slot, parse_pose_action(&action.to_string()));
        self.as_mut().sync_gesture_properties();
        self.send_commands(commands);
    }

    pub fn add_custom_binding(
        mut self: Pin<&mut Self>,
        raw_hex: &QString,
        name: &QString,
        action: &QString,
    ) {
        if !self.as_mut().can_commit_config_change() {
            return;
        }

        let Some(raw_hex) = parse_pose_hex(&raw_hex.to_string()) else {
            self.as_mut()
                .set_connection_status(QString::from("invalid custom pose hex"));
            return;
        };

        let commands = self.as_mut().rust_mut().state.add_custom_binding(
            raw_hex,
            name.to_string(),
            parse_pose_action(&action.to_string()),
        );
        self.as_mut().sync_gesture_properties();
        self.send_commands(commands);
    }

    pub fn set_custom_binding_action(mut self: Pin<&mut Self>, index: i32, action: &QString) {
        let Ok(index) = usize::try_from(index) else {
            self.as_mut()
                .set_connection_status(QString::from("invalid custom binding index"));
            return;
        };
        if !self.as_mut().can_commit_config_change() {
            return;
        }

        let commands = self.as_mut().rust_mut().state.set_binding_action(
            BindingSlot::Custom(index),
            parse_pose_action(&action.to_string()),
        );
        self.as_mut().sync_gesture_properties();
        self.send_commands(commands);
    }

    pub fn remove_custom_binding(mut self: Pin<&mut Self>, index: i32) {
        let Ok(index) = usize::try_from(index) else {
            self.as_mut()
                .set_connection_status(QString::from("invalid custom binding index"));
            return;
        };
        if !self.as_mut().can_commit_config_change() {
            return;
        }

        let commands = self.as_mut().rust_mut().state.remove_custom_binding(index);
        self.as_mut().sync_gesture_properties();
        self.send_commands(commands);
    }

    pub fn start_calibration(mut self: Pin<&mut Self>) {
        let started = self.as_mut().rust_mut().state.start_calibration();
        if !started {
            self.as_mut()
                .set_connection_status(QString::from("waiting for daemon config"));
            return;
        }
        self.as_mut().sync_calibration_properties();
    }

    pub fn cancel_calibration(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().state.cancel_calibration();
        self.as_mut().sync_calibration_properties();
    }

    pub fn restart_calibration(mut self: Pin<&mut Self>) {
        let restarted = self.as_mut().rust_mut().state.start_calibration();
        if !restarted {
            self.as_mut()
                .set_connection_status(QString::from("waiting for daemon config"));
            return;
        }
        self.as_mut().sync_calibration_properties();
    }

    pub fn start_leap_calibration(self: Pin<&mut Self>) {
        let commands = self.as_ref().rust().state.start_leap_calibration();
        self.send_commands(commands);
    }

    pub fn cancel_leap_calibration(self: Pin<&mut Self>) {
        let commands = self.as_ref().rust().state.cancel_leap_calibration();
        self.send_commands(commands);
    }

    pub fn capture_leap_calibration_step(self: Pin<&mut Self>) {
        let commands = self.as_ref().rust().state.capture_leap_calibration_step();
        self.send_commands(commands);
    }

    pub fn reset_leap_calibration(self: Pin<&mut Self>) {
        let commands = self.as_ref().rust().state.reset_leap_calibration();
        self.send_commands(commands);
    }

    pub fn advance_mapping_prompt(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().state.advance_mapping_prompt();
        self.as_mut().sync_calibration_properties();
    }

    pub fn retake_mapping_prompt(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().state.retake_mapping_prompt();
        self.as_mut().sync_calibration_properties();
    }

    pub fn apply_mapping_recommendation(mut self: Pin<&mut Self>) {
        if !self.as_mut().can_commit_config_change() {
            self.as_mut().sync_calibration_properties();
            return;
        }
        let commands = self
            .as_mut()
            .rust_mut()
            .state
            .apply_mapping_recommendation();
        self.as_mut().sync_myo_pointer_properties();
        self.as_mut().sync_calibration_properties();
        self.send_commands(commands);
    }

    pub fn keep_current_mapping(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().state.keep_current_mapping();
        self.as_mut().sync_calibration_properties();
    }

    fn apply_telemetry(mut self: Pin<&mut Self>, telemetry: Telemetry) {
        self.as_mut().rust_mut().state.apply_telemetry(telemetry);
        self.as_mut().sync_task4_properties();
        self.as_mut().sync_myo_pointer_properties();
        self.as_mut().sync_leap_properties();
        self.as_mut().sync_gesture_properties();
        self.as_mut().sync_scenario_properties();
        self.as_mut().sync_calibration_properties();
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
            pointer_output_text,
            bias_text,
            rest_text,
            arm_sign_text,
            last_interaction_text,
            raw_channel_text,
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
                QString::from(pointer_output_text(telemetry).as_str()),
                QString::from(format_vec3(telemetry.map(|i| i.bias_gyro)).as_str()),
                QString::from(rest_text(telemetry).as_str()),
                QString::from(arm_sign_text(telemetry).as_str()),
                QString::from(state.last_interaction.as_str()),
                QString::from(state.last_raw_telemetry.as_str()),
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
        self.as_mut().set_pointer_output_text(pointer_output_text);
        self.as_mut().set_bias_text(bias_text);
        self.as_mut().set_rest_text(rest_text);
        self.as_mut().set_arm_sign_text(arm_sign_text);
        self.as_mut()
            .set_last_interaction_text(last_interaction_text);
        self.as_mut().set_raw_channel_text(raw_channel_text);
        self.as_mut().set_roll_captured(roll_captured);
        self.as_mut().set_config_loaded(config_loaded);

        let (
            gyro_x_axis,
            gyro_y_axis,
            gyro_invert_x,
            gyro_invert_y,
            gyro_gain_x,
            gyro_gain_y,
            gyro_skew_x_from_y,
            gyro_skew_y_from_x,
        ) = {
            let this = self.as_ref();
            let imu = &this.rust().state.imu;
            (
                QString::from(imu.gyro_x_axis.as_str()),
                QString::from(imu.gyro_y_axis.as_str()),
                imu.gyro_invert_x,
                imu.gyro_invert_y,
                imu.gyro_gain_x,
                imu.gyro_gain_y,
                imu.gyro_skew_x_from_y,
                imu.gyro_skew_y_from_x,
            )
        };

        self.as_mut().set_gyro_x_axis(gyro_x_axis);
        self.as_mut().set_gyro_y_axis(gyro_y_axis);
        self.as_mut().set_gyro_invert_x(gyro_invert_x);
        self.as_mut().set_gyro_invert_y(gyro_invert_y);
        self.as_mut().set_gyro_gain_x(gyro_gain_x);
        self.as_mut().set_gyro_gain_y(gyro_gain_y);
        self.as_mut().set_gyro_skew_x_from_y(gyro_skew_x_from_y);
        self.as_mut().set_gyro_skew_y_from_x(gyro_skew_y_from_x);
    }

    fn sync_leap_properties(mut self: Pin<&mut Self>) {
        let (preview_sources, frame_text, diagnostics, tracking_texts) = {
            let mut rust = self.as_mut().rust_mut();
            let preview_sources = rust.refresh_leap_preview_sources();
            let state = &rust.state;
            let preview = state.last_leap_preview.as_ref();
            let primitive = state.last_leap_primitives.as_ref();
            let tracking = state.last_leap_tracking.as_ref();

            (
                preview_sources,
                QString::from(leap_frame_text(preview).as_str()),
                leap_diagnostic_texts(primitive),
                leap_tracking_texts(tracking),
            )
        };

        if let Some(sources) = preview_sources {
            self.as_mut()
                .set_leap_preview_source_left(QString::from(sources.left.as_str()));
            self.as_mut()
                .set_leap_preview_source_right(QString::from(sources.right.as_str()));
        }
        self.as_mut().set_leap_frame_text(frame_text);
        self.as_mut()
            .set_leap_presence_text(QString::from(diagnostics.presence.as_str()));
        self.as_mut()
            .set_leap_centroid_text(QString::from(diagnostics.centroid.as_str()));
        self.as_mut()
            .set_leap_confidence_text(QString::from(diagnostics.confidence.as_str()));
        self.as_mut()
            .set_leap_absence_reason(QString::from(diagnostics.absence_reason.as_str()));
        self.as_mut()
            .set_leap_signal_text(QString::from(diagnostics.signal.as_str()));
        self.as_mut()
            .set_leap_coverage_text(QString::from(diagnostics.coverage.as_str()));
        self.as_mut()
            .set_leap_threshold_text(QString::from(diagnostics.threshold.as_str()));
        self.as_mut()
            .set_leap_detector_summary(QString::from(diagnostics.summary.as_str()));
        self.as_mut()
            .set_leap_tracking_state(QString::from(tracking_texts.state.as_str()));
        self.as_mut()
            .set_leap_tracking_reason(QString::from(tracking_texts.reason.as_str()));
        self.as_mut()
            .set_leap_shape_score_text(QString::from(tracking_texts.shape_score.as_str()));
        self.as_mut()
            .set_leap_stereo_score_text(QString::from(tracking_texts.stereo_score.as_str()));
        self.as_mut()
            .set_leap_temporal_score_text(QString::from(tracking_texts.temporal_score.as_str()));
        self.as_mut()
            .set_leap_fingertip_text(QString::from(tracking_texts.fingertip.as_str()));
        self.as_mut()
            .set_leap_calibration_step(QString::from(tracking_texts.calibration_step.as_str()));
        self.as_mut()
            .set_leap_calibration_progress(tracking_texts.calibration_progress);
        self.as_mut()
            .set_leap_mouse_lock_text(QString::from(tracking_texts.mouse_lock.as_str()));
        self.as_mut()
            .set_leap_fps_text(QString::from(tracking_texts.fps.as_str()));
    }

    fn sync_gesture_properties(mut self: Pin<&mut Self>) {
        let (
            engagement_required,
            safety_double_tap_disable,
            pose_hold_ms,
            fist_action,
            fingers_spread_action,
            wave_in_action,
            wave_out_action,
            last_pose_hex_text,
            custom_bindings_json,
        ) = {
            let this = self.as_ref();
            let state = &this.rust().state;
            let bindings = &state.gestures.bindings;

            (
                state.gestures.engagement_required,
                state.gestures.safety_double_tap_disable,
                state.gestures.pose_hold_ms as i32,
                QString::from(format_pose_action(bindings.fist)),
                QString::from(format_pose_action(bindings.fingers_spread)),
                QString::from(format_pose_action(bindings.wave_in)),
                QString::from(format_pose_action(bindings.wave_out)),
                QString::from(
                    state
                        .last_pose_hex
                        .map(|raw| format!("{:#06x}", raw))
                        .unwrap_or_else(|| state.new_binding_hex.clone())
                        .as_str(),
                ),
                QString::from(custom_bindings_json(state).as_str()),
            )
        };

        self.as_mut().set_engagement_required(engagement_required);
        self.as_mut()
            .set_safety_double_tap_disable(safety_double_tap_disable);
        self.as_mut().set_pose_hold_ms(pose_hold_ms);
        self.as_mut().set_fist_action(fist_action);
        self.as_mut()
            .set_fingers_spread_action(fingers_spread_action);
        self.as_mut().set_wave_in_action(wave_in_action);
        self.as_mut().set_wave_out_action(wave_out_action);
        self.as_mut().set_last_pose_hex_text(last_pose_hex_text);
        self.as_mut().set_custom_bindings_json(custom_bindings_json);
    }

    fn sync_scenario_properties(mut self: Pin<&mut Self>) {
        let scenario_cards_json = {
            let this = self.as_ref();
            QString::from(this.rust().state.scenario_cards_json().as_str())
        };

        self.as_mut().set_scenario_cards_json(scenario_cards_json);
    }

    fn sync_calibration_properties(mut self: Pin<&mut Self>) {
        let (
            active,
            stage,
            progress,
            wait_reason,
            prompt_title_text,
            prompt_instruction_text,
            review_text,
            can_apply,
            can_continue,
            can_keep_current,
        ) = {
            let this = self.as_ref();
            let state = &this.rust().state;
            let calibration_stage = state.calibration_stage.as_ref();
            let (
                prompt_title_text,
                prompt_instruction_text,
                can_apply,
                can_continue,
                can_keep_current,
            ) = match calibration_stage {
                Some(CalibrationStage::MappingLab { lab }) => (
                    prompt_title(lab.current_prompt()).to_string(),
                    prompt_instruction(lab.current_prompt()).to_string(),
                    state.config_loaded && lab.can_apply(),
                    state.config_loaded && lab.can_continue(),
                    state.config_loaded && lab.can_keep_current(),
                ),
                Some(CalibrationStage::Done) => (
                    "Complete".to_string(),
                    "Mapping workflow complete.".to_string(),
                    false,
                    false,
                    false,
                ),
                _ => (
                    "Baseline".to_string(),
                    "Start calibration to capture mapping prompts.".to_string(),
                    false,
                    false,
                    false,
                ),
            };

            (
                calibration_stage.is_some(),
                calibration_stage
                    .map(|stage| stage.label().to_string())
                    .unwrap_or_else(|| "Not Started".to_string()),
                calibration_stage
                    .map(CalibrationStage::progress)
                    .unwrap_or(0.0),
                calibration_wait_reason(calibration_stage),
                prompt_title_text,
                prompt_instruction_text,
                state.mapping_review_text(),
                can_apply,
                can_continue,
                can_keep_current,
            )
        };

        self.as_mut().set_calibration_active(active);
        self.as_mut()
            .set_calibration_stage(QString::from(stage.as_str()));
        self.as_mut().set_calibration_progress(progress);
        self.as_mut()
            .set_calibration_wait_reason(QString::from(wait_reason.as_str()));
        self.as_mut()
            .set_mapping_prompt_title(QString::from(prompt_title_text.as_str()));
        self.as_mut()
            .set_mapping_prompt_instruction(QString::from(prompt_instruction_text.as_str()));
        self.as_mut()
            .set_mapping_review_text(QString::from(review_text.as_str()));
        self.as_mut().set_mapping_can_apply(can_apply);
        self.as_mut().set_mapping_can_continue(can_continue);
        self.as_mut().set_mapping_can_keep_current(can_keep_current);
    }

    fn can_commit_config_change(mut self: Pin<&mut Self>) -> bool {
        if self.as_ref().rust().state.config_writes_ready() {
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

        if !try_send_command_batch(&command_tx, commands) {
            self.as_mut()
                .set_connection_status(QString::from("ipc command queue full"));
        }
    }
}

fn try_send_command_batch(command_tx: &mpsc::Sender<Command>, commands: Vec<Command>) -> bool {
    if commands.is_empty() {
        return true;
    }

    let Ok(mut permits) = command_tx.try_reserve_many(commands.len()) else {
        return false;
    };

    for command in commands {
        let Some(permit) = permits.next() else {
            return false;
        };
        permit.send(command);
    }

    true
}

impl cxx_qt::Initialize for ffi::HandrailAppModel {
    fn initialize(mut self: Pin<&mut Self>) {
        let (command_tx, command_rx) = mpsc::channel(32);
        let (telemetry_tx, mut telemetry_rx) = mpsc::channel(32);
        self.as_mut().rust_mut().command_tx = Some(command_tx);
        self.as_mut().sync_task4_properties();
        self.as_mut().sync_myo_pointer_properties();
        self.as_mut().sync_leap_properties();
        self.as_mut().sync_gesture_properties();
        self.as_mut().sync_scenario_properties();
        self.as_mut().sync_calibration_properties();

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

fn pointer_output_text(telemetry: Option<&crate::ipc::ImuTelemetry>) -> String {
    telemetry
        .map(|imu| {
            format!(
                "dx {}, dy {} · mouse {} · pointer {} · {}",
                imu.dx,
                imu.dy,
                if imu.mouse_active { "active" } else { "idle" },
                if imu.pointer_active { "active" } else { "idle" },
                if imu.engaged { "engaged" } else { "open" },
            )
        })
        .unwrap_or_else(|| "dx --, dy -- · mouse --- · pointer --- · ---".to_string())
}

fn rest_text(telemetry: Option<&crate::ipc::ImuTelemetry>) -> String {
    telemetry
        .map(|imu| {
            if imu.at_rest {
                "at rest".to_string()
            } else {
                "moving".to_string()
            }
        })
        .unwrap_or_else(|| "unknown".to_string())
}

fn arm_sign_text(telemetry: Option<&crate::ipc::ImuTelemetry>) -> String {
    telemetry
        .map(|imu| format!("x {:+.0}, y {:+.0}", imu.arm_sign_x, imu.arm_sign_y))
        .unwrap_or_else(|| "x --, y --".to_string())
}

struct LeapPreviewSources {
    left: String,
    right: String,
}

fn leap_preview_sources_for_generation(
    preview: Option<&LeapPreviewTelemetry>,
    generation: u64,
    last_generation: &mut u64,
) -> Option<LeapPreviewSources> {
    let Some(preview) = preview else {
        if *last_generation == 0 {
            return None;
        }

        *last_generation = 0;
        return Some(LeapPreviewSources {
            left: String::new(),
            right: String::new(),
        });
    };

    if generation != 0 && generation == *last_generation {
        return None;
    }

    *last_generation = generation;
    Some(LeapPreviewSources {
        left: leap_preview_source(preview, true),
        right: leap_preview_source(preview, false),
    })
}

struct LeapDiagnosticTexts {
    presence: String,
    centroid: String,
    confidence: String,
    absence_reason: String,
    signal: String,
    coverage: String,
    threshold: String,
    summary: String,
}

fn leap_diagnostic_texts(primitive: Option<&LeapPrimitiveTelemetry>) -> LeapDiagnosticTexts {
    LeapDiagnosticTexts {
        presence: leap_presence_text(primitive),
        centroid: leap_centroid_text(primitive),
        confidence: percent_text(primitive.map(|primitive| primitive.confidence)),
        absence_reason: leap_absence_reason(primitive),
        signal: primitive
            .map(|primitive| primitive.signal_pixels.to_string())
            .unwrap_or_else(|| "------".to_string()),
        coverage: percent_text(primitive.map(|primitive| primitive.coverage)),
        threshold: primitive
            .map(|primitive| primitive.threshold.to_string())
            .unwrap_or_else(|| "---".to_string()),
        summary: leap_detector_summary(primitive),
    }
}

struct LeapTrackingTexts {
    state: String,
    reason: String,
    shape_score: String,
    stereo_score: String,
    temporal_score: String,
    fingertip: String,
    calibration_step: String,
    calibration_progress: f32,
    mouse_lock: String,
    fps: String,
}

fn leap_tracking_texts(tracking: Option<&LeapTrackingTelemetry>) -> LeapTrackingTexts {
    LeapTrackingTexts {
        state: tracking
            .map(|tracking| tracking.state.label().to_string())
            .unwrap_or_else(|| "No Hand".to_string()),
        reason: tracking
            .map(|tracking| tracking.reason.clone())
            .unwrap_or_else(|| "No calibrated Leap tracking frame yet".to_string()),
        shape_score: tracking
            .map(|tracking| score_text(tracking.shape_score))
            .unwrap_or_else(|| "---%".to_string()),
        stereo_score: tracking
            .map(|tracking| score_text(tracking.stereo_score))
            .unwrap_or_else(|| "---%".to_string()),
        temporal_score: tracking
            .map(|tracking| score_text(tracking.temporal_score))
            .unwrap_or_else(|| "---%".to_string()),
        fingertip: leap_fingertip_text(tracking),
        calibration_step: tracking
            .map(|tracking| tracking.calibration_step.label().to_string())
            .unwrap_or_else(|| "Idle".to_string()),
        calibration_progress: tracking
            .map(|tracking| tracking.calibration_progress)
            .unwrap_or(0.0),
        mouse_lock: if tracking.map_or(true, |tracking| tracking.mouse_locked) {
            "Mouse Locked".to_string()
        } else {
            "Mouse Unlocked".to_string()
        },
        fps: leap_fps_text(tracking),
    }
}

fn leap_preview_source(preview: &LeapPreviewTelemetry, left: bool) -> String {
    let pixels = if left {
        &preview.left_rgba
    } else {
        &preview.right_rgba
    };
    rgba_to_bmp_data_url(
        pixels,
        preview.preview_width,
        preview.preview_height,
        preview.frame,
        if left { 1 } else { 2 },
    )
}

fn leap_frame_text(preview: Option<&LeapPreviewTelemetry>) -> String {
    preview
        .map(|preview| {
            format!(
                "FRAME {:>6}  SRC {:>4}x{:<4}  PREVIEW {:>3}x{:<3}  THRESH {:>3}",
                preview.frame,
                preview.source_width,
                preview.source_height,
                preview.preview_width,
                preview.preview_height,
                preview.threshold,
            )
        })
        .unwrap_or_else(|| "FRAME ------  SRC ----x----  PREVIEW ---x---  THRESH ---".to_string())
}

fn leap_presence_text(primitive: Option<&LeapPrimitiveTelemetry>) -> String {
    primitive
        .map(|primitive| {
            if primitive.presence {
                "present".to_string()
            } else {
                "absent".to_string()
            }
        })
        .unwrap_or_else(|| "unknown".to_string())
}

fn leap_centroid_text(primitive: Option<&LeapPrimitiveTelemetry>) -> String {
    primitive
        .filter(|primitive| primitive.presence)
        .map(|primitive| format!("{:.2},{:.2}", primitive.centroid_x, primitive.centroid_y))
        .unwrap_or_else(|| "--,--".to_string())
}

fn leap_absence_reason(primitive: Option<&LeapPrimitiveTelemetry>) -> String {
    match primitive {
        Some(primitive) if primitive.presence => "hand present".to_string(),
        Some(primitive) => primitive
            .absent_reason
            .map(|reason| reason.as_str().to_string())
            .unwrap_or_else(|| "unknown".to_string()),
        None => "no Leap primitive detector frame yet".to_string(),
    }
}

fn leap_detector_summary(primitive: Option<&LeapPrimitiveTelemetry>) -> String {
    let Some(primitive) = primitive else {
        return "no Leap primitive detector frame yet".to_string();
    };

    if primitive.presence {
        let bounds = primitive
            .bounding_box
            .map(|bounds| {
                format!(
                    "bbox {}:{}-{}:{}",
                    bounds.min_x, bounds.min_y, bounds.max_x, bounds.max_y
                )
            })
            .unwrap_or_else(|| "bbox --:---:--".to_string());

        format!(
            "frame {:>6}, present, signal {:>6}, {}, mean {:>5.1}, max {:>3}",
            primitive.frame,
            primitive.signal_pixels,
            bounds,
            primitive.mean_luma,
            primitive.max_luma
        )
    } else {
        let reason = primitive
            .absent_reason
            .map(|reason| reason.as_str())
            .unwrap_or("unknown");
        format!(
            "frame {:>6}, absent: {}, signal {:>6}, mean {:>5.1}, max {:>3}",
            primitive.frame,
            reason,
            primitive.signal_pixels,
            primitive.mean_luma,
            primitive.max_luma
        )
    }
}

fn score_text(value: f32) -> String {
    format!("{:.0}%", value.clamp(0.0, 1.0) * 100.0)
}

fn leap_fingertip_text(tracking: Option<&LeapTrackingTelemetry>) -> String {
    tracking
        .and_then(|tracking| tracking.fingertip)
        .map(|fingertip| format!("{:.2},{:.2}", fingertip.x, fingertip.y))
        .unwrap_or_else(|| "--,--".to_string())
}

fn leap_fps_text(tracking: Option<&LeapTrackingTelemetry>) -> String {
    tracking
        .map(|tracking| {
            format!(
                "capture {:.1} · tracking {:.1} · preview {:.1}",
                tracking.capture_fps, tracking.tracking_fps, tracking.preview_fps,
            )
        })
        .unwrap_or_else(|| "capture -- · tracking -- · preview --".to_string())
}

fn percent_text(value: Option<f32>) -> String {
    value
        .map(|value| format!("{:.0}%", value * 100.0))
        .unwrap_or_else(|| "---%".to_string())
}

fn custom_bindings_json(state: &GuiState) -> String {
    let mut out = String::from("[");
    for (index, binding) in state.gestures.bindings.custom.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str("{\"raw_hex\":\"");
        out.push_str(format!("{:#06x}", binding.raw_hex).as_str());
        out.push_str("\",\"name\":\"");
        out.push_str(escape_json_string(binding.name.as_str()).as_str());
        out.push_str("\",\"action\":\"");
        out.push_str(format_pose_action(binding.action));
        out.push_str("\"}");
    }
    out.push(']');
    out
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

fn rgba_to_bmp_data_url(pixels: &[u8], width: u32, height: u32, frame: u64, eye: u32) -> String {
    let Some(pixel_count) = (width as usize).checked_mul(height as usize) else {
        return String::new();
    };
    let Some(expected_len) = pixel_count.checked_mul(4) else {
        return String::new();
    };
    if width == 0 || height == 0 || pixels.len() != expected_len {
        return String::new();
    }
    if width > i32::MAX as u32 || height > i32::MAX as u32 {
        return String::new();
    }

    let pixel_bytes = expected_len;
    let Some(file_size) = 54usize.checked_add(pixel_bytes) else {
        return String::new();
    };
    let Ok(file_size_u32) = u32::try_from(file_size) else {
        return String::new();
    };
    let Ok(pixel_bytes_u32) = u32::try_from(pixel_bytes) else {
        return String::new();
    };

    let mut bmp = Vec::with_capacity(file_size);
    bmp.extend_from_slice(b"BM");
    push_u32(&mut bmp, file_size_u32);
    let stamp = (frame as u32).wrapping_mul(16_777_619) ^ eye;
    push_u16(&mut bmp, stamp as u16);
    push_u16(&mut bmp, (stamp >> 16) as u16);
    push_u32(&mut bmp, 54);

    push_u32(&mut bmp, 40);
    push_i32(&mut bmp, width as i32);
    push_i32(&mut bmp, -(height as i32));
    push_u16(&mut bmp, 1);
    push_u16(&mut bmp, 32);
    push_u32(&mut bmp, 0);
    push_u32(&mut bmp, pixel_bytes_u32);
    push_i32(&mut bmp, 2835);
    push_i32(&mut bmp, 2835);
    push_u32(&mut bmp, 0);
    push_u32(&mut bmp, 0);

    for rgba in pixels.chunks_exact(4) {
        bmp.extend_from_slice(&[rgba[2], rgba[1], rgba[0], rgba[3]]);
    }

    format!("data:image/bmp;base64,{}", base64_encode(&bmp))
}

fn push_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_i32(out: &mut Vec<u8>, value: i32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut encoded = String::with_capacity(bytes.len().div_ceil(3) * 4);

    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);

        encoded.push(TABLE[(b0 >> 2) as usize] as char);
        encoded.push(TABLE[(((b0 & 0b0000_0011) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            encoded.push(TABLE[(((b1 & 0b0000_1111) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            encoded.push('=');
        }
        if chunk.len() > 2 {
            encoded.push(TABLE[(b2 & 0b0011_1111) as usize] as char);
        } else {
            encoded.push('=');
        }
    }

    encoded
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
            state: QString::from("waiting"),
            message: QString::from("waiting for daemon device status"),
            enabled: default_enabled,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::GestureConfig;
    use crate::ipc::ImuTelemetry;
    use crate::spatial::{
        LeapAbsentReason, LeapBoundingBox, LeapCalibrationStep, LeapFingerTarget,
        LeapPreviewTelemetry, LeapTrackingState, LeapTrackingTelemetry,
    };
    use std::collections::BTreeSet;

    #[derive(Debug, PartialEq, Eq)]
    struct BridgeAuditReport {
        unused_properties: Vec<String>,
        unused_invokables: Vec<String>,
        missing_references: Vec<String>,
    }

    const INTENTIONAL_UNREFERENCED_PROPERTIES: &[&str] = &[];
    const INTENTIONAL_UNREFERENCED_INVOKABLES: &[&str] = &[];

    fn bridge_audit_report() -> BridgeAuditReport {
        let bridge_source = include_str!("qobjects.rs")
            .split_once("#[cfg(test)]\nmod tests")
            .map(|(production_source, _)| production_source)
            .unwrap_or_else(|| include_str!("qobjects.rs"));
        let qml_source = [
            include_str!("../../qml/Handrail/Main.qml"),
            include_str!("../../qml/Handrail/Theme.qml"),
            include_str!("../../qml/Handrail/components/FineSlider.qml"),
            include_str!("../../qml/Handrail/components/GestureBindings.qml"),
            include_str!("../../qml/Handrail/components/LeapPreview.qml"),
            include_str!("../../qml/Handrail/components/MarqueeText.qml"),
            include_str!("../../qml/Handrail/components/MetricCard.qml"),
            include_str!("../../qml/Handrail/components/ScenarioCard.qml"),
            include_str!("../../qml/Handrail/components/StatusChip.qml"),
            include_str!("../../qml/Handrail/components/TelemetryRow.qml"),
            include_str!("../../qml/Handrail/pages/CalibrationPage.qml"),
            include_str!("../../qml/Handrail/pages/MissionControlPage.qml"),
            include_str!("../../qml/Handrail/pages/ScenarioLabPage.qml"),
        ]
        .join("\n");

        audit_bridge_usage(bridge_source, &qml_source)
    }

    fn audit_bridge_usage(bridge_source: &str, qml_source: &str) -> BridgeAuditReport {
        let properties = exposed_qproperties(bridge_source);
        let invokables = exposed_qinvokables(bridge_source);
        let references = qml_app_model_references(qml_source);
        let intentional_properties = INTENTIONAL_UNREFERENCED_PROPERTIES
            .iter()
            .map(|name| name.to_string())
            .collect::<BTreeSet<_>>();
        let intentional_invokables = INTENTIONAL_UNREFERENCED_INVOKABLES
            .iter()
            .map(|name| name.to_string())
            .collect::<BTreeSet<_>>();
        let exposed = properties
            .iter()
            .chain(invokables.iter())
            .cloned()
            .collect::<BTreeSet<_>>();

        BridgeAuditReport {
            unused_properties: properties
                .difference(&references)
                .filter(|name| !intentional_properties.contains(*name))
                .cloned()
                .collect::<Vec<_>>(),
            unused_invokables: invokables
                .difference(&references)
                .filter(|name| !intentional_invokables.contains(*name))
                .cloned()
                .collect::<Vec<_>>(),
            missing_references: references.difference(&exposed).cloned().collect::<Vec<_>>(),
        }
    }

    fn exposed_qproperties(source: &str) -> BTreeSet<String> {
        source
            .lines()
            .filter_map(|line| {
                let declaration = line.trim().strip_prefix("#[qproperty(")?;
                let declaration = declaration.strip_suffix(")]")?;
                declaration
                    .rsplit_once(',')
                    .map(|(_, name)| name.trim().to_string())
            })
            .collect()
    }

    fn exposed_qinvokables(source: &str) -> BTreeSet<String> {
        let mut names = BTreeSet::new();
        let mut awaiting_cxx_name = false;

        for line in source.lines().map(str::trim) {
            if line == "#[qinvokable]" {
                awaiting_cxx_name = true;
                continue;
            }

            if awaiting_cxx_name {
                if let Some(name) = line
                    .strip_prefix("#[cxx_name = \"")
                    .and_then(|rest| rest.strip_suffix("\"]"))
                {
                    names.insert(name.to_string());
                    awaiting_cxx_name = false;
                } else if !line.starts_with("#[") {
                    awaiting_cxx_name = false;
                }
            }
        }

        names
    }

    fn qml_app_model_references(source: &str) -> BTreeSet<String> {
        ["appModel.", "handrailModel."]
            .into_iter()
            .flat_map(|prefix| references_after_prefix(source, prefix))
            .collect()
    }

    fn references_after_prefix(source: &str, prefix: &str) -> Vec<String> {
        let mut references = Vec::new();
        let mut remainder = source;

        while let Some(index) = remainder.find(prefix) {
            let after_prefix = &remainder[index + prefix.len()..];
            let ident_len = after_prefix
                .chars()
                .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
                .map(char::len_utf8)
                .sum();

            if ident_len > 0 {
                references.push(after_prefix[..ident_len].to_string());
            }

            remainder = &after_prefix[ident_len..];
        }

        references
    }

    #[test]
    fn bridge_audit_detects_unused_and_missing_entries() {
        let report = audit_bridge_usage(
            r#"
            #[qproperty(QString, used_text)]
            #[qproperty(QString, dead_text)]
            #[qinvokable]
            #[cxx_name = "usedAction"]
            fn used_action(self: Pin<&mut HandrailAppModel>);
            #[qinvokable]
            #[cxx_name = "deadAction"]
            fn dead_action(self: Pin<&mut HandrailAppModel>);
            "#,
            "root.appModel.used_text; root.appModel.usedAction(); root.appModel.missing_text",
        );

        assert_eq!(report.unused_properties, vec!["dead_text"]);
        assert_eq!(report.unused_invokables, vec!["deadAction"]);
        assert_eq!(report.missing_references, vec!["missing_text"]);
    }

    #[test]
    fn qml_bridge_has_no_dead_public_properties_or_invokables() {
        let report = bridge_audit_report();

        assert!(
            report.unused_properties.is_empty(),
            "unused qproperties exposed to QML: {:?}",
            report.unused_properties
        );
        assert!(
            report.unused_invokables.is_empty(),
            "unused qinvokables exposed to QML: {:?}",
            report.unused_invokables
        );
    }

    #[test]
    fn qml_bridge_covers_every_app_model_reference() {
        let report = bridge_audit_report();

        assert!(
            report.missing_references.is_empty(),
            "QML references missing bridge properties/invokables: {:?}",
            report.missing_references
        );
    }

    fn preview(frame: u64) -> LeapPreviewTelemetry {
        LeapPreviewTelemetry {
            frame,
            source_width: 640,
            source_height: 240,
            preview_width: 1,
            preview_height: 1,
            left_rgba: vec![5, 6, 7, 255],
            right_rgba: vec![8, 9, 10, 255],
            threshold: 55,
        }
    }

    fn primitive_present() -> LeapPrimitiveTelemetry {
        LeapPrimitiveTelemetry {
            frame: 9,
            width: 640,
            height: 240,
            mean_luma: 42.5,
            max_luma: 210,
            threshold: 55,
            signal_pixels: 1234,
            coverage: 0.125,
            presence: true,
            centroid_x: 0.25,
            centroid_y: 0.75,
            bounding_box: Some(LeapBoundingBox {
                min_x: 1,
                min_y: 2,
                max_x: 3,
                max_y: 4,
            }),
            confidence: 0.88,
            absent_reason: None,
        }
    }

    fn imu_frame() -> ImuTelemetry {
        ImuTelemetry {
            frame: 7,
            orientation: [1.0, 0.0, 0.0, 0.0],
            gyroscope: [10.0, 20.0, 30.0],
            accelerometer: [0.0, 0.0, 1.0],
            dx: -4,
            dy: 8,
            mouse_active: true,
            pointer_active: false,
            engaged: true,
            bias_gyro: [1.0, -2.0, 3.0],
            at_rest: false,
            arm_sign_x: -1.0,
            arm_sign_y: 1.0,
            gravity: [0.0, 0.0, 1.0],
            roll_rad: 0.0,
            roll_confidence: 0.5,
            pre_filter_x: 1.0,
            pre_filter_y: -1.0,
            roll_calibrated: true,
        }
    }

    #[test]
    fn myo_diagnostic_helpers_surface_pointer_rest_and_arm_state() {
        let imu = imu_frame();

        assert_eq!(
            pointer_output_text(Some(&imu)),
            "dx -4, dy 8 · mouse active · pointer idle · engaged"
        );
        assert_eq!(rest_text(Some(&imu)), "moving");
        assert_eq!(arm_sign_text(Some(&imu)), "x -1, y +1");
        assert_eq!(
            pointer_output_text(None),
            "dx --, dy -- · mouse --- · pointer --- · ---"
        );
        assert_eq!(rest_text(None), "unknown");
        assert_eq!(arm_sign_text(None), "x --, y --");
    }

    #[test]
    fn default_model_exposes_pose_hold_ms() {
        let model = HandrailAppModelRust::default();

        assert_eq!(
            model.pose_hold_ms,
            GestureConfig::default().pose_hold_ms as i32
        );
    }

    #[test]
    fn default_model_exposes_leap_tracking_defaults() {
        let model = HandrailAppModelRust::default();

        assert_eq!(model.leap_tracking_state.to_string(), "No Hand");
        assert_eq!(
            model.leap_tracking_reason.to_string(),
            "No calibrated Leap tracking frame yet"
        );
        assert_eq!(model.leap_shape_score_text.to_string(), "---%");
        assert_eq!(model.leap_stereo_score_text.to_string(), "---%");
        assert_eq!(model.leap_temporal_score_text.to_string(), "---%");
        assert_eq!(model.leap_fingertip_text.to_string(), "--,--");
        assert_eq!(model.leap_calibration_step.to_string(), "Idle");
        assert_eq!(model.leap_calibration_progress, 0.0);
        assert_eq!(model.leap_mouse_lock_text.to_string(), "Mouse Locked");
        assert_eq!(
            model.leap_fps_text.to_string(),
            "capture -- · tracking -- · preview --"
        );
    }

    #[test]
    fn leap_tracking_diagnostics_keep_primitive_preview_fields_stable() {
        let primitive = primitive_present();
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

        let diagnostics = leap_diagnostic_texts(Some(&primitive));

        assert_eq!(diagnostics.presence.as_str(), "present");
        assert_eq!(diagnostics.centroid.as_str(), "0.25,0.75");
        assert_eq!(diagnostics.absence_reason.as_str(), "hand present");
        assert_eq!(diagnostics.confidence.as_str(), "88%");
        assert_eq!(diagnostics.coverage.as_str(), "12%");
        assert_eq!(leap_fingertip_text(Some(&tracking)).as_str(), "0.34,0.56");
        assert_eq!(
            leap_fps_text(Some(&tracking)).as_str(),
            "capture 60.0 · tracking 59.5 · preview 30.0"
        );
    }

    #[test]
    fn missing_device_summary_reports_waiting_status() {
        let model = HandrailAppModelRust::default();
        let enabled = device_summary(None, true);
        let disabled = device_summary(None, false);

        assert_eq!(model.myo_state.to_string(), "waiting");
        assert_eq!(model.leap_state.to_string(), "waiting");
        assert_eq!(
            model.myo_message.to_string(),
            "waiting for daemon device status"
        );
        assert_eq!(
            model.leap_message.to_string(),
            "waiting for daemon device status"
        );
        assert_eq!(enabled.state.to_string(), "waiting");
        assert_eq!(
            enabled.message.to_string(),
            "waiting for daemon device status"
        );
        assert!(enabled.enabled);
        assert_eq!(disabled.state.to_string(), "waiting");
        assert_eq!(
            disabled.message.to_string(),
            "waiting for daemon device status"
        );
        assert!(!disabled.enabled);
    }

    #[test]
    fn leap_preview_source_is_bounded_image_url_that_changes_per_frame() {
        let first = leap_preview_source(&preview(6), true);
        let second = leap_preview_source(&preview(7), true);

        assert!(first.starts_with("data:image/bmp;base64,"));
        assert_ne!(first, second);
        assert!(first.len() < 128);
    }

    #[test]
    fn leap_detector_diagnostics_surface_legacy_primitive_fields() {
        let diagnostics = leap_diagnostic_texts(Some(&primitive_present()));

        assert_eq!(diagnostics.signal.as_str(), "1234");
        assert_eq!(diagnostics.coverage.as_str(), "12%");
        assert_eq!(diagnostics.threshold.as_str(), "55");
        assert_eq!(diagnostics.centroid.as_str(), "0.25,0.75");
        assert_eq!(diagnostics.confidence.as_str(), "88%");
        assert!(diagnostics.summary.contains("frame      9"));
        assert!(diagnostics.summary.contains("present"));
        assert!(diagnostics.summary.contains("signal   1234"));
        assert!(diagnostics.summary.contains("bbox 1:2-3:4"));
        assert!(diagnostics.summary.contains("mean  42.5"));
        assert!(diagnostics.summary.contains("max 210"));
    }

    #[test]
    fn leap_detector_diagnostics_surface_absence_reason() {
        let mut primitive = primitive_present();
        primitive.presence = false;
        primitive.centroid_x = -1.0;
        primitive.centroid_y = -1.0;
        primitive.bounding_box = None;
        primitive.absent_reason = Some(LeapAbsentReason::TooFewSignalPixels);

        let diagnostics = leap_diagnostic_texts(Some(&primitive));

        assert_eq!(diagnostics.centroid.as_str(), "--,--");
        assert_eq!(diagnostics.absence_reason.as_str(), "too_few_signal_pixels");
        assert!(
            diagnostics
                .summary
                .contains("absent: too_few_signal_pixels")
        );
        assert!(diagnostics.summary.contains("mean  42.5"));
        assert!(diagnostics.summary.contains("max 210"));
    }

    #[test]
    fn leap_preview_sources_refresh_once_per_preview_generation() {
        let mut last_generation = 0;

        let first = leap_preview_sources_for_generation(Some(&preview(6)), 1, &mut last_generation)
            .expect("first preview should refresh sources");
        let repeated =
            leap_preview_sources_for_generation(Some(&preview(6)), 1, &mut last_generation);
        let next = leap_preview_sources_for_generation(Some(&preview(7)), 2, &mut last_generation)
            .expect("new preview generation should refresh sources");

        assert!(repeated.is_none());
        assert_ne!(first.left, next.left);
        assert_eq!(last_generation, 2);
    }

    #[test]
    fn command_batch_enqueue_is_all_or_nothing_when_channel_has_partial_capacity() {
        let (command_tx, mut command_rx) = mpsc::channel(2);
        command_tx
            .try_send(Command::Recenter)
            .expect("fill one command slot");

        let sent = try_send_command_batch(
            &command_tx,
            vec![
                Command::SetMode(OperatingMode::Mouse),
                Command::SaveConfig { path: None },
            ],
        );

        assert!(!sent);
        assert!(matches!(command_rx.try_recv(), Ok(Command::Recenter)));
        assert!(command_rx.try_recv().is_err());
    }
}
