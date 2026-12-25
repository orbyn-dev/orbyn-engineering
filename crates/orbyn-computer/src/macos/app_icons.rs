//! Fast, thread-safe, bounded 64x64 macOS application icon extraction with an in-memory cache.

use std::collections::HashMap;
use std::ffi::c_void;
use std::io::Cursor;
use std::sync::{Mutex, OnceLock};

use image::{ImageFormat, RgbaImage};
use objc2::encode::{Encoding, RefEncode};
use objc2::msg_send;
use objc2::runtime::AnyObject;
use objc2_app_kit::NSRunningApplication;

use super::cf::{CGPoint, CGRect, CGSize, Cf};
use crate::normalize::MAX_ICON_DIMENSION;

pub(super) const MAX_ICON_CACHE_ENTRIES: usize = 256;
const K_CG_IMAGE_ALPHA_PREMULTIPLIED_LAST: u32 = 1;
const K_CG_BITMAP_BYTE_ORDER_32_BIG: u32 = 4 << 12;
const K_CG_INTERPOLATION_HIGH: i32 = 3;

#[repr(C)]
struct CGImage {
    _private: [u8; 0],
}

// SAFETY: Apple's `CGImageRef` is `const struct CGImage *` with Objective-C encoding `^{CGImage=}`.
unsafe impl RefEncode for CGImage {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("CGImage", &[]));
}

type CGImageRef = *const CGImage;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGImageGetWidth(image: CGImageRef) -> usize;
    fn CGImageGetHeight(image: CGImageRef) -> usize;
    fn CGColorSpaceCreateDeviceRGB() -> *const c_void;
    fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits_per_component: usize,
        bytes_per_row: usize,
        space: *const c_void,
        bitmap_info: u32,
    ) -> *mut c_void;
    fn CGContextSetInterpolationQuality(context: *mut c_void, quality: i32);
    fn CGContextDrawImage(context: *mut c_void, rect: CGRect, image: CGImageRef);
    #[cfg(test)]
    fn CGBitmapContextCreateImage(context: *mut c_void) -> CGImageRef;
}

#[derive(Default)]
struct IconCache {
    entries: HashMap<String, Option<Vec<u8>>>,
}

impl IconCache {
    fn get(&self, key: &str) -> Option<Option<Vec<u8>>> {
        self.entries.get(key).cloned()
    }

    fn insert(&mut self, key: String, value: Option<Vec<u8>>) {
        if !self.entries.contains_key(&key) && self.entries.len() >= MAX_ICON_CACHE_ENTRIES {
            self.entries.clear();
        }
        self.entries.insert(key, value);
    }
}

static ICON_CACHE: OnceLock<Mutex<IconCache>> = OnceLock::new();

fn global_icon_cache() -> &'static Mutex<IconCache> {
    ICON_CACHE.get_or_init(|| Mutex::new(IconCache::default()))
}

pub(super) fn icon_cache_key(bundle_id: Option<&str>, pid: u32, name: &str) -> String {
    match bundle_id.filter(|b| !b.is_empty()) {
        Some(bundle) => bundle.to_string(),
        None => format!("pid:{pid}:{name}"),
    }
}

/// Returns a bounded `<= 64x64` PNG icon for `app`, backed by a bounded in-memory cache.
/// Safe to invoke from background (`spawn_blocking`) threads inside an autorelease pool.
pub(super) fn cached_app_icon_png(cache_key: &str, app: &NSRunningApplication) -> Option<Vec<u8>> {
    if let Some(hit) = global_icon_cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(cache_key)
    {
        return hit;
    }
    let extracted = extract_app_icon_png(app);
    global_icon_cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(cache_key.to_string(), extracted.clone());
    extracted
}

fn extract_app_icon_png(app: &NSRunningApplication) -> Option<Vec<u8>> {
    let icon = app.icon()?;
    let dim = f64::from(MAX_ICON_DIMENSION);
    let mut proposed = CGRect {
        origin: CGPoint { x: 0.0, y: 0.0 },
        size: CGSize {
            width: dim,
            height: dim,
        },
    };
    let nil: *const AnyObject = std::ptr::null();
    // SAFETY: `-CGImageForProposedRect:context:hints:` returns a non-retained `CGImageRef` valid
    // for the enclosing autorelease pool (or null); the caller must not release it.
    let cg_image: CGImageRef = unsafe {
        msg_send![&*icon, CGImageForProposedRect: &mut proposed, context: nil, hints: nil]
    };
    (!cg_image.is_null())
        .then(|| render_cg_image_to_bounded_png(cg_image))
        .flatten()
}

fn bounded_icon_dimensions(src_w: usize, src_h: usize) -> Option<(u32, u32)> {
    if src_w == 0 || src_h == 0 {
        return None;
    }
    let max_dim = MAX_ICON_DIMENSION as usize;
    if src_w <= max_dim && src_h <= max_dim {
        return Some((u32::try_from(src_w).ok()?, u32::try_from(src_h).ok()?));
    }
    let scale = (max_dim as f64 / src_w as f64).min(max_dim as f64 / src_h as f64);
    let clamp = |v: usize| ((v as f64 * scale).round() as u32).clamp(1, MAX_ICON_DIMENSION);
    Some((clamp(src_w), clamp(src_h)))
}

fn unpremultiply_rgba(pixels: &mut [u8]) {
    for px in pixels.as_chunks_mut::<4>().0 {
        let a = px[3];
        if a == 0 {
            px[..3].fill(0);
        } else if a < 255 {
            let (a16, half) = (u16::from(a), u16::from(a) / 2);
            for ch in &mut px[..3] {
                *ch = ((u16::from(*ch) * 255 + half) / a16).min(255) as u8;
            }
        }
    }
}

fn render_cg_image_to_bounded_png(cg_image: CGImageRef) -> Option<Vec<u8>> {
    // SAFETY: `cg_image` is non-null and valid for the duration of this call.
    let (src_w, src_h) = unsafe { (CGImageGetWidth(cg_image), CGImageGetHeight(cg_image)) };
    let (dst_w, dst_h) = bounded_icon_dimensions(src_w, src_h)?;
    let bytes_per_row = (dst_w as usize).checked_mul(4)?;
    let mut pixels = vec![0_u8; bytes_per_row.checked_mul(dst_h as usize)?];
    {
        // SAFETY: `CGColorSpaceCreateDeviceRGB` returns a +1 CF-compatible CGColorSpace or null.
        let color_space = Cf::owned(unsafe { CGColorSpaceCreateDeviceRGB() })?;
        // SAFETY: `pixels` stays uniquely owned until `ctx` drops at block end; stride matches len.
        let ctx = Cf::owned(unsafe {
            CGBitmapContextCreate(
                pixels.as_mut_ptr().cast(),
                dst_w as usize,
                dst_h as usize,
                8,
                bytes_per_row,
                color_space.as_ptr(),
                K_CG_IMAGE_ALPHA_PREMULTIPLIED_LAST | K_CG_BITMAP_BYTE_ORDER_32_BIG,
            )
            .cast_const()
        })?;
        let rect = CGRect {
            origin: CGPoint { x: 0.0, y: 0.0 },
            size: CGSize {
                width: f64::from(dst_w),
                height: f64::from(dst_h),
            },
        };
        // SAFETY: `ctx` is a live `CGBitmapContext` backed by `pixels` and `cg_image` is live.
        unsafe {
            let raw_ctx = ctx.as_ptr().cast_mut();
            CGContextSetInterpolationQuality(raw_ctx, K_CG_INTERPOLATION_HIGH);
            CGContextDrawImage(raw_ctx, rect, cg_image);
        }
    }
    unpremultiply_rgba(&mut pixels);
    let rgba = RgbaImage::from_raw(dst_w, dst_h, pixels)?;
    let mut out = Cursor::new(Vec::new());
    rgba.write_to(&mut out, ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_cache_enforces_entry_cap_and_caches_none_entries() {
        let mut cache = IconCache::default();
        for idx in 0..MAX_ICON_CACHE_ENTRIES {
            let val = (idx % 2 == 0).then(|| vec![idx as u8]);
            cache.insert(format!("com.example.app.{idx}"), val);
        }
        assert_eq!(cache.entries.len(), MAX_ICON_CACHE_ENTRIES);
        assert_eq!(cache.get("com.example.app.0"), Some(Some(vec![0])));
        assert_eq!(cache.get("com.example.app.1"), Some(None));
        assert_eq!(cache.get("com.example.missing"), None);

        cache.insert("com.example.app.0".to_string(), Some(vec![99]));
        assert_eq!(cache.entries.len(), MAX_ICON_CACHE_ENTRIES);
        cache.insert("com.example.overflow".to_string(), Some(vec![7]));
        assert_eq!(cache.entries.len(), 1);
        assert_eq!(cache.get("com.example.overflow"), Some(Some(vec![7])));
        assert_eq!(cache.get("com.example.app.0"), None);
    }

    #[test]
    fn bounded_icon_dimensions_and_cg_image_render_preserve_aspect_and_channels() {
        assert_eq!(bounded_icon_dimensions(1024, 1024), Some((64, 64)));
        assert_eq!(bounded_icon_dimensions(256, 128), Some((64, 32)));
        assert_eq!(bounded_icon_dimensions(32, 48), Some((32, 48)));
        assert_eq!(bounded_icon_dimensions(0, 64), None);

        let (w, h) = (128_usize, 64_usize);
        let mut src = vec![0_u8; w * h * 4];
        for (y, row) in src.chunks_exact_mut(w * 4).enumerate() {
            let px = if y < h / 2 {
                [255, 0, 0, 255]
            } else {
                [0, 128, 0, 128] // Premultiplied 50% green -> unpremultiplies to [0, 255, 0, 128].
            };
            for slot in row.as_chunks_mut::<4>().0 {
                *slot = px;
            }
        }
        let color_space = Cf::owned(unsafe { CGColorSpaceCreateDeviceRGB() }).unwrap();
        let ctx = Cf::owned(unsafe {
            CGBitmapContextCreate(
                src.as_mut_ptr().cast(),
                w,
                h,
                8,
                w * 4,
                color_space.as_ptr(),
                K_CG_IMAGE_ALPHA_PREMULTIPLIED_LAST | K_CG_BITMAP_BYTE_ORDER_32_BIG,
            )
            .cast_const()
        })
        .unwrap();
        let cg_image =
            Cf::owned(unsafe { CGBitmapContextCreateImage(ctx.as_ptr().cast_mut()).cast() })
                .unwrap();
        let png = render_cg_image_to_bounded_png(cg_image.as_ptr().cast()).unwrap();

        let decoded = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!(decoded.dimensions(), (64, 32));
        assert_eq!(decoded.get_pixel(32, 4).0, [255, 0, 0, 255]);
        let bottom = decoded.get_pixel(32, 28).0;
        assert!(bottom[0] == 0 && bottom[1] >= 250 && bottom[2] == 0);
        assert!((126..=130).contains(&bottom[3]));
    }
}
