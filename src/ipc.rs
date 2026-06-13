/// IPC: Cap'n Proto messages over a Unix domain socket.
///
/// The schema lives in `proto/handrail.capnp` and is compiled at build time
/// by `build.rs`. We re-export the generated module as `schema` and provide
/// async read/write helpers that bridge `tokio` Unix sockets to capnp's
/// `futures::AsyncRead`/`AsyncWrite`-based serializers via `tokio_util::compat`.
///
/// Each socket carries a stream of length-prefixed capnp messages — one per
/// `Telemetry` (daemon → client) or `Command` (client → daemon). There's no
/// RPC layer; both sides treat the stream as a fan-out of independent events.
use anyhow::{Context, Result, anyhow};
use capnp::message::ReaderOptions;
use std::path::PathBuf;

use crate::config::{
    CustomPoseBinding, GestureConfig, GyroAxis, ImuConfig, OperatingMode, PointingMode, PoseAction,
    PoseBindings,
};
use crate::leap_calibration::LeapCalibrationCommand;
use crate::spatial::{
    CoordinateSpace, DaemonStatus, DeviceKind, DeviceState, DeviceStatus, InteractionEvent,
    InteractionKind, LeapAbsentReason, LeapBoundingBox, LeapCalibrationStep, LeapFingerTarget,
    LeapFrameTelemetry, LeapPreviewTelemetry, LeapPrimitiveTelemetry, LeapTrackingState,
    LeapTrackingTelemetry, RawTelemetry, SourceTarget,
};

// The generated capnp module lives at the crate root (lib.rs in library
// builds; or main.rs in the daemon binary build) because the codegen emits
// absolute `crate::handrail_capnp::...` paths. Use a non-pub `use` so this
// works whether the upstream module is `pub` (lib.rs) or private (main.rs).
use crate::handrail_capnp as schema;

/// Default socket path — mirrors `Config::default()`.
pub fn default_socket_path() -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    dir.join("handrail.sock")
}

// ───── Plain-Rust mirrors of the capnp message variants ─────────────────
//
// Capnp's generated readers borrow from the wire buffer, which makes them
// awkward to pass around through tokio channels. We translate to/from these
// owned mirror types at the IPC boundary so the daemon's main loop can keep
// its existing serde-style ergonomics.

#[derive(Debug, Clone)]
pub enum Telemetry {
    Imu(ImuTelemetry),
    Pose(PoseTelemetry),
    Status(StatusTelemetry),
    Mode(OperatingMode),
    /// Battery level percentage (0..=100).
    Battery(u8),
    DaemonStatus(DaemonStatus),
    Interaction(InteractionEvent),
    RawTelemetry(RawTelemetry),
    ConfigSnapshot(ConfigSnapshotTelemetry),
}

#[derive(Debug, Clone)]
pub struct ImuTelemetry {
    pub frame: u64,
    pub orientation: [f32; 4],
    pub gyroscope: [f32; 3],
    pub accelerometer: [f32; 3],
    pub dx: i32,
    pub dy: i32,
    pub mouse_active: bool,
    pub pointer_active: bool,
    pub engaged: bool,
    /// Current bias estimate the daemon's IMU pipeline has converged on.
    pub bias_gyro: [f32; 3],
    /// True while the daemon's rest gate is suppressing cursor motion.
    pub at_rest: bool,
    pub arm_sign_x: f32,
    pub arm_sign_y: f32,
    pub gravity: [f32; 3],
    pub roll_rad: f32,
    pub roll_confidence: f32,
    pub pre_filter_x: f32,
    pub pre_filter_y: f32,
    pub roll_calibrated: bool,
}

#[derive(Debug, Clone)]
pub struct PoseTelemetry {
    pub pose: String,
    pub mouse_active: bool,
}

#[derive(Debug, Clone)]
pub struct StatusTelemetry {
    pub connected: bool,
    pub address: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct ConfigSnapshotTelemetry {
    pub imu: ImuConfig,
    pub gestures: GestureConfig,
}

#[derive(Debug, Clone)]
pub enum Command {
    SetMode(OperatingMode),
    SetImuConfig(ImuConfig),
    SetGestureConfig(GestureConfig),
    Recenter,
    SaveConfig {
        path: Option<PathBuf>,
    },
    Vibrate {
        strength: String,
    },
    RequestSnapshot,
    SetSourceTarget {
        source: DeviceKind,
        target: SourceTarget,
    },
    LeapCalibration {
        action: LeapCalibrationCommand,
    },
}

// ───── Encoding (owned → capnp message bytes) ───────────────────────────

pub fn build_telemetry(t: &Telemetry) -> capnp::message::Builder<capnp::message::HeapAllocator> {
    let mut msg = capnp::message::Builder::new_default();
    {
        let mut root = msg.init_root::<schema::telemetry::Builder>();
        match t {
            Telemetry::Imu(i) => {
                let mut b = root.reborrow().init_imu();
                b.set_frame(i.frame);
                b.set_dx(i.dx);
                b.set_dy(i.dy);
                b.set_active(i.mouse_active);
                b.set_pointer_active(i.pointer_active);
                b.set_engaged(i.engaged);
                b.set_at_rest(i.at_rest);
                b.set_arm_sign_x(i.arm_sign_x);
                b.set_arm_sign_y(i.arm_sign_y);
                set_f32_list(b.reborrow().init_orientation(4), &i.orientation);
                set_f32_list(b.reborrow().init_gyroscope(3), &i.gyroscope);
                set_f32_list(b.reborrow().init_accelerometer(3), &i.accelerometer);
                set_f32_list(b.reborrow().init_bias_gyro(3), &i.bias_gyro);
                set_f32_list(b.reborrow().init_gravity(3), &i.gravity);
                b.set_roll_rad(i.roll_rad);
                b.set_roll_confidence(i.roll_confidence);
                b.set_pre_filter_x(i.pre_filter_x);
                b.set_pre_filter_y(i.pre_filter_y);
                b.set_roll_calibrated(i.roll_calibrated);
            }
            Telemetry::Pose(p) => {
                let mut b = root.reborrow().init_pose();
                b.set_pose(p.pose.as_str());
                b.set_active(p.mouse_active);
            }
            Telemetry::Status(s) => {
                let mut b = root.reborrow().init_status();
                b.set_connected(s.connected);
                b.set_address(s.address.as_deref().unwrap_or(""));
                b.set_message(s.message.as_str());
            }
            Telemetry::Mode(m) => {
                let mut b = root.reborrow().init_mode();
                b.set_mode(m.as_str());
            }
            Telemetry::Battery(level) => {
                let mut b = root.reborrow().init_battery();
                b.set_level(*level);
            }
            Telemetry::DaemonStatus(status) => {
                let b = root.reborrow().init_daemon_status();
                fill_daemon_status(b, status);
            }
            Telemetry::Interaction(event) => {
                let mut b = root.reborrow().init_interaction();
                b.set_kind(event.kind.as_str());
                b.set_source(event.source.as_str());
                b.set_coordinate_space(event.coordinate_space.as_str());
                b.set_confidence(event.confidence);
                b.set_label(event.label.as_str());
                b.set_dx(event.dx);
                b.set_dy(event.dy);
            }
            Telemetry::RawTelemetry(raw) => {
                let mut b = root.reborrow().init_raw_telemetry();
                match raw {
                    RawTelemetry::Myo { label } => {
                        b.set_source("myo");
                        b.set_label(label.as_str());
                        b.set_frame(0);
                        b.set_width(0);
                        b.set_height(0);
                        b.set_bytes_used(0);
                        b.set_mean_luma(-1.0);
                        b.set_max_luma(0);
                    }
                    RawTelemetry::LeapFrame(frame) => {
                        b.set_source("leap");
                        b.set_label("");
                        b.set_frame(frame.frame);
                        b.set_width(frame.width);
                        b.set_height(frame.height);
                        b.set_bytes_used(frame.bytes_used as u64);
                        b.set_mean_luma(frame.mean_luma);
                        b.set_max_luma(frame.max_luma);
                    }
                    RawTelemetry::LeapPrimitives(primitive) => {
                        b.set_source("leap_primitives");
                        b.set_label(if primitive.presence {
                            "hand_present"
                        } else {
                            "hand_absent"
                        });
                        b.set_frame(primitive.frame);
                        b.set_width(primitive.width);
                        b.set_height(primitive.height);
                        b.set_bytes_used(0);
                        b.set_mean_luma(primitive.mean_luma);
                        b.set_max_luma(primitive.max_luma);
                        b.set_presence(primitive.presence);
                        b.set_centroid_x(primitive.centroid_x);
                        b.set_centroid_y(primitive.centroid_y);
                        b.set_signal_pixels(primitive.signal_pixels);
                        b.set_confidence(primitive.confidence);
                        b.set_threshold(primitive.threshold);
                        b.set_coverage(primitive.coverage);
                        if let Some(bounds) = primitive.bounding_box {
                            b.set_bbox_present(true);
                            b.set_bbox_min_x(bounds.min_x as i32);
                            b.set_bbox_min_y(bounds.min_y as i32);
                            b.set_bbox_max_x(bounds.max_x as i32);
                            b.set_bbox_max_y(bounds.max_y as i32);
                        } else {
                            b.set_bbox_present(false);
                            b.set_bbox_min_x(-1);
                            b.set_bbox_min_y(-1);
                            b.set_bbox_max_x(-1);
                            b.set_bbox_max_y(-1);
                        }
                        b.set_absent_reason(
                            primitive
                                .absent_reason
                                .map(LeapAbsentReason::as_str)
                                .unwrap_or(""),
                        );
                    }
                    RawTelemetry::LeapPreview(preview) => {
                        b.set_source("leap_preview");
                        b.set_label("stereo_preview");
                        b.set_frame(preview.frame);
                        b.set_width(preview.source_width);
                        b.set_height(preview.source_height);
                        b.set_bytes_used(
                            preview.left_rgba.len() as u64 + preview.right_rgba.len() as u64,
                        );
                        b.set_preview_width(preview.preview_width);
                        b.set_preview_height(preview.preview_height);
                        b.set_left_rgba(&preview.left_rgba);
                        b.set_right_rgba(&preview.right_rgba);
                        b.set_threshold(preview.threshold);
                    }
                    RawTelemetry::LeapTracking(tracking) => {
                        b.set_source("leap_tracking");
                        b.set_label(tracking.state.as_str());
                        b.set_frame(tracking.frame);
                        b.set_presence(matches!(
                            tracking.state,
                            LeapTrackingState::Palm | LeapTrackingState::Pointing
                        ));
                        b.set_confidence(tracking.confidence);
                        b.set_tracking_state(tracking.state.as_str());
                        b.set_tracking_reason(tracking.reason.as_str());
                        b.set_shape_score(tracking.shape_score);
                        b.set_stereo_score(tracking.stereo_score);
                        b.set_temporal_score(tracking.temporal_score);
                        if let Some(target) = tracking.fingertip {
                            b.set_fingertip_x(target.x);
                            b.set_fingertip_y(target.y);
                        } else {
                            b.set_fingertip_x(-1.0);
                            b.set_fingertip_y(-1.0);
                        }
                        b.set_calibration_step(tracking.calibration_step.as_str());
                        b.set_calibration_progress(tracking.calibration_progress);
                        b.set_mouse_locked(tracking.mouse_locked);
                        b.set_capture_fps(tracking.capture_fps);
                        b.set_tracking_fps(tracking.tracking_fps);
                        b.set_preview_fps(tracking.preview_fps);
                    }
                }
            }
            Telemetry::ConfigSnapshot(snapshot) => {
                let mut b = root.reborrow().init_config_snapshot();
                fill_imu_config(b.reborrow().init_imu(), &snapshot.imu);
                fill_gesture_config(b.reborrow().init_gestures(), &snapshot.gestures);
            }
        }
    }
    msg
}

pub fn build_command(c: &Command) -> capnp::message::Builder<capnp::message::HeapAllocator> {
    let mut msg = capnp::message::Builder::new_default();
    {
        let mut root = msg.init_root::<schema::command::Builder>();
        match c {
            Command::SetMode(m) => root.set_set_mode(m.as_str()),
            Command::SetImuConfig(cfg) => {
                let mut b = root.reborrow().init_set_imu_config();
                fill_imu_config(b.reborrow(), cfg);
            }
            Command::SetGestureConfig(cfg) => {
                let mut b = root.reborrow().init_set_gesture_config();
                fill_gesture_config(b.reborrow(), cfg);
            }
            Command::Recenter => root.set_recenter(()),
            Command::SaveConfig { path } => {
                let s = path
                    .as_ref()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_default();
                root.set_save_config(s.as_str());
            }
            Command::Vibrate { strength } => root.set_vibrate(strength.as_str()),
            Command::RequestSnapshot => root.set_request_snapshot(()),
            Command::SetSourceTarget { source, target } => {
                let mut b = root.reborrow().init_source_control();
                b.set_source(source.as_str());
                b.set_target(target.as_str());
            }
            Command::LeapCalibration { action } => {
                let mut b = root.reborrow().init_leap_calibration();
                b.set_action(leap_calibration_action_str(*action));
            }
        }
    }
    msg
}

fn set_f32_list(mut list: capnp::primitive_list::Builder<f32>, src: &[f32]) {
    for (i, v) in src.iter().enumerate() {
        list.set(i as u32, *v);
    }
}

fn fill_daemon_status(mut b: schema::daemon_status_update::Builder, status: &DaemonStatus) {
    b.set_mode(status.mode.as_str());
    let mut devices = b.reborrow().init_devices(status.devices.len() as u32);
    for (i, device) in status.devices.iter().enumerate() {
        fill_device_status(devices.reborrow().get(i as u32), device);
    }
    let mut warnings = b.init_warnings(status.warnings.len() as u32);
    for (i, warning) in status.warnings.iter().enumerate() {
        warnings.set(i as u32, warning.as_str());
    }
}

fn fill_device_status(mut b: schema::device_status_update::Builder, device: &DeviceStatus) {
    b.set_kind(device.kind.as_str());
    b.set_state(device.state.as_str());
    b.set_label(device.label.as_str());
    b.set_message(device.message.as_str());
    b.set_battery(device.battery.map(i16::from).unwrap_or(-1));
    b.set_quality(device.quality.unwrap_or(-1.0));
}

fn fill_imu_config(mut b: schema::imu_config::Builder, c: &ImuConfig) {
    b.set_pointing_mode(c.pointing_mode.as_str());
    b.set_deadzone_deg_s(c.deadzone_deg_s);
    b.set_sensitivity(c.sensitivity);
    b.set_curve_exponent(c.curve_exponent);
    b.set_one_euro_min_cutoff(c.one_euro_min_cutoff);
    b.set_one_euro_beta(c.one_euro_beta);
    b.set_max_delta(c.max_delta);
    b.set_gyro_x_axis(c.gyro_x_axis.as_str());
    b.set_gyro_y_axis(c.gyro_y_axis.as_str());
    b.set_gyro_invert_x(c.gyro_invert_x);
    b.set_gyro_invert_y(c.gyro_invert_y);
    b.set_gyro_gain_x(c.gyro_gain_x);
    b.set_gyro_gain_y(c.gyro_gain_y);
    b.set_gyro_skew_x_from_y(c.gyro_skew_x_from_y);
    b.set_gyro_skew_y_from_x(c.gyro_skew_y_from_x);
    b.set_roll_calibration_rad(c.roll_calibration_rad);
    b.set_roll_calibration_valid(c.roll_calibration_valid);
    b.set_auto_level_alpha(c.auto_level_alpha);
    b.set_auto_level_gravity_tolerance(c.auto_level_gravity_tolerance);
}

fn fill_gesture_config(mut b: schema::gesture_config::Builder, c: &GestureConfig) {
    b.set_pose_hold_ms(c.pose_hold_ms);
    b.set_safety_double_tap_disable(c.safety_double_tap_disable);
    b.set_engagement_required(c.engagement_required);
    let mut bb = b.init_bindings();
    bb.set_fist(pose_action_str(c.bindings.fist));
    bb.set_fingers_spread(pose_action_str(c.bindings.fingers_spread));
    bb.set_wave_in(pose_action_str(c.bindings.wave_in));
    bb.set_wave_out(pose_action_str(c.bindings.wave_out));
    let mut list = bb.init_custom(c.bindings.custom.len() as u32);
    for (i, cp) in c.bindings.custom.iter().enumerate() {
        let mut row = list.reborrow().get(i as u32);
        row.set_raw_hex(cp.raw_hex);
        row.set_name(cp.name.as_str());
        row.set_action(pose_action_str(cp.action));
    }
}

fn pose_action_str(a: PoseAction) -> &'static str {
    match a {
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

fn parse_pose_action(s: &str) -> PoseAction {
    match s {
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

fn leap_calibration_action_str(action: LeapCalibrationCommand) -> &'static str {
    match action {
        LeapCalibrationCommand::Start => "start",
        LeapCalibrationCommand::Cancel => "cancel",
        LeapCalibrationCommand::CaptureStep => "capture_step",
        LeapCalibrationCommand::Reset => "reset",
    }
}

fn parse_leap_calibration_action(value: &str) -> Option<LeapCalibrationCommand> {
    match value {
        "start" => Some(LeapCalibrationCommand::Start),
        "cancel" => Some(LeapCalibrationCommand::Cancel),
        "capture_step" => Some(LeapCalibrationCommand::CaptureStep),
        "reset" => Some(LeapCalibrationCommand::Reset),
        _ => None,
    }
}

// ───── Decoding (capnp Reader → owned mirror types) ─────────────────────

pub fn decode_telemetry(reader: schema::telemetry::Reader<'_>) -> Result<Telemetry> {
    use schema::telemetry::Which;
    Ok(match reader.which()? {
        Which::Imu(b) => {
            let b = b?;
            // bias_gyro and at_rest were appended to the schema later;
            // use to_option() so older daemons that don't yet emit them
            // round-trip cleanly with default values rather than erroring.
            let bias_gyro = b
                .get_bias_gyro()
                .ok()
                .and_then(|l| read_f32_array_3(l).ok())
                .unwrap_or([0.0, 0.0, 0.0]);
            let gravity = b
                .get_gravity()
                .ok()
                .and_then(|l| read_f32_array_3(l).ok())
                .unwrap_or([0.0, 0.0, 0.0]);
            Telemetry::Imu(ImuTelemetry {
                frame: b.get_frame(),
                orientation: read_f32_array(b.get_orientation()?)?,
                gyroscope: read_f32_array_3(b.get_gyroscope()?)?,
                accelerometer: read_f32_array_3(b.get_accelerometer()?)?,
                dx: b.get_dx(),
                dy: b.get_dy(),
                mouse_active: b.get_active(),
                pointer_active: b.get_pointer_active(),
                engaged: b.get_engaged(),
                bias_gyro,
                at_rest: b.get_at_rest(),
                arm_sign_x: b.get_arm_sign_x(),
                arm_sign_y: b.get_arm_sign_y(),
                gravity,
                roll_rad: b.get_roll_rad(),
                roll_confidence: b.get_roll_confidence(),
                pre_filter_x: b.get_pre_filter_x(),
                pre_filter_y: b.get_pre_filter_y(),
                roll_calibrated: b.get_roll_calibrated(),
            })
        }
        Which::Pose(b) => {
            let b = b?;
            Telemetry::Pose(PoseTelemetry {
                pose: b.get_pose()?.to_string()?,
                mouse_active: b.get_active(),
            })
        }
        Which::Status(b) => {
            let b = b?;
            let address = b.get_address()?.to_string()?;
            Telemetry::Status(StatusTelemetry {
                connected: b.get_connected(),
                address: if address.is_empty() {
                    None
                } else {
                    Some(address)
                },
                message: b.get_message()?.to_string()?,
            })
        }
        Which::Mode(b) => {
            let b = b?;
            let s = b.get_mode()?.to_string()?;
            Telemetry::Mode(OperatingMode::parse(&s).unwrap_or(OperatingMode::Disabled))
        }
        Which::Battery(b) => {
            let b = b?;
            Telemetry::Battery(b.get_level())
        }
        Which::DaemonStatus(b) => Telemetry::DaemonStatus(read_daemon_status(b?)?),
        Which::Interaction(b) => {
            let b = b?;
            let kind = b.get_kind()?.to_str()?;
            let source = b.get_source()?.to_str()?;
            let coordinate_space = b.get_coordinate_space()?.to_str()?;
            Telemetry::Interaction(InteractionEvent {
                kind: InteractionKind::parse(kind).unwrap_or(InteractionKind::Intent),
                source: DeviceKind::parse(source).unwrap_or(DeviceKind::Myo),
                coordinate_space: CoordinateSpace::parse(coordinate_space)
                    .unwrap_or(CoordinateSpace::Device),
                confidence: b.get_confidence(),
                label: b.get_label()?.to_string()?,
                dx: b.get_dx(),
                dy: b.get_dy(),
            })
        }
        Which::RawTelemetry(b) => {
            let b = b?;
            let source = b.get_source()?.to_str()?;
            if source == "leap_tracking" {
                let tracking_state = b.get_tracking_state()?.to_str()?;
                let calibration_step = b.get_calibration_step()?.to_str()?;
                let fingertip_x = b.get_fingertip_x();
                let fingertip_y = b.get_fingertip_y();
                Telemetry::RawTelemetry(RawTelemetry::LeapTracking(LeapTrackingTelemetry {
                    frame: b.get_frame(),
                    state: LeapTrackingState::parse(tracking_state)
                        .unwrap_or(LeapTrackingState::Uncertain),
                    reason: b.get_tracking_reason()?.to_string()?,
                    shape_score: b.get_shape_score(),
                    stereo_score: b.get_stereo_score(),
                    temporal_score: b.get_temporal_score(),
                    confidence: b.get_confidence(),
                    fingertip: if fingertip_x >= 0.0 && fingertip_y >= 0.0 {
                        Some(LeapFingerTarget {
                            x: fingertip_x,
                            y: fingertip_y,
                        })
                    } else {
                        None
                    },
                    calibration_step: LeapCalibrationStep::parse(calibration_step)
                        .unwrap_or(LeapCalibrationStep::Idle),
                    calibration_progress: b.get_calibration_progress(),
                    mouse_locked: b.get_mouse_locked(),
                    capture_fps: b.get_capture_fps(),
                    tracking_fps: b.get_tracking_fps(),
                    preview_fps: b.get_preview_fps(),
                }))
            } else if source == "leap_preview" {
                Telemetry::RawTelemetry(RawTelemetry::LeapPreview(LeapPreviewTelemetry {
                    frame: b.get_frame(),
                    source_width: b.get_width(),
                    source_height: b.get_height(),
                    preview_width: b.get_preview_width(),
                    preview_height: b.get_preview_height(),
                    left_rgba: b.get_left_rgba()?.to_vec(),
                    right_rgba: b.get_right_rgba()?.to_vec(),
                    threshold: b.get_threshold(),
                }))
            } else if source == "leap_primitives" {
                Telemetry::RawTelemetry(RawTelemetry::LeapPrimitives(LeapPrimitiveTelemetry {
                    frame: b.get_frame(),
                    width: b.get_width(),
                    height: b.get_height(),
                    mean_luma: b.get_mean_luma(),
                    max_luma: b.get_max_luma(),
                    threshold: b.get_threshold(),
                    signal_pixels: b.get_signal_pixels(),
                    coverage: b.get_coverage(),
                    presence: b.get_presence(),
                    centroid_x: b.get_centroid_x(),
                    centroid_y: b.get_centroid_y(),
                    bounding_box: decode_bounding_box(
                        b.get_bbox_present(),
                        b.get_bbox_min_x(),
                        b.get_bbox_min_y(),
                        b.get_bbox_max_x(),
                        b.get_bbox_max_y(),
                    ),
                    confidence: b.get_confidence(),
                    absent_reason: LeapAbsentReason::parse(b.get_absent_reason()?.to_str()?),
                }))
            } else if source == "leap" {
                Telemetry::RawTelemetry(RawTelemetry::LeapFrame(LeapFrameTelemetry {
                    frame: b.get_frame(),
                    width: b.get_width(),
                    height: b.get_height(),
                    bytes_used: usize::try_from(b.get_bytes_used())
                        .context("raw telemetry bytesUsed does not fit usize")?,
                    mean_luma: b.get_mean_luma(),
                    max_luma: b.get_max_luma(),
                }))
            } else {
                Telemetry::RawTelemetry(RawTelemetry::Myo {
                    label: b.get_label()?.to_string()?,
                })
            }
        }
        Which::ConfigSnapshot(b) => {
            let b = b?;
            Telemetry::ConfigSnapshot(ConfigSnapshotTelemetry {
                imu: read_imu_config(b.get_imu()?)?,
                gestures: read_gesture_config(b.get_gestures()?)?,
            })
        }
    })
}

pub fn decode_command(reader: schema::command::Reader<'_>) -> Result<Command> {
    use schema::command::Which;
    Ok(match reader.which()? {
        Which::SetMode(s) => {
            let s = s?.to_string()?;
            Command::SetMode(OperatingMode::parse(&s).ok_or_else(|| anyhow!("unknown mode: {s}"))?)
        }
        Which::SetImuConfig(b) => Command::SetImuConfig(read_imu_config(b?)?),
        Which::SetGestureConfig(b) => Command::SetGestureConfig(read_gesture_config(b?)?),
        Which::Recenter(()) => Command::Recenter,
        Which::SaveConfig(s) => {
            let path = s?.to_string()?;
            Command::SaveConfig {
                path: if path.is_empty() {
                    None
                } else {
                    Some(PathBuf::from(path))
                },
            }
        }
        Which::Vibrate(s) => Command::Vibrate {
            strength: s?.to_string()?,
        },
        Which::RequestSnapshot(()) => Command::RequestSnapshot,
        Which::SourceControl(b) => {
            let b = b?;
            let source = b.get_source()?.to_str()?;
            let target = b.get_target()?.to_str()?;
            Command::SetSourceTarget {
                source: DeviceKind::parse(source)
                    .ok_or_else(|| anyhow!("unknown source: {source}"))?,
                target: SourceTarget::parse(target)
                    .ok_or_else(|| anyhow!("unknown source target: {target}"))?,
            }
        }
        Which::LeapCalibration(b) => {
            let b = b?;
            let action = b.get_action()?.to_str()?;
            Command::LeapCalibration {
                action: parse_leap_calibration_action(action)
                    .ok_or_else(|| anyhow!("unknown Leap calibration action: {action}"))?,
            }
        }
    })
}

fn read_imu_config(b: schema::imu_config::Reader<'_>) -> Result<ImuConfig> {
    let pm = b.get_pointing_mode()?.to_str()?;
    let pointing_mode = PointingMode::parse(pm).unwrap_or(PointingMode::CanvasGyro);
    let gyro_x_axis = GyroAxis::parse(b.get_gyro_x_axis()?.to_str()?).unwrap_or(GyroAxis::Y);
    let gyro_y_axis = GyroAxis::parse(b.get_gyro_y_axis()?.to_str()?).unwrap_or(GyroAxis::Z);
    Ok(ImuConfig {
        pointing_mode,
        gyro_x_axis,
        gyro_y_axis,
        gyro_invert_x: b.get_gyro_invert_x(),
        gyro_invert_y: b.get_gyro_invert_y(),
        gyro_gain_x: b.get_gyro_gain_x(),
        gyro_gain_y: b.get_gyro_gain_y(),
        gyro_skew_x_from_y: b.get_gyro_skew_x_from_y(),
        gyro_skew_y_from_x: b.get_gyro_skew_y_from_x(),
        roll_calibration_rad: b.get_roll_calibration_rad(),
        roll_calibration_valid: b.get_roll_calibration_valid(),
        auto_level_alpha: b.get_auto_level_alpha(),
        auto_level_gravity_tolerance: b.get_auto_level_gravity_tolerance(),
        deadzone_deg_s: b.get_deadzone_deg_s(),
        sensitivity: b.get_sensitivity(),
        curve_exponent: b.get_curve_exponent(),
        ema_alpha: 0.3, // legacy field — not transmitted
        one_euro_min_cutoff: b.get_one_euro_min_cutoff(),
        one_euro_beta: b.get_one_euro_beta(),
        max_delta: b.get_max_delta(),
    })
}

fn read_gesture_config(b: schema::gesture_config::Reader<'_>) -> Result<GestureConfig> {
    let bindings = b.get_bindings()?;
    let custom_list = bindings.get_custom()?;
    let mut custom = Vec::with_capacity(custom_list.len() as usize);
    for i in 0..custom_list.len() {
        let row = custom_list.get(i);
        custom.push(CustomPoseBinding {
            raw_hex: row.get_raw_hex(),
            name: row.get_name()?.to_string()?,
            action: parse_pose_action(row.get_action()?.to_str()?),
        });
    }
    Ok(GestureConfig {
        pose_hold_ms: b.get_pose_hold_ms(),
        require_unlock: false,
        safety_double_tap_disable: b.get_safety_double_tap_disable(),
        engagement_required: b.get_engagement_required(),
        bindings: PoseBindings {
            fist: parse_pose_action(bindings.get_fist()?.to_str()?),
            fingers_spread: parse_pose_action(bindings.get_fingers_spread()?.to_str()?),
            wave_in: parse_pose_action(bindings.get_wave_in()?.to_str()?),
            wave_out: parse_pose_action(bindings.get_wave_out()?.to_str()?),
            custom,
        },
    })
}

fn read_daemon_status(b: schema::daemon_status_update::Reader<'_>) -> Result<DaemonStatus> {
    let device_list = b.get_devices()?;
    let mut devices = Vec::with_capacity(device_list.len() as usize);
    for i in 0..device_list.len() {
        let row = device_list.get(i);
        devices.push(DeviceStatus {
            kind: DeviceKind::parse(row.get_kind()?.to_str()?).unwrap_or(DeviceKind::Myo),
            state: DeviceState::parse(row.get_state()?.to_str()?)
                .unwrap_or(DeviceState::Disconnected),
            label: row.get_label()?.to_string()?,
            message: row.get_message()?.to_string()?,
            battery: decode_optional_battery(row.get_battery()),
            quality: if row.get_quality() < 0.0 {
                None
            } else {
                Some(row.get_quality())
            },
        });
    }

    let warning_list = b.get_warnings()?;
    let mut warnings = Vec::with_capacity(warning_list.len() as usize);
    for i in 0..warning_list.len() {
        warnings.push(warning_list.get(i)?.to_string()?);
    }

    Ok(DaemonStatus {
        mode: b.get_mode()?.to_string()?,
        devices,
        warnings,
    })
}

fn decode_optional_battery(value: i16) -> Option<u8> {
    if value < 0 {
        None
    } else {
        u8::try_from(value).ok()
    }
}

fn decode_bounding_box(
    present: bool,
    min_x: i32,
    min_y: i32,
    max_x: i32,
    max_y: i32,
) -> Option<LeapBoundingBox> {
    if !present || min_x < 0 || min_y < 0 || max_x < 0 || max_y < 0 {
        None
    } else {
        Some(LeapBoundingBox {
            min_x: min_x as u32,
            min_y: min_y as u32,
            max_x: max_x as u32,
            max_y: max_y as u32,
        })
    }
}

fn read_f32_array(list: capnp::primitive_list::Reader<'_, f32>) -> Result<[f32; 4]> {
    if list.len() < 4 {
        return Err(anyhow!("expected 4 floats, got {}", list.len()));
    }
    Ok([list.get(0), list.get(1), list.get(2), list.get(3)])
}

fn read_f32_array_3(list: capnp::primitive_list::Reader<'_, f32>) -> Result<[f32; 3]> {
    if list.len() < 3 {
        return Err(anyhow!("expected 3 floats, got {}", list.len()));
    }
    Ok([list.get(0), list.get(1), list.get(2)])
}

// ───── Async I/O helpers ────────────────────────────────────────────────

/// Read a single capnp `Telemetry` message from an async stream.
pub async fn read_telemetry<R>(reader: &mut R) -> Result<Telemetry>
where
    R: futures::AsyncRead + Unpin,
{
    let msg = capnp_futures::serialize::read_message(reader, ReaderOptions::new())
        .await
        .context("failed to read capnp message")?;
    let root = msg.get_root::<schema::telemetry::Reader>()?;
    decode_telemetry(root)
}

/// Read a single capnp `Command` from an async stream.
pub async fn read_command<R>(reader: &mut R) -> Result<Command>
where
    R: futures::AsyncRead + Unpin,
{
    let msg = capnp_futures::serialize::read_message(reader, ReaderOptions::new())
        .await
        .context("failed to read capnp message")?;
    let root = msg.get_root::<schema::command::Reader>()?;
    decode_command(root)
}

/// Write a single capnp message to an async stream.
pub async fn write_message<W, A>(writer: &mut W, msg: capnp::message::Builder<A>) -> Result<()>
where
    W: futures::AsyncWrite + Unpin,
    A: capnp::message::Allocator,
{
    capnp_futures::serialize::write_message(writer, msg)
        .await
        .context("failed to write capnp message")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::io::Cursor;

    #[tokio::test]
    async fn imu_telemetry_round_trips() {
        let original = Telemetry::Imu(ImuTelemetry {
            frame: 7,
            orientation: [1.0, 0.0, 0.0, 0.0],
            gyroscope: [1.0, 2.0, 3.0],
            accelerometer: [0.0, 0.0, 1.0],
            dx: 4,
            dy: -2,
            mouse_active: true,
            pointer_active: true,
            engaged: true,
            bias_gyro: [0.5, -0.25, 0.1],
            at_rest: true,
            arm_sign_x: -1.0,
            arm_sign_y: 1.0,
            gravity: [0.0, 0.0, 0.0],
            roll_rad: 0.0,
            roll_confidence: 0.0,
            pre_filter_x: 0.0,
            pre_filter_y: 0.0,
            roll_calibrated: false,
        });
        let mut buf: Vec<u8> = Vec::new();
        let mut cursor = Cursor::new(&mut buf);
        write_message(&mut cursor, build_telemetry(&original))
            .await
            .unwrap();
        let mut read_cursor = Cursor::new(buf.as_slice());
        let back = read_telemetry(&mut read_cursor).await.unwrap();
        match back {
            Telemetry::Imu(i) => {
                assert_eq!(i.frame, 7);
                assert_eq!(i.dx, 4);
                assert_eq!(i.dy, -2);
                assert!(i.mouse_active);
                assert!(i.pointer_active);
                assert!(i.engaged);
                assert!(i.at_rest);
                assert_eq!(i.arm_sign_x, -1.0);
                assert_eq!(i.arm_sign_y, 1.0);
                assert!((i.bias_gyro[0] - 0.5).abs() < 1e-5);
                assert!((i.bias_gyro[1] - -0.25).abs() < 1e-5);
                assert_eq!(i.orientation, [1.0, 0.0, 0.0, 0.0]);
            }
            other => panic!("wrong variant: {:?}", other),
        }
    }

    #[tokio::test]
    async fn imu_telemetry_missing_arm_signs_default_to_neutral() {
        let mut msg = capnp::message::Builder::new_default();
        {
            let mut root = msg.init_root::<schema::telemetry::Builder>();
            let mut imu = root.reborrow().init_imu();
            imu.set_frame(8);
            set_f32_list(imu.reborrow().init_orientation(4), &[1.0, 0.0, 0.0, 0.0]);
            set_f32_list(imu.reborrow().init_gyroscope(3), &[1.0, 2.0, 3.0]);
            set_f32_list(imu.reborrow().init_accelerometer(3), &[0.0, 0.0, 1.0]);
        }

        let mut buf: Vec<u8> = Vec::new();
        let mut cursor = Cursor::new(&mut buf);
        write_message(&mut cursor, msg).await.unwrap();

        let mut read_cursor = Cursor::new(buf.as_slice());
        let back = read_telemetry(&mut read_cursor).await.unwrap();
        match back {
            Telemetry::Imu(i) => {
                assert_eq!(i.arm_sign_x, 1.0);
                assert_eq!(i.arm_sign_y, 1.0);
            }
            other => panic!("wrong variant: {:?}", other),
        }
    }

    #[tokio::test]
    async fn config_snapshot_telemetry_round_trips_runtime_config() {
        let imu = ImuConfig {
            pointing_mode: PointingMode::CanvasGyroAutoLevel,
            deadzone_deg_s: 9.5,
            sensitivity: 0.08,
            curve_exponent: 1.7,
            one_euro_min_cutoff: 0.9,
            one_euro_beta: 0.05,
            max_delta: 55,
            gyro_x_axis: GyroAxis::Z,
            gyro_y_axis: GyroAxis::X,
            gyro_invert_x: true,
            gyro_invert_y: true,
            gyro_gain_x: 1.4,
            gyro_gain_y: 0.7,
            gyro_skew_x_from_y: 0.18,
            gyro_skew_y_from_x: -0.25,
            roll_calibration_rad: 0.75,
            roll_calibration_valid: true,
            auto_level_alpha: 0.04,
            auto_level_gravity_tolerance: 0.22,
            ..ImuConfig::default()
        };

        let gestures = GestureConfig {
            pose_hold_ms: 125,
            safety_double_tap_disable: true,
            engagement_required: false,
            bindings: PoseBindings {
                fist: PoseAction::RightClick,
                fingers_spread: PoseAction::LeftClick,
                wave_in: PoseAction::ScrollUp,
                wave_out: PoseAction::ScrollDown,
                custom: vec![CustomPoseBinding {
                    raw_hex: 0x1024,
                    name: "Thumb Pinch".into(),
                    action: PoseAction::Recenter,
                }],
            },
            ..GestureConfig::default()
        };

        let original = Telemetry::ConfigSnapshot(ConfigSnapshotTelemetry {
            imu: imu.clone(),
            gestures: gestures.clone(),
        });

        let mut buf: Vec<u8> = Vec::new();
        let mut cursor = Cursor::new(&mut buf);
        write_message(&mut cursor, build_telemetry(&original))
            .await
            .expect("write should succeed");

        let mut read_cursor = Cursor::new(buf.as_slice());
        match read_telemetry(&mut read_cursor)
            .await
            .expect("read should succeed")
        {
            Telemetry::ConfigSnapshot(snapshot) => {
                // `ema_alpha` and `require_unlock` are legacy local-only fields
                // and are intentionally not transmitted by the IPC schema.
                assert_eq!(
                    snapshot.imu.pointing_mode,
                    PointingMode::CanvasGyroAutoLevel
                );
                assert!((snapshot.imu.roll_calibration_rad - 0.75).abs() < 1e-5);
                assert!(snapshot.imu.roll_calibration_valid);
                assert!((snapshot.imu.auto_level_alpha - 0.04).abs() < 1e-5);
                assert!((snapshot.imu.auto_level_gravity_tolerance - 0.22).abs() < 1e-5);
                assert!((snapshot.imu.deadzone_deg_s - 9.5).abs() < 1e-5);
                assert!((snapshot.imu.sensitivity - 0.08).abs() < 1e-5);
                assert!((snapshot.imu.curve_exponent - 1.7).abs() < 1e-5);
                assert!((snapshot.imu.one_euro_min_cutoff - 0.9).abs() < 1e-5);
                assert!((snapshot.imu.one_euro_beta - 0.05).abs() < 1e-5);
                assert_eq!(snapshot.imu.max_delta, 55);
                assert_eq!(snapshot.imu.gyro_x_axis, GyroAxis::Z);
                assert_eq!(snapshot.imu.gyro_y_axis, GyroAxis::X);
                assert!(snapshot.imu.gyro_invert_x);
                assert!(snapshot.imu.gyro_invert_y);
                assert!((snapshot.imu.gyro_gain_x - 1.4).abs() < 1e-5);
                assert!((snapshot.imu.gyro_gain_y - 0.7).abs() < 1e-5);
                assert!((snapshot.imu.gyro_skew_x_from_y - 0.18).abs() < 1e-5);
                assert!((snapshot.imu.gyro_skew_y_from_x + 0.25).abs() < 1e-5);
                assert_eq!(snapshot.gestures.pose_hold_ms, 125);
                assert!(snapshot.gestures.safety_double_tap_disable);
                assert!(!snapshot.gestures.engagement_required);
                assert!(matches!(
                    snapshot.gestures.bindings.fist,
                    PoseAction::RightClick
                ));
                assert!(matches!(
                    snapshot.gestures.bindings.fingers_spread,
                    PoseAction::LeftClick
                ));
                assert!(matches!(
                    snapshot.gestures.bindings.wave_in,
                    PoseAction::ScrollUp
                ));
                assert!(matches!(
                    snapshot.gestures.bindings.wave_out,
                    PoseAction::ScrollDown
                ));
                assert_eq!(snapshot.gestures.bindings.custom[0].raw_hex, 0x1024);
                assert_eq!(snapshot.gestures.bindings.custom[0].name, "Thumb Pinch");
                assert!(matches!(
                    snapshot.gestures.bindings.custom[0].action,
                    PoseAction::Recenter
                ));
            }
            other => panic!("expected config snapshot telemetry, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn imu_telemetry_round_trips_roll_diagnostics() {
        let original = Telemetry::Imu(ImuTelemetry {
            frame: 7,
            orientation: [1.0, 0.0, 0.0, 0.0],
            gyroscope: [1.0, 2.0, 3.0],
            accelerometer: [0.0, 0.0, 1.0],
            dx: 4,
            dy: -5,
            mouse_active: true,
            pointer_active: true,
            engaged: true,
            bias_gyro: [0.1, 0.2, 0.3],
            at_rest: false,
            arm_sign_x: 1.0,
            arm_sign_y: -1.0,
            gravity: [0.0, 0.0, 1.0],
            roll_rad: 0.75,
            roll_confidence: 0.92,
            pre_filter_x: 12.5,
            pre_filter_y: -3.25,
            roll_calibrated: true,
        });

        let mut buf: Vec<u8> = Vec::new();
        let mut cursor = Cursor::new(&mut buf);
        write_message(&mut cursor, build_telemetry(&original))
            .await
            .expect("write should succeed");

        let mut read_cursor = Cursor::new(buf.as_slice());
        match read_telemetry(&mut read_cursor)
            .await
            .expect("read should succeed")
        {
            Telemetry::Imu(imu) => {
                assert_eq!(imu.gravity, [0.0, 0.0, 1.0]);
                assert!((imu.roll_rad - 0.75).abs() < 1e-5);
                assert!((imu.roll_confidence - 0.92).abs() < 1e-5);
                assert!((imu.pre_filter_x - 12.5).abs() < 1e-5);
                assert!((imu.pre_filter_y + 3.25).abs() < 1e-5);
                assert!(imu.roll_calibrated);
            }
            other => panic!("expected imu telemetry, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn set_mode_command_round_trips() {
        let original = Command::SetMode(OperatingMode::Mouse);
        let mut buf: Vec<u8> = Vec::new();
        let mut cursor = Cursor::new(&mut buf);
        write_message(&mut cursor, build_command(&original))
            .await
            .unwrap();
        let mut read_cursor = Cursor::new(buf.as_slice());
        let back = read_command(&mut read_cursor).await.unwrap();
        assert!(matches!(back, Command::SetMode(OperatingMode::Mouse)));
    }

    #[tokio::test]
    async fn leap_calibration_command_round_trips() {
        let original = Command::LeapCalibration {
            action: crate::leap_calibration::LeapCalibrationCommand::CaptureStep,
        };
        let mut buf: Vec<u8> = Vec::new();
        let mut cursor = Cursor::new(&mut buf);
        write_message(&mut cursor, build_command(&original))
            .await
            .unwrap();

        let mut read_cursor = Cursor::new(buf.as_slice());
        let back = read_command(&mut read_cursor).await.unwrap();

        assert!(matches!(
            back,
            Command::LeapCalibration {
                action: crate::leap_calibration::LeapCalibrationCommand::CaptureStep
            }
        ));
    }

    #[tokio::test]
    async fn interaction_telemetry_round_trips() {
        use crate::spatial::{CoordinateSpace, DeviceKind, InteractionEvent, InteractionKind};

        let original = Telemetry::Interaction(InteractionEvent {
            kind: InteractionKind::Motion,
            source: DeviceKind::Myo,
            coordinate_space: CoordinateSpace::Desktop,
            confidence: 0.75,
            label: "myo_pointer_engaged".into(),
            dx: 8,
            dy: -3,
        });
        let mut buf: Vec<u8> = Vec::new();
        let mut cursor = Cursor::new(&mut buf);
        write_message(&mut cursor, build_telemetry(&original))
            .await
            .unwrap();
        let mut read_cursor = Cursor::new(buf.as_slice());
        let back = read_telemetry(&mut read_cursor).await.unwrap();
        match back {
            Telemetry::Interaction(event) => {
                assert_eq!(event.kind, InteractionKind::Motion);
                assert_eq!(event.source, DeviceKind::Myo);
                assert_eq!(event.coordinate_space, CoordinateSpace::Desktop);
                assert!((event.confidence - 0.75).abs() < 1e-5);
                assert_eq!(event.label, "myo_pointer_engaged");
                assert_eq!(event.dx, 8);
                assert_eq!(event.dy, -3);
            }
            other => panic!("wrong variant: {:?}", other),
        }
    }

    #[tokio::test]
    async fn raw_leap_telemetry_round_trips() {
        use crate::spatial::{LeapFrameTelemetry, RawTelemetry};

        let original = Telemetry::RawTelemetry(RawTelemetry::LeapFrame(LeapFrameTelemetry {
            frame: 11,
            width: 640,
            height: 240,
            bytes_used: 307200,
            mean_luma: 21.5,
            max_luma: 240,
        }));
        let mut buf: Vec<u8> = Vec::new();
        let mut cursor = Cursor::new(&mut buf);
        write_message(&mut cursor, build_telemetry(&original))
            .await
            .unwrap();
        let mut read_cursor = Cursor::new(buf.as_slice());
        let back = read_telemetry(&mut read_cursor).await.unwrap();
        match back {
            Telemetry::RawTelemetry(RawTelemetry::LeapFrame(frame)) => {
                assert_eq!(frame.frame, 11);
                assert_eq!(frame.width, 640);
                assert_eq!(frame.height, 240);
                assert_eq!(frame.bytes_used, 307200);
                assert!((frame.mean_luma - 21.5).abs() < 1e-5);
                assert_eq!(frame.max_luma, 240);
            }
            other => panic!("wrong variant: {:?}", other),
        }
    }

    #[tokio::test]
    async fn raw_leap_primitive_telemetry_round_trips() {
        use crate::spatial::{LeapPrimitiveTelemetry, RawTelemetry};

        let original =
            Telemetry::RawTelemetry(RawTelemetry::LeapPrimitives(LeapPrimitiveTelemetry {
                frame: 12,
                width: 640,
                height: 240,
                mean_luma: 18.5,
                max_luma: 242,
                threshold: 42,
                signal_pixels: 777,
                coverage: 0.125,
                presence: true,
                centroid_x: 0.33,
                centroid_y: 0.66,
                bounding_box: Some(crate::spatial::LeapBoundingBox {
                    min_x: 10,
                    min_y: 11,
                    max_x: 20,
                    max_y: 21,
                }),
                confidence: 0.87,
                absent_reason: None,
            }));
        let mut buf: Vec<u8> = Vec::new();
        let mut cursor = Cursor::new(&mut buf);
        write_message(&mut cursor, build_telemetry(&original))
            .await
            .unwrap();
        let mut read_cursor = Cursor::new(buf.as_slice());
        let back = read_telemetry(&mut read_cursor).await.unwrap();
        match back {
            Telemetry::RawTelemetry(RawTelemetry::LeapPrimitives(primitive)) => {
                assert_eq!(primitive.frame, 12);
                assert_eq!(primitive.signal_pixels, 777);
                assert!(primitive.presence);
                assert!((primitive.centroid_x - 0.33).abs() < 1e-5);
                assert!((primitive.centroid_y - 0.66).abs() < 1e-5);
                assert!((primitive.confidence - 0.87).abs() < 1e-5);
                assert_eq!(primitive.threshold, 42);
                assert!((primitive.coverage - 0.125).abs() < 1e-5);
                let bounding_box = primitive.bounding_box.unwrap();
                assert_eq!(bounding_box.min_x, 10);
                assert_eq!(bounding_box.min_y, 11);
                assert_eq!(bounding_box.max_x, 20);
                assert_eq!(bounding_box.max_y, 21);
                assert_eq!(primitive.absent_reason, None);
            }
            other => panic!("wrong variant: {:?}", other),
        }
    }

    #[tokio::test]
    async fn raw_leap_absent_reason_telemetry_round_trips() {
        use crate::spatial::{LeapAbsentReason, LeapPrimitiveTelemetry, RawTelemetry};

        let original =
            Telemetry::RawTelemetry(RawTelemetry::LeapPrimitives(LeapPrimitiveTelemetry {
                frame: 13,
                width: 640,
                height: 240,
                mean_luma: 8.5,
                max_luma: 64,
                threshold: 44,
                signal_pixels: 3,
                coverage: 0.01,
                presence: false,
                centroid_x: -1.0,
                centroid_y: -1.0,
                bounding_box: None,
                confidence: 0.12,
                absent_reason: Some(LeapAbsentReason::TooFewSignalPixels),
            }));

        let mut buf: Vec<u8> = Vec::new();
        let mut cursor = Cursor::new(&mut buf);
        write_message(&mut cursor, build_telemetry(&original))
            .await
            .unwrap();

        let mut read_cursor = Cursor::new(buf.as_slice());
        let back = read_telemetry(&mut read_cursor).await.unwrap();
        match back {
            Telemetry::RawTelemetry(RawTelemetry::LeapPrimitives(primitive)) => {
                assert_eq!(primitive.frame, 13);
                assert_eq!(primitive.threshold, 44);
                assert_eq!(primitive.signal_pixels, 3);
                assert!((primitive.coverage - 0.01).abs() < 1e-5);
                assert!(!primitive.presence);
                assert!((primitive.centroid_x - -1.0).abs() < 1e-5);
                assert!((primitive.centroid_y - -1.0).abs() < 1e-5);
                assert_eq!(primitive.bounding_box, None);
                assert!((primitive.confidence - 0.12).abs() < 1e-5);
                assert_eq!(
                    primitive.absent_reason,
                    Some(LeapAbsentReason::TooFewSignalPixels)
                );
            }
            other => panic!("wrong variant: {:?}", other),
        }
    }

    #[tokio::test]
    async fn raw_leap_primitive_defaults_do_not_fabricate_bbox() {
        let mut msg = capnp::message::Builder::new_default();
        {
            let mut root = msg.init_root::<schema::telemetry::Builder>();
            let mut raw = root.reborrow().init_raw_telemetry();
            raw.set_source("leap_primitives");
            raw.set_label("hand_absent");
            raw.set_frame(14);
            raw.set_width(640);
            raw.set_height(240);
        }

        let mut buf: Vec<u8> = Vec::new();
        let mut cursor = Cursor::new(&mut buf);
        write_message(&mut cursor, msg).await.unwrap();

        let mut read_cursor = Cursor::new(buf.as_slice());
        let back = read_telemetry(&mut read_cursor).await.unwrap();
        match back {
            Telemetry::RawTelemetry(RawTelemetry::LeapPrimitives(primitive)) => {
                assert_eq!(primitive.frame, 14);
                assert_eq!(primitive.bounding_box, None);
            }
            other => panic!("wrong variant: {:?}", other),
        }
    }

    #[tokio::test]
    async fn raw_leap_preview_telemetry_round_trips() {
        use crate::spatial::{LeapPreviewTelemetry, RawTelemetry};

        let original = Telemetry::RawTelemetry(RawTelemetry::LeapPreview(LeapPreviewTelemetry {
            frame: 22,
            source_width: 640,
            source_height: 240,
            preview_width: 2,
            preview_height: 1,
            left_rgba: vec![1, 1, 1, 255, 2, 2, 2, 255],
            right_rgba: vec![3, 3, 3, 255, 4, 4, 4, 255],
            threshold: 41,
        }));

        let mut buf: Vec<u8> = Vec::new();
        let mut cursor = Cursor::new(&mut buf);
        write_message(&mut cursor, build_telemetry(&original))
            .await
            .unwrap();

        let mut read_cursor = Cursor::new(buf.as_slice());
        let back = read_telemetry(&mut read_cursor).await.unwrap();
        match back {
            Telemetry::RawTelemetry(RawTelemetry::LeapPreview(preview)) => {
                assert_eq!(preview.frame, 22);
                assert_eq!(preview.source_width, 640);
                assert_eq!(preview.preview_width, 2);
                assert_eq!(preview.left_rgba, vec![1, 1, 1, 255, 2, 2, 2, 255]);
                assert_eq!(preview.right_rgba, vec![3, 3, 3, 255, 4, 4, 4, 255]);
                assert_eq!(preview.threshold, 41);
            }
            other => panic!("wrong variant: {:?}", other),
        }
    }

    #[tokio::test]
    async fn raw_leap_tracking_telemetry_round_trips() {
        use crate::spatial::{
            LeapCalibrationStep, LeapFingerTarget, LeapTrackingState, LeapTrackingTelemetry,
            RawTelemetry,
        };

        let original = Telemetry::RawTelemetry(RawTelemetry::LeapTracking(LeapTrackingTelemetry {
            frame: 44,
            state: LeapTrackingState::Pointing,
            reason: "stable pointing".into(),
            shape_score: 0.81,
            stereo_score: 0.72,
            temporal_score: 1.0,
            confidence: 0.84,
            fingertip: Some(LeapFingerTarget { x: 0.20, y: 0.30 }),
            calibration_step: LeapCalibrationStep::Complete,
            calibration_progress: 1.0,
            mouse_locked: true,
            capture_fps: 28.0,
            tracking_fps: 27.5,
            preview_fps: 25.0,
        }));

        let mut buf: Vec<u8> = Vec::new();
        let mut cursor = Cursor::new(&mut buf);
        write_message(&mut cursor, build_telemetry(&original))
            .await
            .unwrap();

        let mut read_cursor = Cursor::new(buf.as_slice());
        let back = read_telemetry(&mut read_cursor).await.unwrap();

        match back {
            Telemetry::RawTelemetry(RawTelemetry::LeapTracking(tracking)) => {
                assert_eq!(tracking.frame, 44);
                assert_eq!(tracking.state, LeapTrackingState::Pointing);
                assert_eq!(tracking.reason, "stable pointing");
                assert!((tracking.shape_score - 0.81).abs() < 1e-5);
                assert!((tracking.stereo_score - 0.72).abs() < 1e-5);
                assert!((tracking.temporal_score - 1.0).abs() < 1e-5);
                assert_eq!(tracking.fingertip.unwrap().x, 0.20);
                assert_eq!(tracking.calibration_step, LeapCalibrationStep::Complete);
                assert!(tracking.mouse_locked);
                assert!((tracking.capture_fps - 28.0).abs() < 1e-5);
            }
            other => panic!("wrong variant: {other:?}"),
        }
    }

    #[tokio::test]
    async fn recenter_round_trips() {
        let original = Command::Recenter;
        let mut buf: Vec<u8> = Vec::new();
        let mut cursor = Cursor::new(&mut buf);
        write_message(&mut cursor, build_command(&original))
            .await
            .unwrap();
        let mut read_cursor = Cursor::new(buf.as_slice());
        let back = read_command(&mut read_cursor).await.unwrap();
        assert!(matches!(back, Command::Recenter));
    }

    #[tokio::test]
    async fn source_control_command_round_trips() {
        use crate::spatial::SourceTarget;

        let original = Command::SetSourceTarget {
            source: DeviceKind::Leap,
            target: SourceTarget::Disabled,
        };
        let mut buf: Vec<u8> = Vec::new();
        let mut cursor = Cursor::new(&mut buf);
        write_message(&mut cursor, build_command(&original))
            .await
            .unwrap();

        let mut read_cursor = Cursor::new(buf.as_slice());
        let back = read_command(&mut read_cursor).await.unwrap();

        assert!(matches!(
            back,
            Command::SetSourceTarget {
                source: DeviceKind::Leap,
                target: SourceTarget::Disabled,
            }
        ));
    }

    #[tokio::test]
    async fn imu_config_round_trips() {
        let original = Command::SetImuConfig(ImuConfig {
            pointing_mode: PointingMode::Gyro,
            gyro_x_axis: GyroAxis::X,
            gyro_y_axis: GyroAxis::Z,
            gyro_invert_x: true,
            gyro_invert_y: false,
            gyro_gain_x: 1.4,
            gyro_gain_y: 0.75,
            gyro_skew_x_from_y: -0.22,
            gyro_skew_y_from_x: 0.31,
            roll_calibration_rad: 0.0,
            roll_calibration_valid: false,
            auto_level_alpha: 0.02,
            auto_level_gravity_tolerance: 0.18,
            deadzone_deg_s: 12.0,
            sensitivity: 0.07,
            curve_exponent: 1.3,
            ema_alpha: 0.3,
            one_euro_min_cutoff: 0.8,
            one_euro_beta: 0.04,
            max_delta: 60,
        });
        let mut buf: Vec<u8> = Vec::new();
        let mut cursor = Cursor::new(&mut buf);
        write_message(&mut cursor, build_command(&original))
            .await
            .unwrap();
        let mut read_cursor = Cursor::new(buf.as_slice());
        let back = read_command(&mut read_cursor).await.unwrap();
        match back {
            Command::SetImuConfig(c) => {
                assert!(matches!(c.pointing_mode, PointingMode::Gyro));
                assert!((c.deadzone_deg_s - 12.0).abs() < 1e-5);
                assert_eq!(c.max_delta, 60);
                assert_eq!(c.gyro_x_axis, GyroAxis::X);
                assert!(c.gyro_invert_x);
                assert!(!c.gyro_invert_y);
                assert!((c.gyro_gain_x - 1.4).abs() < 1e-5);
                assert!((c.gyro_gain_y - 0.75).abs() < 1e-5);
                assert!((c.gyro_skew_x_from_y + 0.22).abs() < 1e-5);
                assert!((c.gyro_skew_y_from_x - 0.31).abs() < 1e-5);
            }
            _ => panic!("wrong variant"),
        }
    }

    #[tokio::test]
    async fn custom_pose_bindings_round_trip() {
        use crate::config::{GestureConfig, PoseBindings};
        let original = Command::SetGestureConfig(GestureConfig {
            pose_hold_ms: 80,
            require_unlock: false,
            safety_double_tap_disable: false,
            engagement_required: true,
            bindings: PoseBindings {
                fist: PoseAction::LeftButtonHold,
                fingers_spread: PoseAction::MiddleClick,
                wave_in: PoseAction::ScrollUp,
                wave_out: PoseAction::ScrollDown,
                custom: vec![
                    CustomPoseBinding {
                        raw_hex: 0x0400,
                        name: "thumb_pinch".into(),
                        action: PoseAction::RightClick,
                    },
                    CustomPoseBinding {
                        raw_hex: 0x07ff,
                        name: "wrist_wiggle".into(),
                        action: PoseAction::Recenter,
                    },
                ],
            },
        });
        let mut buf: Vec<u8> = Vec::new();
        let mut cursor = Cursor::new(&mut buf);
        write_message(&mut cursor, build_command(&original))
            .await
            .unwrap();
        let mut read_cursor = Cursor::new(buf.as_slice());
        let back = read_command(&mut read_cursor).await.unwrap();
        match back {
            Command::SetGestureConfig(g) => {
                assert_eq!(g.bindings.custom.len(), 2);
                assert_eq!(g.bindings.custom[0].raw_hex, 0x0400);
                assert_eq!(g.bindings.custom[0].name, "thumb_pinch");
                assert!(matches!(
                    g.bindings.custom[0].action,
                    PoseAction::RightClick
                ));
                assert_eq!(g.bindings.custom[1].raw_hex, 0x07ff);
                assert!(matches!(g.bindings.custom[1].action, PoseAction::Recenter));
            }
            _ => panic!("wrong variant"),
        }
    }
}
