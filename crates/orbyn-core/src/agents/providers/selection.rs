//! What a turn asks of its engine: model, effort and each model's other options.
//! A choice is checked against what the engine reported, so a value the model does
//! not offer is refused rather than dropped on the way to the engine.

use std::collections::BTreeMap;

use orbyn_contracts::{EngineModels, ModelInfo, ModelOption, ModelSelection, Thread};

use crate::app::Core;
use crate::error::{CoreError, Result};

pub(crate) const LEGACY_EFFORT: &str = "config:reasoning_effort";
pub(crate) const HARNESS: &str = crate::agents::driver::harness::ORBYN_HARNESS_ENGINE_ID;

pub(crate) fn harness_effort<'a>(
    effort: Option<&'a str>,
    options: &'a BTreeMap<String, String>,
) -> Option<&'a str> {
    effort.or_else(|| options.get(LEGACY_EFFORT).map(String::as_str))
}

pub(crate) fn merged_for(
    engine: &str,
    base: &ModelSelection,
    changes: &ModelSelection,
) -> ModelSelection {
    let mut result = merged(base, changes);
    if engine == HARNESS {
        let switched = explicit_model(base.model.as_deref()) != result.model.as_deref();
        if switched || changes.options.contains_key(LEGACY_EFFORT) {
            result.effort = changes
                .effort
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_owned);
        }
        if changes.effort.is_some() || (switched && !changes.options.contains_key(LEGACY_EFFORT)) {
            result.options.remove(LEGACY_EFFORT);
        }
    }
    result
}

pub const EFFORT: &str = "effort";
pub const SERVICE_TIER: &str = "service_tier";
pub const FAST_MODE: &str = "fast_mode";
pub const MODE: &str = "mode";
pub const CYBER_ACCESS: &str = "cyber_access";
/// The service tier that means no tier was asked for.
pub const STANDARD_TIER: &str = "default";

/// Sentinel model ids that mean "use the engine's own default model" rather than a named model.
pub fn is_default_model_sentinel(id: &str) -> bool {
    matches!(id.trim(), "default" | "Default" | "antigravity-default")
}

pub fn explicit_model(model: Option<&str>) -> Option<&str> {
    model
        .map(str::trim)
        .filter(|id| !id.is_empty() && !is_default_model_sentinel(id))
}

pub fn of_thread(thread: &Thread) -> ModelSelection {
    ModelSelection {
        model: thread.model.clone(),
        effort: thread.effort.clone(),
        options: thread.options.clone(),
    }
}

/// `changes` over `base`, by the rules of a thread update: an empty string (or a sentinel
/// default model id) goes back to the engine's default.
pub fn merged(base: &ModelSelection, changes: &ModelSelection) -> ModelSelection {
    let pick_model = |change: &Option<String>, current: &Option<String>| match change.as_deref() {
        Some(value) if value.trim().is_empty() || is_default_model_sentinel(value) => None,
        Some(value) => Some(value.trim().to_owned()),
        None => explicit_model(current.as_deref()).map(str::to_owned),
    };
    let pick = |change: &Option<String>, current: &Option<String>| match change.as_deref() {
        Some(value) if value.trim().is_empty() => None,
        Some(value) => Some(value.trim().to_owned()),
        None => current.clone(),
    };
    let mut options: BTreeMap<String, String> = base.options.clone();
    for (key, value) in &changes.options {
        if value.trim().is_empty() {
            options.remove(key);
        } else {
            options.insert(key.clone(), value.trim().to_owned());
        }
    }
    ModelSelection {
        model: pick_model(&changes.model, &base.model),
        effort: pick(&changes.effort, &base.effort),
        options,
    }
}

pub fn is_empty(selection: &ModelSelection) -> bool {
    selection.model.is_none() && selection.effort.is_none() && selection.options.is_empty()
}

/// Harness defaults depend on the project, Crew preset and session binding.
/// Only native admission knows those. Never fill or check against another scope.
fn chosen<'a>(catalog: &'a EngineModels, selection: &ModelSelection) -> Option<&'a ModelInfo> {
    match explicit_model(selection.model.as_deref()) {
        Some(id) => catalog.models.iter().find(|model| model.id == id),
        None if catalog.engine == HARNESS => None,
        None => catalog.models.iter().find(|model| model.is_default),
    }
}

/// True when this list is the engine's own answer. A stand-in list, a failed
/// listing and an engine that cannot list say nothing about what it accepts.
fn authoritative(catalog: &EngineModels) -> bool {
    catalog.source == "engine" && !catalog.fallback && catalog.error.is_none()
}

fn check_value(option: &ModelOption, model: &str, value: &str) -> Result<()> {
    if option.values.iter().any(|known| known.id == value) {
        return Ok(());
    }
    let offered: Vec<&str> = option
        .values
        .iter()
        .map(|known| known.id.as_str())
        .collect();
    Err(CoreError::UnsupportedOption(format!(
        "{model} does not offer {value} for {}. It offers: {}.",
        option.label,
        offered.join(", ")
    )))
}

/// Refuses a value the chosen model does not offer. A model the engine did not
/// list can still be a custom one, so only its engine-wide options are checked.
pub fn check(catalog: &EngineModels, selection: &ModelSelection) -> Result<()> {
    if !authoritative(catalog) {
        return Ok(());
    }
    let model = chosen(catalog, selection);
    let listed_any = !catalog.models.is_empty();
    let name = model.map_or("This model", |model| model.label.as_str());
    let harness = catalog.engine == HARNESS;
    let find = |id: &str| {
        model
            .into_iter()
            .flat_map(|model| &model.options)
            .chain(catalog.options.iter().filter(|_| !harness || id != EFFORT))
            .find(|option| option.id == id)
    };
    let unknown_model = explicit_model(selection.model.as_deref()).is_some() && model.is_none();
    let effort = if harness {
        harness_effort(selection.effort.as_deref(), &selection.options)
    } else {
        selection.effort.as_deref()
    };
    if let Some(effort) = effort.filter(|v| !harness || !matches!(*v, "" | "default" | "auto")) {
        match find(EFFORT) {
            Some(option) => check_value(option, name, effort)?,
            None if (harness && model.is_none()) || unknown_model || !listed_any => {}
            None => {
                return Err(CoreError::UnsupportedOption(format!(
                    "{name} has no effort setting."
                )));
            }
        }
    }
    for (id, value) in &selection.options {
        if harness && id == LEGACY_EFFORT {
            continue;
        }
        match find(id) {
            Some(option) => check_value(option, name, value)?,
            None if unknown_model => {}
            None => {
                return Err(CoreError::UnsupportedOption(format!(
                    "{name} has no {id} setting."
                )));
            }
        }
    }
    Ok(())
}

/// Fills in the catalog's defaults, for an engine that keeps a turn's overrides for
/// the turns after it: leaving a value out there would keep the old one, so going
/// back to the default has to be said.
pub fn with_defaults(catalog: &EngineModels, selection: &ModelSelection) -> ModelSelection {
    let mut filled = selection.clone();
    if explicit_model(filled.model.as_deref()).is_none() {
        filled.model = None;
    }
    let Some(model) = chosen(catalog, &filled) else {
        return filled;
    };
    if filled.model.is_none() {
        filled.model = Some(model.id.clone());
    }
    let default_of = |id: &str| {
        let option = model.options.iter().find(|option| option.id == id)?;
        let value = option.values.iter().find(|value| value.default)?;
        Some(value.id.clone())
    };
    if filled.effort.is_none()
        && !(catalog.engine == HARNESS && filled.options.contains_key(LEGACY_EFFORT))
    {
        filled.effort = default_of(EFFORT);
    }
    for key in [SERVICE_TIER, CYBER_ACCESS] {
        if !filled.options.contains_key(key)
            && let Some(value) = default_of(key)
        {
            filled.options.insert(key.to_owned(), value);
        }
    }
    filled
}

impl Core {
    /// Refuses `changes` if this thread could not run with them. It asks the engine
    /// first, so the check does not depend on someone having opened the picker.
    pub async fn check_turn(&self, thread_id: &str, changes: &ModelSelection) -> Result<()> {
        let thread = self.store.thread(thread_id)?;
        self.check_turn_for(&thread, changes).await
    }

    /// Validate against the same snapshot used for the initial permission check.
    /// Admission still checks live state, including any changes made during the probe.
    pub async fn check_turn_for(&self, thread: &Thread, changes: &ModelSelection) -> Result<()> {
        crate::conversation::runs::check_person_thread(thread)?;
        let wanted = merged_for(&thread.engine, &of_thread(thread), changes);
        if is_empty(&wanted) {
            return Ok(());
        }
        let (catalog, _) = self
            .engine_models_for(&thread.engine, &[wanted.model.as_deref()])
            .await?;
        check(&catalog, &wanted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbyn_contracts::ModelOptionValue;

    fn value(id: &str, default: bool) -> ModelOptionValue {
        ModelOptionValue {
            id: id.into(),
            label: id.into(),
            default,
            description: None,
        }
    }

    fn option(id: &str, values: &[(&str, bool)]) -> ModelOption {
        ModelOption {
            id: id.into(),
            label: id.into(),
            values: values.iter().map(|(id, on)| value(id, *on)).collect(),
        }
    }

    fn model(id: &str, default: bool, options: Vec<ModelOption>) -> ModelInfo {
        ModelInfo {
            id: id.into(),
            label: id.into(),
            description: None,
            is_default: default,
            custom: false,
            options,
            input_modalities: Vec::new(),
            context_window: None,
            supports_tools: None,
            upgrade: None,
        }
    }

    fn catalog() -> EngineModels {
        EngineModels {
            engine: "e".into(),
            source: "engine".into(),
            models: vec![
                model(
                    "big",
                    true,
                    vec![
                        option(EFFORT, &[("low", false), ("high", true)]),
                        option(SERVICE_TIER, &[(STANDARD_TIER, false), ("flex", true)]),
                    ],
                ),
                model("small", false, Vec::new()),
            ],
            error: None,
            checked_at: String::new(),
            fallback: false,
            options: vec![option(MODE, &[("plan", false)])],
            agents: Vec::new(),
            output_styles: Vec::new(),
            output_style: None,
            favorites: Vec::new(),
            remembered: None,
        }
    }

    fn pick(model: Option<&str>, effort: Option<&str>, options: &[(&str, &str)]) -> ModelSelection {
        ModelSelection {
            model: model.map(str::to_owned),
            effort: effort.map(str::to_owned),
            options: options
                .iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect(),
        }
    }

    #[test]
    fn a_value_the_model_offers_passes_and_any_other_is_refused_with_a_stable_code() {
        let catalog = catalog();
        check(&catalog, &pick(Some("big"), Some("low"), &[])).unwrap();
        check(&catalog, &pick(None, Some("high"), &[(MODE, "plan")])).unwrap();
        let refused = check(&catalog, &pick(Some("big"), Some("max"), &[])).unwrap_err();
        assert_eq!(refused.code(), "unsupported_option");
        assert!(refused.to_string().contains("low, high"), "{refused}");
        assert_eq!(
            check(&catalog, &pick(Some("small"), Some("low"), &[]))
                .unwrap_err()
                .code(),
            "unsupported_option"
        );
        assert_eq!(
            check(
                &catalog,
                &pick(Some("small"), None, &[(SERVICE_TIER, "flex")])
            )
            .unwrap_err()
            .code(),
            "unsupported_option"
        );
    }

    #[test]
    fn a_deepseek_engine_wide_effort_offer_is_checked_like_a_model_effort() {
        let mut deepseek = catalog();
        deepseek.models[0].options.clear();
        deepseek.options = vec![
            option(
                EFFORT,
                &[
                    ("off", false),
                    ("low", false),
                    ("medium", true),
                    ("high", false),
                    ("max", false),
                ],
            ),
            option(MODE, &[("plan", false)]),
        ];
        check(&deepseek, &pick(Some("big"), Some("high"), &[])).unwrap();
        let refused = check(&deepseek, &pick(Some("big"), Some("xhigh"), &[])).unwrap_err();
        assert_eq!(refused.code(), "unsupported_option");
        assert!(
            refused.to_string().contains("off, low, medium, high, max"),
            "{refused}"
        );
    }

    #[test]
    fn a_custom_model_passes_but_an_engine_wide_option_still_counts() {
        let catalog = catalog();
        check(&catalog, &pick(Some("mine"), Some("anything"), &[])).unwrap();
        assert!(check(&catalog, &pick(Some("mine"), None, &[(MODE, "nope")])).is_err());
    }

    #[test]
    fn a_list_that_is_not_the_engines_answer_refuses_nothing() {
        let mut stand_in = catalog();
        stand_in.fallback = true;
        check(&stand_in, &pick(Some("big"), Some("max"), &[])).unwrap();
        let mut failed = catalog();
        failed.error = Some("no".into());
        check(&failed, &pick(Some("big"), Some("max"), &[])).unwrap();
        let mut unknown = catalog();
        unknown.source = "none".into();
        check(&unknown, &pick(None, Some("max"), &[])).unwrap();
    }

    #[test]
    fn defaults_fill_what_is_unset_and_leave_a_choice_alone() {
        let filled = with_defaults(&catalog(), &ModelSelection::default());
        assert_eq!(filled.model.as_deref(), Some("big"));
        assert_eq!(filled.effort.as_deref(), Some("high"));
        assert_eq!(filled.options[SERVICE_TIER], "flex");
        let kept = with_defaults(
            &catalog(),
            &pick(Some("big"), Some("low"), &[(SERVICE_TIER, STANDARD_TIER)]),
        );
        assert_eq!(kept.effort.as_deref(), Some("low"));
        assert_eq!(kept.options[SERVICE_TIER], STANDARD_TIER);
        let bare = with_defaults(&catalog(), &pick(Some("small"), None, &[]));
        assert_eq!(bare.effort, None);
        assert!(bare.options.is_empty());
    }

    #[test]
    fn merging_follows_the_update_rules() {
        let base = pick(Some("big"), Some("low"), &[("a", "1"), ("b", "2")]);
        let result = merged(&base, &pick(None, Some(""), &[("a", ""), ("c", "3")]));
        assert_eq!(result.model.as_deref(), Some("big"));
        assert_eq!(result.effort, None);
        assert_eq!(
            result.options.into_iter().collect::<Vec<_>>(),
            vec![
                ("b".to_owned(), "2".to_owned()),
                ("c".to_owned(), "3".to_owned())
            ]
        );
    }

    #[test]
    fn sentinel_default_model_ids_are_treated_as_unset_in_merge_check_and_defaults() {
        let catalog = catalog();
        let empty_catalog = EngineModels {
            models: Vec::new(),
            ..catalog.clone()
        };
        let base = pick(Some("big"), Some("low"), &[]);
        for sentinel in ["default", "Default", "antigravity-default"] {
            assert!(is_default_model_sentinel(sentinel));
            check(&catalog, &pick(Some(sentinel), None, &[])).unwrap();
            check(
                &catalog,
                &pick(Some(sentinel), Some("low"), &[(MODE, "plan")]),
            )
            .unwrap();
            let err = check(&catalog, &pick(Some(sentinel), Some("max"), &[])).unwrap_err();
            assert_eq!(err.code(), "unsupported_option");

            let reset = merged(&base, &pick(Some(sentinel), None, &[]));
            assert_eq!(reset.model, None);
            assert_eq!(reset.effort.as_deref(), Some("low"));

            let filled = with_defaults(&catalog, &pick(Some(sentinel), None, &[]));
            assert_eq!(filled.model.as_deref(), Some("big"));
            assert_eq!(filled.effort.as_deref(), Some("high"));

            let empty_filled = with_defaults(&empty_catalog, &pick(Some(sentinel), None, &[]));
            assert_eq!(empty_filled.model, None);
        }
        assert!(!is_default_model_sentinel("gpt-5"));
    }

    #[test]
    fn cyber_access_defaults_fill_when_unset_and_preserve_explicit_override() {
        let mut catalog = catalog();
        catalog.models[0].options.push(option(
            CYBER_ACCESS,
            &[("disabled", false), ("enabled", true)],
        ));

        let filled = with_defaults(&catalog, &ModelSelection::default());
        assert_eq!(
            filled.options.get(CYBER_ACCESS).map(String::as_str),
            Some("enabled")
        );

        let overridden = with_defaults(
            &catalog,
            &pick(Some("big"), None, &[(CYBER_ACCESS, "disabled")]),
        );
        assert_eq!(
            overridden.options.get(CYBER_ACCESS).map(String::as_str),
            Some("disabled")
        );

        check(&catalog, &overridden).unwrap();
        let invalid = check(
            &catalog,
            &pick(Some("big"), None, &[(CYBER_ACCESS, "bogus")]),
        )
        .unwrap_err();
        assert_eq!(invalid.code(), "unsupported_option");
    }

    #[test]
    fn inherited_harness_effort_waits_for_native_scope_resolution() {
        let mut c = catalog();
        c.engine = HARNESS.into();
        for inherited in [
            pick(None, Some("max"), &[]),
            pick(None, None, &[(LEGACY_EFFORT, "max")]),
            pick(None, None, &[]),
        ] {
            check(&c, &inherited).unwrap();
            assert_eq!(with_defaults(&c, &inherited), inherited);
            let mut explicit = inherited.clone();
            explicit.model = Some("big".into());
            assert_eq!(check(&c, &explicit).is_ok(), is_empty(&inherited));
        }
        assert!(check(&c, &pick(None, None, &[("invalid", "yes")])).is_err());
    }

    #[test]
    fn harness_effort_belongs_only_to_the_selected_model() {
        let mut c = catalog();
        c.engine = HARNESS.into();
        c.options.push(option(EFFORT, &[("high", true)]));
        for base in [
            pick(Some("big"), Some("high"), &[]),
            pick(Some("big"), None, &[(LEGACY_EFFORT, "high")]),
        ] {
            check(&c, &base).unwrap();
            for effort in [None, Some("high")] {
                let changed = merged_for(HARNESS, &base, &pick(Some("small"), effort, &[]));
                assert_eq!(changed.effort.as_deref(), effort);
                assert!(!changed.options.contains_key(LEGACY_EFFORT));
                assert_eq!(check(&c, &changed).is_ok(), effort.is_none());
            }
            let legacy = merged_for(HARNESS, &base, &pick(None, None, &[(LEGACY_EFFORT, "max")]));
            assert!(check(&c, &legacy).is_err());
        }
    }
}
