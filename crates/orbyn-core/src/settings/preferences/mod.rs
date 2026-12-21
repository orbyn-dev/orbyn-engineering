//! Settings beyond `ServerSettings`, each with a default, and project overrides for
//! the ones a project may set for itself. A key not listed here cannot be stored,
//! and a value of the wrong shape is refused. Reading resolves project, then global,
//! then the project file for its supported keys, then default. Provider
//! environments and tokens are left out under rule 1.

use std::collections::{BTreeMap, BTreeSet};

use orbyn_contracts::PreferenceView;

mod scoped;
mod worktree_cleanup;
use serde_json::{Value, json};
pub(crate) use worktree_cleanup::WorktreeRules;

use crate::error::{CoreError, Result};
use crate::source_control::forge::ALL_FORGES;
use crate::store::Store;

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
    // Order 3 Slice 3: opt-in automatic host-triggered compaction. Default OFF; per project or global.
    "context_recovery_host_trigger" Kind::Bool, false, true;
    "context_handoff_token_cap" Kind::Number, 16_000, true;
    "context_handoff_auto_rotate" Kind::Bool, true, true;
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
    "provider_account_defaults" Kind::Object, {}, false;
    "provider_role_defaults" Kind::Object, {}, true;
    "provider_executable_overrides" Kind::Object, {}, false;
    "provider_model_favorites" Kind::Object, {}, false;
    "crew_digest" Kind::Object, {"time": "17:00"}, false;
    "crew_turn_budget" Kind::Number, 0, false;
    "crew_min_free_gb" Kind::Number, 5, false;
    "crew_backtest_settings" Kind::Object, {}, true;
];

/// Global preference: connection id (base engine or provider instance id) -> executable path.
/// Service-owned: written only through the executable route after validation and reasoning.
pub(crate) const EXECUTABLE_OVERRIDES: &str = "provider_executable_overrides";

/// The daily digest's send time (issue #806): a Person route stores it, and the Crew watch reads it.
pub(crate) const CREW_DIGEST: &str = "crew_digest";

/// The crew-wide turn budget's catalog key. Its value is whole turns; 0 is no crew budget.
pub(crate) const CREW_TURN_BUDGET: &str = "crew_turn_budget";

/// The whole free gigabytes (1 to 500) a Crew worker needs on the lead thread's volume.
pub(crate) const CREW_MIN_FREE_GB: &str = "crew_min_free_gb";

/// Catalog key `crew_backtest_settings` (lanes, per-engine token caps, history days).
pub(crate) const CREW_BACKTEST_SETTINGS: &str = "crew_backtest_settings";

/// Token budget for portable context handoffs (`1024..=64000`, default `16000`).
pub(crate) const CONTEXT_HANDOFF_TOKEN_CAP: &str = "context_handoff_token_cap";

pub(crate) const CONTEXT_HANDOFF_TOKEN_CAP_MIN: u64 = 1024;
pub(crate) const CONTEXT_HANDOFF_TOKEN_CAP_MAX: u64 = 64_000;

const MAX_HANDOFF_PIN_CHARS: usize = 4000;

impl crate::app::Core {
    /// Appends a user-pinned constraint (`CUSTOM "context.pin"`) to a thread's event log
    /// so future context handoffs preserve it.
    pub fn pin_handoff_constraint(
        &self,
        thread_id: &str,
        text: &str,
        pinned_at: &str,
    ) -> Result<orbyn_contracts::ThreadEvent> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err(CoreError::Invalid("Enter a constraint to pin.".into()));
        }
        if trimmed.chars().count() > MAX_HANDOFF_PIN_CHARS {
            return Err(CoreError::Invalid("Constraint is too long.".into()));
        }
        self.store.thread(thread_id)?;
        let event = orbyn_contracts::AgUiEvent::Custom {
            name: "context.pin".to_owned(),
            value: json!({
                "text": trimmed,
                "pinned_at": pinned_at,
            }),
        };
        self.store.append_thread_event(thread_id, &event)
    }
}

/// Keys the service writes itself; a client edit names them only through their owner.
const SERVICE_OWNED: &[&str] = &[
    "default_theme_set_at",
    CREW_BACKTEST_SETTINGS,
    "provider_account_defaults",
    "provider_role_defaults",
    "provider_executable_overrides",
    "provider_model_favorites",
];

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
    if definition.key == CONTEXT_HANDOFF_TOKEN_CAP
        && value.as_u64().is_none_or(|tokens| {
            !(CONTEXT_HANDOFF_TOKEN_CAP_MIN..=CONTEXT_HANDOFF_TOKEN_CAP_MAX).contains(&tokens)
        })
    {
        return Err(CoreError::Invalid(
            "Enter a whole token budget from 1024 to 64000.".into(),
        ));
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

mod core;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod context_handoff_tests {
    use super::*;

    #[test]
    fn context_handoff_preferences_defaults_and_bounds() {
        let cap = definition(CONTEXT_HANDOFF_TOKEN_CAP).unwrap();
        assert_eq!((cap.default)(), json!(16_000));
        assert!(cap.project);
        for valid in [1024, 16_000, 64_000] {
            assert!(check(cap, &json!(valid)).is_ok(), "{valid}");
        }
        for bad in [
            json!(0),
            json!(1023),
            json!(64_001),
            json!(-1),
            json!(1.5),
            json!("16000"),
            Value::Null,
        ] {
            assert!(check(cap, &bad).is_err(), "{bad}");
        }
        let rotate = definition("context_handoff_auto_rotate").unwrap();
        assert_eq!((rotate.default)(), json!(true));
        assert!(rotate.project);
        assert!(check(rotate, &json!(true)).is_ok() && check(rotate, &json!(false)).is_ok());
        assert!(check(rotate, &json!("true")).is_err());
    }
}
