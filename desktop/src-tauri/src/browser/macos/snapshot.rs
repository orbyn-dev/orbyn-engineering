use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, mpsc};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSBitmapImageRepPropertyKey, NSImage, NSWindow,
};
use objc2_foundation::{MainThreadMarker, NSData, NSDictionary, NSError, NSNumber};
use objc2_web_kit::WKSnapshotConfiguration;

use super::super::policy::lock_unpoisoned;
use super::super::{MAX_PNG_BYTES, TIMEOUT};
use super::delegate::view;
use super::{Job, Progress, snapshot_width};

/// The web view's window backing scale, read on the main thread. No window, or a scale that is not
/// finite and positive, falls back to 1; the image size check remains the final word.
fn window_scale(webview: &tauri::webview::PlatformWebview) -> f64 {
    let pointer = webview.ns_window().cast::<NSWindow>();
    if pointer.is_null() {
        return 1.0;
    }
    // SAFETY: `ns_window` gave us the window Tauri still holds for this web view, and this runs on
    // the main thread inside `with_webview`. The pointer is only read here.
    unsafe { &*pointer }.backingScaleFactor()
}

/// Takes one image of the page on the window's own thread. The native call returns at once; its
/// completion handler answers through `answer` whenever WebKit calls it. The job's own thread waits
/// for that answer only until its limit.
pub(super) fn snapshot(
    webview: &tauri::webview::PlatformWebview,
    viewport: (u32, u32),
    generation: u64,
    job: &Job,
    answer: mpsc::Sender<Result<Vec<u8>, String>>,
) -> Result<(), String> {
    if job.stopped() {
        return Err(TIMEOUT.to_owned());
    }
    {
        let progress = lock_unpoisoned(&job.progress);
        if let Some(why) = progress.failure(generation) {
            return Err(why);
        }
    }
    let mtm =
        MainThreadMarker::new().ok_or_else(|| "The page's image could not be taken.".to_owned())?;
    // `snapshotWidth` is in points, while the image the PNG describes is in pixels: divide by the
    // window's backing scale so a Retina window does not return an image twice the viewport.
    let width = snapshot_width(viewport.0, window_scale(webview));
    let webview = unsafe { view(webview)? };
    let configuration = unsafe { WKSnapshotConfiguration::new(mtm) };
    let width = NSNumber::numberWithDouble(width);
    unsafe { configuration.setSnapshotWidth(Some(&width)) };
    let progress = job.progress.clone();
    let ended = job.ended.clone();
    let completion = RcBlock::new(move |image: *mut NSImage, error: *mut NSError| {
        let png = image_png(image, error, generation, &progress, &ended);
        let _ = answer.send(png);
    });
    // Asked once more, immediately before the call: the job may have answered while the
    // configuration was being made.
    if job.stopped() {
        return Err(TIMEOUT.to_owned());
    }
    unsafe {
        webview.takeSnapshotWithConfiguration_completionHandler(Some(&configuration), &completion);
    }
    Ok(())
}

/// What one snapshot completion means, in the plain sentences the job answers with.
fn image_png(
    image: *mut NSImage,
    error: *mut NSError,
    generation: u64,
    progress: &Mutex<Progress>,
    ended: &AtomicBool,
) -> Result<Vec<u8>, String> {
    if ended.load(Ordering::SeqCst) {
        return Err(TIMEOUT.to_owned());
    }
    {
        // The page may have moved on while the surface was being rasterised: the image is then of
        // another document than the status, and the job answers with neither.
        let progress = lock_unpoisoned(progress);
        if let Some(why) = progress.failure(generation) {
            return Err(why);
        }
    }
    if !error.is_null() {
        return Err("The page's image could not be taken.".to_owned());
    }
    if image.is_null() {
        return Err("The page's image could not be read.".to_owned());
    }
    let png = unsafe { png_of(&*image)? };
    if png.is_empty() {
        return Err("The page's image could not be read.".to_owned());
    }
    if png.len() > MAX_PNG_BYTES {
        return Err("The page's image was larger than the limit.".to_owned());
    }
    Ok(png)
}

/// The PNG bytes of a snapshot image: the image's TIFF representation is read back as a bitmap
/// representation, and that representation is encoded as PNG.
///
/// # Safety
/// `image` is the non-null image WebKit passed to the completion handler, valid for this call.
unsafe fn png_of(image: &NSImage) -> Result<Vec<u8>, String> {
    let tiff: Retained<NSData> = image
        .TIFFRepresentation()
        .ok_or_else(|| "The page's image could not be read.".to_owned())?;
    let bitmap = NSBitmapImageRep::imageRepWithData(&tiff)
        .ok_or_else(|| "The page's image could not be read.".to_owned())?;
    let properties: Retained<NSDictionary<NSBitmapImageRepPropertyKey, AnyObject>> =
        NSDictionary::new();
    let data = unsafe {
        bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &properties)
    }
    .ok_or_else(|| "The page's image could not be read.".to_owned())?;
    Ok(data.to_vec())
}
