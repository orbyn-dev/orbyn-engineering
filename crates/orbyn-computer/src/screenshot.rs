//! Screenshot downscaling and compact JPEG encoding helpers shared across drivers.

use image::ExtendedColorType;
use image::codecs::jpeg::JpegEncoder;

use crate::types::ComputerError;

/// Maximum captured screenshot width in pixels before aspect-preserving downscale.
pub const MAX_CAPTURE_WIDTH: u32 = 1280;

/// Default JPEG quality used for compact vision screenshots.
pub const DEFAULT_JPEG_QUALITY: u8 = 80;

/// Clamps `(width, height)` so `width <= max_width` while preserving aspect ratio.
pub fn downscale_dimensions(width: u32, height: u32, max_width: u32) -> (u32, u32) {
    if width == 0 || height == 0 {
        return (width.max(1), height.max(1));
    }
    if max_width == 0 || width <= max_width {
        return (width, height);
    }
    let scaled_h = ((u64::from(height) * u64::from(max_width) + u64::from(width) / 2)
        / u64::from(width))
    .max(1) as u32;
    (max_width, scaled_h)
}

/// Encodes an RGBA8 pixel buffer into a compact JPEG byte vector.
pub fn encode_rgba_jpeg(
    rgba: &[u8],
    width: u32,
    height: u32,
    quality: u8,
) -> Result<Vec<u8>, ComputerError> {
    let pixel_count = usize::try_from(width)
        .ok()
        .and_then(|w| usize::try_from(height).ok().and_then(|h| w.checked_mul(h)))
        .ok_or_else(|| ComputerError::ImageError("image dimension overflow".to_string()))?;
    let expected = pixel_count
        .checked_mul(4)
        .ok_or_else(|| ComputerError::ImageError("RGBA buffer size overflow".to_string()))?;
    if rgba.len() < expected {
        return Err(ComputerError::ImageError(format!(
            "RGBA buffer too small: got {}, expected at least {expected}",
            rgba.len()
        )));
    }

    let mut rgb = Vec::with_capacity(pixel_count * 3);
    for px in rgba[..expected].as_chunks::<4>().0 {
        rgb.extend_from_slice(&px[..3]);
    }

    let mut out = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut out, quality);
    encoder
        .encode(&rgb, width, height, ExtendedColorType::Rgb8)
        .map_err(|err| ComputerError::ImageError(format!("JPEG encoding failed: {err}")))?;
    Ok(out)
}

/// Encodes a row-strided BGRA8 pixel buffer (such as a `CVPixelBuffer` from `SCStream`)
/// into a compact JPEG byte vector without an intermediate RGBA copy.
pub fn encode_bgra_jpeg(
    bgra: &[u8],
    width: u32,
    height: u32,
    stride_bytes: usize,
    quality: u8,
) -> Result<Vec<u8>, ComputerError> {
    if width == 0 || height == 0 {
        return Err(ComputerError::ImageError(
            "image dimensions must be non-zero".to_string(),
        ));
    }
    let w = usize::try_from(width)
        .map_err(|_| ComputerError::ImageError("image width overflow".to_string()))?;
    let h = usize::try_from(height)
        .map_err(|_| ComputerError::ImageError("image height overflow".to_string()))?;
    let row_bytes = w
        .checked_mul(4)
        .ok_or_else(|| ComputerError::ImageError("BGRA row size overflow".to_string()))?;
    if stride_bytes < row_bytes {
        return Err(ComputerError::ImageError(format!(
            "BGRA stride too small: got {stride_bytes}, expected at least {row_bytes}"
        )));
    }
    let required = h
        .checked_sub(1)
        .and_then(|rows| rows.checked_mul(stride_bytes))
        .and_then(|prefix| prefix.checked_add(row_bytes))
        .ok_or_else(|| ComputerError::ImageError("BGRA buffer size overflow".to_string()))?;
    if bgra.len() < required {
        return Err(ComputerError::ImageError(format!(
            "BGRA buffer too small: got {}, expected at least {required}",
            bgra.len()
        )));
    }

    let pixel_count = w
        .checked_mul(h)
        .ok_or_else(|| ComputerError::ImageError("image dimension overflow".to_string()))?;
    let mut rgb = Vec::with_capacity(pixel_count * 3);
    for row in 0..h {
        let start = row * stride_bytes;
        let row_slice = &bgra[start..start + row_bytes];
        for px in row_slice.as_chunks::<4>().0 {
            rgb.push(px[2]); // R
            rgb.push(px[1]); // G
            rgb.push(px[0]); // B
        }
    }

    let mut out = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut out, quality);
    encoder
        .encode(&rgb, width, height, ExtendedColorType::Rgb8)
        .map_err(|err| ComputerError::ImageError(format!("JPEG encoding failed: {err}")))?;
    Ok(out)
}

/// Sniffs the encoded image MIME type from magic bytes, defaulting to `image/png`.
pub fn detect_mime_type(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "image/jpeg"
    } else if bytes.starts_with(b"RIFF") && bytes.len() >= 12 && &bytes[8..12] == b"WEBP" {
        "image/webp"
    } else {
        "image/png"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downscale_dimensions_preserves_aspect_ratio_and_clamps_width() {
        assert_eq!(downscale_dimensions(2560, 1600, 1280), (1280, 800));
        assert_eq!(downscale_dimensions(3840, 2160, 1280), (1280, 720));
        assert_eq!(downscale_dimensions(1280, 800, 1280), (1280, 800));
        assert_eq!(downscale_dimensions(800, 600, 1280), (800, 600));
        assert_eq!(downscale_dimensions(3000, 1, 1280), (1280, 1));
    }

    #[test]
    fn encode_rgba_jpeg_produces_valid_jpeg_and_sniffs_mime() {
        let rgba = vec![200u8; 4 * 4 * 4];
        let jpeg = encode_rgba_jpeg(&rgba, 4, 4, DEFAULT_JPEG_QUALITY).unwrap();
        assert!(jpeg.starts_with(&[0xFF, 0xD8, 0xFF]));
        assert_eq!(detect_mime_type(&jpeg), "image/jpeg");
        assert_eq!(detect_mime_type(&[137, 80, 78, 71]), "image/png");
    }

    #[test]
    fn encode_rgba_jpeg_rejects_short_buffer() {
        let err = encode_rgba_jpeg(&[0u8; 8], 4, 4, DEFAULT_JPEG_QUALITY).unwrap_err();
        assert!(matches!(err, ComputerError::ImageError(_)));
    }

    #[test]
    fn jpeg_encoders_preserve_rgb_order_and_ignore_alpha_and_padding() {
        let rgb = [220, 30, 10, 20, 180, 60, 40, 70, 240, 210, 160, 50];
        let rgba = [
            220, 30, 10, 0, 20, 180, 60, 255, 40, 70, 240, 80, 210, 160, 50, 130,
        ];
        let bgra = [
            10, 30, 220, 255, 60, 180, 20, 0, 91, 92, 93, // three padding bytes
            240, 70, 40, 11, 50, 160, 210, 42,
        ];
        // Encode known RGB directly so a matching channel swap in both helpers still fails.
        let mut expected = Vec::new();
        JpegEncoder::new_with_quality(&mut expected, DEFAULT_JPEG_QUALITY)
            .encode(&rgb, 2, 2, ExtendedColorType::Rgb8)
            .unwrap();
        assert_eq!(
            encode_rgba_jpeg(&rgba, 2, 2, DEFAULT_JPEG_QUALITY).unwrap(),
            expected
        );
        assert_eq!(
            encode_bgra_jpeg(&bgra, 2, 2, 11, DEFAULT_JPEG_QUALITY).unwrap(),
            expected
        );
    }

    #[test]
    fn bgra_requires_the_last_pixel_but_no_final_row_padding() {
        let stride = 12;
        let bgra = [0; 12 + 8];
        assert!(encode_bgra_jpeg(&bgra, 2, 2, stride, DEFAULT_JPEG_QUALITY).is_ok());
        let truncated = &bgra[..bgra.len() - 1];
        assert!(matches!(
            encode_bgra_jpeg(truncated, 2, 2, stride, DEFAULT_JPEG_QUALITY),
            Err(ComputerError::ImageError(_))
        ));
    }

    #[test]
    fn encode_bgra_jpeg_handles_strided_buffer_and_rejects_bad_stride() {
        let stride = 4 * 4 + 8;
        let bgra = vec![180u8; stride * 4];
        let jpeg = encode_bgra_jpeg(&bgra, 4, 4, stride, DEFAULT_JPEG_QUALITY).unwrap();
        assert!(jpeg.starts_with(&[0xFF, 0xD8, 0xFF]));
        assert_eq!(detect_mime_type(&jpeg), "image/jpeg");

        let err = encode_bgra_jpeg(&bgra, 4, 4, 8, DEFAULT_JPEG_QUALITY).unwrap_err();
        assert!(matches!(err, ComputerError::ImageError(_)));

        let zero_h = encode_bgra_jpeg(&bgra, 4, 0, stride, DEFAULT_JPEG_QUALITY).unwrap_err();
        assert!(matches!(zero_h, ComputerError::ImageError(_)));

        let overflow =
            encode_bgra_jpeg(&bgra, 4, u32::MAX, usize::MAX / 2, DEFAULT_JPEG_QUALITY).unwrap_err();
        assert!(matches!(overflow, ComputerError::ImageError(_)));
    }
}
