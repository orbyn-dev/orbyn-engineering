use super::*;

#[test]
fn staging_cleanup_retries_transient_release_errors() {
    let dir = TempDir::new();
    let staging = dir.path().join(".workspace-owned");
    std::fs::create_dir(&staging).unwrap();
    std::fs::write(staging.join("partial"), "owned staging bytes").unwrap();
    let mut attempts = 0;
    let result = cleanup_staging(&staging, |path| {
        attempts += 1;
        if attempts < 3 {
            return Err(std::io::ErrorKind::DirectoryNotEmpty.into());
        }
        std::fs::remove_dir_all(path)
    });
    assert!(
        result.is_ok(),
        "temporary release error must not abandon staging: {result:?}"
    );
    assert_eq!(attempts, 3);
    assert!(!staging.exists());
}

#[test]
fn staging_cleanup_missing_is_success_and_permanent_failure_preserves_data() {
    let dir = TempDir::new();
    assert!(
        cleanup_staging(&dir.path().join("missing"), |path| std::fs::remove_dir_all(
            path
        ))
        .is_ok()
    );
    let file = dir.path().join("not-a-staging-directory");
    std::fs::write(&file, "must survive").unwrap();
    assert!(cleanup_staging(&file, |path| std::fs::remove_dir_all(path)).is_err());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "must survive");
    let staging = dir.path().join(".workspace-owned");
    std::fs::create_dir(&staging).unwrap();
    let mut attempts = 0;
    let error = cleanup_staging(&staging, |_| {
        attempts += 1;
        Err(std::io::ErrorKind::InvalidInput.into())
    })
    .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    assert_eq!(attempts, 1);
    assert!(staging.is_dir());
}

#[test]
fn staging_cleanup_only_retries_release_error_classes() {
    assert!(transient_staging_error(
        &std::io::ErrorKind::DirectoryNotEmpty.into()
    ));
    assert!(!transient_staging_error(
        &std::io::ErrorKind::InvalidInput.into()
    ));
    assert!(!transient_staging_error(
        &std::io::ErrorKind::PermissionDenied.into()
    ));
    for code in [5, 32, 33] {
        assert_eq!(
            transient_staging_error(&std::io::Error::from_raw_os_error(code)),
            cfg!(windows)
        );
    }
}

#[test]
fn staging_cleanup_expires_its_retry_budget_and_retains_the_os_error() {
    let dir = TempDir::new();
    let staging = dir.path().join(".workspace-owned");
    std::fs::create_dir(&staging).unwrap();
    std::fs::write(staging.join("partial"), "must survive the failed cleanup").unwrap();
    let original = std::fs::remove_dir(&staging).unwrap_err();
    assert_eq!(original.kind(), std::io::ErrorKind::DirectoryNotEmpty);
    let started = std::time::Instant::now();
    let mut attempts = 0;
    let result = cleanup_staging(&staging, |path| {
        attempts += 1;
        // Keep a broken implementation from making the regression hang.
        if attempts >= 100 {
            return Ok(());
        }
        std::fs::remove_dir(path)
    });
    let elapsed = started.elapsed();
    let error = result.expect_err("persistent release errors must exhaust the retry budget");
    assert_eq!(error.kind(), original.kind());
    assert_eq!(error.raw_os_error(), original.raw_os_error());
    assert_eq!(error.to_string(), original.to_string());
    assert!(attempts < 100);
    assert!(elapsed >= STAGING_CLEANUP_BUDGET);
    assert!(
        elapsed < Duration::from_secs(3),
        "cleanup exceeded its bounded grace: {elapsed:?}"
    );
    assert_eq!(
        std::fs::read_to_string(staging.join("partial")).unwrap(),
        "must survive the failed cleanup"
    );
}

#[cfg(windows)]
#[test]
fn staging_drop_waits_for_a_real_windows_delete_sharing_lock() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = TempDir::new();
    let path = dir.path().join(".workspace-owned");
    std::fs::create_dir(&path).unwrap();
    let file = path.join("held");
    std::fs::write(&file, "owned staging bytes").unwrap();
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&file)
        .unwrap();
    // Positive control: actual Windows IO refuses deletion before release.
    let denied =
        std::fs::remove_dir_all(&path).expect_err("the held handle must deny delete sharing");
    assert!(
        transient_staging_error(&denied),
        "unexpected sharing error: {denied:?}"
    );
    assert_eq!(
        held.metadata().unwrap().len(),
        b"owned staging bytes".len() as u64
    );
    let (release, begin) = std::sync::mpsc::channel();
    let holder = std::thread::spawn(move || {
        begin.recv().unwrap();
        std::thread::sleep(Duration::from_millis(60));
        drop(held);
    });
    release.send(()).unwrap();
    drop(Staging(path.clone()));
    holder.join().unwrap();
    assert!(
        !path.exists(),
        "owned staging must be removed after handle release"
    );
}

#[test]
fn an_entry_or_link_leaving_the_library_refuses_the_bundle() {
    let dir = TempDir::new();
    for entries in [
        vec![("../out", None, "x")],
        vec![("a/link", Some("../../out"), "")],
        vec![("/abs", None, "x")],
    ] {
        let archive = dir.path().join("bad.tar");
        tar_for_tests(&archive, &entries);
        let into = dir.path().join("into");
        std::fs::create_dir_all(&into).unwrap();
        assert!(unpack(&archive, &into).is_err(), "{entries:?}");
        std::fs::remove_dir_all(&into).unwrap();
    }
    assert!(!dir.path().join("out").exists());
}

#[test]
fn a_bundle_with_no_library_in_it_is_refused() {
    let dir = TempDir::new();
    let archive = dir.path().join("empty.tar");
    tar_for_tests(&archive, &[("README", None, "x")]);
    let into = dir.path().join("into");
    std::fs::create_dir_all(&into).unwrap();
    assert!(unpack(&archive, &into).is_err());
}

#[test]
fn a_link_stays_inside_only_when_its_target_does() {
    let into = Path::new("/lib");
    let link = Path::new("/lib/.claude/skills/one");
    assert!(link_stays_inside(into, link, Path::new("../../skills/one")));
    assert!(!link_stays_inside(into, link, Path::new("../../../etc")));
    assert!(!link_stays_inside(into, link, Path::new("/etc")));
}
