//! Platform-neutral Point & Chat selection overlay geometry, window hit-testing, backing-pixel
//! crop math, bounded cancel-wait, and diagnostic classification. Native macOS UI lives in `macos.rs`.

#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

mod compositor;
mod keyboard;
#[cfg(target_os = "macos")]
pub(crate) mod macos;
#[cfg(target_os = "macos")]
pub(crate) mod macos_windows;
pub(crate) mod region;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

pub const MIN_MARQUEE_DRAG_PT: f64 = 8.0;
pub const MIN_WINDOW_DIM_PT: f64 = 48.0;
pub const MIN_WINDOW_ALPHA: f64 = 0.05;
pub const MAX_CAPTURE_EDGE_PX: u32 = 16_384;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
    pub fn is_valid(self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
            && self.width > 0.0
            && self.height > 0.0
    }
    pub fn right(self) -> f64 {
        self.x + self.width
    }
    pub fn bottom(self) -> f64 {
        self.y + self.height
    }
    pub fn contains(self, p: Point) -> bool {
        self.is_valid()
            && p.is_finite()
            && p.x >= self.x
            && p.x <= self.right()
            && p.y >= self.y
            && p.y <= self.bottom()
    }
    pub fn intersection_area(self, other: Rect) -> f64 {
        if !self.is_valid() || !other.is_valid() {
            return 0.0;
        }
        let w = self.right().min(other.right()) - self.x.max(other.x);
        let h = self.bottom().min(other.bottom()) - self.y.max(other.y);
        if w > 0.0 && h > 0.0 { w * h } else { 0.0 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl PixelRect {
    pub const fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

/// On-screen window metadata in front-to-back Quartz z-order (`CGWindowListCopyWindowInfo`).
#[derive(Debug, Clone, PartialEq)]
pub struct WindowCandidate {
    pub window_id: u32,
    pub owner_pid: i32,
    pub layer: i32,
    pub app_id: String,
    pub app_name: String,
    pub title: String,
    pub bounds: Rect,
    pub alpha: f64,
    pub dock_surface: bool,
}

/// Final outcome produced by the interactive Point & Chat selection overlay.
#[derive(Debug, Clone, PartialEq)]
pub enum SelectionOutcome {
    Region {
        display_x: f64,
        display_y: f64,
        width: f64,
        height: f64,
        monitor_scale: f64,
        pinned: Vec<WindowCandidate>,
    },
    Window(WindowCandidate, bool),
    Element {
        toggle: bool,
        window: WindowCandidate,
        point: Point,
        rect: Rect,
    },
    Excluded {
        app_name: String,
    },
    UnverifiedRegion,
    Cancelled,
}

/// Waits for a `SelectionOutcome` on `rx` while polling `stop` so cancellation can never hang.
pub fn recv_outcome_with_stop(
    rx: &Receiver<SelectionOutcome>,
    stop: &AtomicBool,
    poll: Duration,
    mut on_stop: impl FnMut(),
) -> SelectionOutcome {
    loop {
        if stop.load(Ordering::SeqCst) {
            on_stop();
            return SelectionOutcome::Cancelled;
        }
        match rx.recv_timeout(poll) {
            Ok(outcome) => return outcome,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return SelectionOutcome::Cancelled,
        }
    }
}

/// A marquee needs both edges to reach the threshold. A missing marquee alone does not imply a click.
pub fn normalize_marquee(start: Point, current: Point) -> Option<Rect> {
    if !start.is_finite() || !current.is_finite() {
        return None;
    }
    let (w, h) = ((current.x - start.x).abs(), (current.y - start.y).abs());
    (w >= MIN_MARQUEE_DRAG_PT && h >= MIN_MARQUEE_DRAG_PT)
        .then(|| Rect::new(start.x.min(current.x), start.y.min(current.y), w, h))
}

mod safety;
pub use safety::{pick_hovered_window, protected_overlap};

pub fn appkit_point_to_cg(p: Point, primary_h: f64) -> Point {
    Point::new(p.x, primary_h - p.y)
}

pub fn cg_rect_to_view_local(cg: Rect, screen_appkit: Rect, primary_h: f64) -> Rect {
    let ay = primary_h - (cg.y + cg.height);
    Rect::new(
        cg.x - screen_appkit.x,
        ay - screen_appkit.y,
        cg.width,
        cg.height,
    )
}

pub fn view_local_rect_to_cg(view: Rect, screen_appkit: Rect, primary_h: f64) -> Rect {
    let top = screen_appkit.y + view.y + view.height;
    Rect::new(
        screen_appkit.x + view.x,
        primary_h - top,
        view.width,
        view.height,
    )
}

/// Picks the display index matching `region_cg` (center containment first, then largest overlap).
pub fn select_display_for_region(region_cg: Rect, displays: &[Rect]) -> Option<usize> {
    if !region_cg.is_valid() || displays.is_empty() {
        return None;
    }
    let center = Point::new(
        region_cg.x + region_cg.width * 0.5,
        region_cg.y + region_cg.height * 0.5,
    );
    if let Some(idx) = displays.iter().position(|f| f.contains(center)) {
        return Some(idx);
    }
    displays
        .iter()
        .enumerate()
        .filter_map(|(i, f)| {
            let a = f.intersection_area(region_cg);
            (a > 0.0).then_some((i, a))
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

fn positive_scale(scale: f64) -> f64 {
    if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    }
}

/// Computes crisp Retina backing-pixel dimensions from point size + SCK/monitor scale.
pub fn backing_pixel_dimensions(
    w_pt: f64,
    h_pt: f64,
    sck_scale: f64,
    mon_scale: f64,
) -> Option<(u32, u32)> {
    if !w_pt.is_finite() || !h_pt.is_finite() || w_pt < 1.0 || h_pt < 1.0 {
        return None;
    }
    let scale = if sck_scale.is_finite() && sck_scale > 0.0 {
        sck_scale
    } else {
        positive_scale(mon_scale)
    };
    let cap = f64::from(MAX_CAPTURE_EDGE_PX);
    Some((
        (w_pt * scale).round().clamp(1.0, cap) as u32,
        (h_pt * scale).round().clamp(1.0, cap) as u32,
    ))
}

/// Converts a global Quartz region into clamped backing-pixel coordinates inside a captured display.
pub fn region_to_backing_pixel_rect(
    region_cg: Rect,
    display_cg: Rect,
    img_w: u32,
    img_h: u32,
) -> Option<PixelRect> {
    if !region_cg.is_valid() || !display_cg.is_valid() || img_w == 0 || img_h == 0 {
        return None;
    }
    let sx = f64::from(img_w) / display_cg.width;
    let sy = f64::from(img_h) / display_cg.height;
    let (lx, ly) = (region_cg.x - display_cg.x, region_cg.y - display_cg.y);
    let (mw, mh) = (f64::from(img_w), f64::from(img_h));
    let x0 = (lx * sx).floor().clamp(0.0, mw) as u32;
    let y0 = (ly * sy).floor().clamp(0.0, mh) as u32;
    let x1 = ((lx + region_cg.width) * sx).ceil().clamp(0.0, mw) as u32;
    let y1 = ((ly + region_cg.height) * sy).ceil().clamp(0.0, mh) as u32;
    let (w, h) = (x1.saturating_sub(x0), y1.saturating_sub(y0));
    (w > 0 && h > 0).then_some(PixelRect::new(x0, y0, w, h))
}

/// Crops a tightly packed RGBA8 buffer (`src_w * src_h * 4`) to `crop`.
pub fn crop_rgba(rgba: &[u8], src_w: u32, src_h: u32, crop: PixelRect) -> Option<Vec<u8>> {
    if crop.width == 0
        || crop.height == 0
        || crop.x.checked_add(crop.width)? > src_w
        || crop.y.checked_add(crop.height)? > src_h
    {
        return None;
    }
    let src_stride = usize::try_from(src_w).ok()?.checked_mul(4)?;
    if rgba.len() < src_stride.checked_mul(usize::try_from(src_h).ok()?)? {
        return None;
    }
    let dst_stride = usize::try_from(crop.width).ok()?.checked_mul(4)?;
    let dst_h = usize::try_from(crop.height).ok()?;
    let x_off = usize::try_from(crop.x).ok()?.checked_mul(4)?;
    let y_base = usize::try_from(crop.y).ok()?;
    let mut out = Vec::with_capacity(dst_stride.checked_mul(dst_h)?);
    for row in 0..dst_h {
        let start = (y_base + row) * src_stride + x_off;
        out.extend_from_slice(&rgba[start..start + dst_stride]);
    }
    Some(out)
}

pub fn format_dimensions_badge(w_pt: f64, h_pt: f64, scale: f64) -> String {
    let s = positive_scale(scale);
    let (w, h) = (
        (w_pt.max(0.0) * s).round() as u32,
        (h_pt.max(0.0) * s).round() as u32,
    );
    format!("{w} × {h}")
}

pub fn format_hover_pill(app_name: Option<&str>) -> String {
    match app_name.map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => {
            format!("{n} · Click for Window · ⌥ Element · ⌘ Toggle · Drag for Area · Esc")
        }
        None => "Window · Hold ⌥ for Element · Drag for Area · Esc to cancel".to_owned(),
    }
}

/// Classifies a ScreenCaptureKit failure into `(is_permission_error, diagnostic_message)`.
pub fn diagnose_capture_error(
    stage: &str,
    err: &str,
    granted: bool,
    ad_hoc: bool,
) -> (bool, String) {
    let lower = err.to_ascii_lowercase();
    let is_tcc = !granted
        || [
            "3801",
            "declined",
            "not authorized",
            "permission",
            "tcc",
            "screen recording",
        ]
        .iter()
        .any(|k| lower.contains(k));
    if is_tcc {
        let msg = if ad_hoc {
            format!(
                "Screen Recording permission is missing or invalidated by an ad-hoc build signature \
                 (toggle Orbyn off/on in System Settings > Privacy & Security > Screen Recording and relaunch). [{stage}: {err}]"
            )
        } else {
            format!(
                "Screen Recording permission is required in System Settings > Privacy & Security > Screen Recording. [{stage}: {err}]"
            )
        };
        return (true, msg);
    }
    let note = if ad_hoc { " (ad-hoc signed build)" } else { "" };
    (false, format!("{stage} failed: {err}{note}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn pt(x: f64, y: f64) -> Point {
        Point::new(x, y)
    }
    const fn r(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect::new(x, y, w, h)
    }
    const fn pr(x: u32, y: u32, w: u32, h: u32) -> PixelRect {
        PixelRect::new(x, y, w, h)
    }
    fn win(id: u32, pid: i32, layer: i32, app: &str, name: &str, b: Rect) -> WindowCandidate {
        WindowCandidate {
            window_id: id,
            owner_pid: pid,
            layer,
            app_id: app.into(),
            app_name: name.into(),
            title: name.into(),
            bounds: b,
            alpha: 1.0,
            dock_surface: false,
        }
    }

    #[test]
    fn normalize_marquee_and_pick_only_an_unobstructed_window() {
        let p = pt(100.0, 200.0);
        assert_eq!(normalize_marquee(p, p), None);
        assert_eq!(normalize_marquee(p, pt(107.9, 207.9)), None);
        assert_eq!(normalize_marquee(p, pt(150.0, 204.0)), None);
        assert_eq!(normalize_marquee(p, pt(f64::NAN, 220.0)), None);
        assert_eq!(
            normalize_marquee(p, pt(108.0, 208.0)),
            Some(r(100.0, 200.0, 8.0, 8.0))
        );
        let want = Some(r(-500.0, -300.0, 240.0, 160.0));
        for (a, b) in [
            (pt(-500.0, -300.0), pt(-260.0, -140.0)),
            (pt(-260.0, -140.0), pt(-500.0, -300.0)),
            (pt(-260.0, -300.0), pt(-500.0, -140.0)),
            (pt(-500.0, -140.0), pt(-260.0, -300.0)),
        ] {
            assert_eq!(normalize_marquee(a, b), want);
        }

        let (self_pid, full) = (4242, r(0.0, 0.0, 1440.0, 900.0));
        let (box600, safari_r) = (r(50.0, 50.0, 600.0, 500.0), r(50.0, 50.0, 800.0, 600.0));
        let mut ghost = win(5, 200, 0, "com.example.ghost", "Ghost", full);
        ghost.alpha = 0.0;
        let list = vec![
            ghost,
            win(6, 300, 0, "com.1password.1password", "1Password", box600),
            win(7, 301, 0, "com.example.secret", "SecretVault", box600),
            win(8, 400, 0, "com.apple.Safari", "Safari", safari_r),
            win(9, 401, 0, "com.apple.Notes", "Notes", full),
        ];
        let excl = vec!["com.example.secret".to_owned()];
        let pick = |x, y| pick_hovered_window(pt(x, y), &list, self_pid, &excl).unwrap();
        assert!(pick_hovered_window(pt(110., 110.), &list, self_pid, &excl).is_none());
        assert_eq!(pick(700., 110.).window_id, 8);
        assert_eq!(pick(1100.0, 700.0).window_id, 9);
        let bg = vec![
            win(10, 401, 0, "com.apple.Notes", "Notes", full),
            win(11, 300, 0, "com.1password.1password", "1Password", full),
        ];
        assert_eq!(
            pick_hovered_window(pt(300.0, 300.0), &bg, self_pid, &[])
                .unwrap()
                .window_id,
            10
        );
    }

    #[test]
    fn protected_popover_blocks_click_and_area_but_not_adjacent_pixels() {
        let popup = r(-30., 10., 12., 12.);
        let list = [
            win(1, 11, 7, "secret", "Popover", popup),
            win(2, 22, 0, "editor", "Editor", r(-200., 0., 500., 400.)),
        ];
        let excluded = vec!["secret".to_owned()];
        assert!(pick_hovered_window(pt(-20., 15.), &list, 99, &excluded).is_none());
        assert_eq!(
            protected_overlap(r(-19., 20., 20., 20.), &list, 99, &excluded),
            Some(SelectionOutcome::Excluded {
                app_name: "Popover".into()
            })
        );
        assert!(protected_overlap(r(-18., 20., 20., 20.), &list, 99, &excluded).is_none());
        assert!(protected_overlap(popup, &list, 11, &excluded).is_none());
        assert_eq!(
            pick_hovered_window(pt(-20., 15.), &list, 11, &excluded),
            None
        );
    }

    #[test]
    fn capture_requires_the_same_window_owner_bundle_and_frame() {
        let frame = r(-340., 20., 300., 400.);
        let w = win(10, 20, 0, "editor", "Editor", frame);
        assert!(w.matches_live(10, 20, "editor", frame));
        assert!(!w.matches_live(11, 20, "editor", frame));
        assert!(!w.matches_live(10, 21, "editor", frame));
        assert!(!w.matches_live(10, 20, "other", frame));
        assert!(!w.matches_live(10, 20, "", frame));
        assert!(!w.matches_live(10, 20, "editor", Rect { x: -339., ..frame }));
        assert!(!w.matches_live(
            10,
            20,
            "editor",
            Rect {
                width: 301.,
                ..frame
            }
        ));
    }

    #[test]
    fn multi_monitor_negative_coordinates_retina_crop_and_diagnostics() {
        let (ph, left_ak) = (900.0, r(-1920.0, -180.0, 1920.0, 1080.0));
        let cg_win = r(-1800.0, 100.0, 800.0, 600.0);
        let local = cg_rect_to_view_local(cg_win, left_ak, ph);
        assert_eq!(local, r(120.0, 380.0, 800.0, 600.0));
        assert_eq!(view_local_rect_to_cg(local, left_ak, ph), cg_win);
        let top_ak = r(0.0, 900.0, 1920.0, 1080.0);
        assert_eq!(
            view_local_rect_to_cg(r(100.0, 680.0, 400.0, 300.0), top_ak, ph),
            r(100.0, -980.0, 400.0, 300.0)
        );
        assert_eq!(appkit_point_to_cg(pt(100.0, 1880.0), ph), pt(100.0, -980.0));

        let (d0, d1) = (
            r(0.0, 0.0, 1440.0, 900.0),
            r(-1920.0, -300.0, 1920.0, 1080.0),
        );
        let reg = r(-1800.0, -200.0, 800.0, 600.0);
        assert_eq!(select_display_for_region(reg, &[d0, d1]), Some(1));
        assert_eq!(
            region_to_backing_pixel_rect(reg, d1, 3840, 2160),
            Some(pr(240, 200, 1600, 1200))
        );
        let ovh = r(-1950.0, 680.0, 100.0, 200.0);
        assert_eq!(
            region_to_backing_pixel_rect(ovh, d1, 3840, 2160),
            Some(pr(0, 1960, 140, 200))
        );
        assert_eq!(
            region_to_backing_pixel_rect(r(500.0, 500.0, 100.0, 100.0), d1, 3840, 2160),
            None
        );

        let rgba: Vec<u8> = (0..3u8)
            .flat_map(|y| (0..4u8).flat_map(move |x| [x, y, 100, 255]))
            .collect();
        let want_px = vec![
            1, 1, 100, 255, 2, 1, 100, 255, 1, 2, 100, 255, 2, 2, 100, 255,
        ];
        assert_eq!(crop_rgba(&rgba, 4, 3, pr(1, 1, 2, 2)), Some(want_px));
        assert!(crop_rgba(&rgba, 4, 3, pr(3, 0, 2, 1)).is_none());
        assert_eq!(
            backing_pixel_dimensions(1000.0, 600.0, 2.0, 1.0),
            Some((2000, 1200))
        );
        assert_eq!(
            backing_pixel_dimensions(1000.0, 600.0, 0.0, 2.0),
            Some((2000, 1200))
        );
        assert_eq!(format_dimensions_badge(480.0, 320.0, 2.0), "960 × 640");
        assert!(format_hover_pill(Some("Safari")).starts_with("Safari · Click for Window"));

        let (p1, m1) =
            diagnose_capture_error("SCShareableContent", "declined (-3801)", false, true);
        assert!(p1 && m1.contains("ad-hoc") && m1.contains("Screen Recording"));
        let (p2, m2) = diagnose_capture_error("SCScreenshotManager", "stream busy", true, false);
        assert!(!p2 && m2.contains("stream busy"));
    }

    #[test]
    fn recv_outcome_with_stop_delivers_outcomes_and_unblocks_on_cancel() {
        let (tx, rx) = std::sync::mpsc::channel();
        let stop = AtomicBool::new(false);
        let region = SelectionOutcome::Region {
            display_x: 10.0,
            display_y: 20.0,
            width: 300.0,
            height: 200.0,
            monitor_scale: 2.0,
            pinned: vec![],
        };
        tx.send(region.clone()).unwrap();
        assert_eq!(
            recv_outcome_with_stop(&rx, &stop, Duration::from_millis(5), || {}),
            region
        );
        let win = SelectionOutcome::Window(
            win(
                7,
                401,
                0,
                "com.apple.Safari",
                "Safari",
                r(0., 0., 800., 600.),
            ),
            false,
        );
        tx.send(win.clone()).unwrap();
        assert_eq!(
            recv_outcome_with_stop(&rx, &stop, Duration::from_millis(5), || {}),
            win
        );
        stop.store(true, Ordering::SeqCst);
        let mut dismissed = false;
        let out = recv_outcome_with_stop(&rx, &stop, Duration::from_millis(5), || dismissed = true);
        assert_eq!(out, SelectionOutcome::Cancelled);
        assert!(dismissed);
    }
}
