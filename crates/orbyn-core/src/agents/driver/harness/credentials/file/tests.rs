use super::*;
use orbyn_util::testing::TempDir;
use std::fs;

fn save(path: &Path) -> Result<(), CredentialError> {
    update(path, |_| Ok((b"initial".to_vec(), ())))
}

#[test]
fn concurrent_updates_keep_every_edit_and_discard_rejected_updates() {
    let home = TempDir::new();
    let path = home.path().join("harness/auth.json");
    assert!(read(&path).unwrap().is_none());
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                update(&path, |old| {
                    let mut next = old.unwrap_or_default().to_vec();
                    next.push(1);
                    Ok((next, ()))
                })
                .unwrap();
            });
        }
    });
    assert!(update::<()>(&path, |_| Err(CredentialError::InvalidSecret)).is_err());
    assert!(update(&path, |_| Ok((vec![], ()))).is_err());
    assert_eq!(read(&path).unwrap().unwrap(), vec![1; 8]);
    assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 2);
}

#[test]
fn hard_links_and_truncated_stores_never_reach_an_editor() {
    let home = TempDir::new();
    let path = home.path().join("harness/auth.json");
    save(&path).unwrap();
    let alias = home.path().join("alias");
    fs::hard_link(&path, &alias).unwrap();
    assert!(read(&path).is_err());
    assert!(update::<()>(&path, |_| panic!("unsafe input")).is_err());
    fs::remove_file(alias).unwrap();
    fs::write(&path, []).unwrap();
    assert!(save(&path).is_err());
    assert_eq!(fs::metadata(path).unwrap().len(), 0);
}

#[cfg(unix)]
#[test]
fn reject_shared_permissions_and_links_on_every_leaf() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let home = TempDir::new();
    let dir = home.path().join("harness");
    let path = dir.join("auth.json");
    save(&path).unwrap();
    for (item, expected) in [(&dir, 0o700), (&path, 0o600)] {
        assert_eq!(
            fs::metadata(item).unwrap().permissions().mode() & 0o777,
            expected
        );
        fs::set_permissions(item, fs::Permissions::from_mode(expected | 0o040)).unwrap();
        assert!(read(&path).is_err() && save(&path).is_err());
        fs::set_permissions(item, fs::Permissions::from_mode(expected)).unwrap();
    }
    for item in [dir.join(LOCK), path.clone(), dir] {
        let moved = home.path().join("moved");
        fs::rename(&item, &moved).unwrap();
        symlink(&moved, &item).unwrap();
        assert!(save(&path).is_err());
        fs::remove_file(&item).unwrap();
        fs::rename(moved, item).unwrap();
    }
}

#[cfg(windows)]
#[test]
fn reject_inherited_windows_acl_on_directory_and_file() {
    let home = TempDir::new();
    let path = home.path().join("harness/auth.json");
    fs::create_dir(path.parent().unwrap()).unwrap();
    assert!(save(&path).is_err());
    fs::remove_dir(path.parent().unwrap()).unwrap();
    save(&path).unwrap();
    let lock = path.with_file_name(LOCK);
    fs::remove_file(&lock).unwrap();
    fs::write(&lock, []).unwrap();
    assert!(matches!(save(&path), Err(CredentialError::AccessDenied(_))));
    fs::remove_file(&lock).unwrap();
    fs::remove_file(&path).unwrap();
    fs::write(&path, b"shared").unwrap();
    assert!(read(&path).is_err() && save(&path).is_err());
}

#[test]
fn sync_failure_after_rename_leaves_both_revisions_for_recovery() {
    let home = TempDir::new();
    let path = home.path().join("harness/auth.json");
    save(&path).unwrap();
    let result = update_with_sync(
        &path,
        |old| {
            let mut bytes = old.unwrap().to_vec();
            bytes.extend_from_slice(b"+staged");
            Ok((bytes, ()))
        },
        |_| Err(ErrorKind::Other.into()),
    );
    assert_eq!(result, Err(CredentialError::PublicationUncertain));
    assert_eq!(read(&path).unwrap().unwrap(), b"initial+staged");
}

#[cfg(target_os = "macos")]
#[test]
fn extended_read_grants_are_rejected_even_when_mode_is_private() {
    use std::os::fd::AsRawFd;
    unsafe extern "C" {
        fn acl_from_text(text: *const libc::c_char) -> *mut libc::c_void;
        fn acl_set_fd_np(fd: i32, acl: *mut libc::c_void, kind: i32) -> i32;
        fn acl_free(acl: *mut libc::c_void) -> i32;
    }
    for leaf in ["", LOCK, "auth.json"] {
        let home = TempDir::new();
        let dir = home.path().join("harness");
        let path = dir.join("auth.json");
        save(&path).unwrap();
        let file = File::open(dir.join(leaf)).unwrap();
        let grant = c"!#acl 1\ngroup:ABCDEFAB-CDEF-ABCD-EFAB-CDEF0000000C:everyone:12:allow:read\n";
        // SAFETY: live descriptor and terminated ACL text, owned ACL freed once.
        unsafe {
            let acl = acl_from_text(grant.as_ptr());
            assert!(!acl.is_null());
            let result = acl_set_fd_np(file.as_raw_fd(), acl, 0x100);
            acl_free(acl);
            assert_eq!(result, 0);
        }
        assert!(matches!(save(&path), Err(CredentialError::AccessDenied(_))));
        if leaf != LOCK {
            assert!(matches!(read(&path), Err(CredentialError::AccessDenied(_))));
        }
    }
}
