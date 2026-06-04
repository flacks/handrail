use crate::leap::frame_telemetry;
use crate::spatial::{LeapAbsentReason, LeapBoundingBox, LeapPrimitiveTelemetry};

const MIN_SIGNAL_DELTA: f32 = 24.0;
const MIN_SIGNAL_FLOOR: u8 = 32;
const MIN_PRESENCE_CONFIDENCE: f32 = 0.25;

pub fn detect_primitives(
    frame: u64,
    width: u32,
    height: u32,
    bytes: &[u8],
) -> LeapPrimitiveTelemetry {
    let summary = frame_telemetry(frame, width, height, bytes);
    let sample_count = width.saturating_mul(height) as usize;
    if width == 0 || height == 0 || sample_count == 0 {
        return empty_primitive(
            summary.frame,
            width,
            height,
            summary.mean_luma,
            summary.max_luma,
            0,
            0,
            0.0,
            LeapAbsentReason::LowContrast,
        );
    }

    let threshold = ((summary.mean_luma + MIN_SIGNAL_DELTA).min(summary.max_luma as f32))
        .clamp(0.0, 255.0) as u8;

    if summary.max_luma as f32 <= summary.mean_luma + MIN_SIGNAL_DELTA {
        return empty_primitive(
            summary.frame,
            width,
            height,
            summary.mean_luma,
            summary.max_luma,
            threshold,
            0,
            0.0,
            LeapAbsentReason::LowContrast,
        );
    }

    let mut signal_pixels = 0u32;
    let mut sum_x = 0f32;
    let mut sum_y = 0f32;
    let mut min_x = u32::MAX;
    let mut min_y = u32::MAX;
    let mut max_x = 0u32;
    let mut max_y = 0u32;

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
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }

    let required_pixels = required_signal_pixels(width, height);
    if signal_pixels < required_pixels {
        return empty_primitive(
            summary.frame,
            width,
            height,
            summary.mean_luma,
            summary.max_luma,
            threshold,
            signal_pixels,
            0.0,
            LeapAbsentReason::TooFewSignalPixels,
        );
    }

    let contrast = ((summary.max_luma as f32 - summary.mean_luma) / 128.0).clamp(0.0, 1.0);
    let coverage = (signal_pixels as f32 / sample_count as f32 * 20.0).clamp(0.0, 1.0);
    let confidence = (contrast * 0.7 + coverage * 0.3).clamp(0.0, 1.0);
    if confidence < MIN_PRESENCE_CONFIDENCE {
        return empty_primitive(
            summary.frame,
            width,
            height,
            summary.mean_luma,
            summary.max_luma,
            threshold,
            signal_pixels,
            confidence,
            LeapAbsentReason::LowContrast,
        );
    }

    LeapPrimitiveTelemetry {
        frame: summary.frame,
        width,
        height,
        mean_luma: summary.mean_luma,
        max_luma: summary.max_luma,
        threshold,
        signal_pixels,
        coverage: signal_pixels as f32 / sample_count as f32,
        presence: true,
        centroid_x: normalized_centroid(sum_x / signal_pixels as f32, width),
        centroid_y: normalized_centroid(sum_y / signal_pixels as f32, height),
        bounding_box: Some(LeapBoundingBox {
            min_x,
            min_y,
            max_x,
            max_y,
        }),
        confidence,
        absent_reason: None,
    }
}

fn empty_primitive(
    frame: u64,
    width: u32,
    height: u32,
    mean_luma: f32,
    max_luma: u8,
    threshold: u8,
    signal_pixels: u32,
    confidence: f32,
    absent_reason: LeapAbsentReason,
) -> LeapPrimitiveTelemetry {
    LeapPrimitiveTelemetry {
        frame,
        width,
        height,
        mean_luma,
        max_luma,
        threshold,
        signal_pixels,
        coverage: if width == 0 || height == 0 {
            0.0
        } else {
            signal_pixels as f32 / width.saturating_mul(height) as f32
        },
        presence: false,
        centroid_x: -1.0,
        centroid_y: -1.0,
        bounding_box: None,
        confidence,
        absent_reason: Some(absent_reason),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spatial::{LeapAbsentReason, LeapBoundingBox};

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
        assert!(
            primitive.confidence > 0.5,
            "confidence was {}",
            primitive.confidence
        );
    }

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
        assert_eq!(
            primitive.absent_reason,
            Some(LeapAbsentReason::TooFewSignalPixels)
        );
    }

    #[test]
    fn low_confidence_signal_reports_absent_reason_without_centroid() {
        let mut bytes = vec![100u8; 64 * 64 * 2];
        for idx in 0..13 {
            bytes[idx * 2] = 125;
            bytes[idx * 2 + 1] = 125;
        }

        let primitive = detect_primitives(12, 64, 64, &bytes);

        assert!(!primitive.presence);
        assert_eq!(primitive.signal_pixels, 13);
        assert!(primitive.confidence < 0.25);
        assert_eq!(primitive.centroid_x, -1.0);
        assert_eq!(primitive.centroid_y, -1.0);
        assert_eq!(primitive.bounding_box, None);
        assert_eq!(primitive.absent_reason, Some(LeapAbsentReason::LowContrast));
    }

    #[test]
    fn uniform_bright_frame_reports_no_presence() {
        let bytes = vec![240u8; 4 * 4 * 2];
        let primitive = detect_primitives(10, 4, 4, &bytes);

        assert!(!primitive.presence);
        assert_eq!(primitive.signal_pixels, 0);
        assert_eq!(primitive.centroid_x, -1.0);
        assert_eq!(primitive.centroid_y, -1.0);
        assert_eq!(primitive.confidence, 0.0);
    }
}
