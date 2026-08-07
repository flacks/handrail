use crate::leap_calibration::{LeapCalibratedTracker, LeapCalibrationCommand, LeapFpsSnapshot};
use crate::spatial::{LeapTrackingState, LeapTrackingTelemetry};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const BUNDLE_FORMAT_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleMetadata {
    pub format_version: u32,
    pub scenario: String,
    pub device_path: String,
    pub pixel_format: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplayFrameInput {
    pub sequence: u64,
    pub timestamp_us: u64,
    pub bytes: Vec<u8>,
    pub label: Option<String>,
    pub expected_state: Option<LeapTrackingState>,
    pub recorded_telemetry: Option<serde_json::Value>,
    pub commands_before: Vec<LeapCalibrationCommand>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplayBundle {
    pub metadata: BundleMetadata,
    pub frames: Vec<ReplayFrameInput>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReplayReport {
    pub format_version: u32,
    pub backend: String,
    pub scenario: String,
    pub frames: Vec<ReplayFrameOutput>,
    pub summary: ReplaySummary,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReplayFrameOutput {
    pub sequence: u64,
    pub timestamp_us: u64,
    pub label: Option<String>,
    pub expected_state: Option<LeapTrackingState>,
    pub expectation_met: Option<bool>,
    pub recorded_telemetry: Option<serde_json::Value>,
    pub tracking: LeapTrackingTelemetry,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReplaySummary {
    pub frames: usize,
    pub expectations: usize,
    pub expectation_mismatches: usize,
    pub states: BTreeMap<String, usize>,
}

impl ReplayReport {
    pub fn to_json_bytes(&self) -> Result<Vec<u8>> {
        let mut encoded =
            serde_json::to_vec_pretty(self).context("failed to encode Leap replay report")?;
        encoded.push(b'\n');
        Ok(encoded)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct BundleManifest {
    #[serde(flatten)]
    metadata: BundleMetadata,
    frames: Vec<FrameManifest>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct FrameManifest {
    sequence: u64,
    timestamp_us: u64,
    bytes_used: usize,
    data_file: String,
    label: Option<String>,
    expected_state: Option<LeapTrackingState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    recorded_telemetry: Option<serde_json::Value>,
    commands_before: Vec<LeapCalibrationCommand>,
}

impl ReplayBundle {
    pub fn replay_legacy(&self) -> Result<ReplayReport> {
        if self.metadata.format_version != BUNDLE_FORMAT_VERSION {
            bail!(
                "unsupported Leap replay bundle format version {}",
                self.metadata.format_version
            );
        }

        let expected_bytes = self.metadata.width as usize * self.metadata.height as usize * 2;
        let mut tracker = LeapCalibratedTracker::new();
        let mut outputs = Vec::with_capacity(self.frames.len());
        let mut expectations = 0;
        let mut expectation_mismatches = 0;
        let mut states = BTreeMap::new();

        for frame in &self.frames {
            if frame.bytes.len() != expected_bytes {
                bail!(
                    "replay frame {} has {} bytes, expected {} for {}x{} YUYV",
                    frame.sequence,
                    frame.bytes.len(),
                    expected_bytes,
                    self.metadata.width,
                    self.metadata.height
                );
            }
            for command in &frame.commands_before {
                tracker.handle_command(*command);
            }
            let tracking = tracker.process_frame(
                frame.sequence,
                self.metadata.width,
                self.metadata.height,
                &frame.bytes,
                LeapFpsSnapshot::default(),
            );
            let expectation_met = frame.expected_state.map(|expected| {
                expectations += 1;
                let matches = tracking.state == expected;
                if !matches {
                    expectation_mismatches += 1;
                }
                matches
            });
            *states
                .entry(tracking.state.as_str().to_owned())
                .or_insert(0) += 1;
            outputs.push(ReplayFrameOutput {
                sequence: frame.sequence,
                timestamp_us: frame.timestamp_us,
                label: frame.label.clone(),
                expected_state: frame.expected_state,
                expectation_met,
                recorded_telemetry: frame.recorded_telemetry.clone(),
                tracking,
            });
        }

        Ok(ReplayReport {
            format_version: BUNDLE_FORMAT_VERSION,
            backend: "legacy".into(),
            scenario: self.metadata.scenario.clone(),
            summary: ReplaySummary {
                frames: outputs.len(),
                expectations,
                expectation_mismatches,
                states,
            },
            frames: outputs,
        })
    }

    pub fn write(
        path: &Path,
        metadata: &BundleMetadata,
        frames: &[ReplayFrameInput],
    ) -> Result<()> {
        if metadata.format_version != BUNDLE_FORMAT_VERSION {
            bail!(
                "unsupported Leap replay bundle format version {}",
                metadata.format_version
            );
        }

        let frame_dir = path.join("frames");
        fs::create_dir_all(&frame_dir)
            .with_context(|| format!("failed to create {}", frame_dir.display()))?;

        let mut manifest_frames = Vec::with_capacity(frames.len());
        for (index, frame) in frames.iter().enumerate() {
            let data_file = format!("frames/{index:08}.raw");
            fs::write(path.join(&data_file), &frame.bytes)
                .with_context(|| format!("failed to write replay frame {index}"))?;
            manifest_frames.push(FrameManifest {
                sequence: frame.sequence,
                timestamp_us: frame.timestamp_us,
                bytes_used: frame.bytes.len(),
                data_file,
                label: frame.label.clone(),
                expected_state: frame.expected_state,
                recorded_telemetry: frame.recorded_telemetry.clone(),
                commands_before: frame.commands_before.clone(),
            });
        }

        let manifest = BundleManifest {
            metadata: metadata.clone(),
            frames: manifest_frames,
        };
        let mut encoded = serde_json::to_vec_pretty(&manifest)
            .context("failed to encode Leap replay manifest")?;
        encoded.push(b'\n');
        fs::write(path.join("manifest.json"), encoded)
            .with_context(|| format!("failed to write {}/manifest.json", path.display()))?;
        Ok(())
    }

    pub fn read(path: &Path) -> Result<Self> {
        let manifest_path = path.join("manifest.json");
        let manifest: BundleManifest = serde_json::from_slice(
            &fs::read(&manifest_path)
                .with_context(|| format!("failed to read {}", manifest_path.display()))?,
        )
        .with_context(|| format!("failed to decode {}", manifest_path.display()))?;

        if manifest.metadata.format_version != BUNDLE_FORMAT_VERSION {
            bail!(
                "unsupported Leap replay bundle format version {}",
                manifest.metadata.format_version
            );
        }

        let mut frames = Vec::with_capacity(manifest.frames.len());
        for frame in manifest.frames {
            let data_path = safe_data_path(path, &frame.data_file)?;
            let bytes = fs::read(&data_path)
                .with_context(|| format!("failed to read {}", data_path.display()))?;
            if bytes.len() != frame.bytes_used {
                bail!(
                    "replay frame {} has {} bytes, manifest declares {}",
                    frame.sequence,
                    bytes.len(),
                    frame.bytes_used
                );
            }
            frames.push(ReplayFrameInput {
                sequence: frame.sequence,
                timestamp_us: frame.timestamp_us,
                bytes,
                label: frame.label,
                expected_state: frame.expected_state,
                recorded_telemetry: frame.recorded_telemetry,
                commands_before: frame.commands_before,
            });
        }

        Ok(Self {
            metadata: manifest.metadata,
            frames,
        })
    }
}

fn safe_data_path(bundle: &Path, relative: &str) -> Result<PathBuf> {
    let relative = Path::new(relative);
    if relative.is_absolute()
        || relative
            .components()
            .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        bail!("unsafe replay frame path {}", relative.display());
    }
    Ok(bundle.join(relative))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::leap_calibration::LeapCalibrationCommand;
    use crate::spatial::LeapTrackingState;
    use std::fs;
    use std::path::PathBuf;

    fn temp_bundle(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "handrail-leap-replay-{name}-{}",
            std::process::id()
        ))
    }

    #[test]
    fn legacy_replay_produces_byte_identical_machine_readable_output() {
        let bundle = ReplayBundle {
            metadata: BundleMetadata {
                format_version: BUNDLE_FORMAT_VERSION,
                scenario: "deterministic baseline".into(),
                device_path: "/dev/video-test".into(),
                pixel_format: "YUYV".into(),
                width: 2,
                height: 2,
            },
            frames: vec![
                ReplayFrameInput {
                    sequence: 41,
                    timestamp_us: 0,
                    bytes: vec![12; 8],
                    label: Some("empty".into()),
                    expected_state: Some(LeapTrackingState::NoHand),
                    recorded_telemetry: Some(serde_json::json!({
                        "tracking": { "state": "no_hand", "confidence": 1.0 }
                    })),
                    commands_before: vec![
                        LeapCalibrationCommand::Start,
                        LeapCalibrationCommand::CaptureStep,
                    ],
                },
                ReplayFrameInput {
                    sequence: 42,
                    timestamp_us: 16_667,
                    bytes: vec![12; 8],
                    label: Some("validation".into()),
                    expected_state: Some(LeapTrackingState::NoHand),
                    recorded_telemetry: None,
                    commands_before: Vec::new(),
                },
            ],
        };

        let first = bundle.replay_legacy().expect("first replay succeeds");
        let second = bundle.replay_legacy().expect("second replay succeeds");
        assert_eq!(
            first.to_json_bytes().expect("first report encodes"),
            second.to_json_bytes().expect("second report encodes")
        );
        assert_eq!(first.backend, "legacy");
        assert_eq!(first.frames.len(), 2);
        assert_eq!(first.frames[0].sequence, 41);
        assert_eq!(first.frames[0].tracking.frame, 41);
        assert_eq!(
            first.frames[0].recorded_telemetry,
            bundle.frames[0].recorded_telemetry
        );
        assert_eq!(first.summary.frames, 2);
        assert_eq!(first.summary.expectation_mismatches, 0);
    }

    #[test]
    fn bundle_round_trip_preserves_raw_frames_and_metadata_deterministically() {
        let first_path = temp_bundle("round-trip-a");
        let second_path = temp_bundle("round-trip-b");
        let _ = fs::remove_dir_all(&first_path);
        let _ = fs::remove_dir_all(&second_path);

        let metadata = BundleMetadata {
            format_version: BUNDLE_FORMAT_VERSION,
            scenario: "synthetic calibration".into(),
            device_path: "/dev/video-test".into(),
            pixel_format: "YUYV".into(),
            width: 2,
            height: 2,
        };
        let frames = vec![
            ReplayFrameInput {
                sequence: 41,
                timestamp_us: 0,
                bytes: vec![1, 2, 3, 4, 5, 6, 7, 8],
                label: Some("empty".into()),
                expected_state: Some(LeapTrackingState::NoHand),
                recorded_telemetry: None,
                commands_before: vec![
                    LeapCalibrationCommand::Start,
                    LeapCalibrationCommand::CaptureStep,
                ],
            },
            ReplayFrameInput {
                sequence: 42,
                timestamp_us: 16_667,
                bytes: vec![8, 7, 6, 5, 4, 3, 2, 1],
                label: Some("palm".into()),
                expected_state: Some(LeapTrackingState::Palm),
                recorded_telemetry: None,
                commands_before: vec![LeapCalibrationCommand::CaptureStep],
            },
        ];

        ReplayBundle::write(&first_path, &metadata, &frames).expect("first bundle writes");
        ReplayBundle::write(&second_path, &metadata, &frames).expect("second bundle writes");

        let loaded = ReplayBundle::read(&first_path).expect("bundle reads");
        assert_eq!(loaded.metadata, metadata);
        assert_eq!(loaded.frames, frames);
        assert_eq!(
            fs::read(first_path.join("manifest.json")).expect("first manifest"),
            fs::read(second_path.join("manifest.json")).expect("second manifest"),
            "identical input must produce byte-identical manifests"
        );

        fs::remove_dir_all(first_path).expect("remove first bundle");
        fs::remove_dir_all(second_path).expect("remove second bundle");
    }
}
