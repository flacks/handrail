@0xb8c35e7fa92043d1;

# Handrail daemon IPC. The daemon listens on a
# Unix domain socket and exchanges length-prefixed capnp messages with each
# connected client (GUI or TUI). The wire format is `serialize_packed`'s
# default framing — every read_message / write_message call corresponds to a
# single Telemetry or Command.
#
# Two top-level message types:
#   Telemetry — daemon → client (push: IMU frames, pose events, status, mode)
#   Command   — client → daemon (push: set mode, tune config, recenter, etc.)
#
# A client should issue `requestSnapshot` after connecting to receive an
# initial Status + Mode update.

# ───── Telemetry payloads ────────────────────────────────────────────────

struct ImuFrame {
  frame         @0 :UInt64;
  orientation   @1 :List(Float32);   # [w, x, y, z], Madgwick-fused
  gyroscope     @2 :List(Float32);   # [gx, gy, gz] deg/s
  accelerometer @3 :List(Float32);   # [ax, ay, az] g
  dx            @4 :Int32;            # cursor delta this frame (px)
  dy            @5 :Int32;
  active        @6 :Bool;             # daemon's OperatingMode is Mouse
  engaged       @7 :Bool;             # engagement pose currently held
  biasGyro      @8 :List(Float32);   # [bx, by, bz] deg/s — current bias estimate
  atRest        @9 :Bool;             # rest gate is currently engaged
  pointerActive @10 :Bool;            # true when this IMU frame was authorized to move the cursor
  armSignX      @11 :Float32 = 1.0;
  armSignY      @12 :Float32 = 1.0;
  gravity             @13 :List(Float32);   # [gx, gy, gz] normalized estimate, or zeros
  rollRad             @14 :Float32;
  rollConfidence      @15 :Float32;
  preFilterX          @16 :Float32;
  preFilterY          @17 :Float32;
  rollCalibrated      @18 :Bool;
}

struct PoseEvent {
  pose   @0 :Text;                    # "Fist" | "FingersSpread" | ... | "ArmSynced(...)"
  active @1 :Bool;
}

struct StatusUpdate {
  connected @0 :Bool;
  address   @1 :Text;                 # BLE address or "" if not connected
  message   @2 :Text;
}

struct ModeUpdate {
  mode @0 :Text;                      # serialized OperatingMode ("disabled"|"mouse")
}

struct BatteryUpdate {
  level @0 :UInt8;                    # 0..=100 percent
}

struct DeviceStatusUpdate {
  kind    @0 :Text;      # "myo" | "leap"
  state   @1 :Text;      # "disabled" | "disconnected" | "connecting" | "connected" | "streaming" | "error"
  label   @2 :Text;
  message @3 :Text;
  battery @4 :Int16;     # -1 = unknown, otherwise 0..=100
  quality @5 :Float32;   # -1.0 = unknown, otherwise 0.0..=1.0
}

struct DaemonStatusUpdate {
  mode     @0 :Text;
  devices  @1 :List(DeviceStatusUpdate);
  warnings @2 :List(Text);
}

struct InteractionUpdate {
  kind            @0 :Text;    # see spatial::InteractionKind
  source          @1 :Text;    # see spatial::DeviceKind
  coordinateSpace @2 :Text;    # see spatial::CoordinateSpace
  confidence      @3 :Float32;
  label           @4 :Text;
  dx              @5 :Int32;
  dy              @6 :Int32;
}

struct RawTelemetryUpdate {
  source       @0 :Text;
  label        @1 :Text;
  frame        @2 :UInt64;
  width        @3 :UInt32;
  height       @4 :UInt32;
  bytesUsed    @5 :UInt64;
  meanLuma     @6 :Float32;
  maxLuma      @7 :UInt8;
  presence     @8 :Bool;
  centroidX    @9 :Float32;
  centroidY    @10 :Float32;
  signalPixels @11 :UInt32;
  confidence   @12 :Float32;
  previewWidth @13 :UInt32;
  previewHeight @14 :UInt32;
  leftRgba @15 :Data;
  rightRgba @16 :Data;
  threshold @17 :UInt8;
  coverage @18 :Float32;
  bboxMinX @19 :Int32;
  bboxMinY @20 :Int32;
  bboxMaxX @21 :Int32;
  bboxMaxY @22 :Int32;
  absentReason @23 :Text;
  bboxPresent @24 :Bool;
  trackingState @25 :Text;
  trackingReason @26 :Text;
  shapeScore @27 :Float32;
  stereoScore @28 :Float32;
  temporalScore @29 :Float32;
  fingertipX @30 :Float32 = -1.0;
  fingertipY @31 :Float32 = -1.0;
  calibrationStep @32 :Text;
  calibrationProgress @33 :Float32;
  mouseLocked @34 :Bool = true;
  captureFps @35 :Float32;
  trackingFps @36 :Float32;
  previewFps @37 :Float32;
}

struct ConfigSnapshotUpdate {
  imu      @0 :ImuConfig;
  gestures @1 :GestureConfig;
}

struct Telemetry {
  union {
    imu          @0 :ImuFrame;
    pose         @1 :PoseEvent;
    status       @2 :StatusUpdate;
    mode         @3 :ModeUpdate;
    battery      @4 :BatteryUpdate;
    daemonStatus @5 :DaemonStatusUpdate;
    interaction  @6 :InteractionUpdate;
    rawTelemetry @7 :RawTelemetryUpdate;
    configSnapshot @8 :ConfigSnapshotUpdate;
  }
}

# ───── Command payloads ──────────────────────────────────────────────────

struct ImuConfig {
  pointingMode     @0 :Text;          # "canvas_gyro" | "canvas_gyro_auto_level" | "air_pointer" | "manual_gyro"; old "gyro"/"quaternion" still parse
  deadzoneDegS     @1 :Float32;
  sensitivity      @2 :Float32;
  curveExponent    @3 :Float32;
  oneEuroMinCutoff @4 :Float32;
  oneEuroBeta      @5 :Float32;
  maxDelta         @6 :Int32;
  # Gyro-mode axis remapping ("x"|"y"|"z") and per-axis sign flips.
  gyroXAxis        @7 :Text;
  gyroYAxis        @8 :Text;
  gyroInvertX      @9 :Bool;
  gyroInvertY      @10 :Bool;
  gyroGainX        @11 :Float32 = 1.0;
  gyroGainY        @12 :Float32 = 1.0;
  gyroSkewXFromY   @13 :Float32;
  gyroSkewYFromX   @14 :Float32;
  rollCalibrationRad           @15 :Float32;
  rollCalibrationValid         @16 :Bool;
  autoLevelAlpha               @17 :Float32 = 0.02;
  autoLevelGravityTolerance    @18 :Float32 = 0.18;
}

struct CustomPoseBinding {
  rawHex @0 :UInt16;
  name   @1 :Text;
  action @2 :Text;
}

struct PoseBindings {
  fist          @0 :Text;
  fingersSpread @1 :Text;
  waveIn        @2 :Text;
  waveOut       @3 :Text;
  custom        @4 :List(CustomPoseBinding);
}

struct GestureConfig {
  poseHoldMs              @0 :UInt64;
  bindings                @1 :PoseBindings;
  safetyDoubleTapDisable  @2 :Bool;
  engagementRequired      @3 :Bool;
}

struct SourceControlCommand {
  source @0 :Text;                    # "myo" | "leap"
  target @1 :Text;                    # "enabled" | "disabled"
}

struct LeapCalibrationCommand {
  action @0 :Text;                    # "start" | "cancel" | "capture_step" | "reset"
}

struct Command {
  union {
    setMode          @0 :Text;        # "disabled" | "mouse"
    setImuConfig     @1 :ImuConfig;
    setGestureConfig @2 :GestureConfig;
    recenter         @3 :Void;
    saveConfig       @4 :Text;        # path to write to; empty string = daemon default
    vibrate          @5 :Text;        # "short" | "medium" | "long"
    requestSnapshot  @6 :Void;        # ask daemon for current status + mode
    sourceControl    @7 :SourceControlCommand;
    leapCalibration  @8 :LeapCalibrationCommand;
  }
}
