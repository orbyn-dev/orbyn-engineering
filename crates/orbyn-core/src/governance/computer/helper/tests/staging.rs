use super::*;

#[test]
fn shared_install_keeps_metadata_private_and_refuses_unrelated_or_modified_apps() {
    let dir = TempDir::new();
    let src = dir.path().join("source").join(HELPER_APP_NAME);
    let apps = dir.path().join("Applications");
    let state = dir.path().join("state");
    fs::create_dir(&apps).unwrap();
    let original_mode = fs::metadata(&apps).unwrap().permissions().mode();
    let target = apps.join(HELPER_APP_NAME);
    let stage = || stage_into(&src, &apps, &state, |_| Ok(()));
    write_bundle(&src, b"v1", b"plist");
    write_bundle(&target, b"other", b"plist");
    assert!(stage().is_err());
    assert_eq!(
        fs::read(target.join(HELPER_BINARY_REL_PATH)).unwrap(),
        b"other"
    );
    write_bundle(&target, b"v1", b"plist");
    assert!(!stage().unwrap().copied);
    assert!(state.join(HELPER_SHA256_STAMP).is_file());
    assert_eq!(fs::read_dir(&apps).unwrap().count(), 1);
    write_bundle(&src, b"v2", b"plist");
    assert!(stage().unwrap().copied);
    assert_eq!(
        fs::metadata(&apps).unwrap().permissions().mode(),
        original_mode
    );
    write_bundle(&target, b"tampered", b"plist");
    assert!(stage().is_err());
    assert_eq!(
        fs::read(target.join(HELPER_BINARY_REL_PATH)).unwrap(),
        b"tampered"
    );
}

#[test]
fn staging_rejects_redirected_bundles_and_nested_links() {
    let dir = TempDir::new();
    let src = dir.path().join("source").join(HELPER_APP_NAME);
    let stage = dir.path().join("stage");
    write_bundle(&src, b"v1", b"plist");
    fs::create_dir(&stage).unwrap();
    let target = stage.join(HELPER_APP_NAME);
    std::os::unix::fs::symlink(&src, &target).unwrap();
    assert!(stage_helper_app(&src, &stage).is_err());
    fs::remove_file(target).unwrap();
    std::os::unix::fs::symlink(&src, src.join("Contents/redirect")).unwrap();
    assert!(stage_helper_app(&src, &stage).is_err());
}
