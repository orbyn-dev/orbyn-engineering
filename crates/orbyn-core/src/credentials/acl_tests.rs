use std::sync::Arc;

use super::*;

fn store() -> (Credentials, Arc<MemoryBackend>) {
    let memory = Arc::new(MemoryBackend::default());
    (Credentials::new(memory.clone(), DEV_SERVICE), memory)
}

#[test]
fn classify_macos_status_distinguishes_unlocked_acl_denial_from_locked_and_unusable() {
    use super::backend::classify_macos_status;

    for code in [-25308, -25293] {
        assert_eq!(
            classify_macos_status(code, Some(true)),
            Failure::AccessDenied,
            "unlocked keychain with code {code} means ACL refusal"
        );
        assert_eq!(
            classify_macos_status(code, Some(false)),
            Failure::Blocked,
            "locked keychain with code {code} must fail closed as Blocked"
        );
        assert_eq!(
            classify_macos_status(code, None),
            Failure::Blocked,
            "unknown lock status with code {code} must fail closed as Blocked"
        );
    }

    for unlocked in [Some(true), Some(false), None] {
        for code in [-128, -25295, -25292, -61] {
            assert_eq!(
                classify_macos_status(code, unlocked),
                Failure::Blocked,
                "code {code} is always Blocked"
            );
        }
        for code in [-25291, -25294, -25307] {
            assert_eq!(
                classify_macos_status(code, unlocked),
                Failure::Unusable,
                "code {code} is always Unusable"
            );
        }
        assert_eq!(classify_macos_status(-99999, unlocked), Failure::Other);
    }
}

#[test]
fn access_denied_propagates_through_credentials_without_leaking_secrets() {
    let (c, m) = store();
    let secret = "sk-ant-never-leak-this-secret-value";
    m.fail_with(Some(Failure::AccessDenied));

    assert_eq!(c.status("cursor", true), Ok(Status::Blocked));
    let save_err = c.save("cursor", true, secret).unwrap_err();
    assert_eq!(save_err, CredentialError::AccessDenied);
    assert!(!save_err.to_string().contains(secret));
    assert_eq!(
        c.take_for_spawn("cursor", true).unwrap_err(),
        CredentialError::AccessDenied
    );
    assert_eq!(c.remove("cursor"), Err(CredentialError::AccessDenied));
}

#[test]
fn set_with_acl_recovery_handles_every_branch_and_caps_retries() {
    use super::backend::set_with_acl_recovery;
    use std::cell::Cell;

    const NOT_FOUND: i32 = -25300;
    let classify = |code: &i32| super::backend::classify_macos_status(*code, Some(true));
    let is_not_found = |code: &i32| *code == NOT_FOUND;

    // 1. AccessDenied -> delete succeeds -> single retry succeeds.
    let sets = Cell::new(0);
    let deletes = Cell::new(0);
    let res = set_with_acl_recovery(
        || {
            sets.set(sets.get() + 1);
            if sets.get() == 1 { Err(-25308) } else { Ok(()) }
        },
        || {
            deletes.set(deletes.get() + 1);
            Ok(())
        },
        classify,
        is_not_found,
    );
    assert_eq!(res, Ok(()));
    assert_eq!((sets.get(), deletes.get()), (2, 1));

    // 2. AccessDenied -> delete returns ERR_SEC_ITEM_NOT_FOUND -> tolerated, retry succeeds.
    let sets = Cell::new(0);
    let deletes = Cell::new(0);
    let res = set_with_acl_recovery(
        || {
            sets.set(sets.get() + 1);
            if sets.get() == 1 { Err(-25293) } else { Ok(()) }
        },
        || {
            deletes.set(deletes.get() + 1);
            Err(NOT_FOUND)
        },
        classify,
        is_not_found,
    );
    assert_eq!(res, Ok(()));
    assert_eq!((sets.get(), deletes.get()), (2, 1));

    // 3. AccessDenied -> delete fails with non-not-found error -> propagated without retry.
    let sets = Cell::new(0);
    let deletes = Cell::new(0);
    let res = set_with_acl_recovery(
        || {
            sets.set(sets.get() + 1);
            Err(-25308)
        },
        || {
            deletes.set(deletes.get() + 1);
            Err(-128)
        },
        classify,
        is_not_found,
    );
    assert_eq!(res, Err(Failure::Blocked));
    assert_eq!((sets.get(), deletes.get()), (1, 1));

    // 4. Non-AccessDenied failures (Blocked, Unusable, Other) never delete or retry.
    for (code, expected) in [
        (-128, Failure::Blocked),
        (-25291, Failure::Unusable),
        (-99999, Failure::Other),
    ] {
        let sets = Cell::new(0);
        let deletes = Cell::new(0);
        let res = set_with_acl_recovery(
            || {
                sets.set(sets.get() + 1);
                Err(code)
            },
            || {
                deletes.set(deletes.get() + 1);
                Ok(())
            },
            classify,
            is_not_found,
        );
        assert_eq!(res, Err(expected));
        assert_eq!((sets.get(), deletes.get()), (1, 0));
    }

    // 5. Retry cap = 1: if the second set also returns AccessDenied, fail without looping.
    let sets = Cell::new(0);
    let deletes = Cell::new(0);
    let res = set_with_acl_recovery(
        || {
            sets.set(sets.get() + 1);
            Err(-25308)
        },
        || {
            deletes.set(deletes.get() + 1);
            Ok(())
        },
        classify,
        is_not_found,
    );
    assert_eq!(res, Err(Failure::AccessDenied));
    assert_eq!((sets.get(), deletes.get()), (2, 1));
}

#[cfg(all(
    target_os = "macos",
    any(feature = "engine-client", feature = "engine-credentials")
))]
#[test]
fn macos_non_interactive_keychain_read_and_unlock_check_never_hang_or_mutate() {
    // Non-interactive unlock status query returns promptly (`Some(bool)` or `None`).
    let _unlocked = super::backend::default_keychain_unlocked();

    // Reading a nonexistent non-app probe item completes immediately without UI prompts
    // and never touches any `app.orbyn.engineering.*` entries.
    let result = super::SystemKeychain.get("orbyn.engineering.unit-test.nonexistent", "probe");
    assert!(matches!(
        result,
        Ok(None) | Err(Failure::Unusable | Failure::Blocked | Failure::AccessDenied)
    ));
}
