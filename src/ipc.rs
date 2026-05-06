/// IPC: Cap'n Proto messages over a Unix domain socket.
///
/// The schema lives in `proto/myo_mouse.capnp` and is compiled at build time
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

// The generated capnp module lives at the crate root (lib.rs in library
// builds; or main.rs in the daemon binary build) because the codegen emits
// absolute `crate::myo_mouse_capnp::...` paths. Use a non-pub `use` so this
// works whether the upstream module is `pub` (lib.rs) or private (main.rs).
use crate::myo_mouse_capnp as schema;

/// Default socket path — mirrors `Config::default()`.
pub fn default_socket_path() -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    dir.join("myo-mouse.sock")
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
    pub engaged: bool,
    /// Current bias estimate the daemon's IMU pipeline has converged on.
    pub bias_gyro: [f32; 3],
    /// True while the daemon's rest gate is suppressing cursor motion.
    pub at_rest: bool,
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
pub enum Command {
    SetMode(OperatingMode),
    SetImuConfig(ImuConfig),
    SetGestureConfig(GestureConfig),
    Recenter,
    SaveConfig { path: Option<PathBuf> },
    Vibrate { strength: String },
    RequestSnapshot,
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
                b.set_engaged(i.engaged);
                b.set_at_rest(i.at_rest);
                set_f32_list(b.reborrow().init_orientation(4), &i.orientation);
                set_f32_list(b.reborrow().init_gyroscope(3), &i.gyroscope);
                set_f32_list(b.reborrow().init_accelerometer(3), &i.accelerometer);
                set_f32_list(b.reborrow().init_bias_gyro(3), &i.bias_gyro);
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
        }
    }
    msg
}

fn set_f32_list(mut list: capnp::primitive_list::Builder<f32>, src: &[f32]) {
    for (i, v) in src.iter().enumerate() {
        list.set(i as u32, *v);
    }
}

fn fill_imu_config(mut b: schema::imu_config::Builder, c: &ImuConfig) {
    b.set_pointing_mode(match c.pointing_mode {
        PointingMode::Quaternion => "quaternion",
        PointingMode::Gyro => "gyro",
    });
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
            Telemetry::Imu(ImuTelemetry {
                frame: b.get_frame(),
                orientation: read_f32_array(b.get_orientation()?)?,
                gyroscope: read_f32_array_3(b.get_gyroscope()?)?,
                accelerometer: read_f32_array_3(b.get_accelerometer()?)?,
                dx: b.get_dx(),
                dy: b.get_dy(),
                mouse_active: b.get_active(),
                engaged: b.get_engaged(),
                bias_gyro,
                at_rest: b.get_at_rest(),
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
    })
}

fn read_imu_config(b: schema::imu_config::Reader<'_>) -> Result<ImuConfig> {
    let pm = b.get_pointing_mode()?.to_str()?;
    let pointing_mode = match pm {
        "gyro" => PointingMode::Gyro,
        _ => PointingMode::Quaternion,
    };
    let gyro_x_axis = GyroAxis::parse(b.get_gyro_x_axis()?.to_str()?).unwrap_or(GyroAxis::Y);
    let gyro_y_axis = GyroAxis::parse(b.get_gyro_y_axis()?.to_str()?).unwrap_or(GyroAxis::Z);
    Ok(ImuConfig {
        pointing_mode,
        gyro_x_axis,
        gyro_y_axis,
        gyro_invert_x: b.get_gyro_invert_x(),
        gyro_invert_y: b.get_gyro_invert_y(),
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
            engaged: true,
            bias_gyro: [0.5, -0.25, 0.1],
            at_rest: true,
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
                assert!(i.engaged);
                assert!(i.at_rest);
                assert!((i.bias_gyro[0] - 0.5).abs() < 1e-5);
                assert!((i.bias_gyro[1] - -0.25).abs() < 1e-5);
                assert_eq!(i.orientation, [1.0, 0.0, 0.0, 0.0]);
            }
            other => panic!("wrong variant: {:?}", other),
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
    async fn imu_config_round_trips() {
        let original = Command::SetImuConfig(ImuConfig {
            pointing_mode: PointingMode::Gyro,
            gyro_x_axis: GyroAxis::X,
            gyro_y_axis: GyroAxis::Z,
            gyro_invert_x: true,
            gyro_invert_y: false,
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
