# Leap Diagnostics Instrument Deck Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build a raw-first Leap diagnostics deck, make Mission Control responsive and layout-stable, and configure `ruin` to target the user's Myo by address.

**Architecture:** Keep the existing daemon and IPC stream, extending it additively with downsampled Leap preview telemetry and richer detector facts. Render previews in Iced using the image widget, with layout decisions isolated in pure helper functions that can be unit-tested. Keep Leap diagnostic-only; Myo remains the pointer-output source.

**Tech Stack:** Rust 2024, Cap'n Proto IPC, V4L2 via `v4l`, Iced 0.14 GUI, Nix flakes/NixOS user service.

---

## File Structure

- `/home/jean/Sources/nixos/system/machine/ruin/default.nix`: set `module.handrail.deviceAddress` for the user's Myo.
- `Cargo.toml`: enable Iced's `image` feature for GUI preview rendering.
- `proto/handrail.capnp`: add fields to `RawTelemetryUpdate` for preview bytes and detector explanations.
- `src/spatial.rs`: add preview telemetry, bounding box, and absent-reason types used across daemon, IPC, and GUI.
- `src/leap.rs`: add downsampled stereo preview generation from interleaved Leap frame bytes.
- `src/leap_tracker.rs`: expose detector threshold, coverage, bounding box, and no-hand reason.
- `src/ipc.rs`: encode/decode richer primitive telemetry and new Leap preview telemetry.
- `src/main.rs`: publish preview telemetry from the Leap streaming loop.
- `src/bin/gui.rs`: store latest Leap preview and richer primitive telemetry in GUI state.
- `src/bin/gui/mission_control.rs`: render the responsive Instrument Deck with stable controls, raw stereo preview, detector overlay, Myo output, and metrics.
- `/home/jean/Sources/nixos/flake.lock`: update after Handrail changes are pushed.

## Task 1: Configure `ruin` Myo Address

**Files:**

- Modify: `/home/jean/Sources/nixos/system/machine/ruin/default.nix`

- [ ] **Step 1: Verify the current generated config is missing the Myo address**

Run:

```bash
rtk nix eval .#nixosConfigurations.ruin.config.module.handrail.deviceAddress --json
```

Expected before implementation:

```text
null
```

- [ ] **Step 2: Add the Myo address to `ruin`**

In `/home/jean/Sources/nixos/system/machine/ruin/default.nix`, change the Handrail block to:

```nix
    handrail = {
      configFile = pkgs.writeText "handrail-ruin.toml" ''
        [sources.leap]
        enabled = true
      '';
      deviceAddress = "C3:F0:AD:C4:A7:7E";
      enable = true;
      installGui = true;
      user = "jean";
    };
```

- [ ] **Step 3: Verify the evaluated Myo address**

Run:

```bash
rtk nix eval .#nixosConfigurations.ruin.config.module.handrail.deviceAddress --raw
```

Expected:

```text
C3:F0:AD:C4:A7:7E
```

- [ ] **Step 4: Build `ruin` after the config change**

Run:

```bash
rtk nix build .#nixosConfigurations.ruin.config.system.build.toplevel
```

Expected: build succeeds.

- [ ] **Step 5: Commit the NixOS config change**

Run:

```bash
rtk git add system/machine/ruin/default.nix
rtk git commit -m "handrail: set ruin myo address"
```

## Task 2: Add Leap Preview Data Types And Downsampling Tests

**Files:**

- Modify: `src/spatial.rs`
- Modify: `src/leap.rs`

- [ ] **Step 1: Write failing preview tests**

Add these tests to the existing `#[cfg(test)] mod tests` in `src/leap.rs`:

```rust
    #[test]
    fn stereo_preview_downsamples_each_eye_to_rgba() {
        let bytes = [
            10, 110, 20, 120, 30, 130, 40, 140,
            50, 150, 60, 160, 70, 170, 80, 180,
        ];

        let preview = stereo_preview(42, 4, 2, &bytes, 2, 1, 99);

        assert_eq!(preview.frame, 42);
        assert_eq!(preview.source_width, 4);
        assert_eq!(preview.source_height, 2);
        assert_eq!(preview.preview_width, 2);
        assert_eq!(preview.preview_height, 1);
        assert_eq!(preview.threshold, 99);
        assert_eq!(preview.left_rgba, vec![10, 10, 10, 255, 30, 30, 30, 255]);
        assert_eq!(preview.right_rgba, vec![110, 110, 110, 255, 130, 130, 130, 255]);
    }

    #[test]
    fn stereo_preview_clamps_preview_size_to_source_size() {
        let bytes = [7, 17, 8, 18];

        let preview = stereo_preview(7, 2, 1, &bytes, 16, 8, 31);

        assert_eq!(preview.preview_width, 2);
        assert_eq!(preview.preview_height, 1);
        assert_eq!(preview.left_rgba.len(), 2 * 4);
        assert_eq!(preview.right_rgba.len(), 2 * 4);
    }
```

- [ ] **Step 2: Run the failing preview tests**

Run:

```bash
rtk nix develop -c cargo test leap::tests::stereo_preview --lib
```

Expected before implementation: compile fails because `stereo_preview` and `LeapPreviewTelemetry` do not exist.

- [ ] **Step 3: Add the preview telemetry type**

In `src/spatial.rs`, add this struct near `LeapFrameTelemetry`:

```rust
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LeapPreviewTelemetry {
    pub frame: u64,
    pub source_width: u32,
    pub source_height: u32,
    pub preview_width: u32,
    pub preview_height: u32,
    pub left_rgba: Vec<u8>,
    pub right_rgba: Vec<u8>,
    pub threshold: u8,
}
```

Extend `RawTelemetry` in `src/spatial.rs`:

```rust
pub enum RawTelemetry {
    Myo { label: String },
    LeapFrame(LeapFrameTelemetry),
    LeapPrimitives(LeapPrimitiveTelemetry),
    LeapPreview(LeapPreviewTelemetry),
}
```

- [ ] **Step 4: Add downsampling implementation**

In `src/leap.rs`, update the import:

```rust
use crate::spatial::{LeapFrameTelemetry, LeapPreviewTelemetry};
```

Add this implementation after `split_interleaved_stereo`:

```rust
pub fn stereo_preview(
    frame: u64,
    width: u32,
    height: u32,
    bytes: &[u8],
    preview_width: u32,
    preview_height: u32,
    threshold: u8,
) -> LeapPreviewTelemetry {
    let preview_width = preview_width.clamp(1, width.max(1));
    let preview_height = preview_height.clamp(1, height.max(1));
    let (left, right) = split_interleaved_stereo(bytes);

    LeapPreviewTelemetry {
        frame,
        source_width: width,
        source_height: height,
        preview_width,
        preview_height,
        left_rgba: downsample_luma_to_rgba(&left, width, height, preview_width, preview_height),
        right_rgba: downsample_luma_to_rgba(&right, width, height, preview_width, preview_height),
        threshold,
    }
}

fn downsample_luma_to_rgba(
    luma: &[u8],
    source_width: u32,
    source_height: u32,
    preview_width: u32,
    preview_height: u32,
) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(preview_width as usize * preview_height as usize * 4);
    if source_width == 0 || source_height == 0 || luma.is_empty() {
        return rgba;
    }

    for y in 0..preview_height {
        let source_y = (y as u64 * source_height as u64 / preview_height as u64) as u32;
        for x in 0..preview_width {
            let source_x = (x as u64 * source_width as u64 / preview_width as u64) as u32;
            let idx = source_y.saturating_mul(source_width).saturating_add(source_x) as usize;
            let px = luma.get(idx).copied().unwrap_or(0);
            rgba.extend_from_slice(&[px, px, px, 255]);
        }
    }
    rgba
}
```

- [ ] **Step 5: Run preview tests green**

Run:

```bash
rtk nix develop -c cargo test leap::tests::stereo_preview --lib
```

Expected: both preview tests pass.

- [ ] **Step 6: Commit preview helpers**

Run:

```bash
rtk git add src/spatial.rs src/leap.rs
rtk git commit -m "leap: add stereo preview downsampling"
```

## Task 3: Expose Detector Threshold, Bounds, Coverage, And Reasons

**Files:**

- Modify: `src/spatial.rs`
- Modify: `src/leap_tracker.rs`

- [ ] **Step 1: Write failing detector observability tests**

Add these tests to `src/leap_tracker.rs`:

```rust
    #[test]
    fn bright_cluster_reports_threshold_coverage_and_bounds() {
        let bytes = interleaved_frame(4, 4, &[(1, 1), (2, 1), (1, 2), (2, 2)]);
        let primitive = detect_primitives(9, 4, 4, &bytes);

        assert_eq!(primitive.threshold, 87);
        assert!((primitive.coverage - 0.25).abs() < 0.001);
        assert_eq!(
            primitive.bounding_box,
            Some(LeapBoundingBox {
                min_x: 1,
                min_y: 1,
                max_x: 2,
                max_y: 2,
            })
        );
        assert_eq!(primitive.absent_reason, None);
    }

    #[test]
    fn low_contrast_frame_reports_absent_reason() {
        let bytes = vec![30u8; 4 * 4 * 2];
        let primitive = detect_primitives(10, 4, 4, &bytes);

        assert!(!primitive.presence);
        assert_eq!(primitive.absent_reason, Some(LeapAbsentReason::LowContrast));
    }

    #[test]
    fn sparse_signal_reports_too_few_pixels() {
        let bytes = interleaved_frame(8, 8, &[(3, 3)]);
        let primitive = detect_primitives(11, 8, 8, &bytes);

        assert!(!primitive.presence);
        assert_eq!(primitive.signal_pixels, 1);
        assert_eq!(primitive.absent_reason, Some(LeapAbsentReason::TooFewSignalPixels));
    }
```

Add this import inside the test module:

```rust
    use crate::spatial::{LeapAbsentReason, LeapBoundingBox};
```

- [ ] **Step 2: Run detector tests red**

Run:

```bash
rtk nix develop -c cargo test leap_tracker::tests --lib
```

Expected before implementation: compile fails because `threshold`, `coverage`, `bounding_box`, and `absent_reason` do not exist.

- [ ] **Step 3: Add detector explanation types**

In `src/spatial.rs`, add before `LeapPrimitiveTelemetry`:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LeapAbsentReason {
    LowContrast,
    TooFewSignalPixels,
    FrameTooDark,
    FrameSaturated,
}

impl LeapAbsentReason {
    pub fn as_str(self) -> &'static str {
        match self {
            LeapAbsentReason::LowContrast => "low_contrast",
            LeapAbsentReason::TooFewSignalPixels => "too_few_signal_pixels",
            LeapAbsentReason::FrameTooDark => "frame_too_dark",
            LeapAbsentReason::FrameSaturated => "frame_saturated",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "low_contrast" => Some(LeapAbsentReason::LowContrast),
            "too_few_signal_pixels" => Some(LeapAbsentReason::TooFewSignalPixels),
            "frame_too_dark" => Some(LeapAbsentReason::FrameTooDark),
            "frame_saturated" => Some(LeapAbsentReason::FrameSaturated),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeapBoundingBox {
    pub min_x: u32,
    pub min_y: u32,
    pub max_x: u32,
    pub max_y: u32,
}
```

Extend `LeapPrimitiveTelemetry`:

```rust
pub struct LeapPrimitiveTelemetry {
    pub frame: u64,
    pub width: u32,
    pub height: u32,
    pub mean_luma: f32,
    pub max_luma: u8,
    pub threshold: u8,
    pub signal_pixels: u32,
    pub coverage: f32,
    pub presence: bool,
    pub centroid_x: f32,
    pub centroid_y: f32,
    pub bounding_box: Option<LeapBoundingBox>,
    pub confidence: f32,
    pub absent_reason: Option<LeapAbsentReason>,
}
```

- [ ] **Step 4: Implement detector fields**

In `src/leap_tracker.rs`, update imports:

```rust
use crate::spatial::{
    LeapAbsentReason, LeapBoundingBox, LeapPrimitiveTelemetry,
};
```

Track bounds in the signal loop:

```rust
    let mut min_x = u32::MAX;
    let mut min_y = u32::MAX;
    let mut max_x = 0u32;
    let mut max_y = 0u32;
```

Inside the `if luma` signal branch, update bounds:

```rust
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
```

When returning a present primitive, set the new fields:

```rust
        threshold,
        coverage: signal_pixels as f32 / sample_count as f32,
        bounding_box: Some(LeapBoundingBox {
            min_x,
            min_y,
            max_x,
            max_y,
        }),
        absent_reason: None,
```

Change `empty_primitive` to accept `threshold`, `signal_pixels`, and `absent_reason`:

```rust
fn empty_primitive(
    frame: u64,
    width: u32,
    height: u32,
    mean_luma: f32,
    max_luma: u8,
    threshold: u8,
    signal_pixels: u32,
    absent_reason: LeapAbsentReason,
) -> LeapPrimitiveTelemetry {
```

Set these fields in the returned `LeapPrimitiveTelemetry`:

```rust
        threshold,
        coverage: if width == 0 || height == 0 {
            0.0
        } else {
            signal_pixels as f32 / width.saturating_mul(height) as f32
        },
        bounding_box: None,
        absent_reason: Some(absent_reason),
```

Use these reasons at the existing early returns:

```rust
LeapAbsentReason::LowContrast
LeapAbsentReason::TooFewSignalPixels
```

- [ ] **Step 5: Update existing primitive tests**

In existing tests that construct `LeapPrimitiveTelemetry`, add:

```rust
threshold: 0,
coverage: 0.0,
bounding_box: None,
absent_reason: None,
```

For absent cases, use:

```rust
absent_reason: Some(LeapAbsentReason::LowContrast),
```

- [ ] **Step 6: Run detector tests green**

Run:

```bash
rtk nix develop -c cargo test leap_tracker::tests --lib
```

Expected: all Leap tracker tests pass.

- [ ] **Step 7: Commit detector observability**

Run:

```bash
rtk git add src/spatial.rs src/leap_tracker.rs
rtk git commit -m "leap: expose detector diagnostics"
```

## Task 4: Extend IPC For Leap Preview And Detector Fields

**Files:**

- Modify: `proto/handrail.capnp`
- Modify: `src/ipc.rs`

- [ ] **Step 1: Write failing IPC round-trip test for preview telemetry**

Add this test to `src/ipc.rs` tests:

```rust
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
        write_message(&mut cursor, build_telemetry(&original)).await.unwrap();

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
```

- [ ] **Step 2: Extend existing primitive IPC test expectations**

In `raw_leap_primitive_telemetry_round_trips`, include and assert:

```rust
threshold: 42,
coverage: 0.125,
bounding_box: Some(crate::spatial::LeapBoundingBox {
    min_x: 10,
    min_y: 11,
    max_x: 20,
    max_y: 21,
}),
absent_reason: None,
```

And after decode:

```rust
assert_eq!(primitive.threshold, 42);
assert!((primitive.coverage - 0.125).abs() < 1e-5);
assert_eq!(primitive.bounding_box.unwrap().min_x, 10);
assert_eq!(primitive.absent_reason, None);
```

- [ ] **Step 3: Run IPC tests red**

Run:

```bash
rtk nix develop -c cargo test ipc::tests::raw_leap --lib
```

Expected before implementation: compile fails because IPC does not encode/decode preview or the new primitive fields.

- [ ] **Step 4: Add Cap'n Proto fields**

In `proto/handrail.capnp`, extend `RawTelemetryUpdate`:

```capnp
  previewWidth  @13 :UInt32;
  previewHeight @14 :UInt32;
  leftRgba      @15 :Data;
  rightRgba     @16 :Data;
  threshold     @17 :UInt8;
  coverage      @18 :Float32;
  bboxMinX      @19 :Int32;
  bboxMinY      @20 :Int32;
  bboxMaxX      @21 :Int32;
  bboxMaxY      @22 :Int32;
  absentReason  @23 :Text;
```

Use `-1` in bbox fields when no bounding box is present, and an empty string when no absent reason is present.

- [ ] **Step 5: Encode the new variants and fields**

In `src/ipc.rs`, update imports:

```rust
use crate::spatial::{
    CoordinateSpace, DaemonStatus, DeviceKind, DeviceState, DeviceStatus, InteractionEvent,
    InteractionKind, LeapAbsentReason, LeapBoundingBox, LeapFrameTelemetry,
    LeapPreviewTelemetry, LeapPrimitiveTelemetry, RawTelemetry,
};
```

Add a `RawTelemetry::LeapPreview(preview)` branch in `build_telemetry`:

```rust
                    RawTelemetry::LeapPreview(preview) => {
                        b.set_source("leap_preview");
                        b.set_label("stereo_preview");
                        b.set_frame(preview.frame);
                        b.set_width(preview.source_width);
                        b.set_height(preview.source_height);
                        b.set_bytes_used((preview.left_rgba.len() + preview.right_rgba.len()) as u64);
                        b.set_preview_width(preview.preview_width);
                        b.set_preview_height(preview.preview_height);
                        b.set_left_rgba(&preview.left_rgba);
                        b.set_right_rgba(&preview.right_rgba);
                        b.set_threshold(preview.threshold);
                    }
```

In the primitive branch, add:

```rust
                        b.set_threshold(primitive.threshold);
                        b.set_coverage(primitive.coverage);
                        if let Some(bounds) = primitive.bounding_box {
                            b.set_bbox_min_x(bounds.min_x as i32);
                            b.set_bbox_min_y(bounds.min_y as i32);
                            b.set_bbox_max_x(bounds.max_x as i32);
                            b.set_bbox_max_y(bounds.max_y as i32);
                        } else {
                            b.set_bbox_min_x(-1);
                            b.set_bbox_min_y(-1);
                            b.set_bbox_max_x(-1);
                            b.set_bbox_max_y(-1);
                        }
                        b.set_absent_reason(
                            primitive.absent_reason.map(LeapAbsentReason::as_str).unwrap_or(""),
                        );
```

- [ ] **Step 6: Decode the new variants and fields**

In `decode_telemetry`, add a `source == "leap_preview"` branch before `source == "leap"`:

```rust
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
```

In the primitive decode branch, add:

```rust
                    threshold: b.get_threshold(),
                    coverage: b.get_coverage(),
                    bounding_box: decode_bounding_box(
                        b.get_bbox_min_x(),
                        b.get_bbox_min_y(),
                        b.get_bbox_max_x(),
                        b.get_bbox_max_y(),
                    ),
                    absent_reason: LeapAbsentReason::parse(b.get_absent_reason()?.to_str()?),
```

Add helper function near decode helpers:

```rust
fn decode_bounding_box(min_x: i32, min_y: i32, max_x: i32, max_y: i32) -> Option<LeapBoundingBox> {
    if min_x < 0 || min_y < 0 || max_x < 0 || max_y < 0 {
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
```

- [ ] **Step 7: Run IPC tests green**

Run:

```bash
rtk nix develop -c cargo test ipc::tests::raw_leap --lib
```

Expected: raw Leap frame, primitive, and preview round-trip tests pass.

- [ ] **Step 8: Commit IPC telemetry**

Run:

```bash
rtk git add proto/handrail.capnp src/ipc.rs src/spatial.rs
rtk git commit -m "ipc: stream leap preview telemetry"
```

## Task 5: Publish Leap Preview From The Daemon

**Files:**

- Modify: `src/main.rs`

- [ ] **Step 1: Write failing daemon snapshot test**

Add this test to `src/main.rs` tests:

```rust
    #[test]
    fn daemon_status_uses_extended_leap_confidence() {
        let snap = SharedState {
            mode: OperatingMode::Disabled,
            myo_enabled: true,
            last_status: StatusTelemetry {
                connected: false,
                address: None,
                message: "disconnected".into(),
            },
            last_battery: None,
            leap_state: DeviceState::Streaming,
            leap_message: "hand present 87% at (0.33, 0.66)".into(),
            last_raw_telemetry: None,
            last_leap_primitives: Some(LeapPrimitiveTelemetry {
                frame: 1,
                width: 640,
                height: 240,
                mean_luma: 18.5,
                max_luma: 242,
                threshold: 42,
                signal_pixels: 777,
                coverage: 0.005,
                presence: true,
                centroid_x: 0.33,
                centroid_y: 0.66,
                bounding_box: None,
                confidence: 0.87,
                absent_reason: None,
            }),
        };

        let status = daemon_status_from_state(&snap);
        let leap = status.devices.iter().find(|d| d.kind == DeviceKind::Leap).unwrap();
        assert_eq!(leap.quality, Some(0.87));
    }
```

- [ ] **Step 2: Run daemon tests red if struct updates are incomplete**

Run:

```bash
rtk nix develop -c cargo test daemon_status_uses_extended_leap_confidence --bin handrail
```

Expected before all struct call sites are updated: compile errors name missing primitive fields in tests or constructors.

- [ ] **Step 3: Emit preview telemetry in the Leap loop**

In `src/main.rs`, after `let primitives = leap_tracker::detect_primitives(...)`, add:

```rust
                        let preview = leap::stereo_preview(
                            frame.frame,
                            frame.width,
                            frame.height,
                            &frame.bytes,
                            160,
                            120,
                            primitives.threshold,
                        );
```

Then after `raw_primitives`, add:

```rust
                        let raw_preview = RawTelemetry::LeapPreview(preview);
```

Send preview telemetry after primitive telemetry:

```rust
                        let _ = telemetry_tx.send(Telemetry::RawTelemetry(raw_preview));
```

Keep `guard.last_raw_telemetry = Some(raw_primitives.clone());` so snapshot text remains compact and clients are not forced to receive the latest image in the initial snapshot.

- [ ] **Step 4: Run daemon-focused tests green**

Run:

```bash
rtk nix develop -c cargo test daemon_status_uses_extended_leap_confidence --bin handrail
```

Expected: test passes.

- [ ] **Step 5: Run library tests that touch shared telemetry types**

Run:

```bash
rtk nix develop -c cargo test --lib
```

Expected: all library tests pass.

- [ ] **Step 6: Commit daemon preview publication**

Run:

```bash
rtk git add src/main.rs
rtk git commit -m "leap: publish stereo preview telemetry"
```

## Task 6: Store Preview Telemetry In The GUI And Enable Iced Images

**Files:**

- Modify: `Cargo.toml`
- Modify: `src/bin/gui.rs`

- [ ] **Step 1: Write a failing GUI state hydration test**

Add this test to `src/bin/gui.rs` tests or create a `#[cfg(test)] mod tests` at the bottom if none exists:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use handrail::spatial::{LeapPreviewTelemetry, RawTelemetry};

    #[test]
    fn gui_stores_latest_leap_preview() {
        let (mut app, _) = App::new();
        let preview = LeapPreviewTelemetry {
            frame: 5,
            source_width: 640,
            source_height: 240,
            preview_width: 2,
            preview_height: 1,
            left_rgba: vec![1, 1, 1, 255, 2, 2, 2, 255],
            right_rgba: vec![3, 3, 3, 255, 4, 4, 4, 255],
            threshold: 44,
        };

        let _ = app.update(Message::Telemetry(Telemetry::RawTelemetry(
            RawTelemetry::LeapPreview(preview),
        )));

        let stored = app.last_leap_preview.as_ref().unwrap();
        assert_eq!(stored.frame, 5);
        assert_eq!(stored.threshold, 44);
        assert_eq!(stored.left_rgba.len(), 8);
    }
}
```

- [ ] **Step 2: Run GUI test red**

Run:

```bash
rtk nix develop -c cargo test --features gui --bin handrail-gui gui_stores_latest_leap_preview
```

Expected before implementation: compile fails because `last_leap_preview` is missing or `LeapPreview` is not handled.

- [ ] **Step 3: Enable Iced image support**

In `Cargo.toml`, change the GUI feature line:

```toml
gui = ["iced", "iced/image"]
```

Keep the dependency line unchanged:

```toml
iced = { version = "0.14", features = ["tokio", "canvas"], optional = true }
```

- [ ] **Step 4: Add GUI preview state**

In `src/bin/gui.rs`, add a field to `App`:

```rust
    last_leap_preview: Option<handrail::spatial::LeapPreviewTelemetry>,
```

Initialize it in `App::new()`:

```rust
            last_leap_preview: None,
```

Handle the new telemetry variant in `App::update`:

```rust
                    Telemetry::RawTelemetry(handrail::spatial::RawTelemetry::LeapPreview(preview)) => {
                        self.last_raw_telemetry = format!(
                            "Leap preview frame {} {}x{} threshold={}",
                            preview.frame,
                            preview.preview_width,
                            preview.preview_height,
                            preview.threshold,
                        );
                        self.last_leap_preview = Some(preview);
                    }
```

- [ ] **Step 5: Run GUI state test green**

Run:

```bash
rtk nix develop -c cargo test --features gui --bin handrail-gui gui_stores_latest_leap_preview
```

Expected: test passes.

- [ ] **Step 6: Commit GUI state hydration**

Run:

```bash
rtk git add Cargo.toml src/bin/gui.rs
rtk git commit -m "gui: store leap preview telemetry"
```

## Task 7: Render Responsive Instrument Deck With Stable Regions

**Files:**

- Modify: `src/bin/gui/mission_control.rs`

- [ ] **Step 1: Write failing layout helper tests**

Add this test module to `src/bin/gui/mission_control.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use iced::Size;

    #[test]
    fn portrait_bounds_stack_deck_cards() {
        assert_eq!(deck_layout_for(Size::new(560.0, 980.0)), DeckLayout::Portrait);
    }

    #[test]
    fn landscape_bounds_use_columns() {
        assert_eq!(deck_layout_for(Size::new(1280.0, 760.0)), DeckLayout::Landscape);
    }

    #[test]
    fn metric_value_width_is_stable_for_normal_updates() {
        assert_eq!(fixed_percent(Some(0.0)).len(), fixed_percent(Some(0.99)).len());
        assert_eq!(fixed_percent(None).len(), fixed_percent(Some(0.42)).len());
    }
}
```

- [ ] **Step 2: Run layout tests red**

Run:

```bash
rtk nix develop -c cargo test --features gui --bin handrail-gui mission_control::tests
```

Expected before implementation: compile fails because `DeckLayout`, `deck_layout_for`, and `fixed_percent` do not exist.

- [ ] **Step 3: Add layout helpers**

At the top of `src/bin/gui/mission_control.rs`, update imports:

```rust
use iced::widget::{button, column, container, image, responsive, row, scrollable, text};
use iced::{Color, ContentFit, Element, Length, Size};
use iced::widget::image::{FilterMethod, Handle};
```

Add helper types and constants near existing constants:

```rust
const CONTROL_BAND_HEIGHT: f32 = 132.0;
const CARD_MIN_HEIGHT: f32 = 190.0;
const PREVIEW_HEIGHT: f32 = 128.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeckLayout {
    Portrait,
    Landscape,
}

fn deck_layout_for(size: Size) -> DeckLayout {
    if size.width < 860.0 || size.height > size.width * 1.15 {
        DeckLayout::Portrait
    } else {
        DeckLayout::Landscape
    }
}

fn fixed_percent(value: Option<f32>) -> String {
    value
        .map(|v| format!("{:>4.0}%", v.clamp(0.0, 1.0) * 100.0))
        .unwrap_or_else(|| " ---%".into())
}
```

- [ ] **Step 4: Wrap Mission Control in `responsive`**

Replace `view(app)` with:

```rust
pub fn view(app: &App) -> Element<'_, Message> {
    responsive(move |size| instrument_deck(app, size)).into()
}

fn instrument_deck(app: &App, size: Size) -> Element<'_, Message> {
    let layout = deck_layout_for(size);
    let controls = top_control_band(app);
    let deck = match layout {
        DeckLayout::Landscape => row![
            column![leap_raw_card(app), leap_detector_card(app)].spacing(PANEL_GAP),
            column![myo_output_card(app), explanation_panel(app)].spacing(PANEL_GAP),
        ]
        .spacing(PANEL_GAP)
        .into(),
        DeckLayout::Portrait => column![
            leap_raw_card(app),
            leap_detector_card(app),
            myo_output_card(app),
            explanation_panel(app),
        ]
        .spacing(PANEL_GAP)
        .into(),
    };

    scrollable(
        container(column![controls, deck, scenario_strip(app)].spacing(PANEL_GAP))
            .padding(SHELL_PAD)
            .width(Length::Fill),
    )
    .into()
}
```

- [ ] **Step 5: Add stable top control band**

Add:

```rust
fn top_control_band(app: &App) -> Element<'_, Message> {
    let battery = app
        .battery
        .map(|level| format!("BAT {:>3}%", level))
        .unwrap_or_else(|| "BAT  --%".into());

    container(
        row![
            column![
                text("HANDRAIL").size(13).color(Color::from_rgb(0.52, 0.72, 0.78)),
                text("Instrument Deck").size(28).color(Color::from_rgb(0.88, 0.96, 0.94)),
                text(format!("MODE {:>8}", app.mode.as_str().to_uppercase()))
                    .size(16)
                    .color(mode_color(app.mode)),
            ]
            .spacing(4)
            .width(Length::FillPortion(2)),
            status_stack(app).width(Length::FillPortion(3)),
            column![
                row![
                    button(text("DISABLED")).on_press(Message::SetMode(OperatingMode::Disabled)),
                    button(text("MOUSE")).on_press(Message::SetMode(OperatingMode::Mouse)),
                ]
                .spacing(8),
                row![
                    button(text("RECENTER")).on_press(Message::Recenter),
                    button(text("SAVE CONFIG")).on_press(Message::SaveConfig),
                    button(text("CALIBRATE MYO")).on_press(Message::StartCalibration),
                ]
                .spacing(8),
                text(battery).size(12),
            ]
            .spacing(8)
            .width(Length::FillPortion(3)),
        ]
        .spacing(PANEL_GAP),
    )
    .padding(PANEL_PAD)
    .height(Length::Fixed(CONTROL_BAND_HEIGHT))
    .width(Length::Fill)
    .into()
}
```

Add `status_stack(app)` using fixed-height device rows:

```rust
fn status_stack(app: &App) -> iced::widget::Column<'_, Message> {
    let mut stack = column![text(format!("IPC {:<48}", app.status)).size(12)].spacing(4);
    for device in app.devices.iter().take(3) {
        stack = stack.push(
            row![
                text(format!("{:<6}", device.kind.as_str().to_uppercase())).size(12),
                text(format!("{:<12}", device.state.as_str().to_uppercase()))
                    .size(12)
                    .color(status_color(device.state.as_str())),
                text(clamp_status(&device.message)).size(12),
                text(fixed_percent(device.quality)).size(12),
            ]
            .spacing(8),
        );
    }
    stack
}

fn clamp_status(message: &str) -> String {
    const MAX: usize = 44;
    if message.chars().count() <= MAX {
        format!("{message:<44}")
    } else {
        let mut out: String = message.chars().take(MAX - 3).collect();
        out.push_str("...");
        out
    }
}
```

- [ ] **Step 6: Render raw stereo preview card**

Add:

```rust
fn leap_raw_card(app: &App) -> Element<'_, Message> {
    let content: Element<'_, Message> = if let Some(preview) = &app.last_leap_preview {
        row![
            preview_image("LEFT", preview.preview_width, preview.preview_height, preview.left_rgba.clone()),
            preview_image("RIGHT", preview.preview_width, preview.preview_height, preview.right_rgba.clone()),
        ]
        .spacing(8)
        .into()
    } else {
        container(text("Waiting for Leap preview telemetry").size(13))
            .height(Length::Fixed(PREVIEW_HEIGHT))
            .width(Length::Fill)
            .into()
    };

    card(
        "Raw Stereo",
        column![
            content,
            text(app.last_leap_preview.as_ref().map(|p| {
                format!("frame {:>6}  source {}x{}  preview {}x{}  threshold {:>3}",
                    p.frame, p.source_width, p.source_height, p.preview_width, p.preview_height, p.threshold)
            }).unwrap_or_else(|| "frame ------  source ----x---  preview ---x---  threshold ---".into())).size(12),
        ]
        .spacing(8),
    )
}

fn preview_image(label: &'static str, width: u32, height: u32, rgba: Vec<u8>) -> Element<'static, Message> {
    let handle = Handle::from_rgba(width, height, rgba);
    container(
        column![
            text(label).size(11).color(Color::from_rgb(0.66, 0.82, 0.84)),
            image(handle)
                .width(Length::Fill)
                .height(Length::Fixed(PREVIEW_HEIGHT))
                .content_fit(ContentFit::Contain)
                .filter_method(FilterMethod::Nearest),
        ]
        .spacing(4),
    )
    .width(Length::Fill)
    .into()
}
```

- [ ] **Step 7: Render detector and Myo cards**

Add detector card:

```rust
fn leap_detector_card(app: &App) -> Element<'_, Message> {
    let raw = app.last_raw_telemetry.as_str();
    card(
        "Detector Overlay",
        column![
            text(raw).size(12),
            row![
                metric("Presence", if raw.contains("hand") { "  yes".into() } else { "   no".into() }),
                metric("Trust", app.devices.iter().find(|d| d.kind.as_str() == "leap").and_then(|d| d.quality).map(|q| fixed_percent(Some(q))).unwrap_or_else(|| " ---%".into())),
                metric("Mode", app.mode.as_str().to_string()),
            ]
            .spacing(8),
        ]
        .spacing(8),
    )
}
```

Rename existing `fusion_canvas(app)` to `myo_output_card(app)` and keep its Myo aim trace and pointer-output telemetry. Keep `explanation_panel(app)` but remove the buttons from it because buttons now live in the top control band.

Add shared card helper:

```rust
fn card<'a>(title: &'a str, body: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(column![section_label(title), body.into()].spacing(8))
        .padding(PANEL_PAD)
        .height(Length::Fixed(CARD_MIN_HEIGHT))
        .width(Length::Fill)
        .into()
}
```

- [ ] **Step 8: Run GUI layout tests green**

Run:

```bash
rtk nix develop -c cargo test --features gui --bin handrail-gui mission_control::tests
```

Expected: layout tests pass.

- [ ] **Step 9: Compile GUI**

Run:

```bash
rtk nix develop -c cargo check --features gui --bin handrail-gui
```

Expected: GUI compiles.

- [ ] **Step 10: Commit responsive Instrument Deck**

Run:

```bash
rtk git add src/bin/gui/mission_control.rs
rtk git commit -m "gui: add responsive leap instrument deck"
```

## Task 8: Full Local Verification

**Files:**

- No source edits unless verification finds a failure.

- [ ] **Step 1: Format check**

Run:

```bash
rtk nix develop -c cargo fmt -- --check
```

Expected: no formatting diff.

- [ ] **Step 2: Run library tests**

Run:

```bash
rtk nix develop -c cargo test --lib
```

Expected: all library tests pass.

- [ ] **Step 3: Check daemon binary tests**

Run:

```bash
rtk nix develop -c cargo test --bin handrail
```

Expected: daemon tests pass.

- [ ] **Step 4: Check GUI and TUI builds**

Run:

```bash
rtk nix develop -c cargo check --features gui --bin handrail-gui
rtk nix develop -c cargo check --features tui --bin handrail-tui
```

Expected: both binaries compile.

- [ ] **Step 5: Run clippy**

Run:

```bash
rtk nix develop -c cargo clippy --release --locked --all-targets -- -D warnings
```

Expected: clippy exits successfully with warnings denied.

- [ ] **Step 6: Check diff whitespace**

Run:

```bash
rtk git diff --check
```

Expected: no output.

## Task 9: Deploy And Verify On `ruin`

**Files:**

- Modify after Handrail push: `/home/jean/Sources/nixos/flake.lock`

- [ ] **Step 1: Test-build `ruin` with the local Handrail path**

Run in `/home/jean/Sources/nixos`:

```bash
rtk nix build .#nixosConfigurations.ruin.config.system.build.toplevel --override-input handrail path:/home/jean/Projects/handrail
```

Expected: build succeeds.

- [ ] **Step 2: Switch `ruin` with local Handrail override**

Run in `/home/jean/Sources/nixos`:

```bash
rtk nixos-rebuild switch --flake .#ruin --target-host ruin --sudo --override-input handrail path:/home/jean/Projects/handrail
```

Expected: switch succeeds and restarts `handrail.service`.

- [ ] **Step 3: Verify service command line includes Myo address**

Run:

```bash
rtk ssh ruin 'tr "\0" " " < /proc/$(systemctl --user show -p MainPID --value handrail.service)/cmdline'
```

Expected: command line contains:

```text
--device C3:F0:AD:C4:A7:7E
```

- [ ] **Step 4: Verify service health**

Run:

```bash
rtk ssh ruin 'systemctl --user show handrail.service -p ActiveState -p SubState -p NRestarts'
```

Expected:

```text
ActiveState=active
SubState=running
NRestarts=0
```

- [ ] **Step 5: Verify IPC telemetry still flows**

Run:

```bash
rtk ssh ruin 'sh -c '\''sleep 3 | ncat -U /run/user/1000/handrail.sock | wc -c'\'''
```

Expected: byte count is greater than `0`.

- [ ] **Step 6: Manually verify GUI preview**

Launch `handrail-gui` on `ruin` from the desktop session.

Expected observations:

- raw stereo card updates,
- left and right previews are visible,
- detector metrics update without moving the top control buttons,
- portrait window stacks cards and keeps text readable,
- landscape window uses columns and fills space,
- Leap remains diagnostic-only,
- Myo connection attempts target the configured address.

- [ ] **Step 7: Push Handrail after hardware smoke test**

Run in `/home/jean/Projects/handrail`:

```bash
rtk git status --short --branch
rtk git push origin main
```

Expected: push succeeds.

- [ ] **Step 8: Update NixOS lock to pushed Handrail commit**

Run in `/home/jean/Sources/nixos`:

```bash
rtk nix flake update handrail
rtk git diff -- flake.lock
```

Expected: `flake.lock` updates only the Handrail input.

- [ ] **Step 9: Build and switch `ruin` without override**

Run in `/home/jean/Sources/nixos`:

```bash
rtk nix build .#nixosConfigurations.ruin.config.system.build.toplevel
rtk nixos-rebuild switch --flake .#ruin --target-host ruin --sudo
```

Expected: build and switch succeed.

- [ ] **Step 10: Commit and push NixOS lock update**

Run in `/home/jean/Sources/nixos`:

```bash
rtk git add flake.lock
rtk git commit -m "handrail: bump input for leap diagnostics"
rtk git push origin master
```

Expected: commit and push succeed.
