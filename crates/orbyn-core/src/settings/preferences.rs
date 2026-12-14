//! Settings beyond `ServerSettings`, each with a default, and project overrides for
//! the ones a project may set for itself. A key not listed here cannot be stored,
//! and a value of the wrong shape is refused. Reading resolves project, then global,
//! then the project file for its supported keys, then default. Provider
//! environments and tokens are left out under rule 1.

use std::collections::{BTreeMap, BTreeSet};

use orbyn_contracts::{ModelSelection, PreferenceView};

mod scoped;
mod worktree_cleanup;
use serde_json::{Value, json};
pub(crate) use worktree_cleanup::WorktreeRules;

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::source_control::forge::ALL_FORGES;
use crate::store::{AuditRecord, Store};

#[derive(Clone, Copy)]
enum Kind {
    Bool,
    Text,
    Number,
    OneOf(&'static [&'static str]),
    List,
    Object,
    Days,
}

struct Definition {
    key: &'static str,
    kind: Kind,
    default: fn() -> Value,
    project: bool,
}

macro_rules! defs {
    ($($key:literal $kind:expr, $default:tt, $project:literal;)*) => {
        &[$(Definition { key: $key, kind: $kind, default: || json!($default), project: $project },)*]
    };
}

const BACKGROUND: &[&str] = &["balanced", "saver", "performance"];
const STREAMING: &[&str] = &["paragraph", "turn"];
const SUBMODULES: &[&str] = &["recursive", "top-level", "none", "top_level", "skip"];

/// Preserve older stored values without exposing their retired wire spellings.
pub(crate) fn submodule_mode(value: &str) -> &str {
    match value {
        "top_level" => "top-level",
        "skip" => "none",
        value => value,
    }
}

fn normalized(key: &str, value: Value) -> Value {
    if key == "worktree_submodules"
        && let Some(text) = value.as_str()
    {
        return json!(submodule_mode(text));
    }
    // A shipped build keeps the switch off (H27, `refuse_agent_device_access`), so a stored
    // true resolves off unless the debug E2E override allows the switch.
    if key == "enable_agent_device_access"
        && value.as_bool() == Some(true)
        && !agent_device_access_override()
    {
        return json!(false);
    }
    value
}

/// A debug build started with `ORBYN_E2E_AGENT_DEVICE_ACCESS=1` lets the switch turn on, so the
/// real end-to-end spec can run the agent-device path. A release build never reads the variable:
/// the whole function is compiled to `false`, so the shipped setting stays refused.
#[cfg(debug_assertions)]
pub(crate) fn agent_device_access_override() -> bool {
    override_on(
        std::env::var("ORBYN_E2E_AGENT_DEVICE_ACCESS")
            .ok()
            .as_deref(),
    )
}

#[cfg(debug_assertions)]
fn override_on(value: Option<&str>) -> bool {
    value == Some("1")
}

#[cfg(not(debug_assertions))]
pub(crate) fn agent_device_access_override() -> bool {
    false
}
/// Machine kinds the local environment can be shown as; empty is the plain monitor.
pub(crate) const ENVIRONMENT_ICONS: &[&str] = &["", "laptop", "desktop", "tower", "server"];
const QUIT: &[&str] = &["direct", "hold", "double_press"];
const NAMING: &[&str] = &["static", "semantic", "custom"];
const ENV_MODE: &[&str] = &["local", "worktree"];
const MERGE: &[&str] = &["", "merge", "squash", "rebase"];
const IDLE: &[&str] = &["on_return", "before_cache_expiry", "never"];

const DEFINITIONS: &[Definition] = defs![
    "response_streaming_mode" Kind::OneOf(STREAMING), "paragraph", false;
    "enable_provider_update_checks" Kind::Bool, true, false;
    "continue_threads_after_update" Kind::Bool, true, true;
    "enable_agent_browser_access" Kind::Bool, true, true;
    "preview_zoom" Kind::Number, 1, false;
    "preview_appearance" Kind::OneOf(&["system", "light", "dark"]), "system", false;
    "preview_profiles" Kind::List, [], false;
    "open_web_links_in_app" Kind::Bool, false, false;
    "enable_agent_device_access" Kind::Bool, false, true;
    "auto_settle_after_days" Kind::Days, 3, true;
    "auto_settle_on_merge" Kind::Bool, true, true;
    "auto_settle_keep_pull_requests" Kind::Bool, false, true;
    "auto_pull" Kind::Bool, false, true;
    "task_skip_near_limit" Kind::Bool, false, false;
    "poll_pull_requests" Kind::Bool, true, false;
    "default_project_scripts" Kind::List, [], true;
    "default_model" Kind::Text, "", true;
    "prefer_saved_login" Kind::Bool, false, false;
    "warm_next_turn" Kind::Bool, false, false;
    "app_update_mode" Kind::OneOf(&["automatic", "notify", "off"]), "notify", false;
    "keep_awake_during_runs" Kind::Bool, true, false;
    "terminal_attention_enabled" Kind::Bool, true, false;
    "terminal_attention_quiet_seconds" Kind::Number, 20, false;
    "quit_confirmation" Kind::OneOf(QUIT), "direct", false;
    "default_engine" Kind::Text, "", true;
    "default_effort" Kind::Text, "", true;
    "default_model_options" Kind::Object, {}, true;
    "fallback_model" Kind::Text, "", true;
    "default_permission_mode" Kind::OneOf(&["supervised", "auto_edits", "auto", "full_access"]), "full_access", false;
    "default_thread_env_mode" Kind::OneOf(ENV_MODE), "local", false;
    "new_worktrees_start_from_origin" Kind::Bool, true, true;
    "worktree_submodules" Kind::OneOf(SUBMODULES), "recursive", true;
    "add_project_base_directory" Kind::Text, "", false;
    "text_generation_model" Kind::Text, "", true;
    "text_generation_models" Kind::Object, {}, true;
    "auto_thread_titles" Kind::Bool, true, true;
    "project_title_instructions" Kind::Text, "", true;
    "branch_naming_mode" Kind::OneOf(NAMING), "static", true;
    "branch_name_prefix" Kind::Text, "feat", true;
    "branch_name_instructions" Kind::Text, "", true;
    "orbyn_coauthor_attribution" Kind::Bool, true, true;
    "remove_agent_credits_on_merge" Kind::Bool, false, true;
    "source_control_writing_style" Kind::Object, {}, true;
    "disabled_source_control_hosts" Kind::List, [], false;
    "review_guides_enabled" Kind::Bool, false, true;
    "review_guide_instructions" Kind::Text, "", true;
    "review_guide_model" Kind::Text, "", true;
    "pull_request_merge_method" Kind::OneOf(MERGE), "", true;
    "compact_idle_threads" Kind::Bool, false, false;
    "idle_compaction" Kind::OneOf(IDLE), "never", false;
    "snooze_limited_threads" Kind::Bool, false, false;
    "auto_resume_limited_threads" Kind::Bool, false, false;
    "background_activity_profile" Kind::OneOf(BACKGROUND), "balanced", false;
    "automatic_git_fetch_minutes" Kind::Number, 5, false;
    "provider_health_refresh_minutes" Kind::Number, 5, false;
    "default_theme" Kind::Text, "", false;
    "default_theme_set_at" Kind::Number, 0, false;
    "environment_icon" Kind::OneOf(ENVIRONMENT_ICONS), "", false;
    "observability" Kind::Object, {}, false;
    "storage_cleanup" Kind::Object, {}, true;
    "worktree_cleanup" Kind::Object, {}, true;
    "favorite_models" Kind::List, [], false;
    "hidden_models" Kind::List, [], false;
    "model_order" Kind::List, [], false;
    "custom_models" Kind::List, [], false;
    "disabled_engines" Kind::List, [], true;
    "provider_instances" Kind::List, [], false;
    "crew_digest" Kind::Object, {"time": "17:00"}, false;
    "crew_turn_budget" Kind::Number, 0, false;
    "crew_min_free_gb" Kind::Number, 5, false;
    "crew_backtest_settings" Kind::Object, {}, true;
    "claude_engine_path" Kind::OneOf(&["sdk", "cli"]), "sdk", false;
];

/// Which path Claude runs take: `sdk` (the engine host, the default) or `cli`. Read at each run's start.
pub(crate) const CLAUDE_ENGINE_PATH: &str = "claude_engine_path";

/// The daily digest's send time (issue #806): a Person route stores it, and the Crew watch reads it.
pub(crate) const CREW_DIGEST: &str = "crew_digest";

/// The crew-wide turn budget's catalog key. Its value is whole turns; 0 is no crew budget.
pub(crate) const CREW_TURN_BUDGET: &str = "crew_turn_budget";

/// The whole free gigabytes (1 to 500) a Crew worker needs on the lead thread's volume.
pub(crate) const CREW_MIN_FREE_GB: &str = "crew_min_free_gb";

/// Catalog key `crew_backtest_settings` (lanes, per-engine token caps, history days).
pub(crate) const CREW_BACKTEST_SETTINGS: &str = "crew_backtest_settings";

/// Keys the service writes itself; a client edit names them only through their owner.
const SERVICE_OWNED: &[&str] = &["default_theme_set_at", CREW_BACKTEST_SETTINGS];

/// The minutes-apart settings whose field in Settings › General shows a minimum of 1.
const BACKGROUND_INTERVALS: [&str; 2] = [
    "automatic_git_fetch_minutes",
    "provider_health_refresh_minutes",
];

/// The fewest minutes those fields accept, matching the `min` each row draws.
const INTERVAL_MIN_MINUTES: f64 = 1.0;

/// A catalog key a client may write.
fn writable(key: &str) -> Result<&'static Definition> {
    if SERVICE_OWNED.contains(&key) {
        return Err(CoreError::Invalid(format!("{key} is set by the service.")));
    }
    definition(key)
}

/// Agent device access (H27) is built and enforced: the shim's token routes, the person's answer, revoke and pause
/// routes and the state read all exist, and every request re-reads this switch and the H21 install at use time. What
/// a shipped build still withholds is switching it on, so a write that would turn it on is refused instead of kept.
/// Still open: the third-party `agent-device` CLI has only run as a stand-in, never against a real device, and
/// Windows shells have no shim, so they stay ungated.
fn refuse_agent_device_access(key: &str, value: &Value) -> Result<()> {
    if key == "enable_agent_device_access"
        && value.as_bool() == Some(true)
        && !agent_device_access_override()
    {
        return Err(CoreError::Invalid(
            "Agent device access is built, but this build keeps it off. It has not run on a real device yet.".into(),
        ));
    }
    Ok(())
}

/// A source-control host is a known forge id, and a host can be listed only once.
fn validate_disabled_source_control_hosts(value: &Value) -> Result<()> {
    let Some(hosts) = value.as_array() else {
        return Ok(());
    };
    let mut seen = BTreeSet::new();
    for host in hosts {
        let Some(id) = host.as_str() else {
            return Err(CoreError::Invalid(
                "Every source-control host is a forge id, like github.".into(),
            ));
        };
        if !ALL_FORGES.iter().any(|forge| forge.id() == id) {
            return Err(CoreError::Invalid(format!(
                "Unknown source-control host {id}."
            )));
        }
        if !seen.insert(id) {
            return Err(CoreError::Invalid(format!(
                "The source-control host {id} is listed twice."
            )));
        }
    }
    Ok(())
}

/// A theme name is a scheme or a preset id: short lowercase words joined by hyphens.
fn theme_name(value: &Value) -> bool {
    value.as_str().is_some_and(|name| {
        name.is_empty()
            || (name.len() <= 64
                && name.split('-').all(|part| {
                    !part.is_empty()
                        && part
                            .bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                }))
    })
}

fn definition(key: &str) -> Result<&'static Definition> {
    DEFINITIONS
        .iter()
        .find(|definition| definition.key == key)
        .ok_or_else(|| CoreError::Invalid(format!("Unknown setting {key}.")))
}

/// `auto_every_days` is a whole number of days from 1 through 90, or null/absent
/// for Off. Other storage-cleanup keys stay forward-compatible objects.
fn validate_storage_cleanup(value: &Value) -> Result<()> {
    let Some(days) = value.get("auto_every_days") else {
        return Ok(());
    };
    if days.is_null() || days.as_u64().is_some_and(|days| (1..=90).contains(&days)) {
        return Ok(());
    }
    Err(CoreError::Invalid(
        "That is not a valid value for storage_cleanup.".into(),
    ))
}

fn check(definition: &Definition, value: &Value) -> Result<()> {
    let fits = match definition.kind {
        Kind::Bool => value.is_boolean(),
        Kind::Text => value.is_string(),
        Kind::Number => value.as_f64().is_some_and(|number| number >= 0.0),
        Kind::OneOf(choices) => value.as_str().is_some_and(|text| choices.contains(&text)),
        Kind::List => value.is_array(),
        Kind::Object => value.is_object(),
        Kind::Days => {
            value.is_null() || value.as_u64().is_some_and(|days| (1..=365).contains(&days))
        }
    };
    if fits && definition.key == "worktree_cleanup" {
        worktree_cleanup::validate(value)?;
    }
    if fits && definition.key == "storage_cleanup" {
        validate_storage_cleanup(value)?;
    }
    if fits && definition.key == "default_theme" && !theme_name(value) {
        return Err(CoreError::Invalid(
            "A theme is system, light, dark or a theme id.".into(),
        ));
    }
    if fits && definition.key == "default_project_scripts" {
        crate::project::project_file::validate_scripts(value)?;
    }
    if fits && definition.key == "source_control_writing_style" {
        crate::source_control::scm::writing::validate_style(value)?;
    }
    if fits && definition.key == "disabled_source_control_hosts" {
        validate_disabled_source_control_hosts(value)?;
    }
    if fits && definition.key == CREW_DIGEST && digest_schedule(value).is_none() {
        return Err(CoreError::Invalid(
            "A digest time is HH:MM and an offset in minutes east of UTC, like 17:00 and 660."
                .into(),
        ));
    }
    if fits && definition.key == "default_model_options" && !model_options(value) {
        return Err(CoreError::Invalid(
            "Model options are option ids with one value each, and effort is set on its own."
                .into(),
        ));
    }
    if fits && definition.key == crate::agents::text_models::SETTING {
        crate::agents::text_models::validate_syntax(value)?;
    }
    if fits && definition.key == CREW_TURN_BUDGET && value.as_u64().is_none() {
        // Whole turns only: a fraction could never be spent, and 0 is no crew-wide budget.
        return Err(CoreError::Invalid(
            "A crew turn budget is a whole number of turns, or 0 for no budget.".into(),
        ));
    }
    if fits && definition.key == CREW_BACKTEST_SETTINGS {
        crate::crew::backtest::validate_settings_value(value)?;
    }
    if definition.key == CREW_MIN_FREE_GB
        && value
            .as_u64()
            .is_none_or(|gigabytes| !(1..=500).contains(&gigabytes))
    {
        // Whole gigabytes from 1 to 500; an old install's 0 no longer switches the floor off.
        return Err(CoreError::Invalid("Enter a number from 1 to 500.".into()));
    }
    if fits && definition.key == crate::agents::attention::QUIET_PREFERENCE {
        let allowed = value.as_u64().is_some_and(|seconds| {
            (crate::agents::attention::QUIET_MIN_SECS..=crate::agents::attention::QUIET_MAX_SECS)
                .contains(&seconds)
        });
        if !allowed {
            return Err(CoreError::Invalid(
                "Quiet time is a whole number of seconds from 10 to 120.".into(),
            ));
        }
    }
    if fits
        && BACKGROUND_INTERVALS.contains(&definition.key)
        && value
            .as_f64()
            .is_some_and(|minutes| minutes < INTERVAL_MIN_MINUTES)
    {
        // The rows in Settings show `min: 1` on their fields; a client that sends 0
        // would be stored and read back as a pause the field cannot show.
        return Err(CoreError::Invalid(format!(
            "The shortest background interval is {INTERVAL_MIN_MINUTES} minute."
        )));
    }
    if fits {
        Ok(())
    } else {
        Err(CoreError::Invalid(format!(
            "That is not a valid value for {}.",
            definition.key
        )))
    }
}

/// The daily digest's stored send time: `(hour, minute, offset minutes east of UTC)`.
/// `None` when the value is not a digest schedule at all. The offset is `None` until a person first
/// saves; a schedule with no offset sends nothing, because "17:00 local" cannot be resolved.
pub(crate) fn digest_schedule(value: &Value) -> Option<(u8, u8, Option<i32>)> {
    let object = value.as_object()?;
    if object
        .keys()
        .any(|key| key != "time" && key != "utc_offset_minutes")
    {
        return None;
    }
    let (hour, minute) = object.get("time")?.as_str()?.split_once(':')?;
    let (hour, minute) = (hour.parse::<u8>().ok()?, minute.parse::<u8>().ok()?);
    if hour > 23 || minute > 59 {
        return None;
    }
    let offset = match object.get("utc_offset_minutes") {
        None | Some(Value::Null) => None,
        Some(offset) => {
            let minutes = i32::try_from(offset.as_i64()?).ok()?;
            let seconds = minutes.checked_mul(60)?;
            time::UtcOffset::from_whole_seconds(seconds).ok()?;
            Some(minutes)
        }
    };
    Some((hour, minute, offset))
}

/// Default model options: short option ids, each with one value, and never effort,
/// which `default_effort` holds.
fn model_options(value: &Value) -> bool {
    value.as_object().is_some_and(|options| {
        options.len() <= 32
            && options.iter().all(|(id, value)| {
                !id.is_empty()
                    && id.len() <= 128
                    && id != crate::agents::selection::EFFORT
                    && value
                        .as_str()
                        .is_some_and(|text| !text.is_empty() && text.len() <= 128)
            })
    })
}

/// Every key in the catalog, for checks that must cover all of them.
#[cfg(test)]
pub(crate) fn catalog_keys() -> impl Iterator<Item = &'static str> {
    DEFINITIONS.iter().map(|definition| definition.key)
}

/// Whether `value` is valid for `key`: the same check a local write gets, for a value
/// that arrives from a synced device.
pub(crate) fn check_synced(key: &str, value: &Value) -> Result<()> {
    check(definition(key)?, value)
}

/// The writes for one person-level value that arrived from a synced device: the same
/// preparation a local write gets, so `default_theme` is stamped as applied here.
pub(crate) fn prepare_synced_write(
    writes: &mut Vec<crate::store::scoped_settings::SettingWrite>,
    key: &str,
    value: Option<&Value>,
) {
    scoped::prepare_write(writes, key, None, value);
}

fn setting_key(key: &str) -> String {
    format!("pref:{key}")
}

/// Every setting as it applies globally, or in `project_id`.
pub(crate) fn stored_preferences(
    store: &Store,
    project_id: Option<&str>,
) -> Result<Vec<PreferenceView>> {
    stored_preferences_from_file(store, project_id, None)
}

/// Runtime consumers may resolve the file in a thread's actual worktree while
/// keeping the same project/environment precedence as the settings UI.
pub(crate) fn stored_preferences_from_file(
    store: &Store,
    project_id: Option<&str>,
    file: Option<&orbyn_contracts::ProjectFileView>,
) -> Result<Vec<PreferenceView>> {
    let snapshot = store.settings_snapshot()?;
    // A no-project thread has a hidden scratch row for run ownership. Its
    // settings are environment defaults; it is not a selectable project scope.
    let project_id = match project_id {
        Some(id) if !snapshot.projects.iter().any(|project| project.id == id) => {
            if store.project(id)?.scratch {
                None
            } else {
                return Err(CoreError::NotFound("project".into()));
            }
        }
        id => id,
    };
    let files = if file.is_some() {
        BTreeMap::new()
    } else {
        scoped::observe_files(&snapshot, project_id)?
    };
    scoped::resolved_views_from_file(&snapshot, &files, project_id, file)
}

/// One setting's effective value.
pub(crate) fn stored_preference(
    store: &Store,
    key: &str,
    project_id: Option<&str>,
) -> Result<Value> {
    stored_preferences(store, project_id)?
        .into_iter()
        .find(|view| view.key == key)
        .map(|view| view.value)
        .ok_or_else(|| CoreError::Invalid(format!("Unknown setting {key}.")))
}

impl Core {
    pub(crate) fn project_lifecycle_settings(
        &self,
    ) -> Result<BTreeMap<String, (Option<i64>, bool)>> {
        let snapshot = self.store.settings_snapshot()?;
        snapshot
            .projects
            .iter()
            .map(|project| {
                let views = scoped::resolved_views(&snapshot, &BTreeMap::new(), Some(&project.id))?;
                let value = |key: &str| {
                    &views
                        .iter()
                        .find(|view| view.key == key)
                        .expect("fixed catalog")
                        .value
                };
                let days = value("auto_settle_after_days")
                    .as_i64()
                    .map(|days| days * 24 * 60 * 60);
                Ok((
                    project.id.clone(),
                    (
                        days,
                        value("auto_settle_keep_pull_requests") == &json!(true),
                    ),
                ))
            })
            .collect()
    }

    /// Every setting as it applies globally, or in `project_id`.
    pub fn preferences(&self, project_id: Option<&str>) -> Result<Vec<PreferenceView>> {
        stored_preferences(&self.store, project_id)
    }

    /// One setting's effective value.
    pub fn preference(&self, key: &str, project_id: Option<&str>) -> Result<Value> {
        stored_preference(&self.store, key, project_id)
    }

    /// Validates every value, then commits all preference changes in one transaction.
    pub fn set_preferences(
        &self,
        project_id: Option<&str>,
        values: &BTreeMap<String, Value>,
    ) -> Result<()> {
        if let Some(id) = project_id {
            self.store.project(id)?;
        }
        for (key, value) in values {
            let definition = writable(key)?;
            if project_id.is_some() && !definition.project {
                return Err(CoreError::Invalid(format!("{key} is not set per project.")));
            }
            if key == CREW_MIN_FREE_GB && value.is_null() {
                return Err(CoreError::Invalid("Enter a number from 1 to 500.".into()));
            }
            if !value.is_null() {
                check(definition, value)?;
                refuse_agent_device_access(key, value)?;
                if key == crate::agents::text_models::SETTING {
                    crate::agents::text_models::check_offered(&self.engines, value)?;
                }
            }
            if key == crate::agents::engines::instances::PREFERENCE && !value.is_null() {
                let list = crate::agents::engines::instances::parse(value)?;
                self.engines.check_instances(&list)?;
            }
        }
        // The whole batch has passed, so a refused batch never leaves a change in the log.
        if let Some(floor) = values.get(CREW_MIN_FREE_GB) {
            self.store.append_audit(&AuditRecord {
                actor: "user".into(),
                action: "crew.disk_floor.set".into(),
                target: "crew_min_free_gb".into(),
                decision: None,
                source: "user".into(),
                thread_id: None,
                run_id: None,
                detail: json!({"gb": floor}),
            })?;
        }
        let _cleanup_policy =
            self.cleanup_policy_write(values.keys().map(String::as_str), project_id.is_none())?;
        let gate = values
            .contains_key(crate::agents::engines::instances::PREFERENCE)
            .then(|| self.engines.configuration_gate())
            .transpose()?;
        self.store.change_settings(|snapshot| {
            if let Some(id) = project_id
                && !snapshot.projects.iter().any(|project| project.id == id)
            {
                return Err(CoreError::NotFound("project".into()));
            }
            let mut writes = Vec::new();
            for (key, value) in values {
                scoped::prepare_write(
                    &mut writes,
                    key,
                    project_id,
                    (!value.is_null()).then_some(value),
                );
            }
            Ok(((), writes))
        })?;
        drop(gate);
        if project_id.is_none() && values.contains_key("default_theme") {
            self.notify_environment_theme();
        }
        self.apply_login_preference()
    }

    /// Owner-only write for `CREW_BACKTEST_SETTINGS` (`SERVICE_OWNED` keeps generic preference routes and MCP tools out).
    pub(crate) fn set_crew_backtest_settings_internal(
        &self,
        project_id: &str,
        value: Value,
    ) -> Result<()> {
        let definition = definition(CREW_BACKTEST_SETTINGS)?;
        check(definition, &value)?;
        self.store.project(project_id)?;
        let audit = crate::crew::backtest::settings_audit_record(project_id, &value);
        self.store.append_audit(&audit)?;
        self.store.change_settings(|snapshot| {
            if !snapshot
                .projects
                .iter()
                .any(|project| project.id == project_id)
            {
                return Err(CoreError::NotFound("project".into()));
            }
            let mut writes = Vec::new();
            scoped::prepare_write(
                &mut writes,
                CREW_BACKTEST_SETTINGS,
                Some(project_id),
                Some(&value),
            );
            Ok(((), writes))
        })
    }

    /// Spawning has no store, so this preference is handed to it directly.
    pub(crate) fn apply_login_preference(&self) -> Result<()> {
        let prefer = self.preference("prefer_saved_login", None)?;
        crate::host::child_env::set_prefer_saved_login(prefer == json!(true));
        Ok(())
    }

    /// The project's default model with its effort and options, when it applies to
    /// this engine. Effort and options belong to that model and to no other.
    pub fn project_default_selection(
        &self,
        engine: &str,
        project_id: &str,
    ) -> Result<Option<ModelSelection>> {
        let text = |key: &str| -> Result<String> {
            Ok(self
                .preference(key, Some(project_id))?
                .as_str()
                .unwrap_or_default()
                .to_owned())
        };
        let default_engine = text("default_engine")?;
        let model = text("default_model")?;
        if !(default_engine.is_empty() || default_engine == engine) || model.is_empty() {
            return Ok(None);
        }
        let effort = text("default_effort")?;
        let options = self
            .preference("default_model_options", Some(project_id))?
            .as_object()
            .map(|options| {
                options
                    .iter()
                    .filter_map(|(id, value)| Some((id.clone(), value.as_str()?.to_owned())))
                    .collect()
            })
            .unwrap_or_default();
        Ok(Some(ModelSelection {
            model: Some(model),
            effort: (!effort.is_empty()).then_some(effort),
            options,
        }))
    }

    /// Refuses an engine this project turned off.
    pub fn check_engine_enabled(&self, engine: &str, project_id: &str) -> Result<()> {
        self.engines.check_enabled(engine)?;
        let disabled = self.preference("disabled_engines", Some(project_id))?;
        let off = disabled
            .as_array()
            .is_some_and(|list| list.iter().any(|item| item.as_str() == Some(engine)));
        if off {
            return Err(CoreError::Invalid(format!(
                "{} is turned off for this project.",
                self.engines.display_name(engine)
            )));
        }
        Ok(())
    }

    /// The engine's models with custom ones added and hidden ones removed, in the
    /// saved order, then the engine's own.
    pub async fn engine_models(
        &self,
        id: &str,
        refresh: bool,
    ) -> Result<orbyn_contracts::EngineModels> {
        let mut models = self.engines.models(id, refresh).await?;
        let list = |key: &str| -> Result<Vec<Value>> {
            Ok(self
                .preference(key, None)?
                .as_array()
                .cloned()
                .unwrap_or_default())
        };
        for custom in list("custom_models")? {
            let field = |key: &str| custom.get(key).and_then(Value::as_str);
            let (Some(engine), Some(model)) = (field("engine"), field("id")) else {
                continue;
            };
            if engine == id && !models.models.iter().any(|known| known.id == model) {
                models.models.push(orbyn_contracts::ModelInfo {
                    id: model.to_owned(),
                    label: field("label").unwrap_or(model).to_owned(),
                    description: None,
                    is_default: false,
                    custom: true,
                    options: Vec::new(),
                    input_modalities: Vec::new(),
                    upgrade: None,
                });
            }
        }
        let named = |model: &str| json!(format!("{id}:{model}"));
        let hidden = list("hidden_models")?;
        models
            .models
            .retain(|model| !hidden.contains(&named(&model.id)));
        let order = list("model_order")?;
        models.models.sort_by_key(|model| {
            order
                .iter()
                .position(|entry| *entry == named(&model.id))
                .unwrap_or(usize::MAX)
        });
        let remembered = self.store.remembered_selection(id)?;
        models.remembered =
            (!crate::agents::selection::is_empty(&remembered)).then_some(remembered);
        Ok(models)
    }
}

#[cfg(test)]
/// The call refused the value with exactly this message.
fn invalid<T>(result: Result<T>, message: &str) {
    match result {
        Err(CoreError::Invalid(got)) => {
            assert_eq!(got, message)
        }
        Err(other) => panic!("refused with {other:?}, not {message}"),
        Ok(_) => panic!("accepted what must be refused: {message}"),
    }
}

#[cfg(test)]
mod tests {
    use super::invalid;
    use super::*;

    #[test]
    fn scoped_edits_are_explicit_and_null_is_only_a_nullable_value() {
        use orbyn_contracts::{PreferenceEdit, ScopedPreferencesQuery};
        assert!(serde_json::from_value::<PreferenceEdit>(json!({"op":"set"})).is_err());
        assert!(
            serde_json::from_value::<PreferenceEdit>(json!({"op":"inherit","value":null})).is_err()
        );
        assert!(serde_json::from_value::<ScopedPreferencesQuery>(json!({})).is_err());
        assert!(serde_json::from_value::<ScopedPreferencesQuery>(json!({"scope":null})).is_err());
        assert!(check(definition("auto_settle_after_days").unwrap(), &Value::Null).is_ok());
        invalid(
            check(definition("auto_pull").unwrap(), &Value::Null),
            "That is not a valid value for auto_pull.",
        );
    }

    #[test]
    fn a_crew_turn_budget_is_whole_turns_or_none() {
        let budget = definition(CREW_TURN_BUDGET).unwrap();
        assert!(check(budget, &json!(0)).is_ok(), "0 is no crew budget");
        assert!(check(budget, &json!(30)).is_ok());
        invalid(
            check(budget, &json!(1.5)),
            "A crew turn budget is a whole number of turns, or 0 for no budget.",
        );
        invalid(
            check(budget, &json!("30")),
            "That is not a valid value for crew_turn_budget.",
        );
        invalid(
            check(budget, &json!(-1)),
            "That is not a valid value for crew_turn_budget.",
        );
    }

    #[test]
    fn a_crew_disk_floor_defaults_to_five_gigabytes() {
        assert_eq!((definition(CREW_MIN_FREE_GB).unwrap().default)(), json!(5));
    }

    #[test]
    fn a_crew_disk_floor_is_whole_gigabytes_from_one_to_five_hundred() {
        let floor = definition(CREW_MIN_FREE_GB).unwrap();
        for good in [1, 5, 500] {
            assert!(check(floor, &json!(good)).is_ok(), "{good}");
        }
        for bad in [json!(0), json!(501), json!(-1), json!(1.5)] {
            let error = check(floor, &bad).unwrap_err();
            assert!(
                matches!(
                    &error,
                    CoreError::Invalid(message) if message == "Enter a number from 1 to 500."
                ),
                "{bad}: {error:?}"
            );
        }
    }

    #[test]
    fn a_background_interval_is_at_least_a_minute() {
        for key in BACKGROUND_INTERVALS {
            let interval = definition(key).unwrap();
            invalid(
                check(interval, &json!(0)),
                "The shortest background interval is 1 minute.",
            );
            invalid(
                check(interval, &json!(-5)),
                &format!("That is not a valid value for {key}."),
            );
            assert!(
                check(interval, &json!(1)).is_ok(),
                "{key} refused its own min"
            );
            assert!(
                check(interval, &json!(5)).is_ok(),
                "{key} refused a normal value"
            );
        }
    }

    #[test]
    fn defaults_fit_their_own_rules_and_keys_are_unique() {
        for definition in DEFINITIONS {
            check(definition, &(definition.default)()).unwrap();
            let same = DEFINITIONS
                .iter()
                .filter(|d| d.key == definition.key)
                .count();
            assert_eq!(same, 1, "{}", definition.key);
        }
    }

    #[test]
    fn the_claude_engine_path_defaults_to_sdk_and_takes_only_sdk_or_cli() {
        let path = definition(CLAUDE_ENGINE_PATH).unwrap();
        assert_eq!((path.default)(), json!("sdk"));
        assert!(!path.project, "one choice for the whole computer");
        assert!(check(path, &json!("cli")).is_ok());
        assert!(check(path, &json!("sdk")).is_ok());
        for bad in [json!("auto"), json!(""), json!(true), json!(null)] {
            invalid(
                check(path, &bad),
                "That is not a valid value for claude_engine_path.",
            );
        }
    }

    #[test]
    fn automatic_storage_cleanup_is_whole_days_from_one_to_ninety_or_off() {
        let cleanup = definition("storage_cleanup").unwrap();
        for good in [
            json!({}),
            json!({"auto_every_days": 1}),
            json!({"auto_every_days": 90}),
            json!({"auto_every_days": null}),
            json!({"logs_after_days": 7}),
        ] {
            assert!(check(cleanup, &good).is_ok(), "{good}");
        }
        for bad in [
            json!({"auto_every_days": 0}),
            json!({"auto_every_days": 91}),
            json!({"auto_every_days": 1.5}),
            json!({"auto_every_days": "7"}),
            json!({"auto_every_days": -1}),
        ] {
            invalid(
                check(cleanup, &bad),
                "That is not a valid value for storage_cleanup.",
            );
        }
    }

    #[test]
    fn shapes_are_enforced() {
        let submodules = definition("worktree_submodules").unwrap();
        assert!(check(submodules, &json!("skip")).is_ok());
        invalid(
            check(submodules, &json!("sometimes")),
            "That is not a valid value for worktree_submodules.",
        );
        invalid(
            check(definition("auto_pull").unwrap(), &json!("yes")),
            "That is not a valid value for auto_pull.",
        );
        invalid(definition("api_token"), "Unknown setting api_token.");
    }
}

#[cfg(test)]
mod scoped_consumer_tests {
    use super::invalid;
    use super::*;
    use crate::{
        CoreConfig,
        store::{NewProject, NewThread},
        testing::TempDir,
    };

    #[test]
    fn an_old_project_override_of_a_device_only_key_no_longer_applies() {
        let dir = TempDir::new();
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        let path = dir.path().join("one");
        std::fs::create_dir_all(&path).unwrap();
        let project = core
            .store
            .add_project(NewProject {
                path: path.to_str().unwrap(),
                name: "one",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core.set_preferences(
            None,
            &BTreeMap::from([("default_permission_mode".into(), json!("auto_edits"))]),
        )
        .unwrap();
        core.store
            .change_settings(|_| {
                Ok((
                    (),
                    vec![crate::store::scoped_settings::SettingWrite::Project {
                        project_id: project.id.clone(),
                        key: "default_permission_mode".into(),
                        value: Some(json!("full_access").to_string()),
                    }],
                ))
            })
            .unwrap();
        assert_eq!(
            core.preference("default_permission_mode", Some(&project.id))
                .unwrap(),
            json!("auto_edits")
        );
        let view = core
            .preferences(Some(&project.id))
            .unwrap()
            .into_iter()
            .find(|view| view.key == "default_permission_mode")
            .unwrap();
        assert_eq!(
            (view.source.as_str(), view.project_scoped),
            ("global", false)
        );
        invalid(
            core.set_preferences(
                Some(&project.id),
                &BTreeMap::from([("default_permission_mode".into(), json!("auto"))]),
            ),
            "default_permission_mode is not set per project.",
        );
    }

    #[test]
    fn lifecycle_uses_each_projects_nullable_window_and_keeps_global_defaults_separate() {
        let dir = TempDir::new();
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        let mut projects = Vec::new();
        let mut threads = Vec::new();
        for name in ["one", "two"] {
            let path = dir.path().join(name);
            std::fs::create_dir_all(&path).unwrap();
            let project = core
                .store
                .add_project(NewProject {
                    path: path.to_str().unwrap(),
                    name,
                    is_git: false,
                    managed: false,
                    scratch: false,
                })
                .unwrap();
            threads.push(
                core.store
                    .create_thread(NewThread {
                        project_id: project.id.clone(),
                        title: name.into(),
                        engine: "fixture".into(),
                        model: None,
                        cwd: project.path.clone(),
                        worktree: None,
                        skill_profile: None,
                        parent_thread_id: None,
                        relation: None,
                        scratch: false,
                    })
                    .unwrap(),
            );
            projects.push(project);
        }
        core.store
            .change_settings(|_| {
                Ok((
                    (),
                    vec![crate::store::scoped_settings::SettingWrite::ServerField {
                        field:
                            crate::store::scoped_settings::ServerSettingField::AutoSettleAfterDays,
                        value: Value::Null,
                    }],
                ))
            })
            .unwrap();
        core.set_preferences(
            Some(&projects[0].id),
            &BTreeMap::from([("auto_settle_after_days".into(), json!(1))]),
        )
        .unwrap();
        assert!(
            core.preference("auto_settle_after_days", None)
                .unwrap()
                .is_null()
        );
        let report = core
            .lifecycle_tick(crate::util::unix_now() + 4 * 24 * 60 * 60)
            .unwrap();
        assert_eq!(report.settled, vec![threads[0].id.clone()]);
        core.set_preferences(
            None,
            &BTreeMap::from([("response_streaming_mode".into(), json!("turn"))]),
        )
        .unwrap();
        let scratch_path = dir.path().join("scratch");
        std::fs::create_dir_all(&scratch_path).unwrap();
        let scratch = core
            .store
            .add_project(NewProject {
                path: scratch_path.to_str().unwrap(),
                name: "scratch",
                is_git: false,
                managed: false,
                scratch: true,
            })
            .unwrap();
        assert_eq!(
            core.preference("response_streaming_mode", Some(&scratch.id))
                .unwrap(),
            json!("turn")
        );
        assert!(matches!(
            core.preference("response_streaming_mode", Some("missing")),
            Err(CoreError::NotFound(_))
        ));
        assert!(
            core.store
                .thread(&threads[1].id)
                .unwrap()
                .lifecycle
                .unwrap()
                .settled_at
                .is_none()
        );
    }

    #[cfg(debug_assertions)]
    #[test]
    fn only_the_exact_value_one_turns_the_debug_override_on() {
        assert!(override_on(Some("1")));
        for value in [
            None,
            Some(""),
            Some("0"),
            Some("true"),
            Some("1 "),
            Some("yes"),
        ] {
            assert!(!override_on(value), "{value:?}");
        }
    }

    #[test]
    fn agent_device_access_cannot_be_turned_on_in_a_shipped_build() {
        let dir = TempDir::new();
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        // The safe default is off, and turning it on is refused with a plain reason.
        assert_eq!(
            core.preference("enable_agent_device_access", None).unwrap(),
            json!(false)
        );
        let error = core
            .set_preferences(
                None,
                &BTreeMap::from([("enable_agent_device_access".into(), json!(true))]),
            )
            .unwrap_err();
        assert!(matches!(
            &error,
            CoreError::Invalid(message) if message.contains("keeps it off")
        ));
        assert_eq!(
            core.preference("enable_agent_device_access", None).unwrap(),
            json!(false)
        );
        // A project-scoped write is refused the same way and leaves no override behind.
        let path = dir.path().join("one");
        std::fs::create_dir_all(&path).unwrap();
        let project = core
            .store
            .add_project(NewProject {
                path: path.to_str().unwrap(),
                name: "one",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        let error = core
            .set_preferences(
                Some(&project.id),
                &BTreeMap::from([("enable_agent_device_access".into(), json!(true))]),
            )
            .unwrap_err();
        assert!(matches!(
            &error,
            CoreError::Invalid(message) if message.contains("keeps it off")
        ));
        let view = core
            .preferences(Some(&project.id))
            .unwrap()
            .into_iter()
            .find(|view| view.key == "enable_agent_device_access")
            .unwrap();
        assert_eq!(
            (view.value, view.source.as_str(), view.project_scoped),
            (json!(false), "default", true)
        );
        // A write that leaves it off still works, and other settings are unaffected.
        core.set_preferences(
            None,
            &BTreeMap::from([
                ("enable_agent_device_access".into(), json!(false)),
                ("auto_pull".into(), json!(true)),
            ]),
        )
        .unwrap();
        assert_eq!(core.preference("auto_pull", None).unwrap(), json!(true));
    }

    #[test]
    fn disabled_source_control_hosts_is_a_global_list_of_known_forges() {
        let dir = TempDir::new();
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        let key = "disabled_source_control_hosts";
        let setting = definition(key).unwrap();
        assert_eq!((setting.default)(), json!([]));
        assert!(!setting.project, "one list for the whole computer");
        assert_eq!(core.preference(key, None).unwrap(), json!([]));
        core.set_preferences(
            None,
            &BTreeMap::from([(key.to_owned(), json!(["github", "gitlab"]))]),
        )
        .unwrap();
        assert_eq!(
            core.preference(key, None).unwrap(),
            json!(["github", "gitlab"])
        );
        invalid(
            core.set_preferences(
                None,
                &BTreeMap::from([(key.to_owned(), json!(["github", "unknown"]))]),
            ),
            "Unknown source-control host unknown.",
        );
        invalid(
            core.set_preferences(
                None,
                &BTreeMap::from([(key.to_owned(), json!(["github", "github"]))]),
            ),
            "The source-control host github is listed twice.",
        );
        invalid(
            core.set_preferences(None, &BTreeMap::from([(key.to_owned(), json!([1]))])),
            "Every source-control host is a forge id, like github.",
        );
        assert_eq!(
            core.preference(key, None).unwrap(),
            json!(["github", "gitlab"])
        );
    }

    #[test]
    fn a_stored_agent_device_access_grant_resolves_off() {
        let dir = TempDir::new();
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        let path = dir.path().join("one");
        std::fs::create_dir_all(&path).unwrap();
        let project = core
            .store
            .add_project(NewProject {
                path: path.to_str().unwrap(),
                name: "one",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        // A grant written before this guard, at either scope, never resolves as granted.
        core.store
            .change_settings(|_| {
                Ok((
                    (),
                    vec![
                        crate::store::scoped_settings::SettingWrite::Global {
                            key: "pref:enable_agent_device_access".into(),
                            value: Some("true".into()),
                        },
                        crate::store::scoped_settings::SettingWrite::Project {
                            project_id: project.id.clone(),
                            key: "enable_agent_device_access".into(),
                            value: Some("true".into()),
                        },
                    ],
                ))
            })
            .unwrap();
        assert_eq!(
            core.preference("enable_agent_device_access", None).unwrap(),
            json!(false)
        );
        assert_eq!(
            core.preference("enable_agent_device_access", Some(&project.id))
                .unwrap(),
            json!(false)
        );
    }

    #[test]
    fn a_crew_disk_floor_cannot_be_cleared_and_a_change_is_audited() {
        let dir = TempDir::new();
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        let err = core
            .set_preferences(
                None,
                &BTreeMap::from([(CREW_MIN_FREE_GB.into(), Value::Null)]),
            )
            .unwrap_err();
        assert!(matches!(&err, CoreError::Invalid(m) if m == "Enter a number from 1 to 500."));
        assert_eq!(core.preference(CREW_MIN_FREE_GB, None).unwrap(), json!(5));
        core.set_preferences(None, &BTreeMap::from([(CREW_MIN_FREE_GB.into(), json!(7))]))
            .unwrap();
        assert_eq!(core.preference(CREW_MIN_FREE_GB, None).unwrap(), json!(7));
        let audit = core.store.list_audit(None, 20).unwrap();
        let row = audit
            .iter()
            .find(|row| row.action == "crew.disk_floor.set")
            .expect("the floor change is audited");
        assert_eq!(
            (row.actor.as_str(), row.target.as_str(), row.source.as_str()),
            ("user", "crew_min_free_gb", "user")
        );
        assert_eq!(row.detail, json!({"gb": 7}));
    }

    #[test]
    fn a_refused_batch_leaves_no_floor_change_in_the_audit_log() {
        let dir = TempDir::new();
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        // One valid floor and one key the catalog does not know: the batch is refused whole.
        let error = core.set_preferences(
            None,
            &BTreeMap::from([
                (CREW_MIN_FREE_GB.to_owned(), json!(7)),
                ("no_such_preference".to_owned(), json!(1)),
            ]),
        );
        invalid(error, "Unknown setting no_such_preference.");
        assert_eq!(core.preference(CREW_MIN_FREE_GB, None).unwrap(), json!(5));
        let audit = core.store.list_audit(None, 20).unwrap();
        assert!(
            audit.iter().all(|row| row.action != "crew.disk_floor.set"),
            "a refused batch must not be audited as a change"
        );
    }
}
