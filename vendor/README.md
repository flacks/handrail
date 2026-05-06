# vendor/

Upstream reference files vendored into the repo so we don't have to chase
flaky URLs while iterating.

## `myohw.h`

The Myo Bluetooth wire-format header from
[`thalmiclabs/myo-bluetooth`](https://github.com/thalmiclabs/myo-bluetooth)
(Apache-2.0). 396 lines. Authoritative source for:

- Service / characteristic UUIDs (16-bit shorts substituted into the base
  `d506xxxx-a904-deb9-4748-2c7f4a124842`).
- Packet layouts: `myohw_imu_data_t` (20 B), `myohw_classifier_event_t`
  (3 B), `myohw_motion_event_t` (3 B), `myohw_emg_data_t` (16 B).
- IMU scale factors (`MYOHW_ORIENTATION_SCALE = 16384.0`,
  `MYOHW_ACCELEROMETER_SCALE = 2048.0`, `MYOHW_GYROSCOPE_SCALE = 16.0`).
- Default IMU sample rate (50 Hz) and EMG sample rate (200 Hz).
- All command opcodes (`set_mode`, `vibrate`, `vibrate2`, `unlock`, etc.).
- Pose / arm / x-direction enums.

Our `src/protocol.rs` is a hand-translation of this. Cross-check
`src/protocol.rs` against `vendor/myohw.h` whenever firmware behaviour
surprises us.

### Things this header tells us that we are NOT yet using

These map to ideas worth trying when the cursor algorithm gets reworked:

1. **`MotionEventCharacteristic` (0x0502, indicate-only)** — fires on
   physical taps to the armband. Tap events have a `tap_direction` and
   `tap_count`. A hardware-detected single tap is far faster than the
   pose classifier and could serve as an extra click source.

2. **`myohw_imu_mode_send_raw` (0x04)** — gives raw, unfiltered IMU. The
   default `send_data` mode (0x01) returns Madgwick-fused output from
   firmware. If a band has `imu_calibrated: 0` (see `myo.json` /
   `myo.jsonc`), that fused quaternion is unreliable — running our own
   sensor fusion on raw data is likely the big win for pointing quality.

3. **EMG (0x0005 service, 200 Hz)** — actual muscle activity samples.
   Useful as a _click intent_ signal that's quicker than waiting for
   the pose classifier to produce a pose label.

4. **`myohw_command_vibrate2` (0x07)** — programmable 6-step vibration
   pattern (duration + strength per step). Better haptic feedback than
   the three-level short/medium/long.
