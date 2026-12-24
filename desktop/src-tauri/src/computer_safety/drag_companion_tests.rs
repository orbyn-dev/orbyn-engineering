use super::*;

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

    std::fs::create_dir_all(&staged).unwrap();
    assert_eq!(
        resolve_helper_bundle_path_from(None, None, Some(&home), None),
        None
    );
    assert!(helper_bundle_candidates(Some(Path::new("r")), Some(Path::new("r/b"))).is_empty());
    write_bundle(&exp, true);
    let bad = format!("{}/../x/{HELPER_APP_NAME}", p("x").display());
    assert_eq!(valid_app_bundle(&bad), None);
    #[cfg(unix)]
    {
        let link = p("sym").join(HELPER_APP_NAME);
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&exp, &link).unwrap();
        assert_eq!(
            resolve_helper_bundle_path_from(Some(&s(&link)), None, None, None),
            None
        );
    }
    for (b, h) in [
        (&env, true),
        (&staged, true),
        (&legacy, true),
        (&outer, false),
    ] {
        write_bundle(b, h);
    }
    std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
    std::fs::write(&exe, b"").unwrap();
    let pick = |x: Option<&str>, e: Option<&str>| {
        resolve_helper_bundle_path_from(x, e, Some(&home), Some(&exe))
    };
    assert_eq!(pick(Some(&s(&exp)), Some(&s(&env))), Some(s(&exp)));
    assert_eq!(pick(None, Some(&s(&env))), Some(s(&env)));
    assert_eq!(pick(None, None), Some(s(&staged)));
    std::fs::remove_dir_all(&staged).unwrap();
    assert_eq!(pick(None, None), Some(s(&legacy)));
    std::fs::remove_dir_all(&legacy).unwrap();
    assert_eq!(pick(None, None), Some(s(&outer)));
}
