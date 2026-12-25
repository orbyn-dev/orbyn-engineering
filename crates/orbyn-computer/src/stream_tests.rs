use super::*;

fn sample_frame(luma_value: u8) -> CapturedFrame {
    CapturedFrame {
        seq: 0,
        captured_at_ms: 1000,
        display_id: 1,
        width: 1280,
        height: 720,
        scale_factor: 1.0,
        jpeg_bytes: vec![0xFF, 0xD8, 0xFF, luma_value],
        thumb_luma: vec![luma_value; THUMB_WIDTH * THUMB_HEIGHT],
    }
}

#[test]
fn stream_config_defaults_and_sanitization() {
    let cfg = StreamConfig::default();
    assert_eq!(cfg.max_fps, 1.5);
    assert_eq!(cfg.max_width, 1280);
    assert_eq!(cfg.jpeg_quality, 80);
    assert_eq!(cfg.change_threshold, 0.015);
    assert_eq!(cfg.ring_capacity, 4);
    assert_eq!(cfg.min_interval_ms(), 667);

    let bad = StreamConfig {
        max_fps: f32::NAN,
        max_width: 0,
        jpeg_quality: 5,
        change_threshold: -1.0,
        ring_capacity: 0,
    };
    let clean = bad.sanitized();
    assert_eq!(clean.max_fps, DEFAULT_STREAM_MAX_FPS);
    assert_eq!(clean.max_width, MAX_CAPTURE_WIDTH);
    assert_eq!(clean.jpeg_quality, 20);
    assert_eq!(clean.change_threshold, 0.0);
    assert_eq!(clean.ring_capacity, 1);
}

#[test]
fn frame_gate_drops_static_frames_and_accepts_changes() {
    let mut gate = FrameGate::new(0.015);
    let a = vec![100u8; THUMB_WIDTH * THUMB_HEIGHT];
    let mut slightly_noisy = a.clone();
    slightly_noisy[0] = 102; // 2 / (576 * 255) << 0.015
    let changed = vec![120u8; THUMB_WIDTH * THUMB_HEIGHT]; // 20/255 = 0.078 >= 0.015

    assert!(gate.should_accept(&a).0);
    assert!(!gate.should_accept(&a).0);
    assert!(!gate.should_accept(&slightly_noisy).0);
    let (accepted, diff) = gate.should_accept(&changed);
    assert!(accepted);
    assert!(diff > 0.05);
    // Repeating the changed frame is now static again.
    assert!(!gate.should_accept(&changed).0);
}

#[test]
fn frame_ring_bounds_capacity_tracks_stats_and_latest_since() {
    let ring = FrameRing::new(2, 0.015);
    assert!(ring.latest().is_none());

    let f1 = ring.push_if_changed(sample_frame(10)).expect("first frame");
    assert_eq!(f1.seq, 1);
    assert!(ring.push_if_changed(sample_frame(10)).is_none());

    let f2 = ring.push_if_changed(sample_frame(80)).expect("second");
    assert_eq!(f2.seq, 2);
    let f3 = ring.push_if_changed(sample_frame(200)).expect("third");
    assert_eq!(f3.seq, 3);

    assert_eq!(ring.latest().unwrap().seq, 3);
    assert_eq!(ring.latest_since(2).unwrap().seq, 3);
    assert!(ring.latest_since(3).is_none());

    let stats = ring.stats();
    assert_eq!(stats.frames_seen, 4);
    assert_eq!(stats.frames_accepted, 3);
    assert_eq!(stats.frames_dropped_static, 1);
    assert_eq!(stats.frames_evicted, 1);
    assert_eq!(stats.latest_seq, 3);
    assert_eq!(stats.buffered, 2);

    ring.clear();
    assert!(ring.latest().is_none());
    assert_eq!(ring.stats().buffered, 0);
    // After clear, the same luma frame is accepted again.
    assert!(ring.push_if_changed(sample_frame(200)).is_some());
}

#[test]
fn push_if_changed_with_skips_builder_on_static_frames() {
    let ring = FrameRing::new(4, 0.015);
    let thumb = vec![64u8; THUMB_WIDTH * THUMB_HEIGHT];
    let mut calls = 0usize;

    let first = ring
        .push_if_changed_with(thumb.clone(), |seq, t| {
            calls += 1;
            Ok(CapturedFrame {
                seq,
                thumb_luma: t,
                ..sample_frame(64)
            })
        })
        .unwrap();
    assert!(first.is_some());
    assert_eq!(calls, 1);

    let second = ring
        .push_if_changed_with(thumb, |seq, t| {
            calls += 1;
            Ok(CapturedFrame {
                seq,
                thumb_luma: t,
                ..sample_frame(64)
            })
        })
        .unwrap();
    assert!(second.is_none());
    assert_eq!(calls, 1, "builder must not run for static frames");
}

#[test]
fn luma_thumb_matches_between_rgba_and_strided_bgra() {
    let w = 64u32;
    let h = 36u32;
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    let stride = (w as usize) * 4 + 16; // padded stride
    let mut bgra = vec![0u8; stride * (h as usize)];

    for y in 0..h as usize {
        for x in 0..w as usize {
            let r = ((x * 4) % 256) as u8;
            let g = ((y * 7) % 256) as u8;
            let b = 90u8;
            rgba.extend_from_slice(&[r, g, b, 255]);
            let off = y * stride + x * 4;
            bgra[off] = b;
            bgra[off + 1] = g;
            bgra[off + 2] = r;
            bgra[off + 3] = 255;
        }
    }

    let t_rgba = compute_luma_thumb_rgba(&rgba, w, h, (w as usize) * 4);
    let t_bgra = compute_luma_thumb_bgra(&bgra, w, h, stride);
    assert_eq!(t_rgba.len(), THUMB_WIDTH * THUMB_HEIGHT);
    assert_eq!(t_rgba, t_bgra);
}

#[test]
fn excludes_orbyn_and_protected_apps_from_stream() {
    for (bundle, name) in [
        (Some("com.orbyn.engineering"), Some("Orbyn Engineering")),
        (Some("com.kinqsradio.orbyn.engineering"), None),
        (None, Some("Orbyn Engineering")),
        (Some("com.agilebits.onepassword7"), Some("1Password")),
        (Some("com.apple.keychainaccess"), Some("Keychain Access")),
        (Some("com.apple.Passwords"), Some("Passwords")),
        (Some("com.apple.SecurityAgent"), Some("SecurityAgent")),
        (
            Some("com.apple.LocalAuthentication.UIAgent"),
            Some("LocalAuthentication"),
        ),
        (Some("com.bitwarden.desktop"), Some("Bitwarden")),
        (Some("org.keepassxc.keepassxc"), Some("KeePassXC")),
        (Some("com.dashlane.Dashlane"), Some("Dashlane")),
        (Some("com.lastpass.LastPass"), Some("LastPass")),
    ] {
        assert!(
            is_excluded_stream_app(bundle, name),
            "expected excluded: {bundle:?} / {name:?}"
        );
    }

    assert!(!is_excluded_stream_app(
        Some("com.apple.Safari"),
        Some("Safari")
    ));
    assert!(!is_excluded_stream_app(
        Some("com.microsoft.VSCode"),
        Some("Visual Studio Code")
    ));
    assert!(is_excluded_overlay_window(Some("Orbyn Computer Overlay")));
    assert!(!is_excluded_overlay_window(Some("Safari — Docs")));
    assert!(is_protected_stream_app(
        Some("com.agilebits.onepassword7"),
        Some("1Password")
    ));
    assert!(!is_protected_stream_app(
        Some("com.kinqsradio.orbyn.engineering"),
        Some("Orbyn Engineering")
    ));
}

#[test]
fn push_if_changed_with_rolls_back_on_error_without_clobbering_concurrent_clear() {
    let ring = FrameRing::new(4, 0.015);
    let thumb_a = vec![40u8; THUMB_WIDTH * THUMB_HEIGHT];
    let thumb_b = vec![200u8; THUMB_WIDTH * THUMB_HEIGHT];

    // 1. Seed frame A.
    let f1 = ring.push_if_changed(sample_frame(40)).expect("first");
    assert_eq!(f1.seq, 1);

    // 2. Encode error on B rolls back gate so retrying B succeeds with monotonic seq.
    let err = ring.push_if_changed_with(thumb_b.clone(), |_seq, _t| {
        Err(ComputerError::ImageError("boom".into()))
    });
    assert!(err.is_err());
    let retried = ring
        .push_if_changed(sample_frame(200))
        .expect("retry after rollback accepted");
    assert_eq!(retried.seq, 3);

    // 3. If a concurrent `clear()` runs while `build` fails, rollback must NOT restore old thumb.
    let ring_clone = ring.clone();
    let err2 = ring.push_if_changed_with(thumb_a.clone(), |_seq, _t| {
        ring_clone.clear();
        Err(ComputerError::ImageError("boom2".into()))
    });
    assert!(err2.is_err());
    // Because `clear()` ran, even thumb_b (previously `prev_thumb`) is accepted fresh.
    assert!(ring.push_if_changed(sample_frame(200)).is_some());
}

#[test]
fn push_if_changed_with_preserves_seq_order_under_out_of_order_completion() {
    use std::sync::{Arc, Barrier};

    let ring = FrameRing::new(4, 0.015);
    let entered_build = Arc::new(Barrier::new(2));
    let finish_seq1 = Arc::new(Barrier::new(2));

    let ring_t1 = ring.clone();
    let entered_t1 = Arc::clone(&entered_build);
    let finish_t1 = Arc::clone(&finish_seq1);
    let t1 = std::thread::spawn(move || {
        ring_t1
            .push_if_changed_with(vec![40u8; THUMB_WIDTH * THUMB_HEIGHT], |seq, t| {
                assert_eq!(seq, 1);
                entered_t1.wait();
                finish_t1.wait();
                Ok(CapturedFrame {
                    seq,
                    thumb_luma: t,
                    ..sample_frame(40)
                })
            })
            .unwrap()
    });

    // Wait until seq 1 has reserved its seq and released the mutex.
    entered_build.wait();
    let f2 = ring
        .push_if_changed(sample_frame(200))
        .expect("seq 2 accepted");
    assert_eq!(f2.seq, 2);

    // Let seq 1 complete after seq 2 is already buffered.
    finish_seq1.wait();
    let f1 = t1.join().unwrap().expect("seq 1 returned");
    assert_eq!(f1.seq, 1);

    assert_eq!(ring.latest().expect("latest").seq, 2);
    assert_eq!(ring.latest_since(1).expect("latest_since 1").seq, 2);
    assert!(ring.latest_since(2).is_none());
}

#[test]
fn push_if_changed_with_full_capacity_handles_out_of_order_pos_zero_and_middle() {
    use std::sync::{Arc, Barrier};

    // Case 1 (pos == 0 at full capacity): seq 1 completes after seq 2 and seq 3 fill cap=2.
    let ring = FrameRing::new(2, 0.015);
    let entered = Arc::new(Barrier::new(2));
    let release = Arc::new(Barrier::new(2));
    let (ring_t1, entered_t1, release_t1) =
        (ring.clone(), Arc::clone(&entered), Arc::clone(&release));
    let t1 = std::thread::spawn(move || {
        ring_t1
            .push_if_changed_with(vec![20u8; THUMB_WIDTH * THUMB_HEIGHT], |seq, t| {
                assert_eq!(seq, 1);
                entered_t1.wait();
                release_t1.wait();
                Ok(CapturedFrame {
                    seq,
                    thumb_luma: t,
                    ..sample_frame(20)
                })
            })
            .unwrap()
    });
    entered.wait();
    assert_eq!(ring.push_if_changed(sample_frame(120)).unwrap().seq, 2);
    assert_eq!(ring.push_if_changed(sample_frame(220)).unwrap().seq, 3);
    release.wait();
    assert_eq!(t1.join().unwrap().unwrap().seq, 1);
    assert_eq!(ring.latest().unwrap().seq, 3);
    assert_eq!(ring.latest_since(2).unwrap().seq, 3);
    assert_eq!(ring.stats().buffered, 2);
    assert_eq!(ring.stats().frames_evicted, 1);

    // Case 2 (pos > 0 at full capacity): seq 2 completes after seq 1 and seq 3 fill cap=2.
    let ring2 = FrameRing::new(2, 0.015);
    assert_eq!(ring2.push_if_changed(sample_frame(20)).unwrap().seq, 1);
    let entered2 = Arc::new(Barrier::new(2));
    let release2 = Arc::new(Barrier::new(2));
    let (r2_t, e2_t, rel2_t) = (ring2.clone(), Arc::clone(&entered2), Arc::clone(&release2));
    let t2 = std::thread::spawn(move || {
        r2_t.push_if_changed_with(vec![120u8; THUMB_WIDTH * THUMB_HEIGHT], |seq, t| {
            assert_eq!(seq, 2);
            e2_t.wait();
            rel2_t.wait();
            Ok(CapturedFrame {
                seq,
                thumb_luma: t,
                ..sample_frame(120)
            })
        })
        .unwrap()
    });
    entered2.wait();
    assert_eq!(ring2.push_if_changed(sample_frame(220)).unwrap().seq, 3);
    release2.wait();
    assert_eq!(t2.join().unwrap().unwrap().seq, 2);
    assert_eq!(ring2.latest().unwrap().seq, 3);
    assert_eq!(ring2.latest_since(1).unwrap().seq, 3);
    assert_eq!(ring2.stats().buffered, 2);
    assert_eq!(ring2.stats().frames_evicted, 1);
}
