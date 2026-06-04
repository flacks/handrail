use anyhow::{Context, Result};
use v4l::{
    FourCC, buffer::Type, io::mmap::Stream, io::traits::CaptureStream, prelude::*, video::Capture,
};

use crate::spatial::LeapFrameTelemetry;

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

pub fn frame_telemetry(frame: u64, width: u32, height: u32, bytes: &[u8]) -> LeapFrameTelemetry {
    let mut sum: u64 = 0;
    let mut max_luma = 0u8;
    let mut samples = 0u64;

    for pair in bytes.chunks_exact(2) {
        let left = pair[0];
        let right = pair[1];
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
    let mut left = Vec::with_capacity(bytes.len() / 2);
    let mut right = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        left.push(pair[0]);
        right.push(pair[1]);
    }
    (left, right)
}

fn valid_payload_bytes(buf: &[u8], bytesused: u32) -> Vec<u8> {
    let bytesused = (bytesused as usize).min(buf.len());
    buf[..bytesused].to_vec()
}

pub fn capture_once(config: &LeapConfig) -> Result<LeapFrame> {
    let mut dev = Device::with_path(&config.device_path)
        .with_context(|| format!("failed to open Leap V4L2 device {}", config.device_path))?;

    let mut fmt = dev.format().context("failed to read Leap V4L2 format")?;
    fmt.width = config.width;
    fmt.height = config.height;
    fmt.fourcc = FourCC::new(b"YUYV");
    let fmt = dev
        .set_format(&fmt)
        .context("failed to set Leap V4L2 format")?;

    let mut stream = Stream::with_buffers(&mut dev, Type::VideoCapture, 4)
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

    #[test]
    fn split_interleaved_stereo_splits_left_and_right_bytes() {
        let (left, right) = split_interleaved_stereo(&[1, 10, 2, 20, 3, 30]);
        assert_eq!(left, vec![1, 2, 3]);
        assert_eq!(right, vec![10, 20, 30]);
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
}
