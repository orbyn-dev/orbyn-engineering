use super::*;

use orbyn_contracts::{CreateThread, SelectionValue};
use serde_json::json;

fn request(model: Option<&str>, effort: Option<&str>, options: &[(&str, &str)]) -> CreateThread {
    serde_json::from_value(json!({
        "project_id": null,
        "engine": "claude",
        "model": model,
        "title": null,
        "worktree": null,
        "skill_profile": null,
        "effort": effort,
        "options": options.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect::<BTreeMap<_, _>>()
    }))
    .unwrap()
}

fn selection(model: &str, effort: Option<&str>, options: &[(&str, &str)]) -> ModelSelection {
    ModelSelection {
        model: Some(model.to_owned()),
        effort: effort.map(str::to_owned),
        options: options
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
    }
}

fn account() -> SelectionRecord {
    SelectionRecord {
        version: 2,
        provider: "claude".into(),
        model: "account-model".into(),
        effort: Some(SelectionValue {
            id: "off".into(),
            label: None,
        }),
        options: [("service_tier".to_owned(), "priority".to_owned())]
            .into_iter()
            .collect(),
        identity: None,
        legacy_original: None,
    }
}

#[test]
fn an_account_default_fills_in_after_the_project_default_and_before_the_remembered_one() {
    let account = account_record_selection(&account());
    let remembered = selection("remembered-model", Some("low"), &[]);

    // No project default: the account's model, explicit Off and options apply.
    let (model, effort, options) = resolve_new_thread_selection(
        &request(None, None, &[]),
        None,
        Some(account.clone()),
        remembered.clone(),
    );
    assert_eq!(model.as_deref(), Some("account-model"));
    assert_eq!(
        effort.as_deref(),
        Some("off"),
        "explicit Off stays explicit"
    );
    assert_eq!(
        options.get("service_tier").map(String::as_str),
        Some("priority")
    );

    // The project default model wins and drops the account's effort for another model.
    let (model, effort, options) = resolve_new_thread_selection(
        &request(None, None, &[]),
        Some(selection(
            "project-model",
            Some("high"),
            &[("service_tier", "default")],
        )),
        Some(account.clone()),
        remembered.clone(),
    );
    assert_eq!(model.as_deref(), Some("project-model"));
    assert_eq!(effort.as_deref(), Some("high"));
    assert_eq!(
        options.get("service_tier").map(String::as_str),
        Some("default")
    );

    // A request model wins; the account effort is not carried to a different model.
    let (model, effort, options) = resolve_new_thread_selection(
        &request(Some("request-model"), None, &[]),
        None,
        Some(account.clone()),
        remembered.clone(),
    );
    assert_eq!(model.as_deref(), Some("request-model"));
    assert_eq!(
        effort, None,
        "the account default's Off belonged to another model"
    );
    assert!(options.is_empty());

    // With no account default, the remembered selection keeps its old place.
    let (model, effort, _) =
        resolve_new_thread_selection(&request(None, None, &[]), None, None, remembered);
    assert_eq!(model.as_deref(), Some("remembered-model"));
    assert_eq!(effort.as_deref(), Some("low"));
}

#[test]
fn a_project_default_for_the_account_model_keeps_the_project_effort_and_options() {
    let account = account_record_selection(&account());
    let remembered = selection("account-model", Some("low"), &[]);
    let (model, effort, options) = resolve_new_thread_selection(
        &request(None, None, &[]),
        Some(selection(
            "account-model",
            Some("high"),
            &[("service_tier", "default")],
        )),
        Some(account),
        remembered,
    );
    assert_eq!(model.as_deref(), Some("account-model"));
    assert_eq!(
        effort.as_deref(),
        Some("high"),
        "the project layer wins over the account layer"
    );
    assert_eq!(
        options.get("service_tier").map(String::as_str),
        Some("default")
    );
}

#[test]
fn an_explicit_turn_request_keeps_its_own_effort_and_options() {
    let account = account_record_selection(&account());
    let (model, effort, options) = resolve_new_thread_selection(
        &request(
            Some("request-model"),
            Some("high"),
            &[("service_tier", "priority")],
        ),
        None,
        Some(account),
        selection("remembered-model", Some("low"), &[]),
    );
    assert_eq!(model.as_deref(), Some("request-model"));
    assert_eq!(effort.as_deref(), Some("high"));
    assert_eq!(
        options.get("service_tier").map(String::as_str),
        Some("priority")
    );
}

#[test]
fn an_account_record_keeps_default_absent_and_off_explicit() {
    let mut record = account();
    assert_eq!(
        account_record_selection(&record).effort.as_deref(),
        Some("off")
    );
    record.effort = None;
    assert_eq!(account_record_selection(&record).effort, None);
    record.effort = Some(SelectionValue {
        id: "default".into(),
        label: None,
    });
    assert_eq!(account_record_selection(&record).effort, None);
    record.model = "  default  ".into();
    assert_eq!(account_record_selection(&record).model, None);
}

#[test]
fn explicit_default_model_and_empty_or_default_effort_clear_to_none() {
    let account = account_record_selection(&account());
    let project_default = Some(selection(
        "project-model",
        Some("high"),
        &[("service_tier", "priority")],
    ));
    let remembered = selection("remembered-model", Some("low"), &[("service_tier", "fast")]);

    for (raw_model, raw_effort) in [
        (Some("default"), Some("")),
        (Some("antigravity-default"), Some("default")),
        (Some("   "), Some("  Default  ")),
    ] {
        let (model, effort, options) = resolve_new_thread_selection(
            &request(raw_model, raw_effort, &[]),
            project_default.clone(),
            Some(account.clone()),
            remembered.clone(),
        );
        assert_eq!(
            model, None,
            "model={raw_model:?} must normalize to None without inheriting fallback"
        );
        assert_eq!(
            effort, None,
            "effort={raw_effort:?} must clear to None without leaking sentinel or empty string"
        );
        assert!(options.is_empty(), "{options:?}");
    }

    // Keeping the project default model while sending an empty/default effort still clears effort to None.
    let (model, effort, _) = resolve_new_thread_selection(
        &request(None, Some(""), &[]),
        project_default.clone(),
        Some(account.clone()),
        remembered.clone(),
    );
    assert_eq!(model.as_deref(), Some("project-model"));
    assert_eq!(effort, None);

    // Even if a remembered selection contains legacy sentinels, they are never leaked.
    let (model, effort, _) = resolve_new_thread_selection(
        &request(None, None, &[]),
        None,
        None,
        selection("default", Some("default"), &[]),
    );
    assert_eq!(model, None);
    assert_eq!(effort, None);
}

#[test]
fn harness_creation_keeps_explicit_legacy_effort_and_clears_it_on_reset() {
    use crate::agents::selection::{HARNESS, LEGACY_EFFORT};
    let mut req = request(Some("a"), None, &[(LEGACY_EFFORT, "high")]);
    req.engine = HARNESS.into();
    let (_, effort, options) =
        resolve_new_thread_selection(&req, None, None, selection("a", Some("low"), &[]));
    assert_eq!(effort, None);
    assert_eq!(options[LEGACY_EFFORT], "high");
    req.effort = Some("default".into());
    let (_, effort, options) =
        resolve_new_thread_selection(&req, None, None, selection("a", Some("low"), &[]));
    assert_eq!(effort.as_deref(), Some("default"));
    assert!(!options.contains_key(LEGACY_EFFORT));
    req.effort = Some(String::new());
    let (_, effort, options) =
        resolve_new_thread_selection(&req, None, None, selection("a", Some("low"), &[]));
    assert_eq!(effort, None);
    assert!(!options.contains_key(LEGACY_EFFORT));
}
