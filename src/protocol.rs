//! Handrail translated the Myo Bluetooth definitions from `vendor/myohw.h`
//! into Rust and added packet parsers and command builders.
//! The original header is Copyright 2015 Google LLC, licensed under
//! Apache-2.0 (see `vendor/LICENSE-APACHE-2.0`).
//!
//! Myo-specific UUIDs use the base `d506XXXX-a904-deb9-4748-2c7f4a124842`,
//! where `XXXX` is the 16-bit short UUID.

use byteorder::{LittleEndian, ReadBytesExt};
use std::io::Cursor;
use thiserror::Error;
use uuid::Uuid;

// ---------------------------------------------------------------------------
// UUID helpers
// ---------------------------------------------------------------------------

/// Construct a full 128-bit Myo UUID from a 16-bit short UUID.
/// Base: d506XXXX-a904-deb9-4748-2c7f4a124842
pub fn myo_uuid(short: u16) -> Uuid {
    // Base as u128, big-endian:
    // d5 06 00 00 a9 04 de b9 47 48 2c 7f 4a 12 48 42
    // We substitute bytes 2–3 (index 2,3 in big-endian order) with the short UUID.
    let base: u128 = 0xd506_0000_a904_deb9_4748_2c7f_4a12_4842;
    let uuid_u128 = (base & !(0xffff << 96)) | ((short as u128) << 96);
    Uuid::from_u128(uuid_u128)
}

// Service UUIDs
pub fn svc_control() -> Uuid {
    myo_uuid(0x0001)
}
pub fn svc_imu() -> Uuid {
    myo_uuid(0x0002)
}
pub fn svc_classifier() -> Uuid {
    myo_uuid(0x0003)
}
pub fn svc_emg() -> Uuid {
    myo_uuid(0x0005)
}

// Characteristic UUIDs
pub fn char_myo_info() -> Uuid {
    myo_uuid(0x0101)
} // Read: fw_info
pub fn char_firmware_version() -> Uuid {
    myo_uuid(0x0201)
} // Read: fw_version
pub fn char_command() -> Uuid {
    myo_uuid(0x0401)
} // Write: commands
pub fn char_imu_data() -> Uuid {
    myo_uuid(0x0402)
} // Notify: IMU at 50 Hz
pub fn char_motion_event() -> Uuid {
    myo_uuid(0x0502)
} // Indicate: tap events
pub fn char_classifier_event() -> Uuid {
    myo_uuid(0x0103)
} // Indicate: pose events
pub fn char_emg_data_0() -> Uuid {
    myo_uuid(0x0105)
}
pub fn char_emg_data_1() -> Uuid {
    myo_uuid(0x0205)
}
pub fn char_emg_data_2() -> Uuid {
    myo_uuid(0x0305)
}
pub fn char_emg_data_3() -> Uuid {
    myo_uuid(0x0405)
}

/// Standard Bluetooth SIG Battery Service. The Myo exposes this alongside
/// its custom services so any generic BLE tool can read battery level.
/// 16-bit UUID 0x180F → 0000180f-0000-1000-8000-00805f9b34fb (full form).
pub fn svc_battery() -> Uuid {
    Uuid::from_u128(0x0000_180f_0000_1000_8000_0080_5f9b_34fb)
}

/// Standard Battery Level characteristic — reads as a single uint8 (0..=100).
/// Notifications fire when the band updates its estimate (~minutes apart).
pub fn char_battery_level() -> Uuid {
    Uuid::from_u128(0x0000_2a19_0000_1000_8000_0080_5f9b_34fb)
}

/// The advertisement/info UUID used to identify a Myo during scanning.
/// Byte 13 is 0x01 instead of 0x00.
pub fn myo_service_info_uuid() -> Uuid {
    // d5060100-a904-deb9-4748-2c7f4a124842
    Uuid::from_u128(0xd506_0100_a904_deb9_4748_2c7f_4a12_4842)
}

// ---------------------------------------------------------------------------
// Parse errors
// ---------------------------------------------------------------------------

#[derive(Debug, Error)]
pub enum ParseError {
    #[error("packet too short: expected {expected} bytes, got {got}")]
    TooShort { expected: usize, got: usize },
    #[error("unknown pose value: {0:#06x}")]
    UnknownPose(u16),
    #[error("unknown arm value: {0:#04x}")]
    UnknownArm(u8),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

// ---------------------------------------------------------------------------
// IMU data (20 bytes, big-endian)
// ---------------------------------------------------------------------------

/// Scale factors from myohw.h
pub const ORIENTATION_SCALE: f32 = 16384.0;
pub const ACCELEROMETER_SCALE: f32 = 2048.0;
pub const GYROSCOPE_SCALE: f32 = 16.0;

/// Parsed IMU frame. All values are in physical units.
#[derive(Debug, Clone)]
pub struct ImuData {
    /// Unit quaternion [w, x, y, z]
    pub orientation: [f32; 4],
    /// Acceleration in g [-16..+16]
    pub accelerometer: [f32; 3],
    /// Angular velocity in deg/s [-2000..+2000]
    pub gyroscope: [f32; 3],
}

/// Parse a 20-byte IMU notification payload.
///
/// Wire format is **little-endian** despite myohw.h's "all values are
/// big-endian" comment at the top of the data-structures section. That
/// comment refers to the UUID byte sequence (network order); the actual
/// IMU/EMG packet structs are sent as raw little-endian int16s by the
/// Myo's ARM Cortex-M firmware. Every working community Myo library
/// (myo.js, pymyo, etc.) confirms LE for these. Parsing as BE was the
/// root cause of "wild gyro values when stationary" — wire bytes for a
/// genuinely-still 5 deg/s reading came in as [0x50, 0x00] and our BE
/// parser turned that into 0x5000 = 1280 deg/s.
pub fn parse_imu(data: &[u8]) -> Result<ImuData, ParseError> {
    if data.len() < 20 {
        return Err(ParseError::TooShort {
            expected: 20,
            got: data.len(),
        });
    }
    let mut cur = Cursor::new(data);

    let w = cur.read_i16::<LittleEndian>()? as f32 / ORIENTATION_SCALE;
    let x = cur.read_i16::<LittleEndian>()? as f32 / ORIENTATION_SCALE;
    let y = cur.read_i16::<LittleEndian>()? as f32 / ORIENTATION_SCALE;
    let z = cur.read_i16::<LittleEndian>()? as f32 / ORIENTATION_SCALE;

    let ax = cur.read_i16::<LittleEndian>()? as f32 / ACCELEROMETER_SCALE;
    let ay = cur.read_i16::<LittleEndian>()? as f32 / ACCELEROMETER_SCALE;
    let az = cur.read_i16::<LittleEndian>()? as f32 / ACCELEROMETER_SCALE;

    let gx = cur.read_i16::<LittleEndian>()? as f32 / GYROSCOPE_SCALE;
    let gy = cur.read_i16::<LittleEndian>()? as f32 / GYROSCOPE_SCALE;
    let gz = cur.read_i16::<LittleEndian>()? as f32 / GYROSCOPE_SCALE;

    Ok(ImuData {
        orientation: [w, x, y, z],
        accelerometer: [ax, ay, az],
        gyroscope: [gx, gy, gz],
    })
}

// ---------------------------------------------------------------------------
// Classifier event (3 bytes, big-endian)
// ---------------------------------------------------------------------------

/// myohw_pose_t — extended with `Custom(u16)` so unknown / firmware-specific
/// pose codes (e.g. 0x0400 seen in some builds) are preserved verbatim and
/// can be bound by the user via the GUI/TUI rather than rejected as parse
/// errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Pose {
    Rest,
    Fist,
    WaveIn,
    WaveOut,
    FingersSpread,
    DoubleTap,
    /// "Unknown" sentinel from firmware (0xFFFF).
    Unknown,
    /// Any other raw hex value reported by the band.
    Custom(u16),
}

impl Pose {
    /// Wire-format hex value. Round-trips with `from_raw`.
    pub fn raw(&self) -> u16 {
        match self {
            Pose::Rest => 0x0000,
            Pose::Fist => 0x0001,
            Pose::WaveIn => 0x0002,
            Pose::WaveOut => 0x0003,
            Pose::FingersSpread => 0x0004,
            Pose::DoubleTap => 0x0005,
            Pose::Unknown => 0xffff,
            Pose::Custom(v) => *v,
        }
    }

    /// Build from a raw u16. Recognised standard codes map to their named
    /// variant; everything else becomes `Custom(v)` (never errors).
    pub fn from_raw(v: u16) -> Self {
        match v {
            0x0000 => Pose::Rest,
            0x0001 => Pose::Fist,
            0x0002 => Pose::WaveIn,
            0x0003 => Pose::WaveOut,
            0x0004 => Pose::FingersSpread,
            0x0005 => Pose::DoubleTap,
            0xffff => Pose::Unknown,
            v => Pose::Custom(v),
        }
    }

    /// Default human-friendly name for the standard poses; custom codes get
    /// a hex literal like "pose_0x0400".
    pub fn default_name(&self) -> String {
        match self {
            Pose::Rest => "rest".into(),
            Pose::Fist => "fist".into(),
            Pose::WaveIn => "wave_in".into(),
            Pose::WaveOut => "wave_out".into(),
            Pose::FingersSpread => "fingers_spread".into(),
            Pose::DoubleTap => "double_tap".into(),
            Pose::Unknown => "unknown".into(),
            Pose::Custom(v) => format!("pose_{:#06x}", v),
        }
    }
}

impl From<u16> for Pose {
    fn from(v: u16) -> Self {
        Pose::from_raw(v)
    }
}

/// myohw_arm_t
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arm {
    Right,
    Left,
    Unknown,
}

impl TryFrom<u8> for Arm {
    type Error = ParseError;
    fn try_from(v: u8) -> Result<Self, ParseError> {
        match v {
            0x01 => Ok(Arm::Right),
            0x02 => Ok(Arm::Left),
            0xff => Ok(Arm::Unknown),
            v => Err(ParseError::UnknownArm(v)),
        }
    }
}

/// myohw_x_direction_t
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XDirection {
    TowardWrist,
    TowardElbow,
    Unknown,
}

/// myohw_classifier_event_type_t + payload
#[derive(Debug, Clone)]
pub enum ClassifierEvent {
    ArmSynced {
        arm: Arm,
        x_direction: XDirection,
    },
    ArmUnsynced,
    Pose(Pose),
    Unlocked,
    Locked,
    SyncFailed,
    /// Undocumented event types seen in the wild (e.g. 0x07). Ignored.
    Unknown,
}

/// Parse a 3-byte classifier event notification payload.
pub fn parse_classifier_event(data: &[u8]) -> Result<ClassifierEvent, ParseError> {
    if data.len() < 3 {
        return Err(ParseError::TooShort {
            expected: 3,
            got: data.len(),
        });
    }
    let event_type = data[0];
    match event_type {
        // Standard myohw.h events
        0x01 | 0x07 => {
            // arm_synced — 0x01 per spec, 0x07 seen in some firmware revisions.
            // data=[type, arm, x_direction, ...]
            let arm = Arm::try_from(data[1]).unwrap_or(Arm::Unknown);
            let x_direction = match data[2] {
                0x01 => XDirection::TowardWrist,
                0x02 => XDirection::TowardElbow,
                _ => XDirection::Unknown,
            };
            tracing::debug!(
                "ArmSynced: arm={arm:?} x_dir={x_direction:?} (event_type={event_type:#04x})"
            );
            Ok(ClassifierEvent::ArmSynced { arm, x_direction })
        }
        0x02 => Ok(ClassifierEvent::ArmUnsynced),
        0x03 => {
            // Same little-endian wire format as the IMU packets — see
            // parse_imu's comment. With BE parsing, the user's natural
            // fingers-spread gesture (firmware code 0x0004, wire bytes
            // [0x04, 0x00]) was being read back as 0x0400 (Custom),
            // which is why the default fingers_spread binding never
            // fired and engagement stayed off.
            let pose_raw = u16::from_le_bytes([data[1], data[2]]);
            // Pose::from_raw never errors — unknown codes become Custom(v).
            Ok(ClassifierEvent::Pose(Pose::from_raw(pose_raw)))
        }
        0x04 => Ok(ClassifierEvent::Unlocked),
        0x05 => Ok(ClassifierEvent::Locked),
        0x06 => Ok(ClassifierEvent::SyncFailed),
        v => {
            tracing::debug!("Unknown classifier event type: {v:#04x} data={data:?}");
            Ok(ClassifierEvent::Unknown)
        }
    }
}

// ---------------------------------------------------------------------------
// Commands (write to CommandCharacteristic 0x0401)
// ---------------------------------------------------------------------------

/// myohw_emg_mode_t
#[derive(Debug, Clone, Copy)]
#[repr(u8)]
pub enum EmgMode {
    None = 0x00,
    SendEmg = 0x02,
    SendEmgRaw = 0x03,
}

/// myohw_imu_mode_t
#[derive(Debug, Clone, Copy)]
#[repr(u8)]
pub enum ImuMode {
    None = 0x00,
    SendData = 0x01,
    SendEvents = 0x02,
    SendAll = 0x03,
    SendRaw = 0x04,
}

/// myohw_classifier_mode_t
#[derive(Debug, Clone, Copy)]
#[repr(u8)]
pub enum ClassifierMode {
    Disabled = 0x00,
    Enabled = 0x01,
}

/// myohw_vibration_type_t
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum VibrationKind {
    None = 0x00,
    Short = 0x01,
    Medium = 0x02,
    Long = 0x03,
}

/// myohw_sleep_mode_t
#[derive(Debug, Clone, Copy)]
#[repr(u8)]
pub enum SleepMode {
    Normal = 0x00,
    NeverSleep = 0x01,
}

/// myohw_unlock_type_t
#[derive(Debug, Clone, Copy)]
#[repr(u8)]
pub enum UnlockType {
    Lock = 0x00,
    Timed = 0x01,
    Hold = 0x02,
}

/// Build a set_mode command (5 bytes).
pub fn cmd_set_mode(emg: EmgMode, imu: ImuMode, classifier: ClassifierMode) -> Vec<u8> {
    vec![0x01, 0x03, emg as u8, imu as u8, classifier as u8]
}

/// Stop EMG and IMU before disconnecting. Disabled would also reset the
/// onboard pose classifier (see vendor/myohw.h, myohw_classifier_mode_t).
pub fn cmd_stop_sensor_streams() -> Vec<u8> {
    cmd_set_mode(EmgMode::None, ImuMode::None, ClassifierMode::Enabled)
}

/// Build a vibrate command (3 bytes).
pub fn cmd_vibrate(kind: VibrationKind) -> Vec<u8> {
    vec![0x03, 0x01, kind as u8]
}

/// Build a set_sleep_mode command (3 bytes).
pub fn cmd_set_sleep_mode(mode: SleepMode) -> Vec<u8> {
    vec![0x09, 0x01, mode as u8]
}

/// Build an unlock command (3 bytes).
pub fn cmd_unlock(kind: UnlockType) -> Vec<u8> {
    vec![0x0a, 0x01, kind as u8]
}

/// Build a user_action command (3 bytes).
pub fn cmd_user_action() -> Vec<u8> {
    vec![0x0b, 0x01, 0x00]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_myo_uuid_control() {
        // ControlService 0x0001 → d5060001-a904-deb9-4748-2c7f4a124842
        let uuid = myo_uuid(0x0001);
        assert_eq!(uuid.to_string(), "d5060001-a904-deb9-4748-2c7f4a124842");
    }

    #[test]
    fn test_myo_uuid_imu_data() {
        // IMUDataCharacteristic 0x0402
        let uuid = myo_uuid(0x0402);
        assert_eq!(uuid.to_string(), "d5060402-a904-deb9-4748-2c7f4a124842");
    }

    #[test]
    fn test_parse_imu_known_bytes() {
        // 20 bytes, all zero except gyro[1] = 160 raw (= 10 deg/s) in
        // little-endian. Gyro starts at byte 14; gyro[1] occupies 16–17.
        // 160 = 0x00A0 → little-endian wire [0xA0, 0x00].
        let mut data = vec![0u8; 20];
        data[16] = 0xa0;
        data[17] = 0x00;
        let imu = parse_imu(&data).unwrap();
        assert!((imu.gyroscope[1] - 10.0).abs() < 0.001);
    }

    #[test]
    fn test_parse_imu_accel_at_rest_reads_one_g() {
        // Sanity check that drove the LE switch: at rest the band reads
        // ~1 g of gravity on whichever axis is "down". Encode 2048 raw
        // (= 1.0 g) on accel[2] in little-endian: [0x00, 0x08].
        let mut data = vec![0u8; 20];
        data[12] = 0x00;
        data[13] = 0x08;
        let imu = parse_imu(&data).unwrap();
        let mag = (imu.accelerometer[0].powi(2)
            + imu.accelerometer[1].powi(2)
            + imu.accelerometer[2].powi(2))
        .sqrt();
        assert!((mag - 1.0).abs() < 1e-3, "expected |accel|≈1g, got {mag}");
    }

    #[test]
    fn test_parse_classifier_pose_fist() {
        // type=0x03 (pose), pose=0x0001 (Fist) in little-endian wire bytes.
        let data = vec![0x03, 0x01, 0x00];
        let evt = parse_classifier_event(&data).unwrap();
        assert!(matches!(evt, ClassifierEvent::Pose(Pose::Fist)));
    }

    #[test]
    fn test_parse_classifier_pose_fingers_spread() {
        // The user's actual gesture. Wire bytes [0x04, 0x00] should now
        // parse to FingersSpread (0x0004) rather than Custom(0x0400),
        // which is what was breaking engagement.
        let data = vec![0x03, 0x04, 0x00];
        let evt = parse_classifier_event(&data).unwrap();
        assert!(matches!(evt, ClassifierEvent::Pose(Pose::FingersSpread)));
    }

    #[test]
    fn test_parse_classifier_arm_synced() {
        // type=0x01, arm=right(0x01), x_direction=toward_wrist(0x01)
        let data = vec![0x01, 0x01, 0x01];
        let evt = parse_classifier_event(&data).unwrap();
        assert!(matches!(
            evt,
            ClassifierEvent::ArmSynced {
                arm: Arm::Right,
                x_direction: XDirection::TowardWrist
            }
        ));
    }

    #[test]
    fn test_cmd_set_mode() {
        let bytes = cmd_set_mode(EmgMode::None, ImuMode::SendData, ClassifierMode::Enabled);
        assert_eq!(bytes, vec![0x01, 0x03, 0x00, 0x01, 0x01]);
    }

    #[test]
    fn shutdown_stops_sensor_streams_without_resetting_the_classifier() {
        assert_eq!(cmd_stop_sensor_streams(), [0x01, 0x03, 0x00, 0x00, 0x01]);
    }

    #[test]
    fn test_cmd_vibrate() {
        let bytes = cmd_vibrate(VibrationKind::Medium);
        assert_eq!(bytes, vec![0x03, 0x01, 0x02]);
    }

    #[test]
    fn test_cmd_set_sleep_mode() {
        let bytes = cmd_set_sleep_mode(SleepMode::NeverSleep);
        assert_eq!(bytes, vec![0x09, 0x01, 0x01]);
    }
}
