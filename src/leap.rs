use anyhow::{Context, Result};
use std::fs;
use std::path::{Path, PathBuf};
use v4l::{
    FourCC, buffer::Type, io::mmap::Stream, io::traits::CaptureStream, prelude::*, video::Capture,
};

use crate::spatial::{LeapFrameTelemetry, LeapPreviewTelemetry};

#[derive(Debug, Clone)]
pub struct LeapConfig {
    pub device_path: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone)]
pub struct LeapFrame {
    pub frame: u64,
    pub width: u32,
    pub height: u32,
    pub bytes: Vec<u8>,
}

impl LeapFrame {
    // The device occasionally returns a short buffer with a successful DQBUF.
    // A partial stereo image cannot provide a reliable fingertip or calibration.
    pub fn complete_stereo(&self) -> bool {
        !self.bytes.is_empty()
            && self.bytes.len().is_multiple_of(2)
            && self.bytes.len() as u64 / 2 == u64::from(self.width) * u64::from(self.height)
    }
}

pub struct LeapCapture {
    stream: Stream<'static>,
    width: u32,
    height: u32,
}

impl LeapCapture {
    pub fn open(config: LeapConfig) -> Result<Self> {
        let dev = Device::with_path(&config.device_path)
            .with_context(|| format!("failed to open Leap V4L2 device {}", config.device_path))?;

        let mut fmt = dev.format().context("failed to read Leap V4L2 format")?;
        fmt.width = config.width;
        fmt.height = config.height;
        fmt.fourcc = FourCC::new(b"YUYV");
        let fmt = dev
            .set_format(&fmt)
            .context("failed to set Leap V4L2 format")?;

        Ok(Self {
            stream: Stream::with_buffers(&dev, Type::VideoCapture, 4)
                .context("failed to create Leap V4L2 mmap stream")?,
            width: fmt.width,
            height: fmt.height,
        })
    }

    pub fn next_frame(&mut self) -> Result<LeapFrame> {
        let (buf, meta) = self
            .stream
            .next()
            .context("failed to capture Leap V4L2 frame")?;

        Ok(LeapFrame {
            frame: meta.sequence as u64,
            width: self.width,
            height: self.height,
            bytes: valid_payload_bytes(buf, meta.bytesused),
        })
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct LeapRetryBackoff {
    failures: u8,
}

impl LeapRetryBackoff {
    pub fn record_failure(&mut self) {
        self.failures = self.failures.saturating_add(1).min(4);
    }

    pub fn record_success(&mut self) {
        self.failures = 0;
    }

    pub fn next_delay_ms(&self) -> u64 {
        250_u64.saturating_mul(1_u64 << self.failures.min(3))
    }
}

const LEAP_VENDOR_ID: &str = "f182";
const LEAP_PRODUCT_ID: &str = "0003";
const MAX_PREVIEW_WIDTH: u32 = 320;
const MAX_PREVIEW_HEIGHT: u32 = 240;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DiscoverySource {
    ById,
    VideoNode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DeviceCandidate {
    path: PathBuf,
    source: DiscoverySource,
    vendor_id: Option<String>,
    product_id: Option<String>,
    has_capture: bool,
}

fn is_leap_capture(candidate: &DeviceCandidate) -> bool {
    matches!(
        candidate.source,
        DiscoverySource::ById | DiscoverySource::VideoNode
    ) && candidate.vendor_id.as_deref() == Some(LEAP_VENDOR_ID)
        && candidate.product_id.as_deref() == Some(LEAP_PRODUCT_ID)
        && candidate.has_capture
}

fn select_device_path(
    override_path: Option<&str>,
    by_id_candidates: Vec<DeviceCandidate>,
    video_candidates: Vec<DeviceCandidate>,
) -> Result<PathBuf> {
    if let Some(path) = override_path {
        return Ok(PathBuf::from(path));
    }

    by_id_candidates
        .into_iter()
        .chain(video_candidates)
        .find(is_leap_capture)
        .map(|candidate| candidate.path)
        .ok_or_else(|| {
            anyhow::anyhow!("Leap discovery failed: no f182:0003 V4L capture device found")
        })
}

fn looks_like_leap_by_id_capture(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .map(|name| name.contains("Leap_Motion_Controller") && name.ends_with("video-index0"))
        .unwrap_or(false)
}

fn video_node_name(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    let suffix = name.strip_prefix("video")?;
    if suffix.is_empty() || !suffix.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(name.to_string())
}

fn read_trimmed(path: &Path) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_ascii_lowercase())
}

fn sysfs_usb_id(video_name: &str, id_file: &str) -> Option<String> {
    let path = PathBuf::from("/sys/class/video4linux")
        .join(video_name)
        .join("device")
        .join("..")
        .join(id_file);
    read_trimmed(&path)
}

fn has_video_capture(path: &Path) -> bool {
    Device::with_path(path)
        .and_then(|dev| dev.query_caps())
        .map(|caps| {
            caps.capabilities
                .contains(v4l::capability::Flags::VIDEO_CAPTURE)
        })
        .unwrap_or(false)
}

fn candidate_from_path(path: PathBuf, source: DiscoverySource) -> DeviceCandidate {
    let resolved = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
    let video_name = video_node_name(&resolved).or_else(|| video_node_name(&path));
    let vendor_id = video_name
        .as_deref()
        .and_then(|name| sysfs_usb_id(name, "idVendor"));
    let product_id = video_name
        .as_deref()
        .and_then(|name| sysfs_usb_id(name, "idProduct"));

    DeviceCandidate {
        path,
        source,
        vendor_id,
        product_id,
        has_capture: has_video_capture(&resolved),
    }
}

fn by_id_candidates() -> Vec<DeviceCandidate> {
    let dir = Path::new("/dev/v4l/by-id");
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };

    let mut candidates: Vec<_> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| looks_like_leap_by_id_capture(path))
        .map(|path| candidate_from_path(path, DiscoverySource::ById))
        .collect();
    candidates.sort_by(|a, b| a.path.cmp(&b.path));
    candidates
}

fn video_node_candidates() -> Vec<DeviceCandidate> {
    let dir = Path::new("/dev");
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };

    let mut candidates: Vec<_> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| video_node_name(path).is_some())
        .map(|path| candidate_from_path(path, DiscoverySource::VideoNode))
        .collect();
    candidates.sort_by(|a, b| a.path.cmp(&b.path));
    candidates
}

pub fn resolve_device_path(override_path: Option<&str>) -> Result<PathBuf> {
    select_device_path(override_path, by_id_candidates(), video_node_candidates())
}

pub fn frame_telemetry(frame: u64, width: u32, height: u32, bytes: &[u8]) -> LeapFrameTelemetry {
    let mut sum: u64 = 0;
    let mut max_luma = 0u8;
    let mut samples = 0u64;

    let (pairs, _) = bytes.as_chunks::<2>();
    for &[left, right] in pairs {
        sum += left as u64 + right as u64;
        max_luma = max_luma.max(left).max(right);
        samples += 2;
    }

    let mean_luma = if samples == 0 {
        0.0
    } else {
        sum as f32 / samples as f32
    };

    LeapFrameTelemetry {
        frame,
        width,
        height,
        bytes_used: bytes.len(),
        mean_luma,
        max_luma,
    }
}

// Kept for raw Leap stereo debug/preview paths even when the daemon only reports summaries.
#[allow(dead_code)]
pub fn split_interleaved_stereo(bytes: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let mut left = Vec::with_capacity(bytes.len().div_ceil(2));
    let mut right = Vec::with_capacity(bytes.len().div_ceil(2));
    for pair in bytes.chunks(2) {
        left.push(pair[0]);
        right.push(pair.get(1).copied().unwrap_or(0));
    }
    (left, right)
}

pub fn stereo_preview(
    frame: u64,
    width: u32,
    height: u32,
    bytes: &[u8],
    preview_width: u32,
    preview_height: u32,
    threshold: u8,
) -> LeapPreviewTelemetry {
    if width == 0 || height == 0 || bytes.is_empty() {
        return LeapPreviewTelemetry {
            frame,
            source_width: width,
            source_height: height,
            preview_width: 0,
            preview_height: 0,
            left_rgba: Vec::new(),
            right_rgba: Vec::new(),
            threshold,
        };
    }

    let preview_width = preview_width.clamp(1, width.min(MAX_PREVIEW_WIDTH));
    let preview_height = preview_height.clamp(1, height.min(MAX_PREVIEW_HEIGHT));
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
    let capacity = (preview_width as usize)
        .checked_mul(preview_height as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .unwrap_or(0);
    let mut rgba = Vec::with_capacity(capacity);
    if source_width == 0
        || source_height == 0
        || preview_width == 0
        || preview_height == 0
        || luma.is_empty()
    {
        return rgba;
    }

    for y in 0..preview_height {
        let source_y = (y as u64 * source_height as u64 / preview_height as u64) as u32;
        for x in 0..preview_width {
            let source_x = (x as u64 * source_width as u64 / preview_width as u64) as u32;
            let idx = source_y
                .saturating_mul(source_width)
                .saturating_add(source_x) as usize;
            let px = luma.get(idx).copied().unwrap_or(0);
            rgba.extend_from_slice(&[px, px, px, 255]);
        }
    }
    rgba
}

fn valid_payload_bytes(buf: &[u8], bytesused: u32) -> Vec<u8> {
    let bytesused = (bytesused as usize).min(buf.len());
    buf[..bytesused].to_vec()
}

#[allow(dead_code)]
pub fn capture_once(config: &LeapConfig) -> Result<LeapFrame> {
    let dev = Device::with_path(&config.device_path)
        .with_context(|| format!("failed to open Leap V4L2 device {}", config.device_path))?;

    let mut fmt = dev.format().context("failed to read Leap V4L2 format")?;
    fmt.width = config.width;
    fmt.height = config.height;
    fmt.fourcc = FourCC::new(b"YUYV");
    let fmt = dev
        .set_format(&fmt)
        .context("failed to set Leap V4L2 format")?;

    let mut stream = Stream::with_buffers(&dev, Type::VideoCapture, 4)
        .context("failed to create Leap V4L2 mmap stream")?;
    let (buf, meta) = stream.next().context("failed to capture Leap V4L2 frame")?;

    Ok(LeapFrame {
        frame: meta.sequence as u64,
        width: fmt.width,
        height: fmt.height,
        bytes: valid_payload_bytes(buf, meta.bytesused),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn candidate(
        path: &str,
        source: DiscoverySource,
        vendor: &str,
        product: &str,
        has_capture: bool,
    ) -> DeviceCandidate {
        DeviceCandidate {
            path: PathBuf::from(path),
            source,
            vendor_id: Some(vendor.into()),
            product_id: Some(product.into()),
            has_capture,
        }
    }

    #[test]
    fn split_interleaved_stereo_splits_left_and_right_bytes() {
        let (left, right) = split_interleaved_stereo(&[1, 10, 2, 20, 3, 30]);
        assert_eq!(left, vec![1, 2, 3]);
        assert_eq!(right, vec![10, 20, 30]);
    }

    #[test]
    fn stereo_preview_downsamples_each_eye_to_rgba() {
        let bytes = [
            10, 110, 20, 120, 30, 130, 40, 140, 50, 150, 60, 160, 70, 170, 80, 180,
        ];

        let preview = stereo_preview(42, 4, 2, &bytes, 2, 1, 99);

        assert_eq!(preview.frame, 42);
        assert_eq!(preview.source_width, 4);
        assert_eq!(preview.source_height, 2);
        assert_eq!(preview.preview_width, 2);
        assert_eq!(preview.preview_height, 1);
        assert_eq!(preview.threshold, 99);
        assert_eq!(preview.left_rgba, vec![10, 10, 10, 255, 30, 30, 30, 255]);
        assert_eq!(
            preview.right_rgba,
            vec![110, 110, 110, 255, 130, 130, 130, 255]
        );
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

    #[test]
    fn stereo_preview_zero_source_dimensions_returns_empty_preview() {
        let preview = stereo_preview(8, 0, 2, &[7, 17, 8, 18], 2, 1, 31);

        assert_eq!(preview.preview_width, 0);
        assert_eq!(preview.preview_height, 0);
        assert!(preview.left_rgba.is_empty());
        assert!(preview.right_rgba.is_empty());
    }

    #[test]
    fn stereo_preview_empty_bytes_returns_empty_preview() {
        let preview = stereo_preview(8, 2, 1, &[], 2, 1, 31);

        assert_eq!(preview.preview_width, 0);
        assert_eq!(preview.preview_height, 0);
        assert!(preview.left_rgba.is_empty());
        assert!(preview.right_rgba.is_empty());
    }

    #[test]
    fn stereo_preview_short_or_odd_buffers_pad_missing_pixels_with_zero() {
        let preview = stereo_preview(8, 2, 1, &[7, 17, 8], 2, 1, 31);

        assert_eq!(preview.preview_width, 2);
        assert_eq!(preview.preview_height, 1);
        assert_eq!(preview.left_rgba, vec![7, 7, 7, 255, 8, 8, 8, 255]);
        assert_eq!(preview.right_rgba, vec![17, 17, 17, 255, 0, 0, 0, 255]);
    }

    #[test]
    fn stereo_preview_zero_requested_dimensions_clamps_to_one_when_source_is_valid() {
        let preview = stereo_preview(8, 2, 1, &[7, 17, 8, 18], 0, 0, 31);

        assert_eq!(preview.preview_width, 1);
        assert_eq!(preview.preview_height, 1);
        assert_eq!(preview.left_rgba, vec![7, 7, 7, 255]);
        assert_eq!(preview.right_rgba, vec![17, 17, 17, 255]);
    }

    #[test]
    fn stereo_preview_caps_requested_preview_dimensions() {
        let bytes = vec![1; 640 * 480 * 2];

        let preview = stereo_preview(8, 640, 480, &bytes, 999, 999, 31);

        assert_eq!(preview.preview_width, 320);
        assert_eq!(preview.preview_height, 240);
        assert_eq!(preview.left_rgba.len(), 320 * 240 * 4);
        assert_eq!(preview.right_rgba.len(), 320 * 240 * 4);
    }

    #[test]
    fn frame_telemetry_reports_mean_and_max_luma() {
        let t = frame_telemetry(9, 2, 1, &[10, 20, 30, 40]);
        assert_eq!(t.frame, 9);
        assert_eq!(t.width, 2);
        assert_eq!(t.height, 1);
        assert_eq!(t.bytes_used, 4);
        assert_eq!(t.max_luma, 40);
        assert!((t.mean_luma - 25.0).abs() < f32::EPSILON);
    }

    #[test]
    fn valid_payload_bytes_clamps_bytesused_to_buffer_length() {
        assert_eq!(valid_payload_bytes(&[1, 2, 3, 4], 2), vec![1, 2]);
        assert_eq!(valid_payload_bytes(&[1, 2, 3, 4], 9), vec![1, 2, 3, 4]);
    }

    #[test]
    fn leap_retry_delay_backs_off_after_failures() {
        let mut backoff = LeapRetryBackoff::default();

        assert_eq!(backoff.next_delay_ms(), 250);
        backoff.record_failure();
        assert_eq!(backoff.next_delay_ms(), 500);
        backoff.record_failure();
        assert_eq!(backoff.next_delay_ms(), 1000);
        backoff.record_success();
        assert_eq!(backoff.next_delay_ms(), 250);
    }

    #[test]
    fn leap_capture_keeps_stream_open_between_frames() {
        let source = include_str!("leap.rs");
        let start = source
            .find("impl LeapCapture")
            .expect("LeapCapture impl exists");
        let capture_impl = &source[start
            ..source
                .find("#[derive(Debug, Clone, Copy, PartialEq, Eq)]")
                .expect("next section exists")];

        assert!(capture_impl.contains("stream: Stream"));
        assert!(capture_impl.contains("Stream::with_buffers"));
        assert!(capture_impl.contains(".stream"));
        assert!(capture_impl.contains(".next()"));
        assert!(!capture_impl.contains("capture_once(&self.config)"));
    }

    #[test]
    fn select_device_uses_explicit_override_without_scanning() {
        let selected = select_device_path(Some("/tmp/manual-leap"), Vec::new(), Vec::new())
            .expect("override should select immediately");

        assert_eq!(selected, PathBuf::from("/tmp/manual-leap"));
    }

    #[test]
    fn select_device_prefers_matching_by_id_capture_node() {
        let selected = select_device_path(
            None,
            vec![candidate(
                "/dev/v4l/by-id/usb-Leap_Motion_Leap_Motion_Controller-video-index0",
                DiscoverySource::ById,
                "f182",
                "0003",
                true,
            )],
            vec![candidate(
                "/dev/video9",
                DiscoverySource::VideoNode,
                "f182",
                "0003",
                true,
            )],
        )
        .expect("matching by-id node should be selected");

        assert_eq!(
            selected,
            PathBuf::from("/dev/v4l/by-id/usb-Leap_Motion_Leap_Motion_Controller-video-index0")
        );
    }

    #[test]
    fn select_device_ignores_metadata_only_leap_node() {
        let selected = select_device_path(
            None,
            vec![candidate(
                "/dev/v4l/by-id/usb-Leap_Motion_Leap_Motion_Controller-video-index1",
                DiscoverySource::ById,
                "f182",
                "0003",
                false,
            )],
            vec![candidate(
                "/dev/video5",
                DiscoverySource::VideoNode,
                "f182",
                "0003",
                true,
            )],
        )
        .expect("capture-capable fallback should be selected");

        assert_eq!(selected, PathBuf::from("/dev/video5"));
    }

    #[test]
    fn select_device_ignores_non_leap_capture_cameras() {
        let err = select_device_path(
            None,
            Vec::new(),
            vec![candidate(
                "/dev/video0",
                DiscoverySource::VideoNode,
                "1234",
                "5678",
                true,
            )],
        )
        .expect_err("non-Leap camera should not match");

        assert!(
            err.to_string()
                .contains("no f182:0003 V4L capture device found"),
            "unexpected error: {err:#}"
        );
    }

    #[test]
    fn by_id_name_must_identify_leap_capture_index() {
        assert!(looks_like_leap_by_id_capture(Path::new(
            "/dev/v4l/by-id/usb-Leap_Motion_Leap_Motion_Controller-video-index0"
        )));
        assert!(!looks_like_leap_by_id_capture(Path::new(
            "/dev/v4l/by-id/usb-Leap_Motion_Leap_Motion_Controller-video-index1"
        )));
        assert!(!looks_like_leap_by_id_capture(Path::new(
            "/dev/v4l/by-id/usb-8SSC21D67479V1SR42X0BE6_Integrated_Camera_0001-video-index0"
        )));
    }

    #[test]
    fn video_node_name_requires_video_prefix_and_number() {
        assert_eq!(
            video_node_name(Path::new("/dev/video5")).as_deref(),
            Some("video5")
        );
        assert_eq!(
            video_node_name(Path::new("/dev/not-video")).as_deref(),
            None
        );
        assert_eq!(
            video_node_name(Path::new("/dev/video-metadata")).as_deref(),
            None
        );
    }
}
