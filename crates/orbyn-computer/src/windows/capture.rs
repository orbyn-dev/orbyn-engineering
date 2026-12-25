#![cfg(windows)]

use std::ffi::c_void;
use std::mem::size_of;

use image::ExtendedColorType;
use image::ImageEncoder;
use image::codecs::png::PngEncoder;
use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;
use windows_sys::Win32::Foundation::{INVALID_HANDLE_VALUE, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleBitmap, CreateCompatibleDC,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, HBITMAP, HDC, HGDIOBJ, ReleaseDC,
    SelectObject,
};
use windows_sys::Win32::Storage::Xps::PrintWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowRect, PW_RENDERFULLCONTENT};

use crate::normalize::normalize_rect;
use crate::types::{ComputerError, OcrTextBox, Rect, WindowScreenshot};

use super::apps::hwnd_from_u64;
use super::uia::ComGuard;

const MAX_CAPTURE_SIDE: i32 = 16384;

pub(crate) fn capture_window_png(window_id: u64) -> Result<WindowScreenshot, ComputerError> {
    let hwnd = hwnd_from_u64(window_id)?;

    let mut rect = RECT::default();
    // SAFETY: `hwnd` was validated by `IsWindow` and `rect` is a valid writable out-parameter.
    if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
        return Err(ComputerError::PlatformError(
            "GetWindowRect failed during window capture".to_string(),
        ));
    }

    let width = rect.right.saturating_sub(rect.left);
    let height = rect.bottom.saturating_sub(rect.top);
    if width <= 0 || height <= 0 {
        return Err(ComputerError::PlatformError(
            "cannot capture window with zero or negative dimensions".to_string(),
        ));
    }
    if width > MAX_CAPTURE_SIDE || height > MAX_CAPTURE_SIDE {
        return Err(ComputerError::PlatformError(format!(
            "window dimensions {width}x{height} exceed maximum supported capture size"
        )));
    }

    // SAFETY: `GetDC(null)` acquires the screen DC; `ScreenDc` releases it on drop.
    let screen_dc = unsafe { GetDC(std::ptr::null_mut()) };
    if screen_dc.is_null() {
        return Err(ComputerError::PlatformError(
            "GetDC(null) failed".to_string(),
        ));
    }
    let _screen_guard = ScreenDc(screen_dc);

    // SAFETY: `screen_dc` is live; `MemoryDc` deletes the compatible DC on drop.
    let mem_dc = unsafe { CreateCompatibleDC(screen_dc) };
    if mem_dc.is_null() {
        return Err(ComputerError::PlatformError(
            "CreateCompatibleDC failed".to_string(),
        ));
    }
    let _mem_guard = MemoryDc(mem_dc);

    // SAFETY: `screen_dc` is live and `width`/`height` are positive and bounded.
    let bitmap = unsafe { CreateCompatibleBitmap(screen_dc, width, height) };
    if bitmap.is_null() {
        return Err(ComputerError::PlatformError(
            "CreateCompatibleBitmap failed".to_string(),
        ));
    }
    let _bitmap_guard = BitmapGuard(bitmap);

    // SAFETY: `mem_dc` and `bitmap` are live; `SelectedObject` restores `previous` before either
    // `bitmap` or `mem_dc` is destroyed (reverse declaration drop order).
    let previous = unsafe { SelectObject(mem_dc, bitmap as HGDIOBJ) };
    if previous.is_null()
        || std::ptr::eq(
            previous as *const c_void,
            INVALID_HANDLE_VALUE as *const c_void,
        )
    {
        return Err(ComputerError::PlatformError(
            "SelectObject failed".to_string(),
        ));
    }
    let selected_guard = SelectedObject {
        dc: mem_dc,
        previous,
    };

    // SAFETY: `hwnd` is a validated target window and `mem_dc` has a `width x height` bitmap
    // selected; `PW_RENDERFULLCONTENT` captures only the target window's content.
    if unsafe { PrintWindow(hwnd, mem_dc, PW_RENDERFULLCONTENT) } == 0 {
        return Err(ComputerError::PlatformError(
            "PrintWindow(PW_RENDERFULLCONTENT) failed".to_string(),
        ));
    }

    // Deselect `bitmap` from `mem_dc` before calling `GetDIBits`: the Win32 `GetDIBits`
    // contract requires that `hbmp` must not be selected into a DC during the call.
    drop(selected_guard);

    let u_width = width as u32;
    let u_height = height as u32;
    let byte_len = (u_width as usize)
        .checked_mul(u_height as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| ComputerError::ImageError("capture buffer size overflow".to_string()))?;

    let mut bmi = BITMAPINFO::default();
    bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = width;
    bmi.bmiHeader.biHeight = -height;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    let mut pixels = vec![0_u8; byte_len];
    // SAFETY: `mem_dc` and `bitmap` are live, `bitmap` has been deselected from `mem_dc` by
    // dropping `selected_guard`, and `pixels` holds `width * height * 4` writable bytes
    // matching the top-down 32-bpp `bmi` descriptor.
    let scanlines = unsafe {
        GetDIBits(
            mem_dc,
            bitmap,
            0,
            u_height,
            pixels.as_mut_ptr().cast::<c_void>(),
            &mut bmi,
            DIB_RGB_COLORS,
        )
    };
    if scanlines == 0 {
        return Err(ComputerError::PlatformError(
            "GetDIBits failed to copy window pixels".to_string(),
        ));
    }

    for px in pixels.chunks_exact_mut(4) {
        px.swap(0, 2);
        px[3] = 255;
    }

    let mut png_bytes = Vec::new();
    PngEncoder::new(&mut png_bytes)
        .write_image(&pixels, u_width, u_height, ExtendedColorType::Rgba8)
        .map_err(|err| ComputerError::ImageError(format!("PNG encode failed: {err}")))?;

    Ok(WindowScreenshot {
        png_bytes,
        width: u_width,
        height: u_height,
        scale_factor: 1.0,
    })
}

pub(crate) fn recognize_text_from_png(png: &[u8]) -> Result<Vec<OcrTextBox>, ComputerError> {
    let _com = ComGuard::new()?;

    let decoded = image::load_from_memory(png)
        .map_err(|err| ComputerError::ImageError(format!("OCR PNG decode failed: {err}")))?
        .to_rgba8();
    let width = decoded.width();
    let height = decoded.height();
    if width == 0 || height == 0 {
        return Ok(Vec::new());
    }

    let writer = DataWriter::new()
        .map_err(|err| ComputerError::PlatformError(format!("DataWriter::new failed: {err}")))?;
    writer
        .WriteBytes(decoded.as_raw())
        .map_err(|err| ComputerError::PlatformError(format!("DataWriter::WriteBytes: {err}")))?;
    let buffer = writer
        .DetachBuffer()
        .map_err(|err| ComputerError::PlatformError(format!("DataWriter::DetachBuffer: {err}")))?;

    let bitmap = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
        &buffer,
        BitmapPixelFormat::Rgba8,
        width as i32,
        height as i32,
        BitmapAlphaMode::Premultiplied,
    )
    .map_err(|err| {
        ComputerError::PlatformError(format!("SoftwareBitmap creation failed: {err}"))
    })?;

    let engine = OcrEngine::TryCreateFromUserProfileLanguages().map_err(|err| {
        ComputerError::PlatformError(format!("OcrEngine initialization failed: {err}"))
    })?;

    let result = engine
        .RecognizeAsync(&bitmap)
        .map_err(|err| ComputerError::PlatformError(format!("OcrEngine::RecognizeAsync: {err}")))?
        .join()
        .map_err(|err| ComputerError::PlatformError(format!("OcrEngine recognize join: {err}")))?;

    let image_rect = Rect::new(0.0, 0.0, width as f64, height as f64);
    let mut boxes = Vec::new();

    let lines = result
        .Lines()
        .map_err(|err| ComputerError::PlatformError(format!("OcrResult::Lines failed: {err}")))?;
    for line in lines {
        let words = line
            .Words()
            .map_err(|err| ComputerError::PlatformError(format!("OcrLine::Words failed: {err}")))?;
        for word in words {
            let text = word
                .Text()
                .map_err(|err| {
                    ComputerError::PlatformError(format!("OcrWord::Text failed: {err}"))
                })?
                .to_string();
            let rect = word.BoundingRect().map_err(|err| {
                ComputerError::PlatformError(format!("OcrWord::BoundingRect failed: {err}"))
            })?;

            let word_rect = Rect::new(
                f64::from(rect.X),
                f64::from(rect.Y),
                f64::from(rect.Width),
                f64::from(rect.Height),
            );
            boxes.push(OcrTextBox {
                text,
                bounds: normalize_rect(word_rect, image_rect),
                confidence: 1.0,
            });
        }
    }

    Ok(boxes)
}

struct ScreenDc(HDC);

impl Drop for ScreenDc {
    fn drop(&mut self) {
        // SAFETY: `self.0` came from `GetDC(null)` and is released once on drop.
        unsafe {
            ReleaseDC(std::ptr::null_mut(), self.0);
        }
    }
}

struct MemoryDc(HDC);

impl Drop for MemoryDc {
    fn drop(&mut self) {
        // SAFETY: `self.0` came from `CreateCompatibleDC` and is deleted once on drop.
        unsafe {
            DeleteDC(self.0);
        }
    }
}

struct BitmapGuard(HBITMAP);

impl Drop for BitmapGuard {
    fn drop(&mut self) {
        // SAFETY: `self.0` came from `CreateCompatibleBitmap` and is deleted once on drop.
        unsafe {
            DeleteObject(self.0 as HGDIOBJ);
        }
    }
}

struct SelectedObject {
    dc: HDC,
    previous: HGDIOBJ,
}

impl Drop for SelectedObject {
    fn drop(&mut self) {
        // SAFETY: `self.dc` outlives `self` by declaration order, and `self.previous` was returned
        // by `SelectObject` on `self.dc`.
        unsafe {
            SelectObject(self.dc, self.previous);
        }
    }
}
