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
