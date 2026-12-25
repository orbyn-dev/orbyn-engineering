//! macOS keyboard layout translation (`TISCopyCurrentKeyboardLayoutInputSource` +
//! `UCKeyTranslate`) with main-thread-only caching, ASCII-capable layout fallback, ANSI fallback,
//! and surrogate-safe UTF-16 chunking.

use std::ffi::{c_int, c_void};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{OnceLock, RwLock};

use super::cf::{CFIndex, CFTypeID, CFTypeRef, Cf};

const K_UC_KEY_ACTION_DISPLAY: u16 = 3;
const K_UC_KEY_TRANSLATE_NO_DEAD_KEYS_MASK: u32 = 1 << 0;
const UC_SHIFT_MODIFIER_STATE: u32 = 0x0200 >> 8;
const MAX_CHAR_KEYCODE: u16 = 50;
const CF_NOTIFICATION_SUSPENSION_BEHAVIOR_DELIVER_IMMEDIATELY: isize = 4;
/// US ANSI character per macOS virtual keycode `0..=50` (`\0` for non-character keys).
const ANSI_BY_KEYCODE: &[u8; 51] = b"asdfhgzxcv\0bqweryt123465=97-80]ou[ip\0lj'k;\\,/nm.\0\0`";
const F_KEYCODES: [u16; 12] = [122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111];

type CFNotificationCenterRef = *mut c_void;
type CFNotificationCallback = unsafe extern "C" fn(
    center: CFNotificationCenterRef,
    observer: *mut c_void,
    name: CFTypeRef,
    object: *const c_void,
    user_info: CFTypeRef,
);

unsafe extern "C" {
    fn pthread_main_np() -> c_int;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFGetTypeID(value: CFTypeRef) -> CFTypeID;
    fn CFDataGetTypeID() -> CFTypeID;
    fn CFDataGetLength(data: CFTypeRef) -> CFIndex;
    fn CFDataGetBytePtr(data: CFTypeRef) -> *const u8;
    fn CFNotificationCenterGetDistributedCenter() -> CFNotificationCenterRef;
    fn CFNotificationCenterAddObserver(
        center: CFNotificationCenterRef,
        observer: *const c_void,
        callback: CFNotificationCallback,
        name: CFTypeRef,
        object: *const c_void,
        suspension_behavior: isize,
    );
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    static kTISPropertyUnicodeKeyLayoutData: CFTypeRef;
    static kTISNotifySelectedKeyboardInputSourceChanged: CFTypeRef;
    fn TISCopyCurrentKeyboardLayoutInputSource() -> CFTypeRef;
    fn TISCopyCurrentASCIICapableKeyboardLayoutInputSource() -> CFTypeRef;
    fn TISGetInputSourceProperty(source: CFTypeRef, property_key: CFTypeRef) -> CFTypeRef;
    fn LMGetKbdType() -> u8;
}

#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    fn UCKeyTranslate(
        key_layout_ptr: *const c_void,
        virtual_key_code: u16,
        key_action: u16,
        modifier_key_state: u32,
        keyboard_type: u32,
        key_translate_options: u32,
        dead_key_state: *mut u32,
        max_string_length: usize,
        actual_string_length: *mut usize,
        unicode_string: *mut u16,
    ) -> i32;
}

/// Owned snapshot of the active keyboard layout and ASCII-capable fallback layout, captured on the
/// macOS main thread so worker threads can resolve keycodes without touching Carbon/HIToolbox APIs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeyboardLayoutTable {
    pub(crate) active: Vec<(char, u16)>,
    pub(crate) ascii_fallback: Vec<(char, u16)>,
}

impl KeyboardLayoutTable {
    pub fn lookup(&self, target: char) -> Option<u16> {
        let lower = target.to_ascii_lowercase();
        let find = |entries: &[(char, u16)]| {
            entries.iter().find_map(|&(ch, code)| {
                (ch == target || ch.to_ascii_lowercase() == lower).then_some(code)
            })
        };
        find(&self.active).or_else(|| find(&self.ascii_fallback))
    }
}

static LAYOUT_CACHE: OnceLock<RwLock<Option<KeyboardLayoutTable>>> = OnceLock::new();
static OBSERVER_INSTALLED: AtomicBool = AtomicBool::new(false);

fn layout_cache() -> &'static RwLock<Option<KeyboardLayoutTable>> {
    LAYOUT_CACHE.get_or_init(|| RwLock::new(None))
}

pub(crate) fn is_main_thread() -> bool {
    // SAFETY: Pure Darwin/POSIX thread-identity query; safe from any thread.
    unsafe { pthread_main_np() != 0 }
}

/// Splits `text` into UTF-16 chunks of at most `max_units` units without splitting surrogate pairs.
pub fn chunk_utf16_surrogate_safe(text: &str, max_units: usize) -> Vec<Vec<u16>> {
    if text.is_empty() {
        return Vec::new();
    }
    let limit = max_units.max(2);
    let (mut chunks, mut cur, mut buf) = (Vec::new(), Vec::new(), [0_u16; 2]);
    for ch in text.chars() {
        let enc = ch.encode_utf16(&mut buf);
        if !cur.is_empty() && cur.len() + enc.len() > limit {
            chunks.push(std::mem::take(&mut cur));
        }
        cur.extend_from_slice(enc);
    }
    if !cur.is_empty() {
        chunks.push(cur);
    }
    chunks
}

fn special_key(lower: &str) -> Option<u16> {
    if let Some(n) = lower
        .strip_prefix('f')
        .and_then(|s| s.parse::<usize>().ok())
        && (1..=12).contains(&n)
    {
        return Some(F_KEYCODES[n - 1]);
    }
    Some(match lower {
        "return" | "enter" => 36,
        "tab" => 48,
        " " | "space" => 49,
        "backspace" | "delete" => 51,
        "escape" | "esc" => 53,
        "home" => 115,
        "pageup" => 116,
        "forwarddelete" => 117,
        "end" => 119,
        "pagedown" => 121,
        "left" | "arrowleft" => 123,
        "right" | "arrowright" => 124,
        "down" | "arrowdown" => 125,
        "up" | "arrowup" => 126,
        _ => return None,
    })
}

fn key_char(lower: &str) -> Option<char> {
    Some(match lower {
        "equal" => '=',
        "minus" => '-',
        "bracketright" => ']',
        "bracketleft" => '[',
        "quote" => '\'',
        "semicolon" => ';',
        "backslash" => '\\',
        "comma" => ',',
        "slash" => '/',
        "period" => '.',
        "backquote" | "grave" => '`',
        other => {
            let mut it = other.chars();
            return it.next().filter(|_| it.next().is_none());
        }
    })
}

pub(crate) fn ansi_char_to_keycode(ch: char) -> Option<u16> {
    let b = ch.is_ascii().then(|| ch.to_ascii_lowercase() as u8)?;
    (b != 0)
        .then(|| ANSI_BY_KEYCODE.iter().position(|&k| k == b))
        .flatten()
        .map(|idx| idx as u16)
}

pub(crate) fn resolve_keycode_with_layout<F: FnOnce(char) -> Option<u16>>(
    key: &str,
    lookup: F,
) -> Option<u16> {
    let lower = key.to_ascii_lowercase();
    if let Some(code) = special_key(&lower) {
        return Some(code);
    }
    let ch = key_char(&lower)?;
    lookup(ch).or_else(|| ansi_char_to_keycode(ch))
}

fn layout_ptr(source: &Cf) -> Option<*const c_void> {
    // SAFETY: `source` is a live `TISInputSourceRef` on the main thread; `CFDataRef` is borrowed.
    let raw =
        unsafe { TISGetInputSourceProperty(source.as_ptr(), kTISPropertyUnicodeKeyLayoutData) };
    if raw.is_null()
        || unsafe { CFGetTypeID(raw) != CFDataGetTypeID() }
        || unsafe { CFDataGetLength(raw) } <= 0
    {
        return None;
    }
    let ptr = unsafe { CFDataGetBytePtr(raw) };
    (!ptr.is_null()).then_some(ptr.cast::<c_void>())
}

fn translate_char(layout: *const c_void, keycode: u16, mods: u32, kbd: u32) -> Option<char> {
    let (mut dead, mut len, mut buf) = (0_u32, 0_usize, [0_u16; 4]);
    // SAFETY: `layout` points to valid `UCKeyboardLayout` kept alive by the caller's `Cf`.
    let st = unsafe {
        UCKeyTranslate(
            layout,
            keycode,
            K_UC_KEY_ACTION_DISPLAY,
            mods,
            kbd,
            K_UC_KEY_TRANSLATE_NO_DEAD_KEYS_MASK,
            &mut dead,
            buf.len(),
            &mut len,
            buf.as_mut_ptr(),
        )
    };
    if st != 0 || len == 0 || len > buf.len() {
        return None;
    }
    let s = String::from_utf16(&buf[..len]).ok()?;
    let mut it = s.chars();
    it.next().filter(|_| it.next().is_none())
}

fn scan_source_on_main(source_raw: CFTypeRef, kbd: u32) -> Vec<(char, u16)> {
    let Some(source) = Cf::owned(source_raw) else {
        return Vec::new();
    };
    let Some(ptr) = layout_ptr(&source) else {
        return Vec::new();
    };
    let mut entries = Vec::with_capacity(96);
    for mods in [0_u32, UC_SHIFT_MODIFIER_STATE] {
        for keycode in 0..=MAX_CHAR_KEYCODE {
            if !matches!(keycode, 36 | 48 | 49)
                && let Some(ch) = translate_char(ptr, keycode, mods, kbd)
            {
                entries.push((ch, keycode));
            }
        }
    }
    entries
}

fn capture_table_on_main_thread() -> Option<KeyboardLayoutTable> {
    if !is_main_thread() {
        return None;
    }
    // SAFETY: Caller verified `pthread_main_np() != 0`; Carbon TIS APIs run strictly on main thread.
    let kbd = u32::from(unsafe { LMGetKbdType() });
    let active = scan_source_on_main(unsafe { TISCopyCurrentKeyboardLayoutInputSource() }, kbd);
    let ascii_fallback = scan_source_on_main(
        unsafe { TISCopyCurrentASCIICapableKeyboardLayoutInputSource() },
        kbd,
    );
    if active.is_empty() && ascii_fallback.is_empty() {
        None
    } else {
        Some(KeyboardLayoutTable {
            active,
            ascii_fallback,
        })
    }
}

/// Refreshes the cached macOS keyboard layout table. Strict no-op returning `false` off the main
/// thread so HIToolbox main-queue assertions can never be violated.
pub fn refresh_keyboard_layout_cache() -> bool {
    let Some(table) = capture_table_on_main_thread() else {
        return false;
    };
    let mut guard = layout_cache()
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *guard = Some(table);
    true
}

unsafe extern "C" fn on_keyboard_layout_changed(
    _center: CFNotificationCenterRef,
    _observer: *mut c_void,
    _name: CFTypeRef,
    _object: *const c_void,
    _user_info: CFTypeRef,
) {
    let _ = refresh_keyboard_layout_cache();
}

/// Populates the keyboard layout cache on the main thread and subscribes to
/// `kTISNotifySelectedKeyboardInputSourceChanged` on the main run loop so layout switches update
/// the cache without ever calling Carbon APIs from worker threads.
pub fn install_keyboard_layout_observer() -> bool {
    if !is_main_thread() {
        return false;
    }
    let refreshed = refresh_keyboard_layout_cache();
    if OBSERVER_INSTALLED.load(Ordering::Acquire) {
        return refreshed;
    }
    // SAFETY: Runs strictly on the macOS main thread; observer pointer is a process-lifetime static.
    unsafe {
        let center = CFNotificationCenterGetDistributedCenter();
        let name = kTISNotifySelectedKeyboardInputSourceChanged;
        if !center.is_null()
            && !name.is_null()
            && OBSERVER_INSTALLED
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
        {
            CFNotificationCenterAddObserver(
                center,
                std::ptr::from_ref(&OBSERVER_INSTALLED).cast::<c_void>(),
                on_keyboard_layout_changed,
                name,
                std::ptr::null(),
                CF_NOTIFICATION_SUSPENSION_BEHAVIOR_DELIVER_IMMEDIATELY,
            );
        }
    }
    refreshed
}

fn lookup_in_cache(cache: &RwLock<Option<KeyboardLayoutTable>>, target: char) -> Option<u16> {
    cache
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
        .and_then(|table| table.lookup(target))
}

pub(crate) fn current_layout_keycode_for_char(target: char) -> Option<u16> {
    if is_main_thread() && !OBSERVER_INSTALLED.load(Ordering::Acquire) {
        let _ = refresh_keyboard_layout_cache();
    }
    lookup_in_cache(layout_cache(), target)
}

/// Resolves a key name using the main-thread-cached Carbon keyboard layout (`TIS` +
/// `UCKeyTranslate`) and its ASCII-capable fallback, falling back to US ANSI if unavailable.
pub fn key_name_to_keycode(key: &str) -> Option<u16> {
    resolve_keycode_with_layout(key, current_layout_keycode_for_char)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn chunk_utf16_surrogate_safe_preserves_emoji_and_cjk_at_boundary_20() {
        assert!(chunk_utf16_surrogate_safe("", 20).is_empty());
        for sample in [
            format!("{}🚀tail", "a".repeat(19)),
            format!("{}𠀀🎉世界", "漢".repeat(19)),
            "😀".repeat(11),
        ] {
            let chunks = chunk_utf16_surrogate_safe(&sample, 20);
            assert!(chunks.len() == 2 && chunks[0].len() <= 20);
            for c in &chunks {
                assert!(!(0xD800..=0xDBFF).contains(c.last().unwrap()));
                assert!(!(0xDC00..=0xDFFF).contains(c.first().unwrap()));
                assert!(String::from_utf16(c).is_ok());
            }
            let rt: String = chunks
                .iter()
                .map(|c| String::from_utf16(c).unwrap())
                .collect();
            assert_eq!(rt, sample);
        }
    }

    #[test]
    fn dynamic_layout_cyrillic_ascii_fallback_and_worker_thread_cache_safety() {
        let r = |k, f: fn(char) -> Option<u16>| resolve_keycode_with_layout(k, f);
        let dvorak: fn(char) -> Option<u16> =
            |c| (c == 'v').then_some(47).or((c == 'c').then_some(34));
        let azerty: fn(char) -> Option<u16> = |c| match c {
            'a' => Some(12),
            'q' => Some(0),
            'm' => Some(41),
            _ => None,
        };
        let qwertz: fn(char) -> Option<u16> =
            |c| (c == 'y').then_some(6).or((c == 'z').then_some(16));
        let colemak: fn(char) -> Option<u16> =
            |c| (c == 'f').then_some(14).or((c == 'p').then_some(15));
        assert_eq!(
            (r("v", dvorak), r("V", dvorak), r("c", dvorak)),
            (Some(47), Some(47), Some(34))
        );
        assert_eq!(
            (r("a", azerty), r("q", azerty), r("m", azerty)),
            (Some(12), Some(0), Some(41))
        );
        assert_eq!((r("y", qwertz), r("z", qwertz)), (Some(6), Some(16)));
        assert_eq!((r("f", colemak), r("p", colemak)), (Some(14), Some(15)));
        assert_eq!(
            (
                r("Return", |_| Some(999)),
                r("F12", |_| Some(999)),
                r("ArrowLeft", |_| Some(999))
            ),
            (Some(36), Some(111), Some(123))
        );
        assert_eq!(
            (
                r("v", |_| None),
                r("period", |_| None),
                r("grave", |_| None),
                r("bad_xyz", |_| None)
            ),
            (Some(9), Some(47), Some(50), None)
        );

        // Cyrillic active layout misses Latin 'v' and resolves via ASCII-capable fallback (Dvorak 47), not US ANSI (9).
        let cyrillic_plus_dvorak = KeyboardLayoutTable {
            active: vec![('м', 9), ('ф', 0)],
            ascii_fallback: vec![('v', 47), ('c', 34)],
        };
        assert_eq!(cyrillic_plus_dvorak.lookup('м'), Some(9));
        assert_eq!(cyrillic_plus_dvorak.lookup('v'), Some(47));
        assert_eq!(cyrillic_plus_dvorak.lookup('V'), Some(47));

        // Worker thread NEVER invokes Carbon TIS* (refresh/install return false) and safely reads cached table or falls back to ANSI.
        let local_cache = Arc::new(RwLock::new(Some(cyrillic_plus_dvorak)));
        let empty_cache = Arc::new(RwLock::new(None));
        let (worker_refresh, worker_install, cached_v, cached_c, empty_v, live_v) =
            std::thread::spawn(move || {
                assert!(!is_main_thread());
                (
                    refresh_keyboard_layout_cache(),
                    install_keyboard_layout_observer(),
                    resolve_keycode_with_layout("v", |ch| lookup_in_cache(&local_cache, ch)),
                    resolve_keycode_with_layout("c", |ch| lookup_in_cache(&local_cache, ch)),
                    resolve_keycode_with_layout("v", |ch| lookup_in_cache(&empty_cache, ch)),
                    key_name_to_keycode("v"),
                )
            })
            .join()
            .unwrap();
        assert_eq!(
            (worker_refresh, worker_install, cached_v, cached_c, empty_v),
            (false, false, Some(47), Some(34), Some(9))
        );
        assert!(live_v.is_some());
    }
}
