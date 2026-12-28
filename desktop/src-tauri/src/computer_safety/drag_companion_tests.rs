use super::helper_bundle::{
    HELPER_BINARY_REL_PATH, HELPER_INFO_PLIST_REL_PATH, HelperBundleError, is_intact_app_bundle,
    resolve_helper_bundle_path_from, resolve_helper_bundle_with_diagnostics_from,
};
use super::pane_open::{StepTransition, step_transition_action};
use super::*;
use crate::computer_safety::commands;
use crate::computer_safety::commands::helper_bundle_candidates;
use std::path::{Path, PathBuf};

#[test]
fn tall_system_settings_clamps_above_dock_and_centers_horizontally() {
    let vis = Rect2D::new(0.0, 84.0, 1728.0, 995.0);
    let f = dock_below_system_settings(Rect2D::new(504.0, 39.0, 720.0, 1072.0), 1117.0, vis);
    assert_eq!((f.x, f.y), (604.0, vis.y + DOCK_CLEARANCE_MARGIN));
    assert!(f.y >= vis.y + MARGIN && f.y + f.height <= vis.y + vis.height - MARGIN);
}

struct TempDir(PathBuf);
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write_bundle(app_dir: &Path, helper: bool) {
    let touch = |rel: &str| {
        let f = app_dir.join(rel);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(&f, b"ok").unwrap();
    };
    touch(HELPER_INFO_PLIST_REL_PATH);
    if helper {
        touch(HELPER_BINARY_REL_PATH);
    }
}

#[test]
fn settings_presence_auto_dismiss_rules() {
    use SettingsPresence as P;
    let step = |ready, mut s: (bool, u32), p, n| {
        let mut r = (s.0, s.1, false);
        for _ in 0..n {
            r = update_settings_presence(ready, s.0, s.1, p);
            s = (r.0, r.1);
        }
        r
    };
    let (c, m) = (
        SETTINGS_CLOSED_DISMISS_TICKS,
        SETTINGS_MISSING_DISMISS_TICKS,
    );
    for p in [P::Visible, P::NotRunning, P::RunningWithoutWindow] {
        assert_eq!(step(false, (false, 0), p, 1), (false, 0, false));
    }
    assert_eq!(step(true, (false, 0), P::NotRunning, 30), (false, 0, false));
    assert_eq!(step(true, (false, 0), P::Visible, 1), (true, 0, false));
    let hidden = step(true, (true, 0), P::HiddenOrOtherSpace, 30);
    assert_eq!(hidden, (true, 0, false));
    let b = step(true, (true, 0), P::NotRunning, c - 1);
    assert_eq!(b, (true, c - 1, false));
    assert_eq!(step(true, (b.0, b.1), P::Visible, 1), (true, 0, false));
    let a = step(true, (true, 0), P::RunningWithoutWindow, m - 1);
    assert_eq!(a, (true, m - 1, false));
    assert_eq!(
        step(true, (a.0, a.1), P::RunningWithoutWindow, 1),
        (true, m, true)
    );
    assert_eq!(step(true, (true, 0), P::NotRunning, c), (true, c, true));
}

#[test]
fn helper_bundle_path_validation_and_candidate_precedence() {
    let uniq = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = TempDir(std::env::temp_dir().join(format!("orbyn-h-{uniq}")));
    let p = |rel: &str| root.0.join(rel);
    let s = |path: &Path| path.to_string_lossy().into_owned();
    let (home, outer, exe) = (p("h"), p("App.app"), p("App.app/Contents/MacOS/app"));
    let staged = home
        .join("Library/Application Support/Orbyn Engineering/Computer Use")
        .join(HELPER_APP_NAME);
    let legacy = home
        .join("Library/Application Support/Orbyn")
        .join(HELPER_APP_NAME);
    let (env, exp) = (p("e").join(HELPER_APP_NAME), p("x").join(HELPER_APP_NAME));
    let custom_stage_dir = p("custom-stage");
    let custom_stage_app = custom_stage_dir.join(HELPER_APP_NAME);

    std::fs::create_dir_all(&staged).unwrap();
    assert_eq!(
        resolve_helper_bundle_path_from(None, None, None, None, Some(&home), None),
        None
    );
    assert!(helper_bundle_candidates(Some(Path::new("r")), Some(Path::new("r/b"))).is_empty());
    write_bundle(&exp, true);
    let bad = format!("{}/../x/{HELPER_APP_NAME}", p("x").display());
    assert!(!is_intact_app_bundle(Path::new(&bad), true));
    #[cfg(unix)]
    {
        let link = p("sym").join(HELPER_APP_NAME);
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&exp, &link).unwrap();
        assert_eq!(
            resolve_helper_bundle_path_from(None, Some(&s(&link)), None, None, None, None),
            None
        );
    }
    let bundled = outer
        .join("Contents/Resources/helpers")
        .join(HELPER_APP_NAME);
    for (b, h) in [
        (&env, true),
        (&custom_stage_app, true),
        (&staged, true),
        (&legacy, true),
        (&bundled, true),
        (&outer, false),
    ] {
        write_bundle(b, h);
    }
    std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
    std::fs::write(&exe, b"").unwrap();
    let pick = |x: Option<&str>, e: Option<&str>, st: Option<&str>| {
        resolve_helper_bundle_path_from(None, x, e, st, Some(&home), Some(&exe))
    };
    // Untrusted explicit paths are rejected; trusted env/stage-dir/staged/bundled locations are accepted.
    assert_eq!(pick(Some(&s(&exp)), Some(&s(&env)), None), None);
    assert_eq!(
        pick(
            Some(&s(&custom_stage_app)),
            None,
            Some(&s(&custom_stage_dir))
        ),
        Some(s(&custom_stage_app))
    );
    assert_eq!(
        pick(None, None, Some(&s(&custom_stage_dir))),
        Some(s(&custom_stage_app))
    );
    // Relative ORBYN_COMPUTER_HELPER_STAGE_DIR is ignored.
    assert_eq!(
        pick(Some(&s(&custom_stage_app)), None, Some("relative/stage")),
        None
    );
    assert_eq!(
        pick(Some(&s(&staged)), Some(&s(&env)), None),
        Some(s(&staged))
    );
    assert_eq!(pick(Some(&s(&bundled)), None, None), Some(s(&bundled)));
    assert_eq!(pick(None, Some(&s(&env)), None), Some(s(&env)));
    assert_eq!(pick(None, None, None), Some(s(&staged)));
    let applications = p("Applications");
    let installed = applications.join(HELPER_APP_NAME);
    write_bundle(&installed, true);
    let resolve = |explicit: Option<&str>| {
        resolve_helper_bundle_path_from(
            Some(&applications),
            explicit,
            None,
            None,
            Some(&home),
            Some(&exe),
        )
    };
    assert_eq!(resolve(Some(&s(&installed))), None);
    for path in [&installed, &bundled] {
        let seal = path.join("Contents/_CodeSignature/CodeResources");
        std::fs::create_dir_all(seal.parent().unwrap()).unwrap();
        std::fs::write(seal, b"seal").unwrap();
    }
    assert_eq!(resolve(None), Some(s(&installed)));
    assert_eq!(resolve(Some(&s(&installed))), Some(s(&installed)));
    std::fs::write(installed.join(HELPER_BINARY_REL_PATH), b"other").unwrap();
    assert_eq!(resolve(Some(&s(&installed))), None);
    assert_eq!(resolve(None), None);
    for rejected in [&staged, &legacy, &outer, &bundled] {
        assert_eq!(resolve(Some(&s(rejected))), None);
    }
    assert_eq!(
        resolve_helper_bundle_path_from(
            Some(&applications),
            None,
            Some(&s(&env)),
            None,
            Some(&home),
            Some(&exe)
        ),
        Some(s(&env))
    );
    std::fs::remove_dir_all(&installed).unwrap();
    let resolve_diag = |explicit: Option<&str>| {
        resolve_helper_bundle_with_diagnostics_from(
            Some(&applications),
            explicit,
            None,
            None,
            Some(&home),
            Some(&exe),
        )
    };
    let mut probed_paths = Vec::new();
    let (missing_res, missing_grants) = probe_then_resolve(
        |target| {
            probed_paths.push(target.to_owned());
            Some((true, true))
        },
        || resolve_diag(None),
    );
    assert_eq!(
        missing_res,
        Err(HelperBundleError::NotInstalled {
            expected: installed.clone()
        })
    );
    assert_eq!(missing_grants, (false, false));
    assert_eq!(probed_paths, vec![s(&installed)]);

    let (staged_res, staged_grants) = probe_then_resolve(
        |target| {
            assert_eq!(target, s(&installed));
            write_bundle(&installed, true);
            let seal = installed.join("Contents/_CodeSignature/CodeResources");
            std::fs::create_dir_all(seal.parent().unwrap()).unwrap();
            std::fs::write(seal, b"seal").unwrap();
            Some((true, false))
        },
        || resolve_diag(None),
    );
    assert_eq!(staged_res, Ok(s(&installed)));
    assert_eq!(staged_grants, (true, false));
    std::fs::remove_dir_all(&staged).unwrap();
    assert_eq!(pick(None, None, None), Some(s(&legacy)));
    std::fs::remove_dir_all(&legacy).unwrap();
    // The resolver joins from Contents, so separators can differ on Windows.
    assert_eq!(
        pick(None, None, None).as_deref().map(Path::new),
        Some(bundled.as_path())
    );
    std::fs::remove_dir_all(&bundled).unwrap();
    assert_eq!(pick(None, None, None), Some(s(&outer)));
    assert_eq!(pick(Some(&s(&outer)), None, None), Some(s(&outer)));
}

#[test]
fn pill_label_helper_tcc_authority_and_daemon_http_probe() {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    struct Stub(bool, bool);
    impl PermissionChecker for Stub {
        fn is_granted(&self, p: PermissionPane) -> bool {
            match p {
                PermissionPane::Accessibility => self.0,
                PermissionPane::ScreenRecording => self.1,
                _ => false,
            }
        }
        fn open_pane(&self, _: PermissionPane) -> Result<(), String> {
            Ok(())
        }
    }

    let helper = "/Users/u/Library/Application Support/Orbyn Engineering/Computer Use/Orbyn Computer Use.app";
    assert_eq!(bundle_pill_label(helper), "Orbyn Computer Use");
    assert_eq!(
        bundle_pill_label("/Applications/Orbyn Engineering.app"),
        "Orbyn Engineering"
    );
    let vis = Rect2D::new(0.0, 48.0, 1440.0, 827.0);
    let d = dock_below_system_settings(Rect2D::new(300.0, 100.0, 720.0, 500.0), 900.0, vis);
    assert_eq!((d.x, d.y), (400.0, 204.0));
    let ev = Rect2D::new(0.0, 50.0, 1280.0, 725.0);
    let c = dock_below_system_settings(Rect2D::new(980.0, 260.0, 600.0, 540.0), 800.0, ev);
    assert_eq!(
        (c.x, c.y, fallback_centered_frame(ev).x),
        (752.0, 50.0 + DOCK_CLEARANCE_MARGIN, 380.0)
    );
    assert_eq!(
        step_transition_action(TccStep::Accessibility, TccStep::ScreenRecording),
        StepTransition::AdvanceTo(PermissionPane::ScreenRecording)
    );
    assert_eq!(
        step_transition_action(TccStep::ScreenRecording, TccStep::Complete),
        StepTransition::AutoDismiss
    );
    assert!(is_system_settings_owner("System Settings") && !is_system_settings_owner("Finder"));
    let ctrl = DragCompanionController::default();
    assert_eq!(
        (
            ctrl.status_with(&Stub(false, false)).step_index,
            ctrl.status_with(&Stub(true, false)).step,
            ctrl.status_with(&Stub(true, true)).all_granted,
            ctrl.close(None).open
        ),
        (1, TccStep::ScreenRecording, true, false)
    );
    assert_eq!(resolve_helper_bundle_path(Some("rel/Evil.app")), None);
    assert_eq!(resolve_helper_bundle_path(Some("/etc/passwd")), None);
    // Helper bundle queries helper probe exclusively (never main-app Stub); fails closed on None.
    assert_eq!(
        resolve_tcc_grants(Some(helper), &Stub(true, true), |_| Some((false, false))),
        (false, false)
    );
    assert_eq!(
        resolve_tcc_grants(Some(helper), &Stub(false, false), |_| Some((true, false))),
        (true, false)
    );
    assert_eq!(
        resolve_tcc_grants(Some(helper), &Stub(true, true), |_| None),
        (false, false)
    );
    // Non-helper fallback bundle uses PlatformPermissionChecker.
    assert_eq!(
        resolve_tcc_grants(
            Some("/Applications/Orbyn Engineering.app"),
            &Stub(true, false),
            |_| panic!()
        ),
        (true, false)
    );

    // Helper probe returning None must clear stale true last_grants across disconnect/unreachable transitions.
    let mut last_grants = (true, true);
    assert_eq!(apply_helper_probe_result(&mut last_grants, None), None);
    assert_eq!(last_grants, (false, false));
    assert_eq!(
        apply_helper_probe_result(&mut last_grants, Some((true, false))),
        Some((true, false))
    );
    assert_eq!(last_grants, (true, false));

    let serve = |resp: String| {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let j = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut buf = [0u8; 1024];
            let n = s.read(&mut buf).unwrap_or(0);
            let _ = s.write_all(resp.as_bytes());
            String::from_utf8_lossy(&buf[..n]).into_owned()
        });
        (
            url::Url::parse(&format!("http://127.0.0.1:{port}/?token=tok-123")).unwrap(),
            j,
        )
    };
    let (u1, j1) = serve(
        "HTTP/1.1 200 OK\r\n\r\n{\"accessibility\":true,\"screen_recording\":false,\"helper_installed\":true,\"helper_running\":true}".into(),
    );
    assert_eq!(
        commands::fetch_daemon_helper_permissions(&u1),
        Some((true, false))
    );
    assert!(
        j1.join()
            .unwrap()
            .contains("Authorization: Bearer tok-123\r\n")
    );
    let body = "{\"accessibility\":true,\"screen_recording\":true,\"helper_installed\":true,\"helper_running\":true}";
    let (u2, j2) = serve(format!(
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{body}\r\n0\r\n\r\n",
        body.len()
    ));
    assert_eq!(
        commands::fetch_daemon_helper_permissions(&u2),
        Some((true, true))
    );
    let _ = j2.join();
    // Missing or false helper_installed / helper_running and malformed status lines must fail closed.
    for bad_resp in [
        "HTTP/1.1 401 Unauthorized\r\n\r\n",
        "HTTP/1.1 2000 Weird\r\n\r\n{\"accessibility\":true,\"screen_recording\":true,\"helper_installed\":true,\"helper_running\":true}",
        "HTTP/1.1 200 OK\r\n\r\n{\"accessibility\":true,\"screen_recording\":true}",
        "HTTP/1.1 200 OK\r\n\r\n{\"accessibility\":true,\"screen_recording\":true,\"helper_installed\":null,\"helper_running\":true}",
        "HTTP/1.1 200 OK\r\n\r\n{\"accessibility\":true,\"screen_recording\":true,\"helper_installed\":false,\"helper_running\":true}",
        "HTTP/1.1 200 OK\r\n\r\n{\"accessibility\":true,\"screen_recording\":true,\"helper_installed\":true,\"helper_running\":false}",
    ] {
        let (u, j) = serve(bad_resp.into());
        assert_eq!(
            commands::fetch_daemon_helper_permissions(&u),
            None,
            "expected None for response: {bad_resp}"
        );
        let _ = j.join();
    }
}

#[test]
fn focus_tcc_status_uses_helper_probe_and_never_host_grants() {
    struct HostAllGranted;
    impl PermissionChecker for HostAllGranted {
        fn is_granted(&self, _: PermissionPane) -> bool {
            true
        }
        fn open_pane(&self, _: PermissionPane) -> Result<(), String> {
            Ok(())
        }
    }

    let helper = "/Users/dev/Library/Application Support/Orbyn Engineering/Computer Use/Orbyn Computer Use.app";
    let eval = |probe: fn(&str) -> Option<(bool, bool)>| {
        let (ax, sr) = commands::resolve_tcc_grants(Some(helper), &HostAllGranted, probe);
        build_status(ax, sr, false, Some(helper.to_owned()))
    };
    // Switching back from System Settings when host has grants but helper does not must NOT report false-green.
    let denied = eval(|_| Some((false, false)));
    assert!(!denied.accessibility && !denied.screen_recording && !denied.all_granted);
    // Unreachable daemon/helper must fail closed rather than falling back to HostAllGranted.
    let unreachable = eval(|_| None);
    assert!(!unreachable.accessibility && !unreachable.screen_recording);
    // Helper grants advance companion state authoritatively.
    let granted = eval(|_| Some((true, true)));
    assert!(granted.accessibility && granted.screen_recording && granted.all_granted);
}
