# Myo + Leap Fusion Mission Control Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build the first scenario-driven Myo aim + Leap intent milestone without regressing Myo-only pointer behavior.

**Architecture:** Keep the daemon additive: raw Leap capture remains isolated, Leap primitive detection is pure and testable, fusion state is pure and testable, IPC carries additive telemetry, and the GUI reads the expanded telemetry into a Mission Control shell. The first measured scenario is Typing Nearby because it can be measured with existing Myo telemetry plus Leap presence before pinch/grab classification is reliable.

**Tech Stack:** Rust 2024, Tokio, V4L2 via `v4l`, Cap'n Proto IPC, Iced 0.14 GUI, Nix dev shell verification.

---

## Source Map

- Modify `src/spatial.rs`: shared telemetry structs, interaction helper constructors, enum round-trip tests.
- Create `src/leap_tracker.rs`: pure Leap frame-to-primitive detector; no V4L device access.
- Modify `src/leap.rs`: keep discovery/capture and frame summary functions; tests stay there for V4L-independent helpers.
- Modify `src/lib.rs`: export `leap_tracker` and `fusion` so clients and tests can use pure logic.
- Modify `src/main.rs`: add the Leap primitive worker loop and additive telemetry sends; do not change Myo cursor motion gating.
- Modify `proto/handrail.capnp`: append fields to `RawTelemetryUpdate`; never reorder existing fields.
- Modify `src/ipc.rs`: encode/decode new raw Leap primitive telemetry and add IPC round-trip tests.
- Create `src/fusion.rs`: pure Myo + Leap policy state; first milestone emits decisions and diagnostics but does not inject Leap clicks into uinput until scenario data is visible.
- Modify `src/bin/gui.rs`: keep the current app state and IPC subscription, but route the main view through focused Mission Control helpers.
- Create `src/bin/gui/mission_control.rs`: Iced layout helpers for Device Rail, central canvas placeholder, explanation panel, and scenario strip.
- Create `src/bin/gui/scenario_lab.rs`: scenario card model and Typing Nearby measurement logic.
- Modify `docs/superpowers/README.md`: link this plan.

## Verification Commands

Run these from `/home/jean/Projects/handrail` after each task that changes Rust:

```bash
rtk nix develop -c cargo fmt -- --check
rtk nix develop -c cargo test --lib
rtk nix develop -c cargo check --features gui --bin handrail-gui
rtk nix develop -c cargo check --features tui --bin handrail-tui
```

Run before the final milestone commit:

```bash
rtk nix develop -c cargo clippy --release --locked --all-targets -- -D warnings
rtk git diff --check
```

## Task 1: Add Leap Primitive Telemetry And Pure Detector

**Files:**

- Modify: `src/spatial.rs`
- Create: `src/leap_tracker.rs`
- Modify: `src/lib.rs`
- Modify: `src/main.rs`

- [ ] **Step 1: Write failing spatial tests**

Add these tests inside `src/spatial.rs` under the existing `#[cfg(test)] mod tests` block:

```rust
    #[test]
    fn leap_presence_event_reports_confidence_and_centroid() {
        let primitive = LeapPrimitiveTelemetry {
            frame: 42,
            width: 640,
            height: 240,
            mean_luma: 12.0,
            max_luma: 240,
            signal_pixels: 128,
            presence: true,
            centroid_x: 0.25,
            centroid_y: 0.75,
            confidence: 0.8,
        };

        let event = leap_presence_event(&primitive);

        assert_eq!(event.kind, InteractionKind::Presence);
        assert_eq!(event.source, DeviceKind::Leap);
        assert_eq!(event.coordinate_space, CoordinateSpace::Normalized);
        assert_eq!(event.label, "leap_hand_present");
        assert_eq!(event.dx, 250);
        assert_eq!(event.dy, 750);
        assert!((event.confidence - 0.8).abs() < f32::EPSILON);
    }

    #[test]
    fn leap_presence_event_marks_absent_hand() {
        let primitive = LeapPrimitiveTelemetry {
            frame: 7,
            width: 640,
            height: 240,
            mean_luma: 4.0,
            max_luma: 6,
            signal_pixels: 0,
            presence: false,
            centroid_x: -1.0,
            centroid_y: -1.0,
            confidence: 0.0,
        };

        let event = leap_presence_event(&primitive);

        assert_eq!(event.kind, InteractionKind::Presence);
        assert_eq!(event.source, DeviceKind::Leap);
        assert_eq!(event.label, "leap_hand_absent");
        assert_eq!(event.dx, -1);
        assert_eq!(event.dy, -1);
        assert_eq!(event.confidence, 0.0);
    }
```

- [ ] **Step 2: Run spatial tests and verify failure**

Run:

```bash
rtk nix develop -c cargo test --lib spatial::tests::leap_presence_event -- --nocapture
```

Expected: FAIL because `LeapPrimitiveTelemetry` and `leap_presence_event` do not exist yet.

- [ ] **Step 3: Add the primitive telemetry struct and event helper**

In `src/spatial.rs`, add this after `LeapFrameTelemetry`:

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LeapPrimitiveTelemetry {
    pub frame: u64,
    pub width: u32,
    pub height: u32,
    pub mean_luma: f32,
    pub max_luma: u8,
    pub signal_pixels: u32,
    pub presence: bool,
    /// Normalized 0.0..=1.0 centroid X when presence is true; -1.0 otherwise.
    pub centroid_x: f32,
    /// Normalized 0.0..=1.0 centroid Y when presence is true; -1.0 otherwise.
    pub centroid_y: f32,
    pub confidence: f32,
}
```

Add this helper after `myo_pose_event`:

```rust
pub fn leap_presence_event(primitive: &LeapPrimitiveTelemetry) -> InteractionEvent {
    InteractionEvent {
        kind: InteractionKind::Presence,
        source: DeviceKind::Leap,
        coordinate_space: CoordinateSpace::Normalized,
        confidence: primitive.confidence,
        label: if primitive.presence {
            "leap_hand_present"
        } else {
            "leap_hand_absent"
        }
        .into(),
        dx: if primitive.presence {
            (primitive.centroid_x * 1000.0).round() as i32
        } else {
            -1
        },
        dy: if primitive.presence {
            (primitive.centroid_y * 1000.0).round() as i32
        } else {
            -1
        },
    }
}
```

- [ ] **Step 4: Run spatial tests and verify pass**

Run:

```bash
rtk nix develop -c cargo test --lib spatial::tests::leap_presence_event -- --nocapture
```

Expected: PASS for both Leap presence tests.

- [ ] **Step 5: Write failing Leap detector tests**

Create `src/leap_tracker.rs` with tests first:

```rust
use crate::leap::frame_telemetry;
use crate::spatial::LeapPrimitiveTelemetry;

const MIN_SIGNAL_DELTA: f32 = 24.0;
const MIN_SIGNAL_FLOOR: u8 = 32;

pub fn detect_primitives(frame: u64, width: u32, height: u32, bytes: &[u8]) -> LeapPrimitiveTelemetry {
    let summary = frame_telemetry(frame, width, height, bytes);
    LeapPrimitiveTelemetry {
        frame: summary.frame,
        width,
        height,
        mean_luma: summary.mean_luma,
        max_luma: summary.max_luma,
        signal_pixels: 0,
        presence: false,
        centroid_x: -1.0,
        centroid_y: -1.0,
        confidence: 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn interleaved_frame(width: u32, height: u32, lit_pixels: &[(u32, u32)]) -> Vec<u8> {
        let mut bytes = vec![4u8; width as usize * height as usize * 2];
        for &(x, y) in lit_pixels {
            let idx = (y * width + x) as usize * 2;
            bytes[idx] = 240;
            bytes[idx + 1] = 240;
        }
        bytes
    }

    #[test]
    fn dark_frame_reports_no_presence() {
        let bytes = interleaved_frame(4, 4, &[]);
        let primitive = detect_primitives(1, 4, 4, &bytes);

        assert!(!primitive.presence);
        assert_eq!(primitive.signal_pixels, 0);
        assert_eq!(primitive.centroid_x, -1.0);
        assert_eq!(primitive.centroid_y, -1.0);
        assert_eq!(primitive.confidence, 0.0);
    }

    #[test]
    fn bright_cluster_reports_presence_and_centroid() {
        let bytes = interleaved_frame(4, 4, &[(1, 1), (2, 1), (1, 2), (2, 2)]);
        let primitive = detect_primitives(9, 4, 4, &bytes);

        assert!(primitive.presence);
        assert_eq!(primitive.frame, 9);
        assert_eq!(primitive.width, 4);
        assert_eq!(primitive.height, 4);
        assert_eq!(primitive.signal_pixels, 4);
        assert!((primitive.centroid_x - 0.5).abs() < 0.01);
        assert!((primitive.centroid_y - 0.5).abs() < 0.01);
        assert!(primitive.confidence > 0.5, "confidence was {}", primitive.confidence);
    }
}
```

- [ ] **Step 6: Export the new module and verify detector failure**

Add to `src/lib.rs`:

```rust
pub mod leap_tracker;
```

Add to the daemon module list in `src/main.rs` after `mod leap;`:

```rust
mod leap_tracker;
```

Run:

```bash
rtk nix develop -c cargo test --lib leap_tracker::tests -- --nocapture
```

Expected: FAIL because the bright-cluster test receives the deliberate empty primitive from the first stub.

- [ ] **Step 7: Implement minimal primitive detector**

Replace `detect_primitives` and add the helper functions in `src/leap_tracker.rs`:

```rust
pub fn detect_primitives(frame: u64, width: u32, height: u32, bytes: &[u8]) -> LeapPrimitiveTelemetry {
    let summary = frame_telemetry(frame, width, height, bytes);
    let sample_count = width.saturating_mul(height) as usize;
    if width == 0 || height == 0 || sample_count == 0 {
        return empty_primitive(summary.frame, width, height, summary.mean_luma, summary.max_luma);
    }

    let threshold = ((summary.mean_luma + MIN_SIGNAL_DELTA).min(summary.max_luma as f32))
        .clamp(0.0, 255.0) as u8;
    let mut signal_pixels = 0u32;
    let mut sum_x = 0f32;
    let mut sum_y = 0f32;

    for (idx, pair) in bytes.chunks_exact(2).take(sample_count).enumerate() {
        let luma = ((pair[0] as u16 + pair[1] as u16) / 2) as u8;
        if luma < MIN_SIGNAL_FLOOR || luma < threshold {
            continue;
        }

        let x = (idx as u32) % width;
        let y = (idx as u32) / width;
        signal_pixels = signal_pixels.saturating_add(1);
        sum_x += x as f32;
        sum_y += y as f32;
    }

    let required_pixels = required_signal_pixels(width, height);
    if signal_pixels < required_pixels {
        return empty_primitive(summary.frame, width, height, summary.mean_luma, summary.max_luma);
    }

    let contrast = ((summary.max_luma as f32 - summary.mean_luma) / 128.0).clamp(0.0, 1.0);
    let coverage = (signal_pixels as f32 / sample_count as f32 * 20.0).clamp(0.0, 1.0);
    let confidence = (contrast * 0.7 + coverage * 0.3).clamp(0.0, 1.0);

    LeapPrimitiveTelemetry {
        frame: summary.frame,
        width,
        height,
        mean_luma: summary.mean_luma,
        max_luma: summary.max_luma,
        signal_pixels,
        presence: confidence >= 0.25,
        centroid_x: normalized_centroid(sum_x / signal_pixels as f32, width),
        centroid_y: normalized_centroid(sum_y / signal_pixels as f32, height),
        confidence,
    }
}

fn empty_primitive(
    frame: u64,
    width: u32,
    height: u32,
    mean_luma: f32,
    max_luma: u8,
) -> LeapPrimitiveTelemetry {
    LeapPrimitiveTelemetry {
        frame,
        width,
        height,
        mean_luma,
        max_luma,
        signal_pixels: 0,
        presence: false,
        centroid_x: -1.0,
        centroid_y: -1.0,
        confidence: 0.0,
    }
}

fn required_signal_pixels(width: u32, height: u32) -> u32 {
    (width.saturating_mul(height) / 300).clamp(4, 64)
}

fn normalized_centroid(value: f32, extent: u32) -> f32 {
    if extent <= 1 {
        0.0
    } else {
        (value / (extent - 1) as f32).clamp(0.0, 1.0)
    }
}
```

- [ ] **Step 8: Run detector and spatial tests**

Run:

```bash
rtk nix develop -c cargo test --lib leap_tracker::tests spatial::tests::leap_presence_event -- --nocapture
```

Expected: PASS for all Leap primitive and presence event tests.

- [ ] **Step 9: Commit Task 1**

Run:

```bash
rtk git add src/spatial.rs src/leap_tracker.rs src/lib.rs src/main.rs
rtk git commit -m "leap: add primitive telemetry detector"
```

## Task 2: Carry Leap Primitive Telemetry Through IPC

**Files:**

- Modify: `proto/handrail.capnp`
- Modify: `src/spatial.rs`
- Modify: `src/ipc.rs`

- [ ] **Step 1: Write failing IPC round-trip test**

In `src/ipc.rs`, add this test under `raw_leap_telemetry_round_trips`:

```rust
    #[tokio::test]
    async fn raw_leap_primitive_telemetry_round_trips() {
        use crate::spatial::{LeapPrimitiveTelemetry, RawTelemetry};

        let original = Telemetry::RawTelemetry(RawTelemetry::LeapPrimitives(
            LeapPrimitiveTelemetry {
                frame: 12,
                width: 640,
                height: 240,
                mean_luma: 18.5,
                max_luma: 242,
                signal_pixels: 777,
                presence: true,
                centroid_x: 0.33,
                centroid_y: 0.66,
                confidence: 0.87,
            },
        ));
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
            }
            other => panic!("wrong variant: {:?}", other),
        }
    }
```

- [ ] **Step 2: Run IPC test and verify failure**

Run:

```bash
rtk nix develop -c cargo test --lib ipc::tests::raw_leap_primitive_telemetry_round_trips -- --nocapture
```

Expected: FAIL because `RawTelemetry::LeapPrimitives` does not exist yet.

- [ ] **Step 3: Add the raw telemetry variant**

In `src/spatial.rs`, change `RawTelemetry` to:

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum RawTelemetry {
    Myo { label: String },
    LeapFrame(LeapFrameTelemetry),
    LeapPrimitives(LeapPrimitiveTelemetry),
}
```

- [ ] **Step 4: Append Cap'n Proto fields without reordering**

In `proto/handrail.capnp`, extend `RawTelemetryUpdate` to:

```capnp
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
}
```

- [ ] **Step 5: Encode Leap primitives in IPC**

In `src/ipc.rs`, update imports to include `LeapPrimitiveTelemetry`:

```rust
use crate::spatial::{
    CoordinateSpace, DaemonStatus, DeviceKind, DeviceState, DeviceStatus, InteractionEvent,
    InteractionKind, LeapFrameTelemetry, LeapPrimitiveTelemetry, RawTelemetry,
};
```

In `build_telemetry`, add a `RawTelemetry::LeapPrimitives` arm after `RawTelemetry::LeapFrame`:

```rust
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
                    }
```

- [ ] **Step 6: Decode Leap primitives in IPC**

In `decode_telemetry`, replace the `Which::RawTelemetry` branch with:

```rust
        Which::RawTelemetry(b) => {
            let b = b?;
            let source = b.get_source()?.to_str()?;
            if source == "leap_primitives" {
                Telemetry::RawTelemetry(RawTelemetry::LeapPrimitives(LeapPrimitiveTelemetry {
                    frame: b.get_frame(),
                    width: b.get_width(),
                    height: b.get_height(),
                    mean_luma: b.get_mean_luma(),
                    max_luma: b.get_max_luma(),
                    signal_pixels: b.get_signal_pixels(),
                    presence: b.get_presence(),
                    centroid_x: b.get_centroid_x(),
                    centroid_y: b.get_centroid_y(),
                    confidence: b.get_confidence(),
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
```

- [ ] **Step 7: Run IPC tests**

Run:

```bash
rtk nix develop -c cargo test --lib ipc::tests::raw_leap -- --nocapture
```

Expected: PASS for both raw Leap IPC round-trip tests.

- [ ] **Step 8: Commit Task 2**

Run:

```bash
rtk git add proto/handrail.capnp src/spatial.rs src/ipc.rs
rtk git commit -m "ipc: carry leap primitive telemetry"
```

## Task 3: Stream Leap Primitive Telemetry From The Daemon

**Files:**

- Modify: `src/main.rs`
- Modify: `src/bin/gui.rs`

- [ ] **Step 1: Write daemon worker helper before wiring it**

Replace the existing `use spatial::{...};` import near the top of `src/main.rs` and add the `Duration` import:

```rust
use spatial::{DeviceKind, DeviceState, DeviceStatus, RawTelemetry, LeapPrimitiveTelemetry};
use std::time::Duration;
```

Add this helper near `build_daemon_status`:

```rust
fn leap_quality(primitive: Option<&LeapPrimitiveTelemetry>) -> Option<f32> {
    primitive.map(|p| p.confidence)
}
```

Update `SharedState` to include:

```rust
    last_leap_primitives: Option<LeapPrimitiveTelemetry>,
```

Initialize it in `SharedState` construction:

```rust
        last_leap_primitives: None,
```

- [ ] **Step 2: Update daemon status quality**

Change `build_daemon_status` signature to accept `leap_quality: Option<f32>`:

```rust
fn build_daemon_status(
    mode: config::OperatingMode,
    myo_enabled: bool,
    myo_connected: bool,
    myo_address: Option<String>,
    battery: Option<u8>,
    leap_state: DeviceState,
    leap_message: String,
    leap_quality: Option<f32>,
) -> spatial::DaemonStatus {
```

Set the Leap card quality to the passed value:

```rust
        quality: leap_quality,
```

In the snapshot path, pass the stored quality:

```rust
                leap_quality(snap.last_leap_primitives.as_ref()),
```

- [ ] **Step 3: Replace one-shot Leap capture with a low-rate worker loop**

In the `if cfg.sources.leap.enabled` block, keep discovery as-is but replace the single `match leap::capture_once` body with this loop after `leap_cfg` is built:

```rust
            loop {
                match leap::capture_once(&leap_cfg) {
                    Ok(frame) => {
                        let t = leap::frame_telemetry(
                            frame.frame,
                            frame.width,
                            frame.height,
                            &frame.bytes,
                        );
                        let primitives = leap_tracker::detect_primitives(
                            frame.frame,
                            frame.width,
                            frame.height,
                            &frame.bytes,
                        );
                        let raw_frame = RawTelemetry::LeapFrame(t.clone());
                        let raw_primitives = RawTelemetry::LeapPrimitives(primitives.clone());
                        {
                            let mut guard = state.blocking_lock();
                            guard.leap_state = DeviceState::Streaming;
                            guard.leap_message = if primitives.presence {
                                format!(
                                    "hand present {:.0}% at ({:.2}, {:.2})",
                                    primitives.confidence * 100.0,
                                    primitives.centroid_x,
                                    primitives.centroid_y,
                                )
                            } else {
                                format!("captured frame {} from {}", t.frame, leap_cfg.device_path)
                            };
                            guard.last_raw_telemetry = Some(raw_primitives.clone());
                            guard.last_leap_primitives = Some(primitives.clone());
                        }
                        let _ = telemetry_tx.send(Telemetry::RawTelemetry(raw_frame));
                        let _ = telemetry_tx.send(Telemetry::RawTelemetry(raw_primitives));
                        let _ = telemetry_tx.send(Telemetry::Interaction(
                            spatial::leap_presence_event(&primitives),
                        ));
                    }
                    Err(e) => {
                        error!(
                            error = %e,
                            device_path = %leap_cfg.device_path,
                            "Leap capture failed"
                        );
                        let label = format!("leap capture failed: {e:#}");
                        let raw = RawTelemetry::Myo {
                            label: label.clone(),
                        };
                        {
                            let mut guard = state.blocking_lock();
                            guard.leap_state = DeviceState::Error;
                            guard.leap_message = label;
                            guard.last_raw_telemetry = Some(raw.clone());
                        }
                        let _ = telemetry_tx.send(Telemetry::RawTelemetry(raw));
                    }
                }

                std::thread::sleep(Duration::from_millis(250));
            }
```

- [ ] **Step 4: Update GUI raw telemetry display**

In `src/bin/gui.rs`, add a `Telemetry::RawTelemetry(RawTelemetry::LeapPrimitives(...))` branch before the existing `Myo` branch:

```rust
                    Telemetry::RawTelemetry(handrail::spatial::RawTelemetry::LeapPrimitives(primitive)) => {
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
                                primitive.signal_pixels,
                                primitive.mean_luma,
                                primitive.max_luma,
                            )
                        };
                    }
```

- [ ] **Step 5: Run checks for daemon and GUI compilation**

Run:

```bash
rtk nix develop -c cargo test --lib
rtk nix develop -c cargo check --features gui --bin handrail-gui
```

Expected: unit tests PASS and GUI check exits 0.

- [ ] **Step 6: Commit Task 3**

Run:

```bash
rtk git add src/main.rs src/bin/gui.rs
rtk git commit -m "leap: stream primitive telemetry"
```

## Task 4: Add Pure Fusion Policy State

**Files:**

- Create: `src/fusion.rs`
- Modify: `src/lib.rs`
- Modify: `src/main.rs`

- [ ] **Step 1: Write failing fusion tests**

Create `src/fusion.rs` with tests and a minimal API shell:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeapIntentKind {
    None,
    Presence,
    Hover,
    PinchCandidate,
    PinchConfirmed,
    GrabCandidate,
    ScrollCandidate,
    HandLeavingFrame,
}

#[derive(Debug, Clone, Copy)]
pub struct LeapIntentSample {
    pub kind: LeapIntentKind,
    pub confidence: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct MyoMotionSample {
    pub dx: i32,
    pub dy: i32,
    pub mouse_active: bool,
    pub engaged: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct FusionConfig {
    pub intent_threshold: f32,
    pub click_suppression_frames: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FusionAction {
    None,
    SuppressMyoMotion,
    LeftClick,
}

#[derive(Debug, Clone, Copy)]
pub struct FusionDecision {
    pub action: FusionAction,
    pub dx: i32,
    pub dy: i32,
    pub confidence: f32,
    pub label: &'static str,
}

#[derive(Debug, Clone)]
pub struct FusionState {
    config: FusionConfig,
    suppression_remaining: u8,
    last_intent: LeapIntentSample,
}

impl Default for FusionConfig {
    fn default() -> Self {
        Self {
            intent_threshold: 0.75,
            click_suppression_frames: 3,
        }
    }
}

impl FusionState {
    pub fn new(config: FusionConfig) -> Self {
        Self {
            config,
            suppression_remaining: 0,
            last_intent: LeapIntentSample {
                kind: LeapIntentKind::None,
                confidence: 0.0,
            },
        }
    }

    pub fn observe_leap(&mut self, intent: LeapIntentSample) {
        let _ = intent;
    }

    pub fn handle_myo_motion(&mut self, motion: MyoMotionSample) -> FusionDecision {
        FusionDecision {
            action: FusionAction::None,
            dx: motion.dx,
            dy: motion.dy,
            confidence: 1.0,
            label: "myo_passthrough",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn motion(dx: i32, dy: i32) -> MyoMotionSample {
        MyoMotionSample {
            dx,
            dy,
            mouse_active: true,
            engaged: true,
        }
    }

    #[test]
    fn myo_motion_passes_through_without_leap_intent() {
        let mut fusion = FusionState::new(FusionConfig::default());
        let decision = fusion.handle_myo_motion(motion(4, -2));

        assert_eq!(decision.action, FusionAction::None);
        assert_eq!(decision.dx, 4);
        assert_eq!(decision.dy, -2);
        assert_eq!(decision.label, "myo_passthrough");
    }

    #[test]
    fn low_confidence_pinch_candidate_does_not_click() {
        let mut fusion = FusionState::new(FusionConfig::default());
        fusion.observe_leap(LeapIntentSample {
            kind: LeapIntentKind::PinchConfirmed,
            confidence: 0.3,
        });
        let decision = fusion.handle_myo_motion(motion(5, 1));

        assert_eq!(decision.action, FusionAction::None);
        assert_eq!(decision.dx, 5);
        assert_eq!(decision.dy, 1);
        assert_eq!(decision.label, "myo_passthrough");
    }

    #[test]
    fn high_confidence_pinch_suppresses_click_drift() {
        let mut fusion = FusionState::new(FusionConfig::default());
        fusion.observe_leap(LeapIntentSample {
            kind: LeapIntentKind::PinchConfirmed,
            confidence: 0.9,
        });

        let first = fusion.handle_myo_motion(motion(7, 3));
        let second = fusion.handle_myo_motion(motion(6, 2));

        assert_eq!(first.action, FusionAction::LeftClick);
        assert_eq!(first.dx, 0);
        assert_eq!(first.dy, 0);
        assert_eq!(first.label, "leap_click_suppressed_myo");
        assert_eq!(second.action, FusionAction::SuppressMyoMotion);
        assert_eq!(second.dx, 0);
        assert_eq!(second.dy, 0);
    }
}
```

- [ ] **Step 2: Export fusion and verify red tests**

Add to `src/lib.rs`:

```rust
pub mod fusion;
```

Add to `src/main.rs` module declarations:

```rust
#[allow(dead_code)]
mod fusion;
```

Run:

```bash
rtk nix develop -c cargo test --lib fusion::tests -- --nocapture
```

Expected: FAIL because the high-confidence pinch test receives the deliberate passthrough decision from the first stub.

- [ ] **Step 3: Implement fusion policy**

Replace `observe_leap` and `handle_myo_motion` in `src/fusion.rs`:

```rust
    pub fn observe_leap(&mut self, intent: LeapIntentSample) {
        self.last_intent = intent;
        if intent.kind == LeapIntentKind::PinchConfirmed
            && intent.confidence >= self.config.intent_threshold
        {
            self.suppression_remaining = self.config.click_suppression_frames;
        }
    }

    pub fn handle_myo_motion(&mut self, motion: MyoMotionSample) -> FusionDecision {
        if self.suppression_remaining > 0 {
            self.suppression_remaining = self.suppression_remaining.saturating_sub(1);
            let action = if self.last_intent.kind == LeapIntentKind::PinchConfirmed {
                self.last_intent = LeapIntentSample {
                    kind: LeapIntentKind::Presence,
                    confidence: self.last_intent.confidence,
                };
                FusionAction::LeftClick
            } else {
                FusionAction::SuppressMyoMotion
            };
            return FusionDecision {
                action,
                dx: 0,
                dy: 0,
                confidence: self.last_intent.confidence,
                label: "leap_click_suppressed_myo",
            };
        }

        FusionDecision {
            action: FusionAction::None,
            dx: motion.dx,
            dy: motion.dy,
            confidence: if motion.mouse_active && motion.engaged { 1.0 } else { 0.5 },
            label: "myo_passthrough",
        }
    }
```

- [ ] **Step 4: Run fusion tests**

Run:

```bash
rtk nix develop -c cargo test --lib fusion::tests -- --nocapture
```

Expected: PASS for all fusion tests.

- [ ] **Step 5: Keep fusion policy diagnostic-only in the daemon**

Do not route `FusionAction::LeftClick` into uinput in this task. Add a comment above the module declaration in `src/main.rs` so future workers do not wire clicks prematurely:

```rust
// Fusion policy is pure and tested, but the first Mission Control milestone
// keeps Leap click actions diagnostic-only until Scenario Lab shows stable intent.
#[allow(dead_code)]
mod fusion;
```

- [ ] **Step 6: Commit Task 4**

Run:

```bash
rtk git add src/fusion.rs src/lib.rs src/main.rs
rtk git commit -m "fusion: add myo leap policy state"
```

## Task 5: Add Scenario Lab Model And Typing Nearby Measurement

**Files:**

- Create: `src/bin/gui/scenario_lab.rs`
- Modify: `src/bin/gui.rs`

- [ ] **Step 1: Write Scenario Lab model and tests**

Create `src/bin/gui/scenario_lab.rs`:

```rust
use handrail::ipc::ImuTelemetry;
use std::collections::VecDeque;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScenarioStatus {
    NotMeasured,
    Pass,
    Watch,
    Fail,
}

#[derive(Debug, Clone)]
pub struct ScenarioCard {
    pub title: &'static str,
    pub description: &'static str,
    pub status: ScenarioStatus,
    pub score: Option<f32>,
    pub detail: String,
}

#[derive(Debug, Clone, Copy)]
pub struct ImuScenarioSample {
    pub dx: i32,
    pub dy: i32,
    pub mouse_active: bool,
    pub engaged: bool,
}

impl From<&ImuTelemetry> for ImuScenarioSample {
    fn from(value: &ImuTelemetry) -> Self {
        Self {
            dx: value.dx,
            dy: value.dy,
            mouse_active: value.mouse_active,
            engaged: value.engaged,
        }
    }
}

pub fn default_scenarios() -> Vec<ScenarioCard> {
    vec![
        card("Precision pointing", "Small target acquisition and cursor settling."),
        card("Fast traversal", "Cross-screen movement without runaway motion."),
        card("Click without drift", "Click intent should not move the cursor."),
        card("Drag and drop", "Hold, move, and release without stuck buttons."),
        card("Scrolling", "Clear scroll entry, speed control, and exit."),
        card("Typing nearby", "Hands near keyboard should not produce ghost pointer motion."),
        card("Mode switching", "Enter and exit mouse mode with visible confirmation."),
        card("Fatigue posture", "Use relaxed arm and hand positions."),
    ]
}

pub fn typing_nearby_card(samples: &VecDeque<ImuScenarioSample>) -> ScenarioCard {
    let mut card = card(
        "Typing nearby",
        "Hands near keyboard should not produce ghost pointer motion.",
    );
    if samples.len() < 25 {
        card.detail = format!("collecting samples: {} / 25", samples.len());
        return card;
    }

    let idle_samples: Vec<_> = samples.iter().filter(|s| !s.engaged).collect();
    if idle_samples.is_empty() {
        card.status = ScenarioStatus::Watch;
        card.score = Some(0.5);
        card.detail = "no idle samples yet; release engagement pose near the keyboard".into();
        return card;
    }

    let ghost_motion = idle_samples
        .iter()
        .filter(|s| s.mouse_active && (s.dx.abs() + s.dy.abs()) > 0)
        .count();
    let ratio = ghost_motion as f32 / idle_samples.len() as f32;
    let score = (1.0 - ratio).clamp(0.0, 1.0);

    card.score = Some(score);
    card.status = if ratio <= 0.02 {
        ScenarioStatus::Pass
    } else if ratio <= 0.10 {
        ScenarioStatus::Watch
    } else {
        ScenarioStatus::Fail
    };
    card.detail = format!(
        "{} / {} idle samples produced cursor motion",
        ghost_motion,
        idle_samples.len()
    );
    card
}

fn card(title: &'static str, description: &'static str) -> ScenarioCard {
    ScenarioCard {
        title,
        description,
        status: ScenarioStatus::NotMeasured,
        score: None,
        detail: "not yet measured".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(dx: i32, dy: i32, engaged: bool) -> ImuScenarioSample {
        ImuScenarioSample {
            dx,
            dy,
            mouse_active: true,
            engaged,
        }
    }

    #[test]
    fn default_scenarios_include_required_cards() {
        let cards = default_scenarios();
        let titles: Vec<_> = cards.iter().map(|c| c.title).collect();

        assert_eq!(cards.len(), 8);
        assert!(titles.contains(&"Precision pointing"));
        assert!(titles.contains(&"Click without drift"));
        assert!(titles.contains(&"Typing nearby"));
        assert!(titles.contains(&"Fatigue posture"));
    }

    #[test]
    fn typing_nearby_passes_when_idle_motion_is_suppressed() {
        let samples = (0..30).map(|_| sample(0, 0, false)).collect();
        let card = typing_nearby_card(&samples);

        assert_eq!(card.status, ScenarioStatus::Pass);
        assert_eq!(card.score, Some(1.0));
    }

    #[test]
    fn typing_nearby_fails_when_idle_motion_leaks() {
        let samples = (0..30).map(|_| sample(1, 0, false)).collect();
        let card = typing_nearby_card(&samples);

        assert_eq!(card.status, ScenarioStatus::Fail);
        assert_eq!(card.score, Some(0.0));
    }
}
```

- [ ] **Step 2: Wire module into GUI and verify tests compile**

At the top of `src/bin/gui.rs`, add:

```rust
#[path = "gui/scenario_lab.rs"]
mod scenario_lab;
```

Run:

```bash
rtk nix develop -c cargo test --features gui --bin handrail-gui scenario_lab::tests -- --nocapture
```

Expected: PASS for the three Scenario Lab tests.

- [ ] **Step 3: Store scenario samples in App**

Add imports in `src/bin/gui.rs`:

```rust
use scenario_lab::{ImuScenarioSample, ScenarioCard, typing_nearby_card};
```

Add fields to `App`:

```rust
    scenario_samples: VecDeque<ImuScenarioSample>,
    scenario_cards: Vec<ScenarioCard>,
```

Initialize them in `App::new`:

```rust
            scenario_samples: VecDeque::with_capacity(MOTION_TRAIL_LEN),
            scenario_cards: scenario_lab::default_scenarios(),
```

In the `Telemetry::Imu(i)` branch, before `self.last_imu = Some(i);`, add:

```rust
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
```

- [ ] **Step 4: Run GUI tests and check**

Run:

```bash
rtk nix develop -c cargo test --features gui --bin handrail-gui scenario_lab::tests -- --nocapture
rtk nix develop -c cargo check --features gui --bin handrail-gui
```

Expected: Scenario Lab tests PASS and GUI check exits 0.

- [ ] **Step 5: Commit Task 5**

Run:

```bash
rtk git add src/bin/gui.rs src/bin/gui/scenario_lab.rs
rtk git commit -m "gui: add scenario lab model"
```

## Task 6: Replace The Main GUI View With Mission Control Shell

**Files:**

- Create: `src/bin/gui/mission_control.rs`
- Modify: `src/bin/gui.rs`

- [ ] **Step 1: Add Mission Control module skeleton**

Create `src/bin/gui/mission_control.rs`:

```rust
use super::{App, Message};
use iced::widget::{button, column, container, row, text};
use iced::{Color, Element, Length, Theme};

pub fn view(app: &App) -> Element<'_, Message> {
    let shell = row![
        device_rail(app),
        column![fusion_canvas(app), scenario_strip(app)]
            .spacing(12)
            .width(Length::FillPortion(2)),
        explanation_panel(app),
    ]
    .spacing(12)
    .padding(12);

    container(shell).into()
}

fn device_rail(app: &App) -> Element<'_, Message> {
    let mut rail = column![text("Mission Control").size(28)].spacing(8);
    if app.devices.is_empty() {
        rail = rail.push(device_card("Daemon", "connecting", "waiting for snapshot", None));
    } else {
        for device in &app.devices {
            rail = rail.push(device_card(
                device.kind.as_str(),
                device.state.as_str(),
                &device.message,
                device.quality,
            ));
        }
    }
    rail = rail.push(row![
        button(text("Disabled")).on_press(Message::SetMode(handrail::config::OperatingMode::Disabled)),
        button(text("Mouse")).on_press(Message::SetMode(handrail::config::OperatingMode::Mouse)),
    ].spacing(8));
    rail.into()
}

fn device_card<'a>(
    name: &'a str,
    state: &'a str,
    message: &'a str,
    quality: Option<f32>,
) -> Element<'a, Message> {
    let quality_text = quality
        .map(|q| format!("trust {:.0}%", q * 100.0))
        .unwrap_or_else(|| "trust --".into());
    container(
        column![
            text(name).size(18),
            text(state).size(13),
            text(message).size(12),
            text(quality_text).size(12),
        ]
        .spacing(3),
    )
    .padding(12)
    .width(Length::Fill)
    .into()
}

fn fusion_canvas(app: &App) -> Element<'_, Message> {
    let imu = app.last_imu.as_ref();
    let motion = imu
        .map(|i| format!("Myo trail dx={} dy={} engaged={}", i.dx, i.dy, i.engaged))
        .unwrap_or_else(|| "Myo trail waiting for telemetry".into());
    container(
        column![
            text("Fusion Canvas").size(24),
            text("Myo aim + Leap intent").size(14),
            text(motion).size(13),
            text(format!("Last interaction: {}", app.last_interaction)).size(13),
            text(format!("Raw: {}", app.last_raw_telemetry)).size(12),
        ]
        .spacing(6),
    )
    .padding(16)
    .height(Length::FillPortion(2))
    .width(Length::Fill)
    .into()
}

fn scenario_strip(app: &App) -> Element<'_, Message> {
    let mut strip = row![].spacing(8);
    for card in &app.scenario_cards {
        let score = card
            .score
            .map(|s| format!("{:.0}%", s * 100.0))
            .unwrap_or_else(|| "--".into());
        strip = strip.push(
            container(
                column![
                    text(card.title).size(15),
                    text(format!("{:?} · {}", card.status, score)).size(12),
                    text(card.detail.clone()).size(11),
                ]
                .spacing(3),
            )
            .padding(10)
            .width(Length::Fixed(180.0)),
        );
    }
    container(strip).padding(8).width(Length::Fill).into()
}

fn explanation_panel(app: &App) -> Element<'_, Message> {
    let mode_color = if app.mode == handrail::config::OperatingMode::Mouse {
        Color::from_rgb(0.45, 0.9, 0.55)
    } else {
        Color::from_rgb(0.95, 0.65, 0.35)
    };
    container(
        column![
            text("Explanation").size(22),
            text(format!("Mode: {}", app.mode.as_str()))
                .size(14)
                .style(move |_: &Theme| iced::widget::text::Style { color: Some(mode_color) }),
            text("Adaptive smoothing / 1 Euro filter: smooths jitter at rest while reacting faster during intentional movement.").size(12),
            text("Clutch / engagement gate: sends pointer motion only while you intentionally steer.").size(12),
            text("Click stability / motion suppression window: prevents cursor drift while a click is recognized.").size(12),
            text("Trust / fusion confidence: how strongly Handrail trusts the combined device interpretation.").size(12),
            button(text("Save config")).on_press(Message::SaveConfig),
            button(text("Calibrate Myo")).on_press(Message::StartCalibration),
        ]
        .spacing(8),
    )
    .padding(14)
    .width(Length::FillPortion(1))
    .into()
}
```

- [ ] **Step 2: Wire Mission Control module into GUI**

At the top of `src/bin/gui.rs`, add:

```rust
#[path = "gui/mission_control.rs"]
mod mission_control;
```

In `App::view`, keep the calibration branch unchanged, then replace the rest of the regular settings body with:

```rust
        mission_control::view(self)
```

This preserves the existing calibration wizard and switches the normal screen to Mission Control.

- [ ] **Step 3: Resolve visibility needed by child modules**

If the compiler reports private-field access errors from `mission_control.rs`, change only these declarations in `src/bin/gui.rs`:

```rust
pub(crate) enum Message {
```

```rust
pub(crate) struct App {
```

Keep fields private unless the compiler requires more. Child modules should normally be able to read ancestor private fields.

- [ ] **Step 4: Run GUI check**

Run:

```bash
rtk nix develop -c cargo check --features gui --bin handrail-gui
```

Expected: GUI check exits 0.

- [ ] **Step 5: Keep the old helper functions compiling or remove dead code deliberately**

If Rust warns only during clippy about unused GUI helpers that are no longer called by the main view, remove the unused helpers from `src/bin/gui.rs` in this order:

```rust
labeled_slider
binding_row
pose_action_options
parse_hex_u16
```

Do not remove calibration helpers: `advance_calibration`, `EngagementCircle`, `MotionPlot`, and `calibration_view` are still used.

- [ ] **Step 6: Run GUI check and clippy target**

Run:

```bash
rtk nix develop -c cargo check --features gui --bin handrail-gui
rtk nix develop -c cargo clippy --release --locked --all-targets -- -D warnings
```

Expected: both commands exit 0.

- [ ] **Step 7: Commit Task 6**

Run:

```bash
rtk git add src/bin/gui.rs src/bin/gui/mission_control.rs
rtk git commit -m "gui: add mission control shell"
```

## Task 7: Final Verification And Documentation Link

**Files:**

- Modify: `docs/superpowers/README.md`

- [ ] **Step 1: Link this implementation plan**

Add this line under Implementation Plans in `docs/superpowers/README.md`:

```markdown
- [Myo + Leap Fusion Mission Control Implementation](plans/2026-06-04-myo-leap-fusion-mission-control-implementation.md)
```

- [ ] **Step 2: Run full verification**

Run:

```bash
rtk nix develop -c cargo fmt -- --check
rtk nix develop -c cargo test --lib
rtk nix develop -c cargo test --features gui --bin handrail-gui scenario_lab::tests
rtk nix develop -c cargo check --features gui --bin handrail-gui
rtk nix develop -c cargo check --features tui --bin handrail-tui
rtk nix develop -c cargo clippy --release --locked --all-targets -- -D warnings
rtk git diff --check
```

Expected: every command exits 0.

- [ ] **Step 3: Inspect status and final diff**

Run:

```bash
rtk git status --short
rtk git diff --stat HEAD
```

Expected: only intended Handrail source, schema, GUI, docs, and plan changes are present.

- [ ] **Step 4: Commit final docs link if it was not included earlier**

Run:

```bash
rtk git add docs/superpowers/README.md docs/superpowers/plans/2026-06-04-myo-leap-fusion-mission-control-implementation.md
rtk git commit -m "docs: plan myo leap fusion milestone"
```

## Self-Review Checklist

- Spec coverage: config policy is already done; this plan covers Leap primitive telemetry, fusion event model, Mission Control shell, Scenario Lab skeleton, one measured scenario, and preserving Myo-only behavior.
- Scope guard: Leap click output remains diagnostic-only until scenario data exists; no proprietary Ultraleap runtime is introduced.
- IPC compatibility: only append fields to existing Cap'n Proto structs; do not renumber or reorder fields.
- Myo regression guard: do not change `pointer_active` gating in `handle_ble_event`; Myo motion still moves the cursor only through the existing path.
- Verification guard: run the full command list in Task 7 before claiming the milestone is complete.
