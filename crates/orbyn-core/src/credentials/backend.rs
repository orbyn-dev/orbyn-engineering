//! Where the keys are kept: the OS keychain only. The trait exists so tests use memory, and a debug
//! build can keep tracker tokens in memory for a real-service run; there is no file or database
//! implementation, on purpose.

use std::sync::Arc;
#[cfg(any(test, feature = "test-support"))]
use std::sync::atomic::{AtomicUsize, Ordering};

use zeroize::Zeroizing;

/// Why the keychain did not answer, as the decision it drives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// No keychain to ask: nothing can be saved here.
    Unusable,
    /// There is one and it said no for now: locked, interaction not allowed, a refused prompt.
    Blocked,
    /// The login keychain is unlocked, but macOS refused this build ACL access to the item.
    AccessDenied,
    /// Anything else, which may pass.
    Other,
}

/// Classifies a macOS Security framework `OSStatus` code given whether the default login keychain
/// is currently unlocked (`Some(true)` = unlocked, `Some(false)` = locked, `None` = unknown).
///
/// Fails closed to [`Failure::Blocked`] whenever an authorization/interaction error occurs and the
/// keychain is locked or its lock state could not be determined.
#[cfg_attr(
    not(all(
        target_os = "macos",
        any(feature = "engine-client", feature = "engine-credentials")
    )),
    allow(dead_code)
)]
pub(crate) fn classify_macos_status(code: i32, keychain_unlocked: Option<bool>) -> Failure {
    match code {
        -25291 | -25294 | -25307 => Failure::Unusable,
        -25308 | -25293 if keychain_unlocked == Some(true) => Failure::AccessDenied,
        -25308 | -25293 | -128 | -25295 | -25292 | -61 => Failure::Blocked,
        _ => Failure::Other,
    }
}

/// Runs `set_fn`; if and only if it fails with [`Failure::AccessDenied`] (unlocked keychain ACL
/// refusal), calls `delete_fn` (tolerating `not_found`) and retries `set_fn` at most once.
/// Never deletes on [`Failure::Blocked`], [`Failure::Unusable`], or [`Failure::Other`].
#[cfg_attr(
    not(all(
        target_os = "macos",
        any(feature = "engine-client", feature = "engine-credentials")
    )),
    allow(dead_code)
)]
pub(crate) fn set_with_acl_recovery<E>(
    mut set_fn: impl FnMut() -> Result<(), E>,
    delete_fn: impl FnOnce() -> Result<(), E>,
    classify: impl Fn(&E) -> Failure,
    is_not_found: impl Fn(&E) -> bool,
) -> Result<(), Failure> {
    match set_fn() {
        Ok(()) => Ok(()),
        Err(first_err) => {
            let failure = classify(&first_err);
            if failure != Failure::AccessDenied {
                return Err(failure);
            }
            match delete_fn() {
                Ok(()) => {}
                Err(del_err) if is_not_found(&del_err) => {}
                Err(del_err) => return Err(classify(&del_err)),
            }
            set_fn().map_err(|retry_err| classify(&retry_err))
        }
    }
}

/// `get` answers `None` for no item; `delete` of no item is fine.
pub trait SecretBackend: Send + Sync {
    fn get(&self, service: &str, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, Failure>;
    fn set(&self, service: &str, account: &str, bytes: &[u8]) -> Result<(), Failure>;
    fn delete(&self, service: &str, account: &str) -> Result<(), Failure>;
}

/// A platform with no keychain backend: every call says unusable, nothing is stored.
#[cfg(not(all(
    target_os = "macos",
    any(feature = "engine-client", feature = "engine-credentials")
)))]
struct NoKeychain;

#[cfg(not(all(
    target_os = "macos",
    any(feature = "engine-client", feature = "engine-credentials")
)))]
impl SecretBackend for NoKeychain {
    fn get(&self, _: &str, _: &str) -> Result<Option<Zeroizing<Vec<u8>>>, Failure> {
        Err(Failure::Unusable)
    }
    fn set(&self, _: &str, _: &str, _: &[u8]) -> Result<(), Failure> {
        Err(Failure::Unusable)
    }
    fn delete(&self, _: &str, _: &str) -> Result<(), Failure> {
        Err(Failure::Unusable)
    }
}

pub(super) fn system() -> Arc<dyn SecretBackend> {
    #[cfg(all(
        target_os = "macos",
        any(feature = "engine-client", feature = "engine-credentials")
    ))]
    {
        Arc::new(SystemKeychain)
    }
    #[cfg(not(all(
        target_os = "macos",
        any(feature = "engine-client", feature = "engine-credentials")
    )))]
    {
        Arc::new(NoKeychain)
    }
}

#[cfg(all(
    target_os = "macos",
    any(feature = "engine-client", feature = "engine-credentials")
))]
const K_SEC_UNLOCK_STATE_STATUS: u32 = 1;

#[cfg(all(
    target_os = "macos",
    any(feature = "engine-client", feature = "engine-credentials")
))]
#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    fn SecKeychainGetStatus(keychain: *const std::ffi::c_void, keychain_status: *mut u32) -> i32;
}

#[cfg(all(
    target_os = "macos",
    any(feature = "engine-client", feature = "engine-credentials")
))]
fn default_keychain_unlocked_locked() -> Option<bool> {
    let mut status: u32 = 0;
    // `NULL` queries the default keychain non-interactively; returns `errSecSuccess` (0) when readable.
    let code = unsafe { SecKeychainGetStatus(std::ptr::null(), &mut status) };
    if code == 0 {
        Some((status & K_SEC_UNLOCK_STATE_STATUS) != 0)
    } else {
        None
    }
}

#[cfg(all(
    target_os = "macos",
    any(feature = "engine-client", feature = "engine-credentials")
))]
pub(crate) fn with_macos_keychain_non_interactive<T>(op: impl FnOnce() -> T) -> Result<T, i32> {
    use security_framework::os::macos::keychain::SecKeychain;

    static KEYCHAIN_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = KEYCHAIN_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _interaction_guard = if SecKeychain::user_interaction_allowed().unwrap_or(true) {
        SecKeychain::disable_user_interaction().ok()
    } else {
        None
    };
    if let Err(error) = SecKeychain::default() {
        return Err(error.code());
    }
    Ok(op())
}

/// Returns whether the macOS default keychain is currently unlocked, strictly non-interactively.
#[cfg(all(
    target_os = "macos",
    any(feature = "engine-client", feature = "engine-credentials")
))]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn default_keychain_unlocked() -> Option<bool> {
    with_macos_keychain_non_interactive(default_keychain_unlocked_locked)
        .ok()
        .flatten()
}

#[cfg(all(
    target_os = "macos",
    any(feature = "engine-client", feature = "engine-credentials")
))]
fn classify_macos_error_locked(code: i32) -> Failure {
    let unlocked = if matches!(code, -25308 | -25293) {
        default_keychain_unlocked_locked()
    } else {
        None
    };
    classify_macos_status(code, unlocked)
}

/// The macOS login keychain: generic password items, which need no entitlement.
#[cfg(all(
    target_os = "macos",
    any(feature = "engine-client", feature = "engine-credentials")
))]
pub struct SystemKeychain;

#[cfg(all(
    target_os = "macos",
    any(feature = "engine-client", feature = "engine-credentials")
))]
impl SecretBackend for SystemKeychain {
    fn get(&self, service: &str, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, Failure> {
        use security_framework::passwords::{PasswordOptions, generic_password};
        with_macos_keychain_non_interactive(|| {
            match generic_password(PasswordOptions::new_generic_password(service, account)) {
                Ok(bytes) => Ok(Some(Zeroizing::new(bytes))),
                Err(error) if error.code() == ERR_SEC_ITEM_NOT_FOUND => Ok(None),
                Err(error) => Err(classify_macos_error_locked(error.code())),
            }
        })
        .map_err(|code| classify_macos_status(code, None))?
    }

    fn set(&self, service: &str, account: &str, bytes: &[u8]) -> Result<(), Failure> {
        use security_framework::passwords::{delete_generic_password, set_generic_password};
        with_macos_keychain_non_interactive(|| {
            set_with_acl_recovery(
                || set_generic_password(service, account, bytes),
                || delete_generic_password(service, account),
                |err| classify_macos_error_locked(err.code()),
                |err| err.code() == ERR_SEC_ITEM_NOT_FOUND,
            )
        })
        .map_err(|code| classify_macos_status(code, None))?
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), Failure> {
        use security_framework::passwords::delete_generic_password;
        with_macos_keychain_non_interactive(|| match delete_generic_password(service, account) {
            Ok(()) => Ok(()),
            Err(error) if error.code() == ERR_SEC_ITEM_NOT_FOUND => Ok(()),
            Err(error) => Err(classify_macos_error_locked(error.code())),
        })
        .map_err(|code| classify_macos_status(code, None))?
    }
}

#[cfg(all(
    target_os = "macos",
    any(feature = "engine-client", feature = "engine-credentials")
))]
const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;

/// An in-memory keychain for tests, with a switch that makes every call fail the way a real keychain can. Never a product backend.
#[cfg(any(test, feature = "test-support"))]
#[derive(Default)]
pub struct MemoryBackend {
    items: std::sync::Mutex<std::collections::HashMap<(String, String), Vec<u8>>>,
    acl_denied: std::sync::Mutex<std::collections::HashSet<(String, String)>>,
    fail: std::sync::Mutex<Option<Failure>>,
    gets: AtomicUsize,
}

#[cfg(any(test, feature = "test-support"))]
impl MemoryBackend {
    /// Every later call fails with this, or works again with `None`.
    pub fn fail_with(&self, failure: Option<Failure>) {
        *self.fail.lock().unwrap() = failure;
    }

    /// Simulates a stale-ACL item on an unlocked keychain: reads on `(service, account)` fail with
    /// [`Failure::AccessDenied`] without mutating the item, while an explicit `set` or `delete`
    /// replaces or removes the stale entry cleanly.
    pub fn deny_item_access(&self, service: &str, account: &str) {
        self.acl_denied
            .lock()
            .unwrap()
            .insert((service.into(), account.into()));
    }

    /// Returns whether `(service, account)` is currently marked as stale-ACL denied.
    pub fn is_item_acl_denied(&self, service: &str, account: &str) -> bool {
        self.acl_denied
            .lock()
            .unwrap()
            .contains(&(service.into(), account.into()))
    }

    /// Every `(service, account)` that holds an item.
    pub fn accounts(&self) -> Vec<(String, String)> {
        let mut all: Vec<_> = self.items.lock().unwrap().keys().cloned().collect();
        all.sort();
        all
    }

    /// How many `get` calls every use of this backend has made, failed ones included. The env-set state check is one.
    pub fn get_calls(&self) -> usize {
        self.gets.load(Ordering::Relaxed)
    }

    /// The item's bytes, for a test that proves a value reached the keychain.
    pub fn bytes(&self, service: &str, account: &str) -> Option<Vec<u8>> {
        self.items
            .lock()
            .unwrap()
            .get(&(service.into(), account.into()))
            .cloned()
    }

    fn check(&self) -> Result<(), Failure> {
        self.fail.lock().unwrap().map_or(Ok(()), Err)
    }
}

#[cfg(any(test, feature = "test-support"))]
impl SecretBackend for MemoryBackend {
    fn get(&self, service: &str, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, Failure> {
        self.gets.fetch_add(1, Ordering::Relaxed);
        self.check()?;
        if self.is_item_acl_denied(service, account) {
            return Err(Failure::AccessDenied);
        }
        Ok(self.bytes(service, account).map(Zeroizing::new))
    }
    fn set(&self, service: &str, account: &str, bytes: &[u8]) -> Result<(), Failure> {
        self.check()?;
        let key = (service.into(), account.into());
        self.acl_denied.lock().unwrap().remove(&key);
        self.items.lock().unwrap().insert(key, bytes.to_vec());
        Ok(())
    }
    fn delete(&self, service: &str, account: &str) -> Result<(), Failure> {
        self.check()?;
        let key = (service.into(), account.into());
        self.acl_denied.lock().unwrap().remove(&key);
        self.items.lock().unwrap().remove(&key);
        Ok(())
    }
}

/// A debug build's in-process tracker-token store, for a real-service run that cannot reach the
/// keychain: debug builds only, never a product backend, in-process only. It is never written to
/// disk, is gone when the process exits, and prints no value.
#[cfg(debug_assertions)]
#[derive(Default)]
pub(crate) struct DebugMemory {
    items: std::sync::Mutex<DebugItems>,
    fail: std::sync::Mutex<Option<Failure>>,
}

#[cfg(debug_assertions)]
type DebugItems = std::collections::HashMap<(String, String), Zeroizing<Vec<u8>>>;

#[cfg(debug_assertions)]
impl DebugMemory {
    /// Every later call fails with this, or works again with `None`. A debug build started with
    /// `ORBYN_E2E_KEYCHAIN_UNAVAILABLE=1` sets it, so a real-service run can stand in for a machine
    /// with no usable keychain.
    pub(crate) fn fail_with(&self, failure: Option<Failure>) {
        *self.fail.lock().unwrap() = failure;
    }

    fn check(&self) -> Result<(), Failure> {
        self.fail.lock().unwrap().map_or(Ok(()), Err)
    }
}

#[cfg(debug_assertions)]
impl SecretBackend for DebugMemory {
    fn get(&self, service: &str, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, Failure> {
        self.check()?;
        Ok(self
            .items
            .lock()
            .unwrap()
            .get(&(service.into(), account.into()))
            .cloned())
    }

    fn set(&self, service: &str, account: &str, bytes: &[u8]) -> Result<(), Failure> {
        self.check()?;
        self.items.lock().unwrap().insert(
            (service.into(), account.into()),
            Zeroizing::new(bytes.to_vec()),
        );
        Ok(())
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), Failure> {
        self.check()?;
        self.items
            .lock()
            .unwrap()
            .remove(&(service.into(), account.into()));
        Ok(())
    }
}
