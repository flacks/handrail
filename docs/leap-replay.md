# Deterministic Leap replay

Handrail's version-1 replay bundles preserve raw Leap stereo frames and the capture context needed to run the existing `LeapCalibratedTracker` without camera hardware or live pointer output.

## Bundle layout

```text
capture/
├── manifest.json
└── frames/
    ├── 00000000.raw
    ├── 00000001.raw
    └── ...
```

`manifest.json` contains:

- `format_version` (currently `1`);
- scenario name;
- V4L2 device path and pixel format;
- frame width and height;
- per-frame V4L2 sequence, timestamp, and `bytes_used`;
- raw-frame relative path;
- optional scenario label and expected tracking state;
- optional recorded telemetry JSON from the live capture path;
- calibration commands applied immediately before that frame.

Version 1 expects lossless, interleaved stereo YUYV data with exactly `width * height * 2` bytes per frame. Raw frame payloads are separate from JSON so recordings can be streamed and inspected without base64 expansion.

## Recording API

Construct `BundleMetadata` and ordered `ReplayFrameInput` values, then call:

```rust
ReplayBundle::write(bundle_path, &metadata, &frames)?;
```

`recorded_telemetry` accepts the capture-time telemetry object as JSON. This preserves current raw, primitive, tracking, IPC, or future backend-specific telemetry without coupling format version 1 to one telemetry schema.

Live V4L2 integration is intentionally not wired into the daemon yet: recording and replay remain isolated from live tracking behavior until a hardware capture on `ruin` is explicitly approved.

## Replaying

Build the isolated replay package:

```bash
nix build .#replay
```

Run a bundle through the current calibrated tracker:

```bash
nix run .#replay -- ./capture --output report.json --fail-on-mismatch
```

During development:

```bash
nix develop -c cargo run --bin handrail-leap-replay -- \
  ./capture --output report.json --fail-on-mismatch
```

The JSON report contains the backend name (`legacy`), scenario, every per-frame `LeapTrackingTelemetry` result, original timestamp/label/expectation/recorded telemetry, deterministic state counts, and expectation mismatch count.

`--fail-on-mismatch` returns a failing status after writing the report when any labelled expected state differs from replay output. Without it, the command always emits the report and leaves policy to the caller.

## Determinism boundary

The replay runner:

- creates a fresh `LeapCalibratedTracker` for every run;
- applies recorded calibration commands in frame order;
- supplies zeroed FPS snapshots, excluding wall-clock performance measurements from semantic output;
- validates every raw payload against recorded geometry;
- serializes state counts with ordered map keys;
- writes pretty JSON with one final newline.

Identical bundle bytes, tracker code, and configuration therefore produce byte-identical semantic reports. CPU timing and other nondeterministic performance measurements belong in a separate benchmark artifact, not this report.

## Current limits

- Backend selection is fixed to `legacy`; future `opencv-classical` and `onnx-keypoints` implementations should implement the same report contract.
- A bundle has one fixed frame geometry and pixel format.
- Format v1 stores one optional primary scenario label per frame.
- Real captures remain outside Git unless deliberately curated and size-controlled.
- The replay runner does not create uinput devices, connect to Myo, open V4L2 devices, or modify daemon state.
