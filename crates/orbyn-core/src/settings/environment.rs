//! What the local environment says about itself to its viewers: the theme it
//! publishes and the release channel it was built for. Nothing here identifies a
//! remote environment.

use orbyn_contracts::{EnvironmentTheme, ReleaseChannel};
use tokio::sync::watch;

use crate::app::Core;
use crate::error::Result;
use crate::settings::preferences::stored_preference;
use crate::store::Store;

/// The channel this build belongs to, fixed when it was compiled.
pub fn release_channel() -> ReleaseChannel {
    channel_of(option_env!("ORBYN_CHANNEL"), cfg!(debug_assertions))
}

fn channel_of(named: Option<&str>, debug: bool) -> ReleaseChannel {
    match named {
        Some("nightly") => ReleaseChannel::Nightly,
        Some("dev") => ReleaseChannel::Dev,
        Some("stable") => ReleaseChannel::Stable,
        _ if debug => ReleaseChannel::Dev,
        _ => ReleaseChannel::Stable,
    }
}

pub(crate) fn read_environment_theme(store: &Store) -> Result<Option<EnvironmentTheme>> {
    let name = stored_preference(store, "default_theme", None)?;
    let name = name.as_str().unwrap_or_default();
    if name.is_empty() {
        return Ok(None);
    }
    // A theme saved before set times existed has none; 1 is older than any real
    // time yet newer than a viewer that never applied one, so it applies once.
    let set_at = stored_preference(store, "default_theme_set_at", None)?
        .as_i64()
        .filter(|time| *time > 0)
        .unwrap_or(1);
    Ok(Some(EnvironmentTheme {
        name: name.to_owned(),
        set_at,
    }))
}

pub(crate) fn notify_environment_theme_with(
    store: &Store,
    tx: &watch::Sender<Option<EnvironmentTheme>>,
) {
    let next = match read_environment_theme(store) {
        Ok(next) => next,
        Err(error) => {
            tracing::warn!(%error, "could not read environment theme; preserving current watch state");
            return;
        }
    };
    tx.send_if_modified(|current| {
        let changed = *current != next;
        if changed {
            *current = next;
        }
        changed
    });
}

impl Core {
    /// The machine kind chosen for this environment, if any.
    pub fn environment_icon(&self) -> Result<Option<String>> {
        let icon = self.preference("environment_icon", None)?;
        Ok(icon
            .as_str()
            .filter(|icon| !icon.is_empty())
            .map(str::to_owned))
    }

    /// The published theme, or none while `default_theme` is empty.
    pub fn environment_theme(&self) -> Result<Option<EnvironmentTheme>> {
        read_environment_theme(&self.store)
    }

    /// Subscribes to live updates of the published environment theme.
    pub fn subscribe_environment_theme(&self) -> watch::Receiver<Option<EnvironmentTheme>> {
        self.environment_theme_tx.subscribe()
    }

    pub(crate) fn notify_environment_theme(&self) {
        notify_environment_theme_with(&self.store, &self.environment_theme_tx);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::json;

    use crate::{CoreConfig, app::Core, testing::TempDir};

    fn core(dir: &TempDir) -> Core {
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        Core::open(config).unwrap()
    }

    #[test]
    fn setting_the_theme_stamps_a_newer_time_and_clearing_removes_it() {
        let dir = TempDir::new();
        let core = core(&dir);
        assert!(core.environment_theme().unwrap().is_none());
        let set =
            |value| core.set_preferences(None, &BTreeMap::from([("default_theme".into(), value)]));
        set(json!("dusk")).unwrap();
        let first = core.environment_theme().unwrap().unwrap();
        assert_eq!(first.name, "dusk");
        assert!(first.set_at > 0);
        std::thread::sleep(std::time::Duration::from_millis(5));
        set(json!("dusk")).unwrap();
        let second = core.environment_theme().unwrap().unwrap();
        assert!(
            second.set_at > first.set_at,
            "a repeat set is published again"
        );
        set(serde_json::Value::Null).unwrap();
        assert!(core.environment_theme().unwrap().is_none());
        assert_eq!(
            core.preference("default_theme_set_at", None).unwrap(),
            json!(0)
        );
    }

    #[test]
    fn the_icon_is_a_known_machine_kind() {
        let dir = TempDir::new();
        let core = core(&dir);
        assert_eq!(core.environment_icon().unwrap(), None);
        let set = |value| {
            core.set_preferences(None, &BTreeMap::from([("environment_icon".into(), value)]))
        };
        set(json!("laptop")).unwrap();
        assert_eq!(core.environment_icon().unwrap().as_deref(), Some("laptop"));
        assert!(set(json!("toaster")).is_err());
        set(json!("")).unwrap();
        assert_eq!(core.environment_icon().unwrap(), None);
    }

    #[test]
    fn a_named_channel_wins_and_debug_builds_are_dev() {
        use super::channel_of;
        use orbyn_contracts::ReleaseChannel;
        assert_eq!(channel_of(Some("nightly"), false), ReleaseChannel::Nightly);
        assert_eq!(channel_of(Some("stable"), true), ReleaseChannel::Stable);
        assert_eq!(channel_of(None, true), ReleaseChannel::Dev);
        assert_eq!(channel_of(Some("other"), false), ReleaseChannel::Stable);
    }

    #[test]
    fn a_theme_saved_without_a_time_is_still_published_newer_than_never() {
        let dir = TempDir::new();
        let core = core(&dir);
        core.store
            .change_settings(|_| {
                Ok((
                    (),
                    vec![crate::store::scoped_settings::SettingWrite::Global {
                        key: "pref:default_theme".into(),
                        value: Some("\"dark\"".into()),
                    }],
                ))
            })
            .unwrap();
        assert_eq!(core.environment_theme().unwrap().unwrap().set_at, 1);
    }

    #[test]
    fn the_time_is_the_services_and_names_are_checked() {
        let dir = TempDir::new();
        let core = core(&dir);
        let write = |key: &str, value| {
            core.set_preferences(None, &BTreeMap::from([(key.to_owned(), value)]))
        };
        assert!(write("default_theme_set_at", json!(9)).is_err());
        for bad in ["Dark", "dusk ", "a--b", "../x"] {
            assert!(write("default_theme", json!(bad)).is_err(), "{bad}");
        }
        for good in ["", "system", "dark", "my-theme-2"] {
            write("default_theme", json!(good)).unwrap();
        }
    }

    #[tokio::test]
    async fn subscribe_environment_theme_pushes_on_global_changes_and_suppresses_clear() {
        use std::time::Duration;

        use orbyn_contracts::{
            PreferenceEdit, ProjectScopesQuery, ScopedPreferencesChange, ScopedPreferencesQuery,
        };

        let dir = TempDir::new();
        let core = core(&dir);
        let mut rx = core.subscribe_environment_theme();
        assert!(rx.borrow_and_update().is_none());

        // 1. Global set_preferences wakes immediately with the new theme.
        core.set_preferences(
            None,
            &BTreeMap::from([("default_theme".into(), json!("paper"))]),
        )
        .unwrap();
        tokio::time::timeout(Duration::from_millis(200), rx.changed())
            .await
            .expect("set_preferences wakes subscriber")
            .unwrap();
        assert_eq!(rx.borrow_and_update().as_ref().unwrap().name, "paper");

        // 2. Unrelated preference writes do not wake the subscriber.
        core.set_preferences(
            None,
            &BTreeMap::from([("branch_name_prefix".into(), json!("feat"))]),
        )
        .unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(50), rx.changed())
                .await
                .is_err(),
            "unrelated preference must not notify theme subscribers"
        );

        // 3. Clearing to None updates watch state to None, and a repeat clear is suppressed.
        core.set_preferences(
            None,
            &BTreeMap::from([("default_theme".into(), serde_json::Value::Null)]),
        )
        .unwrap();
        tokio::time::timeout(Duration::from_millis(200), rx.changed())
            .await
            .expect("clear wakes watch channel to None")
            .unwrap();
        assert!(rx.borrow_and_update().is_none());

        core.set_preferences(
            None,
            &BTreeMap::from([("default_theme".into(), serde_json::Value::Null)]),
        )
        .unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(50), rx.changed())
                .await
                .is_err(),
            "repeat clear to None must be suppressed"
        );

        // 4. Re-setting via change_scoped_preferences (global scope) wakes subscribers.
        let root = crate::testing::library(&dir.path().join("library"));
        core.workspace
            .setup(orbyn_contracts::WorkspaceSetup {
                url: None,
                adopt_path: Some(root.to_string_lossy().into_owned()),
            })
            .await
            .unwrap();
        let scoped = core
            .scoped_preferences(&ScopedPreferencesQuery {
                scope: ProjectScopesQuery::default(),
                keys: vec!["default_theme".into()],
            })
            .await
            .unwrap();
        let revision = scoped.rows[0].revision.clone();
        core.change_scoped_preferences(&ScopedPreferencesChange {
            scope: ProjectScopesQuery::default(),
            membership_version: scoped.catalog.version,
            if_match: BTreeMap::from([("default_theme".into(), revision)]),
            edits: BTreeMap::from([(
                "default_theme".into(),
                PreferenceEdit::Set {
                    value: json!("dusk"),
                },
            )]),
        })
        .await
        .unwrap();
        tokio::time::timeout(Duration::from_millis(200), rx.changed())
            .await
            .expect("change_scoped_preferences wakes subscriber")
            .unwrap();
        assert_eq!(rx.borrow_and_update().as_ref().unwrap().name, "dusk");
    }

    #[test]
    fn notify_environment_theme_preserves_state_on_store_error() {
        let dir = crate::testing::TempDir::new();
        let store = crate::store::Store::open(&dir.path().join("orbyn.sqlite3"), "e").unwrap();
        let initial = Some(orbyn_contracts::EnvironmentTheme {
            name: "dusk".into(),
            set_at: 42,
        });
        let (tx, rx) = tokio::sync::watch::channel(initial.clone());
        store
            .writer_for_test()
            .execute_batch("DROP TABLE settings")
            .unwrap();
        super::notify_environment_theme_with(&store, &tx);
        assert_eq!(*rx.borrow(), initial);
    }
}
