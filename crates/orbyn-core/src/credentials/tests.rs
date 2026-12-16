use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use zeroize::Zeroizing;

use super::*;
use crate::app::Core;

#[derive(Default)]
struct Memory {
    items: Mutex<HashMap<(String, String), Vec<u8>>>,
    fail: Mutex<Option<Failure>>,
}

impl SecretBackend for Memory {
    fn get(&self, service: &str, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, Failure> {
        if let Some(f) = *self.fail.lock().unwrap() {
            return Err(f);
        }
        Ok(self
            .items
            .lock()
            .unwrap()
            .get(&(service.into(), account.into()))
            .cloned()
            .map(Zeroizing::new))
    }
    fn set(&self, service: &str, account: &str, bytes: &[u8]) -> Result<(), Failure> {
        if let Some(f) = *self.fail.lock().unwrap() {
            return Err(f);
        }
        self.items
            .lock()
            .unwrap()
            .insert((service.into(), account.into()), bytes.to_vec());
        Ok(())
    }
    fn delete(&self, service: &str, account: &str) -> Result<(), Failure> {
        if let Some(f) = *self.fail.lock().unwrap() {
            return Err(f);
        }
        self.items
            .lock()
            .unwrap()
            .remove(&(service.into(), account.into()));
        Ok(())
    }
}

fn store() -> (Credentials, Arc<Memory>) {
    let memory = Arc::new(Memory::default());
    (Credentials::new(memory.clone(), DEV_SERVICE), memory)
}

#[test]
fn off_by_default_reads_and_writes_nothing() {
    let (c, m) = store();
    assert_eq!(c.status("cursor", false), Ok(Status::Off));
    assert_eq!(
        c.save("cursor", false, "key_123"),
        Err(CredentialError::Off)
    );
    assert!(m.items.lock().unwrap().is_empty());
    assert!(c.take_for_spawn("cursor", false).unwrap().is_none());
}

#[test]
fn only_listed_engines_keep_a_key() {
    let (c, m) = store();
    assert_eq!(
        c.save("claude", true, "key_123"),
        Err(CredentialError::UnknownEngine)
    );
    assert_eq!(
        c.status("claude", true),
        Err(CredentialError::UnknownEngine)
    );
    assert_eq!(c.remove("claude"), Err(CredentialError::UnknownEngine));
    assert!(m.items.lock().unwrap().is_empty());
}

#[test]
fn save_status_spawn_remove() {
    let (c, _) = store();
    assert_eq!(c.status("cursor", true), Ok(Status::NotSaved));
    c.save("cursor", true, "  key_abc123  ").unwrap();
    assert_eq!(c.status("cursor", true), Ok(Status::Saved));
    let secret = c.take_for_spawn("cursor", true).unwrap().unwrap();
    assert_eq!(secret.env, "CURSOR_API_KEY");
    assert_eq!(secret.expose(), "key_abc123");
    c.remove("cursor").unwrap();
    assert_eq!(c.status("cursor", true), Ok(Status::NotSaved));
    assert!(c.take_for_spawn("cursor", true).unwrap().is_none());
    assert!(c.remove("cursor").is_ok(), "removing nothing is fine");
}

#[test]
fn replace_overwrites() {
    let (c, _) = store();
    c.save("cursor", true, "key_one").unwrap();
    c.save("cursor", true, "key_two").unwrap();
    assert_eq!(
        c.take_for_spawn("cursor", true).unwrap().unwrap().expose(),
        "key_two"
    );
}

#[test]
fn bad_keys_are_refused_before_the_keychain() {
    let (c, m) = store();
    for bad in [
        "",
        "   ",
        "two words",
        "line\nbreak",
        "tab\tkey",
        &"k".repeat(MAX_KEY_LEN + 1),
    ] {
        assert_eq!(
            c.save("cursor", true, bad),
            Err(CredentialError::InvalidKey),
            "{bad:?}"
        );
    }
    assert!(m.items.lock().unwrap().is_empty());
}

#[test]
fn removal_works_with_the_opt_in_off() {
    let (c, _) = store();
    c.save("cursor", true, "key_abc").unwrap();
    c.remove("cursor").unwrap();
    assert_eq!(c.status("cursor", true), Ok(Status::NotSaved));
}

#[test]
fn keychain_failures_map_to_what_the_person_is_told() {
    let (c, m) = store();
    *m.fail.lock().unwrap() = Some(Failure::Unusable);
    assert_eq!(c.status("cursor", true), Ok(Status::Unavailable));
    assert_eq!(
        c.save("cursor", true, "key_abc"),
        Err(CredentialError::Unavailable)
    );
    *m.fail.lock().unwrap() = Some(Failure::Blocked);
    assert_eq!(c.status("cursor", true), Ok(Status::Blocked));
    assert_eq!(
        c.take_for_spawn("cursor", true).unwrap_err(),
        CredentialError::Blocked
    );
    *m.fail.lock().unwrap() = Some(Failure::Other);
    assert_eq!(c.status("cursor", true), Err(CredentialError::Failed));
}

#[test]
fn nothing_prints_the_key() {
    let (c, _) = store();
    c.save("cursor", true, "key_secretvalue").unwrap();
    let secret = c.take_for_spawn("cursor", true).unwrap().unwrap();
    for text in [
        format!("{secret:?}"),
        format!("{c:?}"),
        format!("{:?}", Status::Saved),
        CredentialError::Failed.to_string(),
    ] {
        assert!(!text.contains("secretvalue"), "{text}");
    }
}

#[test]
fn the_service_name_separates_dev_and_release_items() {
    let memory = Arc::new(Memory::default());
    let dev = Credentials::new(memory.clone(), DEV_SERVICE);
    let release = Credentials::new(memory, "app.orbyn.engineering.engine-keys");
    dev.save("cursor", true, "key_abc").unwrap();
    assert_eq!(release.status("cursor", true), Ok(Status::NotSaved));
}

#[test]
fn a_platform_with_no_backend_says_unavailable_and_stores_nothing() {
    #[cfg(not(all(
        target_os = "macos",
        any(feature = "engine-client", feature = "engine-credentials")
    )))]
    {
        let c = Credentials::system(DEV_SERVICE);
        assert_eq!(c.status("cursor", true), Ok(Status::Unavailable));
        assert_eq!(
            c.save("cursor", true, "key_abc"),
            Err(CredentialError::Unavailable)
        );
    }
}

#[test]
fn the_default_service_is_dev_with_debug_assertions_and_never_the_other_name() {
    assert_ne!(DEV_SERVICE, RELEASE_SERVICE);
    assert_eq!(
        default_service(),
        if cfg!(debug_assertions) {
            DEV_SERVICE
        } else {
            RELEASE_SERVICE
        }
    );
}

#[test]
fn a_tracker_token_is_kept_under_its_own_account_and_only_for_known_trackers() {
    let (c, m) = store();
    assert_eq!(c.tracker_saved("gitlab"), Ok(false));
    assert_eq!(c.tracker_save("gitlab", "glpat-abc123"), Ok(()));
    assert_eq!(c.tracker_saved("gitlab"), Ok(true));
    assert_eq!(
        c.tracker_token("gitlab").unwrap().unwrap().as_str(),
        "glpat-abc123"
    );
    assert!(
        m.items
            .lock()
            .unwrap()
            .contains_key(&(DEV_SERVICE.to_owned(), "tracker:gitlab".to_owned()))
    );
    assert_eq!(
        c.tracker_save("github", "x"),
        Err(CredentialError::UnknownEngine),
        "GitHub keeps no token"
    );
    assert_eq!(
        c.tracker_save("gitlab", "has space"),
        Err(CredentialError::InvalidKey)
    );
    assert_eq!(
        c.tracker_save("gitlab", &"x".repeat(MAX_KEY_LEN + 1)),
        Err(CredentialError::InvalidKey)
    );
    assert_eq!(c.tracker_remove("gitlab"), Ok(()));
    assert_eq!(c.tracker_saved("gitlab"), Ok(false));
    assert_eq!(
        c.tracker_remove("gitlab"),
        Ok(()),
        "removing nothing is fine"
    );
}

#[cfg(debug_assertions)]
#[test]
fn the_debug_memory_store_round_trips_a_tracker_token_and_shares_nothing() {
    let first = Core::issue_credentials_with(true, false);
    first.tracker_save("gitlab", "glpat-memory-only").unwrap();
    assert_eq!(first.tracker_saved("gitlab"), Ok(true));
    assert_eq!(
        first.tracker_token("gitlab").unwrap().unwrap().as_str(),
        "glpat-memory-only"
    );
    assert!(
        !format!("{first:?}").contains("glpat-memory-only"),
        "the store prints no value"
    );
    assert_eq!(first.tracker_remove("gitlab"), Ok(()));
    assert_eq!(
        first.tracker_remove("gitlab"),
        Ok(()),
        "deleting nothing is fine"
    );
    assert_eq!(first.tracker_saved("gitlab"), Ok(false));

    first.tracker_save("gitlab", "glpat-memory-only").unwrap();
    let second = Core::issue_credentials_with(true, false);
    assert_eq!(
        second.tracker_saved("gitlab"),
        Ok(false),
        "a second store shares nothing"
    );
    assert!(second.tracker_token("gitlab").unwrap().is_none());
}

#[cfg(debug_assertions)]
#[test]
fn the_debug_memory_switch_off_is_the_system_store() {
    #[cfg(not(target_os = "macos"))]
    assert_eq!(
        Core::issue_credentials_with(false, false).tracker_saved("gitlab"),
        Err(CredentialError::Unavailable)
    );
    #[cfg(target_os = "macos")]
    let _ = Core::issue_credentials_with(false, false);
}

/// Serializes the process-environment changes the release tests make: `cargo test` runs one binary's
/// tests on parallel threads, and a release build's constructors read neither E2E switch (the readers
/// are `#[cfg(debug_assertions)]`), so the release tests below are the only ones in this binary that
/// touch these variables and they all hold this one guard.
#[cfg(not(debug_assertions))]
static RELEASE_ENV: Mutex<()> = Mutex::new(());

/// A switch set to `1` for as long as this guard lives, with the process's own value put back on
/// drop, including when the store call panics.
#[cfg(not(debug_assertions))]
struct SwitchGuard {
    name: &'static str,
    previous: Option<std::ffi::OsString>,
    _env: std::sync::MutexGuard<'static, ()>,
}

#[cfg(not(debug_assertions))]
impl SwitchGuard {
    fn set(name: &'static str) -> Self {
        let env = RELEASE_ENV
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let previous = std::env::var_os(name);
        // SAFETY: RELEASE_ENV is held across the write until the value is put back, and every test in
        // this binary that reads or writes a switch holds the same guard.
        unsafe { std::env::set_var(name, "1") };
        Self {
            name,
            previous,
            _env: env,
        }
    }
}

#[cfg(not(debug_assertions))]
impl Drop for SwitchGuard {
    fn drop(&mut self) {
        // SAFETY: as in `set`: RELEASE_ENV is still held and the value is put back unchanged.
        match self.previous.take() {
            Some(previous) => unsafe { std::env::set_var(self.name, previous) },
            None => unsafe { std::env::remove_var(self.name) },
        }
    }
}

#[cfg(not(debug_assertions))]
#[test]
fn a_release_build_ignores_the_memory_credentials_variable() {
    // The switch matters only while the store is chosen; the guard puts the process's value back.
    let credentials = {
        let _switch = SwitchGuard::set("ORBYN_E2E_MEMORY_CREDENTIALS");
        Core::issue_credentials()
    };
    #[cfg(not(target_os = "macos"))]
    assert_eq!(
        credentials.tracker_saved("gitlab"),
        Err(CredentialError::Unavailable),
        "the release store is the system store, not the debug memory"
    );
    #[cfg(target_os = "macos")]
    let _ = credentials;
}

#[cfg(debug_assertions)]
#[test]
fn the_debug_no_keychain_switch_answers_every_call_as_a_machine_without_one() {
    // The tracker store: a token cannot be saved, read back or looked up, and nothing is stored.
    let credentials = Core::issue_credentials_with(false, true);
    assert_eq!(
        credentials.tracker_save("gitlab", "glpat-stand-in"),
        Err(CredentialError::Unavailable)
    );
    assert_eq!(
        credentials.tracker_saved("gitlab"),
        Err(CredentialError::Unavailable)
    );
    assert_eq!(
        credentials.tracker_token("gitlab"),
        Err(CredentialError::Unavailable)
    );

    // The environment-set store the library reads: unavailable, so a set reads `planned` and a value
    // write is refused. No value is kept either way.
    let sets = Core::issue_env_sets_with(true);
    assert_eq!(sets.state(), orbyn_contracts::EnvKeychain::Unavailable);
    assert_eq!(
        sets.save("set", "API_TOKEN", "stand-in"),
        Err(EnvError::Unavailable)
    );
    assert_eq!(sets.present("set", "API_TOKEN"), Err(EnvError::Unavailable));

    // The no-keychain switch is the stronger one: with both set, nothing is kept anywhere.
    let both = Core::issue_credentials_with(true, true);
    assert_eq!(
        both.tracker_saved("gitlab"),
        Err(CredentialError::Unavailable)
    );
}

#[cfg(not(debug_assertions))]
#[test]
fn a_release_build_ignores_the_no_keychain_variable() {
    // The switch matters only while the store is chosen; the guard puts the process's value back.
    let sets = {
        let _switch = SwitchGuard::set("ORBYN_E2E_KEYCHAIN_UNAVAILABLE");
        Core::issue_env_sets()
    };
    #[cfg(not(target_os = "macos"))]
    assert_eq!(
        sets.state(),
        orbyn_contracts::EnvKeychain::Unavailable,
        "the release store is the system store, which has no keychain on this platform"
    );
    #[cfg(target_os = "macos")]
    let _ = sets;
}

#[test]
fn antigravity_gemini_and_vertex_keys_round_trip_without_leaking() {
    let (c, _) = store();
    for (engine, expected_env, secret_val) in [
        (
            "antigravity-gemini",
            "GEMINI_API_KEY",
            "AIza-gemini-secret-1",
        ),
        (
            "antigravity-vertex",
            "GOOGLE_API_KEY",
            "AIza-vertex-secret-2",
        ),
    ] {
        assert_eq!(c.status(engine, true), Ok(Status::NotSaved));
        c.save(engine, true, secret_val).unwrap();
        assert_eq!(c.status(engine, true), Ok(Status::Saved));
        let spawn = c.take_for_spawn(engine, true).unwrap().unwrap();
        assert_eq!(spawn.env, expected_env);
        assert_eq!(spawn.expose(), secret_val);
        assert!(!format!("{spawn:?}").contains(secret_val));
        c.remove(engine).unwrap();
        assert_eq!(c.status(engine, true), Ok(Status::NotSaved));
    }
}

#[test]
fn claude_router_token_roundtrip_and_validation() {
    let backend = Arc::new(MemoryBackend::default());
    let creds = Credentials::new(backend, DEV_SERVICE);

    assert_eq!(creds.claude_router_token_saved("claude-work"), Ok(false));
    assert!(
        creds
            .claude_router_token_for_spawn_bound("claude-work", Some("https://router.example.com"))
            .unwrap()
            .is_none()
    );

    assert_eq!(
        creds.claude_router_token_save("bad/id", "sk-router-123"),
        Err(CredentialError::UnknownEngine)
    );
    assert_eq!(
        creds.claude_router_token_save("claude-work", "   "),
        Err(CredentialError::InvalidKey)
    );
    assert_eq!(
        creds.claude_router_token_save("claude-work", "has space"),
        Err(CredentialError::InvalidKey)
    );

    creds
        .claude_router_token_save("claude-work", "  sk-router-secret  ")
        .unwrap();
    assert_eq!(creds.claude_router_token_saved("claude-work"), Ok(true));
    assert_eq!(creds.claude_router_token_saved("claude-other"), Ok(false));

    // A saved token is withheld until its endpoint is bound, and for any other endpoint.
    assert!(
        creds
            .claude_router_token_for_spawn_bound("claude-work", Some("https://router.example.com"))
            .unwrap()
            .is_none()
    );
    let bindings = creds.connection_bindings();
    bindings
        .set(
            "claude-work",
            Some("https://router.example.com"),
            &[crate::credentials::ROUTER_TOKEN_ALIAS.to_owned()],
        )
        .unwrap();
    let secret = creds
        .claude_router_token_for_spawn_bound("claude-work", Some("https://router.example.com/"))
        .unwrap()
        .expect("saved secret");
    assert_eq!(secret.env, "ANTHROPIC_AUTH_TOKEN");
    assert_eq!(secret.expose(), "sk-router-secret");
    assert!(
        !format!("{secret:?}").contains("sk-router-secret"),
        "SpawnSecret Debug must never leak the token"
    );
    assert!(
        creds
            .claude_router_token_for_spawn_bound("claude-work", Some("https://other.example.com"))
            .unwrap()
            .is_none(),
        "the token is never released to a changed endpoint"
    );

    creds.claude_router_token_remove("claude-work").unwrap();
    assert_eq!(creds.claude_router_token_saved("claude-work"), Ok(false));
    assert!(
        creds
            .claude_router_token_for_spawn_bound("claude-work", Some("https://router.example.com"))
            .unwrap()
            .is_none()
    );
}
