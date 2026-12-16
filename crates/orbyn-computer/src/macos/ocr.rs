//! On-device macOS OCR using Apple Vision (`VNRecognizeTextRequest`).

use objc2::msg_send;
use objc2::rc::{Allocated, Retained, autoreleasepool};
use objc2::runtime::{AnyClass, AnyObject};
use objc2_foundation::{NSArray, NSData, NSDictionary, NSError, NSString};

use super::cf::CGRect;
use crate::normalize::vision_box_to_normalized;
use crate::types::{ComputerError, OcrTextBox};

/// `VNRequestTextRecognitionLevelAccurate` from `<Vision/VNRecognizeTextRequest.h>`.
const VN_TEXT_RECOGNITION_LEVEL_ACCURATE: isize = 0;

#[link(name = "Vision", kind = "framework")]
unsafe extern "C" {}

/// Runs Apple Vision text recognition on an in-memory PNG buffer and returns normalized text boxes.
pub fn recognize_text_from_png(png: &[u8]) -> Result<Vec<OcrTextBox>, ComputerError> {
    if png.is_empty() {
        return Err(ComputerError::ImageError(
            "empty PNG buffer for OCR".to_string(),
        ));
    }

    autoreleasepool(|_| {
        let handler_cls = AnyClass::get(c"VNImageRequestHandler").ok_or_else(|| {
            ComputerError::PlatformError("VNImageRequestHandler class unavailable".to_string())
        })?;
        let request_cls = AnyClass::get(c"VNRecognizeTextRequest").ok_or_else(|| {
            ComputerError::PlatformError("VNRecognizeTextRequest class unavailable".to_string())
        })?;

        let data = NSData::with_bytes(png);
        let options = NSDictionary::<AnyObject, AnyObject>::new();

        // SAFETY: `VNImageRequestHandler` responds to `+alloc` and `-initWithData:options:` with
        // valid `NSData` and `NSDictionary` arguments; `Retained` takes ownership of the +1 object.
        let handler: Option<Retained<AnyObject>> = unsafe {
            let alloc: Allocated<AnyObject> = msg_send![handler_cls, alloc];
            msg_send![alloc, initWithData: &*data, options: &*options]
        };
        let handler = handler.ok_or_else(|| {
            ComputerError::PlatformError("failed to create VNImageRequestHandler".to_string())
        })?;

        // SAFETY: `VNRecognizeTextRequest` responds to `+new` returning a +1 owned instance.
        let request: Option<Retained<AnyObject>> = unsafe { msg_send![request_cls, new] };
        let request = request.ok_or_else(|| {
            ComputerError::PlatformError("failed to create VNRecognizeTextRequest".to_string())
        })?;

        // SAFETY: `VNRecognizeTextRequest` exposes `recognitionLevel` (NSInteger) and
        // `usesLanguageCorrection` (BOOL) properties.
        unsafe {
            let _: () =
                msg_send![&*request, setRecognitionLevel: VN_TEXT_RECOGNITION_LEVEL_ACCURATE];
            let _: () = msg_send![&*request, setUsesLanguageCorrection: true];
        }

        let requests = NSArray::from_retained_slice(std::slice::from_ref(&request));
        let mut error_ptr: *mut NSError = std::ptr::null_mut();

        // SAFETY: `performRequests:error:` accepts an `NSArray<VNRequest *>` and an `NSError **`
        // out-pointer; any returned error is autoreleased inside the surrounding `autoreleasepool`.
        let ok: bool =
            unsafe { msg_send![&*handler, performRequests: &*requests, error: &mut error_ptr] };
        if !ok {
            let detail = if !error_ptr.is_null() {
                // SAFETY: `error_ptr` is a valid autoreleased `NSError` populated on failure.
                let err_ref: &NSError = unsafe { &*error_ptr };
                err_ref.localizedDescription().to_string()
            } else {
                "unknown Vision error".to_string()
            };
            return Err(ComputerError::PlatformError(format!(
                "Vision OCR failed: {detail}"
            )));
        }

        // SAFETY: `VNRecognizeTextRequest.results` returns an optional `NSArray` of
        // `VNRecognizedTextObservation` objects.
        let results: Option<Retained<NSArray<AnyObject>>> =
            unsafe { msg_send![&*request, results] };
        let Some(results) = results else {
            return Ok(Vec::new());
        };

        let mut boxes = Vec::with_capacity(results.len());
        for idx in 0..results.len() {
            let obs = results.objectAtIndex(idx);
            // SAFETY: each element in `results` is a `VNRecognizedTextObservation` responding to
            // `-topCandidates:` and `-boundingBox`.
            let candidates: Option<Retained<NSArray<AnyObject>>> =
                unsafe { msg_send![&*obs, topCandidates: 1usize] };
            let Some(candidates) = candidates else {
                continue;
            };
            let Some(top) = candidates.firstObject() else {
                continue;
            };

            // SAFETY: `top` is a `VNRecognizedText` responding to `-string` and `-confidence`.
            let text_ns: Option<Retained<NSString>> = unsafe { msg_send![&*top, string] };
            let Some(text_ns) = text_ns else {
                continue;
            };
            let text = text_ns.to_string();
            if text.is_empty() {
                continue;
            }
            // SAFETY: `top` is a `VNRecognizedText` responding to `-confidence` returning `f32`.
            let confidence: f32 = unsafe { msg_send![&*top, confidence] };
            // SAFETY: `obs` is a `VNRecognizedTextObservation` responding to `-boundingBox` returning `CGRect`.
            let bbox: CGRect = unsafe { msg_send![&*obs, boundingBox] };

            boxes.push(OcrTextBox {
                text,
                bounds: vision_box_to_normalized(
                    bbox.origin.x,
                    bbox.origin.y,
                    bbox.size.width,
                    bbox.size.height,
                ),
                confidence,
            });
        }

        Ok(boxes)
    })
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use image::{ImageBuffer, ImageFormat, Rgba};

    use super::*;

    #[test]
    fn recognize_text_from_minimal_png_succeeds_without_panic() {
        let img: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_pixel(64, 64, Rgba([255, 255, 255, 255]));
        let mut buf = Cursor::new(Vec::new());
        img.write_to(&mut buf, ImageFormat::Png)
            .expect("encode minimal png");
        let png = buf.into_inner();

        let result = recognize_text_from_png(&png);
        assert!(result.is_ok(), "OCR on blank PNG failed: {result:?}");
    }
}
