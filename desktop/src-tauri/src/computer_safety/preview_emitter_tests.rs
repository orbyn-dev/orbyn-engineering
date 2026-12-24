use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::channel;

struct Cap(
    PreviewCaptureAccess,
    FrontmostAppState,
    AtomicUsize,
    AtomicUsize,
);
impl Cap {
    fn new(a: PreviewCaptureAccess, s: FrontmostAppState) -> Self {
        Self(a, s, AtomicUsize::new(0), AtomicUsize::new(0))
    }
    fn id(b: &str, n: &str) -> Self {
        let a = FrontmostApp {
            bundle_id: Some(b.into()),
            app_name: Some(n.into()),
        };
        Self::new(
            PreviewCaptureAccess::Ready,
            FrontmostAppState::Identified(a),
        )
    }
    fn cnt(&self) -> (usize, usize) {
        (self.2.load(Ordering::SeqCst), self.3.load(Ordering::SeqCst))
    }
}
impl PreviewFrameCapturer for Cap {
    fn capture_access(&self) -> PreviewCaptureAccess {
        self.2.fetch_add(1, Ordering::SeqCst);
        self.0.clone()
    }
    fn frontmost_app(&self) -> FrontmostAppState {
        self.1.clone()
    }
    fn capture_jpeg_frame(&self) -> Result<Option<CapturedPreviewFrame>, String> {
        self.3.fetch_add(1, Ordering::SeqCst);
        let jpeg = vec![0xFF, 0xD8, 0xFF, 0xD9];
        Ok(Some(CapturedPreviewFrame {
            jpeg,
            width: 192,
            height: 108,
        }))
    }
}

#[test]
fn preview_tcc_cache_unavailable_exclusions_aspect_and_lifecycle() {
    use FrontmostAppState as S;
    use PreviewCaptureAccess as A;
    let r = PREVIEW_MAIN_APP_SR_REASON;
    let acc = resolve_preview_capture_access;
    let un = A::Unavailable(Some(r.into()));
    assert_eq!(acc(true, Some((true, true)), false), un);
    assert_eq!(acc(true, Some((true, true)), true), A::Ready);
    assert_eq!(acc(true, Some((true, false)), true), A::Unavailable(None));
    assert_eq!(acc(true, None, true), A::Unavailable(None));
    let sf = FrontmostApp {
        bundle_id: Some("com.apple.Safari".into()),
        app_name: Some("Safari".into()),
    };
    let h = Cap::new(un, S::Identified(sf));
    let f = capture_single_preview_frame(&h).unwrap();
    assert!(f.awake && !f.masked && f.data_url.is_none() && h.cnt() == (1, 0));
    assert_eq!(f.unavailable_reason.as_deref(), Some(r));
    let safe = Cap::id("com.apple.Safari", "Safari");
    let live = capture_single_preview_frame(&safe).unwrap();
    assert!(live.awake && !live.masked && live.unavailable_reason.is_none());
    assert_eq!((live.width, live.height, safe.cnt()), (192, 108, (1, 1)));
    let (cache, t0, n) = (SrProbeCache::default(), Instant::now(), AtomicUsize::new(0));
    let run = |dt, v| {
        cache.get_or_probe(HELPER_SR_CACHE_TTL, t0 + Duration::from_secs(dt), || {
            n.fetch_add(1, Ordering::SeqCst);
            v
        })
    };
    assert!(run(0, true) && run(4, false) && n.load(Ordering::SeqCst) == 1);
    cache.invalidate();
    assert!(!run(4, false) && n.load(Ordering::SeqCst) == 2);
    assert!(run(10, true) && n.load(Ordering::SeqCst) == 3);
    let prot = Cap::id("com.1password.1password", "1Password");
    assert!(capture_single_preview_frame(&prot).unwrap().masked && prot.cnt() == (1, 0));
    let unk = Cap::new(A::Ready, S::Unknown);
    assert!(capture_single_preview_frame(&unk).unwrap().masked && unk.cnt() == (1, 0));
    assert!(
        capture_single_preview_frame(&Cap::new(A::Unavailable(None), S::Unsupported)).is_none()
    );
    assert!(capture_single_preview_frame(&Cap::new(A::Ready, S::Unsupported)).is_none());
    fn opt(s: &str) -> Option<&str> {
        (!s.is_empty()).then_some(s)
    }
    let ex = |t, b, n, pid| is_excluded_preview_window(opt(t), opt(b), opt(n), Some(42), Some(pid));
    assert!(!ex(
        "orbyn-engineering — main.rs",
        "com.microsoft.VSCode",
        "Code",
        99
    ));
    assert!(!ex("computer-overlay", "com.apple.Safari", "Safari", 99));
    assert!(!ex("live-pill — zsh", "com.apple.Terminal", "Terminal", 99));
    assert!(ex("Orbyn Computer Overlay", "", "", 99) && ex("Main", "", "", 42));
    assert!(ex("H", "com.orbyn.computer-use", "Orbyn Computer Use", 99));
    assert!(ex("", "com.1password.1password", "1Password", 99));
    assert_eq!(fit_preview_dimensions(1920, 1080, 192, 120), (192, 108));
    assert_eq!(fit_preview_dimensions(3440, 1440, 192, 120), (192, 80));
    assert_eq!(fit_preview_dimensions(1080, 1920, 192, 120), (68, 120));
    let emitter = PreviewEmitter::default();
    let cap = Arc::new(Cap::id("com.apple.Safari", "Safari"));
    let (tx, rx) = channel();
    let d = Duration::from_millis(15);
    let s1 = emitter.acquire_with(d, cap.clone(), move |f| {
        let _ = tx.send(f);
    });
    let s2 = emitter.acquire_with(d, cap.clone(), |_| {});
    assert_eq!((s1.awake, s1.ref_count, s2.ref_count), (true, 1, 2));
    assert!(rx.recv_timeout(Duration::from_secs(1)).unwrap().awake);
    assert_eq!(emitter.release(None).ref_count, 1);
    assert!(!emitter.release(None).awake);
    let _ = emitter.acquire_with(d, cap, |_| {});
    assert!(!emitter.force_sleep(None).awake);
}
