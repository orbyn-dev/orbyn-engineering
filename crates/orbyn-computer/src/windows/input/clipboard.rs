//! Clipboard transaction for Windows paste. Preserve only losslessly restorable content.
use crate::types::ComputerError;
use std::mem::size_of;
use windows_sys::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, CountClipboardFormats, EmptyClipboard, EnumClipboardFormats, GetClipboardData,
    GetClipboardSequenceNumber, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};

const CF_UNICODETEXT: u32 = 13;

fn unsupported() -> ComputerError {
    ComputerError::ClipboardError("Cannot safely restore this clipboard. Paste cancelled.".into())
}

fn check_format(format: u32) -> Result<(), ComputerError> {
    match format {
        1 | 7 | CF_UNICODETEXT | 16 => Ok(()),
        _ => Err(unsupported()),
    }
}

pub(super) struct PasteClipboard {
    snapshot: Option<(u32, Option<String>)>,
}

impl PasteClipboard {
    pub(super) fn write(
        text: &str,
        restore: bool,
        check_focus: impl FnOnce() -> Result<(), ComputerError>,
    ) -> Result<Self, ComputerError> {
        let _guard = ClipboardGuard::open()?;
        let previous = if restore {
            read_clipboard_text()?
        } else {
            None
        };
        check_focus()?;
        if let Err(error) = write_clipboard_text(text) {
            // SAFETY: Still holding the same clipboard lock. Only repair an
            // empty clipboard after a failed transfer, never another owner.
            if let Some(old) = previous
                && unsafe { CountClipboardFormats() } == 0
            {
                write_clipboard_text(&old)?;
            }
            return Err(error);
        }
        // SAFETY: Sequence is sampled before releasing the clipboard lock.
        let sequence = unsafe { GetClipboardSequenceNumber() };
        Ok(Self {
            snapshot: restore.then_some((sequence, previous)),
        })
    }

    pub(super) fn restore(&mut self) -> Result<bool, ComputerError> {
        let Some((sequence, previous)) = &self.snapshot else {
            return Ok(false);
        };
        let _guard = ClipboardGuard::open()?;
        // SAFETY: Compare and restore under the same lock so later copies win.
        if unsafe { GetClipboardSequenceNumber() } != *sequence {
            self.snapshot = None;
            return Ok(false);
        }
        match previous {
            Some(text) => write_clipboard_text(text)?,
            None => clear_clipboard()?,
        }
        self.snapshot = None;
        Ok(true)
    }
}

impl Drop for PasteClipboard {
    fn drop(&mut self) {
        // Input dispatch and focus checks can fail after the clipboard was written.
        let _ = self.restore();
    }
}

struct ClipboardGuard(windows_sys::Win32::Foundation::HWND);

impl ClipboardGuard {
    fn open() -> Result<Self, ComputerError> {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, HWND_MESSAGE,
        };
        // SAFETY: A thread-local message-only STATIC window supplies the non-null
        // clipboard owner required by EmptyClipboard followed by SetClipboardData.
        let owner = unsafe {
            CreateWindowExW(
                0,
                windows_sys::w!("STATIC"),
                std::ptr::null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        if owner.is_null() {
            return Err(ComputerError::ClipboardError(
                "Clipboard owner unavailable".into(),
            ));
        }
        // SAFETY: The owner is valid and belongs to this thread.
        if unsafe { OpenClipboard(owner) } == 0 {
            // SAFETY: The clipboard was never acquired.
            unsafe { DestroyWindow(owner) };
            return Err(ComputerError::ClipboardError("OpenClipboard failed".into()));
        }
        Ok(Self(owner))
    }
}

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        // SAFETY: Matches the successful `OpenClipboard` call above.
        unsafe {
            CloseClipboard();
            windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(self.0);
        }
    }
}

fn read_clipboard_text() -> Result<Option<String>, ComputerError> {
    // The clipboard is held throughout inspection and replacement. Windows may
    // synthesize text, OEM text and locale from the Unicode text format.
    // SAFETY: CountClipboardFormats takes no arguments.
    let count = unsafe { CountClipboardFormats() };
    if count == 0 {
        return Ok(None);
    }
    let mut format = 0;
    for _ in 0..count {
        // SAFETY: Enumerate while holding the open clipboard.
        format = unsafe { EnumClipboardFormats(format) };
        check_format(format)?;
    }
    // SAFETY: Clipboard is open on the current thread; returned handle is owned by the system.
    let handle = unsafe { GetClipboardData(CF_UNICODETEXT) };
    if handle.is_null() {
        return Err(unsupported());
    }
    let hglobal = handle as HGLOBAL;
    // SAFETY: `hglobal` is a valid clipboard global memory handle while the clipboard is open.
    let byte_size = unsafe { GlobalSize(hglobal) };
    if byte_size < 2 {
        return Err(unsupported());
    }
    // SAFETY: Locks `hglobal` for read access; paired with `GlobalUnlock` before closing clipboard.
    let ptr = unsafe { GlobalLock(hglobal) };
    if ptr.is_null() {
        return Err(unsupported());
    }
    let max_units = byte_size / 2;
    // SAFETY: `ptr` points to `byte_size` readable bytes (`max_units` UTF-16 code units).
    let slice = unsafe { std::slice::from_raw_parts(ptr.cast::<u16>(), max_units) };
    let nul_pos = slice.iter().position(|&u| u == 0).unwrap_or(slice.len());
    let text = String::from_utf16(&slice[..nul_pos]);
    // SAFETY: Unlocks the handle locked by `GlobalLock` above.
    unsafe {
        GlobalUnlock(hglobal);
    }
    text.map(Some).map_err(|_| unsupported())
}

fn write_clipboard_text(text: &str) -> Result<(), ComputerError> {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    wide.push(0);
    let byte_len = wide
        .len()
        .checked_mul(size_of::<u16>())
        .ok_or_else(|| ComputerError::ClipboardError("clipboard text size overflow".to_string()))?;

    // SAFETY: Allocates moveable global memory of `byte_len` bytes for `SetClipboardData`.
    let hglobal = unsafe { GlobalAlloc(GMEM_MOVEABLE, byte_len) };
    if hglobal.is_null() {
        return Err(ComputerError::ClipboardError(
            "GlobalAlloc failed".to_string(),
        ));
    }

    // SAFETY: Locks newly allocated `hglobal` to copy UTF-16 data.
    let ptr = unsafe { GlobalLock(hglobal) };
    if ptr.is_null() {
        // SAFETY: `hglobal` was not transferred to the clipboard, so we must free it.
        unsafe {
            GlobalFree(hglobal);
        }
        return Err(ComputerError::ClipboardError(
            "GlobalLock failed".to_string(),
        ));
    }
    // SAFETY: `ptr` points to `byte_len` writable bytes matching `wide.len()` u16 units.
    unsafe {
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr.cast::<u16>(), wide.len());
        GlobalUnlock(hglobal);
    }

    // SAFETY: Only clear after the replacement is allocated and ready.
    if unsafe { EmptyClipboard() } == 0 {
        // SAFETY: Ownership has not been transferred yet.
        unsafe { GlobalFree(hglobal) };
        return Err(ComputerError::ClipboardError(
            "EmptyClipboard failed".into(),
        ));
    }

    // SAFETY: Transfers ownership of `hglobal` to the clipboard on success.
    let res = unsafe { SetClipboardData(CF_UNICODETEXT, hglobal as HANDLE) };
    if res.is_null() {
        // SAFETY: `SetClipboardData` failed, so ownership remains with us and we free `hglobal`.
        unsafe {
            GlobalFree(hglobal);
        }
        return Err(ComputerError::ClipboardError(
            "SetClipboardData failed".to_string(),
        ));
    }

    Ok(())
}

fn clear_clipboard() -> Result<(), ComputerError> {
    // SAFETY: Clipboard is open on the current thread.
    if unsafe { EmptyClipboard() } == 0 {
        return Err(ComputerError::ClipboardError(
            "EmptyClipboard failed".to_string(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_files_images_rich_text_and_enumeration_failures() {
        for format in [0, 2, 8, 15, 17, 0xc000] {
            assert!(check_format(format).is_err());
        }
        for format in [1, 7, CF_UNICODETEXT, 16] {
            assert!(check_format(format).is_ok());
        }
    }
}
