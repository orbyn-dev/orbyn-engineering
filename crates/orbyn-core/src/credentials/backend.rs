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
    /// Anything else, which may pass.
    Other,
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

/// Serializes macOS keychain calls and suppresses interactive prompts so a missing or locked
/// keychain returns an OSStatus error immediately instead of blocking on a system dialog.
#[cfg(all(
    target_os = "macos",
    any(feature = "engine-client", feature = "engine-credentials")
))]
pub(crate) fn with_macos_keychain_non_interactive<T>(
    op: impl FnOnce() -> Result<T, security_framework::base::Error>,
) -> Result<T, i32> {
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
    op().map_err(|error| error.code())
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
        match with_macos_keychain_non_interactive(|| {
            generic_password(PasswordOptions::new_generic_password(service, account))
        }) {
            Ok(bytes) => Ok(Some(Zeroizing::new(bytes))),
            Err(ERR_SEC_ITEM_NOT_FOUND) => Ok(None),
            Err(code) => Err(failure_of(code)),
        }
    }

    fn set(&self, service: &str, account: &str, bytes: &[u8]) -> Result<(), Failure> {
        with_macos_keychain_non_interactive(|| {
            security_framework::passwords::set_generic_password(service, account, bytes)
        })
        .map_err(failure_of)
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), Failure> {
        match with_macos_keychain_non_interactive(|| {
            security_framework::passwords::delete_generic_password(service, account)
        }) {
            Ok(()) | Err(ERR_SEC_ITEM_NOT_FOUND) => Ok(()),
            Err(code) => Err(failure_of(code)),
        }
    }
}

#[cfg(all(
    target_os = "macos",
    any(feature = "engine-client", feature = "engine-credentials")
))]
const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;

/// No keychain at all (-25291, -25294, -25307); a keychain that said no for now (-25308, -25293, -128,
/// -25295, -25292, -61); anything else may pass. Same mapping as the account device's keychain.
#[cfg(all(
    target_os = "macos",
    any(feature = "engine-client", feature = "engine-credentials")
))]
fn failure_of(code: i32) -> Failure {
    match code {
        -25291 | -25294 | -25307 => Failure::Unusable,
        -25308 | -25293 | -128 | -25295 | -25292 | -61 => Failure::Blocked,
        _ => Failure::Other,
    }
}

/// An in-memory keychain for tests, with a switch that makes every call fail the way a real keychain can. Never a product backend.
#[cfg(any(test, feature = "test-support"))]
#[derive(Default)]
pub struct MemoryBackend {
    items: std::sync::Mutex<std::collections::HashMap<(String, String), Vec<u8>>>,
    fail: std::sync::Mutex<Option<Failure>>,
    gets: AtomicUsize,
}

#[cfg(any(test, feature = "test-support"))]
impl MemoryBackend {
    /// Every later call fails with this, or works again with `None`.
    pub fn fail_with(&self, failure: Option<Failure>) {
        *self.fail.lock().unwrap() = failure;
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
        Ok(self.bytes(service, account).map(Zeroizing::new))
    }
    fn set(&self, service: &str, account: &str, bytes: &[u8]) -> Result<(), Failure> {
        self.check()?;
        self.items
            .lock()
            .unwrap()
            .insert((service.into(), account.into()), bytes.to_vec());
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
