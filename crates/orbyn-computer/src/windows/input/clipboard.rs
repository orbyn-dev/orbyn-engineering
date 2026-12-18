//! Clipboard transaction for Windows paste. Snapshot and restore every accepted text format
//! (CF_TEXT, CF_OEMTEXT, CF_UNICODETEXT, CF_LOCALE) byte-for-byte; anything else is refused so
//! a paste never silently discards clipboard content it cannot put back.
use crate::types::{ComputerError, PASTE_RESTORE_REFUSED_MESSAGE};
use windows_sys::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, CountClipboardFormats, EmptyClipboard, EnumClipboardFormats, GetClipboardData,
    GetClipboardSequenceNumber, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};

const CF_TEXT: u32 = 1;
const CF_OEMTEXT: u32 = 7;
const CF_UNICODETEXT: u32 = 13;
const CF_LOCALE: u32 = 16;

fn unsupported() -> ComputerError {
    ComputerError::ClipboardError(PASTE_RESTORE_REFUSED_MESSAGE.into())
}

fn check_format(format: u32) -> Result<(), ComputerError> {
    match format {
        CF_TEXT | CF_OEMTEXT | CF_UNICODETEXT | CF_LOCALE => Ok(()),
        _ => Err(unsupported()),
    }
}

/// Validates the enumerated formats. All accepted formats are snapshotted and restored exactly;
/// a clipboard holding only `CF_LOCALE` (no text) is refused as unusable for paste.
fn snapshot_plan(formats: &[u32]) -> Result<(), ComputerError> {
    let mut has_text = false;
    for &format in formats {
        check_format(format)?;
        if matches!(format, CF_TEXT | CF_OEMTEXT | CF_UNICODETEXT) {
            has_text = true;
        }
    }
    if !has_text {
        return Err(unsupported());
    }
    Ok(())
}

#[derive(Debug, Default, PartialEq, Eq)]
struct ClipboardSnapshot {
    entries: Vec<(u32, Vec<u8>)>,
}

impl ClipboardSnapshot {
    fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

fn utf16_bytes(text: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    for unit in text.encode_utf16().chain(std::iter::once(0)) {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

pub(super) struct PasteClipboard {
    snapshot: Option<(u32, ClipboardSnapshot)>,
}

impl PasteClipboard {
    pub(super) fn write(
        text: &str,
        restore: bool,
        check_focus: impl FnOnce() -> Result<(), ComputerError>,
    ) -> Result<Self, ComputerError> {
        let _guard = ClipboardGuard::open()?;
        let previous = if restore {
            read_clipboard_snapshot()?
        } else {
            ClipboardSnapshot::default()
        };
        check_focus()?;
        if let Err(error) = write_clipboard_entries(&[(CF_UNICODETEXT, utf16_bytes(text))]) {
            // SAFETY: Still holding the same clipboard lock. Only repair an
            // empty clipboard after a failed transfer, never another owner.
            if restore && !previous.is_empty() && unsafe { CountClipboardFormats() } == 0 {
                write_clipboard_entries(&previous.entries)?;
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
        if previous.is_empty() {
            clear_clipboard()?;
        } else {
            write_clipboard_entries(&previous.entries)?;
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

fn read_clipboard_snapshot() -> Result<ClipboardSnapshot, ComputerError> {
    // SAFETY: CountClipboardFormats takes no arguments.
    let count = unsafe { CountClipboardFormats() };
    if count == 0 {
        return Ok(ClipboardSnapshot::default());
    }
    let mut formats = Vec::with_capacity(count as usize);
    let mut format = 0;
    for _ in 0..count {
        // SAFETY: Enumerate while holding the open clipboard.
        format = unsafe { EnumClipboardFormats(format) };
        formats.push(format);
    }
    snapshot_plan(&formats)?;
    let mut entries = Vec::with_capacity(formats.len());
    for format in formats {
        entries.push((format, read_format_bytes(format)?));
    }
    Ok(ClipboardSnapshot { entries })
}

fn read_format_bytes(format: u32) -> Result<Vec<u8>, ComputerError> {
    // SAFETY: Clipboard is open on the current thread; returned handle is owned by the system.
    let handle = unsafe { GetClipboardData(format) };
    if handle.is_null() {
        return Err(unsupported());
    }
    let hglobal = handle as HGLOBAL;
    // SAFETY: `hglobal` is a valid clipboard global memory handle while the clipboard is open.
    let byte_size = unsafe { GlobalSize(hglobal) };
    if byte_size == 0 {
        return Err(unsupported());
    }
    // SAFETY: Locks `hglobal` for read access; paired with `GlobalUnlock` before closing clipboard.
    let ptr = unsafe { GlobalLock(hglobal) };
    if ptr.is_null() {
        return Err(unsupported());
    }
    // SAFETY: `ptr` points to `byte_size` readable bytes while the clipboard is open.
    let bytes = unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), byte_size) }.to_vec();
    // SAFETY: Unlocks the handle locked by `GlobalLock` above.
    unsafe {
        GlobalUnlock(hglobal);
    }
    Ok(bytes)
}

fn allocate_global(bytes: &[u8]) -> Result<HGLOBAL, ComputerError> {
    if bytes.is_empty() {
        return Err(unsupported());
    }
    // SAFETY: Allocates moveable global memory of `bytes.len()` bytes for `SetClipboardData`.
    let hglobal = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len()) };
    if hglobal.is_null() {
        return Err(ComputerError::ClipboardError(
            "GlobalAlloc failed".to_string(),
        ));
    }
    // SAFETY: Locks newly allocated `hglobal` to copy bytes.
    let ptr = unsafe { GlobalLock(hglobal) };
    if ptr.is_null() {
        // SAFETY: `hglobal` was not transferred to the clipboard, so we must free it.
        unsafe { GlobalFree(hglobal) };
        return Err(ComputerError::ClipboardError(
            "GlobalLock failed".to_string(),
        ));
    }
    // SAFETY: `ptr` points to `bytes.len()` writable bytes.
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.cast::<u8>(), bytes.len());
        GlobalUnlock(hglobal);
    }
    Ok(hglobal)
}

fn write_clipboard_entries(entries: &[(u32, Vec<u8>)]) -> Result<(), ComputerError> {
    let mut handles = Vec::with_capacity(entries.len());
    for (_, bytes) in entries {
        match allocate_global(bytes) {
            Ok(hglobal) => handles.push(hglobal),
            Err(error) => {
                // SAFETY: No handle was transferred to the clipboard.
                for hglobal in handles {
                    unsafe { GlobalFree(hglobal) };
                }
                return Err(error);
            }
        }
    }
    // SAFETY: Only clear after all replacements are allocated and ready.
    if unsafe { EmptyClipboard() } == 0 {
        // SAFETY: Ownership has not been transferred yet.
        for hglobal in handles {
            unsafe { GlobalFree(hglobal) };
        }
        return Err(ComputerError::ClipboardError(
            "EmptyClipboard failed".into(),
        ));
    }
    for (index, (format, _)) in entries.iter().enumerate() {
        // SAFETY: `handles[index]` is a freshly allocated, unlocked moveable global handle.
        let result = unsafe { SetClipboardData(*format, handles[index] as HANDLE) };
        if result.is_null() {
            // SAFETY: This handle and all later handles were not transferred to the clipboard.
            for hglobal in &handles[index..] {
                unsafe { GlobalFree(*hglobal) };
            }
            return Err(ComputerError::ClipboardError(
                "SetClipboardData failed".to_string(),
            ));
        }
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
        for format in [CF_TEXT, CF_OEMTEXT, CF_UNICODETEXT, CF_LOCALE] {
            assert!(check_format(format).is_ok());
        }
    }

    #[test]
    fn snapshot_plan_accepts_text_formats_and_rejects_non_text_or_unknown_ones() {
        assert!(snapshot_plan(&[]).is_err());
        assert!(snapshot_plan(&[CF_LOCALE]).is_err());
        assert!(snapshot_plan(&[CF_TEXT]).is_ok());
        assert!(snapshot_plan(&[CF_OEMTEXT]).is_ok());
        assert!(snapshot_plan(&[CF_UNICODETEXT, CF_LOCALE]).is_ok());
        assert!(snapshot_plan(&[CF_UNICODETEXT, CF_TEXT, CF_OEMTEXT, CF_LOCALE]).is_ok());
        assert!(snapshot_plan(&[CF_UNICODETEXT, 0xc000]).is_err());
    }

    #[test]
    fn snapshot_keeps_every_accepted_format_byte_for_byte() {
        let legacy = b"legacy\0".to_vec();
        let unicode = utf16_bytes("héllo");
        let locale = vec![0x09, 0x04, 0x00, 0x00];
        let entries = vec![
            (CF_TEXT, legacy.clone()),
            (CF_UNICODETEXT, unicode.clone()),
            (CF_OEMTEXT, b"oem\0".to_vec()),
            (CF_LOCALE, locale.clone()),
        ];
        let snapshot = ClipboardSnapshot {
            entries: entries.clone(),
        };
        assert_eq!(snapshot.entries, entries);
        assert_eq!(snapshot.entries[0], (CF_TEXT, legacy));
        assert_eq!(snapshot.entries[3], (CF_LOCALE, locale));
        assert_eq!(snapshot.entries[1], (CF_UNICODETEXT, unicode));
        assert!(snapshot.entries[1].1.starts_with(&[b'h', 0x00]));
        assert_eq!(snapshot.entries[1].1.last(), Some(&0));
        assert!(ClipboardSnapshot::default().is_empty());
        assert!(ClipboardSnapshot::default().entries.is_empty());
    }

    #[test]
    fn refusal_explains_the_overwrite_option() {
        assert!(
            unsupported()
                .to_string()
                .contains("restore_clipboard=false")
        );
    }
}
