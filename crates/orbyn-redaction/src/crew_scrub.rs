//! Crew H1/H2 guards and display scrubbing: no secret in any string or key (H2), and no
//! answer-key text in anything that is shown (H1).
//!
//! Secret formats come from `Redactor::locked` so nothing changed in Settings › Secrets weakens
//! Crew's guarantees.

use std::sync::Arc;

use orbyn_contracts::{AnswerKey, CrewCheck, CrewError, ErrorCode};
use orbyn_store::Store;
use orbyn_util::error::{CoreError, Result};
use orbyn_util::util::primitives::crew_lifecycle::is_final;
use serde_json::{Value, json};

use super::{Redactor, cut_safely};

fn strings(value: &Value, visit: &mut dyn FnMut(&str)) {
    match value {
        Value::String(text) => visit(text),
        Value::Array(items) => items.iter().for_each(|item| strings(item, visit)),
        Value::Object(map) => {
            for (key, item) in map {
                visit(key);
                if let Value::String(text) = item {
                    // A field named like a credential and holding a long value reads as an assignment.
                    visit(&format!("{key} = {text}"));
                }
                strings(item, visit);
            }
        }
        _ => {}
    }
}

/// The class of the first secret in any string or key, if there is one.
pub fn find_secret(value: &Value) -> Option<&'static str> {
    let mut found = None;
    strings(value, &mut |text| {
        if found.is_none() {
            found = Redactor::locked().class_of(text);
        }
    });
    found
}

/// `secret_detected` when the value holds a secret. The refusal names the class, never the match.
pub fn refuse_secret(value: &Value) -> std::result::Result<(), CrewError> {
    match find_secret(value) {
        Some(class) => Err(CrewError::new(
            ErrorCode::SecretDetected,
            format!("a {class} was found in a field; objects hold no secrets"),
        )),
        None => Ok(()),
    }
}

/// What the key must never share: its id and every check command of 8 or more characters.
pub fn key_needles(key: &AnswerKey) -> Vec<String> {
    std::iter::once(key.id.as_str().to_owned())
        .chain(check_needles(&key.checks))
        .collect()
}

/// Commands and the core's internal fix digest must not reach a worker.
pub fn check_needles(checks: &[CrewCheck]) -> Vec<String> {
    let mut needles: Vec<String> = checks
        .iter()
        .filter_map(CrewCheck::command)
        .filter(|run| run.len() >= 8)
        .collect();
    needles.extend(checks.iter().filter_map(|check| {
        (check.params["name"] == "crew-fix-touched")
            .then(|| check.params["note"].as_str().map(str::to_owned))
            .flatten()
            .filter(|digest| !digest.is_empty())
    }));
    needles
}

/// A needle and what it is, for a refusal that names the check and never the text.
pub struct Labeled {
    needle: String,
    what: String,
}

/// The key's needles with their owners: the key's id, and the command of each check by its id.
pub fn key_labeled(key: &AnswerKey) -> Vec<Labeled> {
    std::iter::once(Labeled {
        needle: key.id.as_str().to_owned(),
        what: "the id of the answer key".to_owned(),
    })
    .chain(key.checks.iter().flat_map(|check| {
        check_needles(std::slice::from_ref(check))
            .into_iter()
            .map(|needle| Labeled {
                needle,
                what: format!("the command of check `{}`", check.id.as_str()),
            })
    }))
    .collect()
}

/// Every string with the JSON path it sits at, `root` first (`brief.stop_when[0]`).
/// A key that holds a needle is written `<key>` in the path, so the path never repeats it.
fn strings_at(
    value: &Value,
    path: &str,
    hide: &dyn Fn(&str) -> bool,
    visit: &mut dyn FnMut(&str, &str),
) {
    match value {
        Value::String(text) => visit(path, text),
        Value::Array(items) => items
            .iter()
            .enumerate()
            .for_each(|(i, item)| strings_at(item, &format!("{path}[{i}]"), hide, visit)),
        Value::Object(map) => {
            for (key, item) in map {
                let name = if hide(key) { "<key>" } else { key.as_str() };
                let here = if path.is_empty() {
                    name.to_owned()
                } else {
                    format!("{path}.{name}")
                };
                visit(&here, key);
                strings_at(item, &here, hide, visit);
            }
        }
        _ => {}
    }
}

/// `answer_key_forbidden` when any string of the value holds a needle. The refusal names the field
/// path under `root` and what the text repeats (a check's id), never the text itself: it goes to
/// the lead, and what it quoted could reach a worker.
pub fn refuse_leak_in(
    value: &Value,
    root: &str,
    needles: &[Labeled],
) -> std::result::Result<(), CrewError> {
    let mut hit: Option<(String, String)> = None;
    let hide = |key: &str| needles.iter().any(|n| key.contains(n.needle.as_str()));
    strings_at(value, root, &hide, &mut |path, text| {
        if hit.is_none()
            && let Some(found) = needles.iter().find(|n| text.contains(n.needle.as_str()))
        {
            hit = Some((path.to_owned(), found.what.clone()));
        }
    });
    match hit {
        Some((path, what)) => Err(CrewError::new(
            ErrorCode::AnswerKeyForbidden,
            format!("{path} repeats {what}; keep check commands out of the brief"),
        )),
        None => Ok(()),
    }
}

/// `answer_key_forbidden` when any string of the value holds a needle; the path is named, the owner is not known.
pub fn refuse_leak(value: &Value, needles: &[String]) -> std::result::Result<(), CrewError> {
    let labeled: Vec<Labeled> = needles
        .iter()
        .map(|needle| Labeled {
            needle: needle.clone(),
            what: "answer-key text".to_owned(),
        })
        .collect();
    refuse_leak_in(value, "", &labeled)
}

/// A check's output with every secret of the spec's classes replaced by `[redacted]`. The core
/// does this to an Evidence excerpt before the H2 scan (SPEC.md section 8, "Redaction"); no
/// other field is redacted, so a secret anywhere else is still refused.
pub fn redact(text: &str) -> String {
    Redactor::locked().replace_each(text, "[redacted]")
}

/// `text` with every needle replaced by `[check]`, for output that goes back to a worker: a
/// failing test may print the command that ran it, and the command is part of the key (H1).
pub fn withhold(text: &str, needles: &[String]) -> String {
    needles.iter().fold(text.to_owned(), |text, needle| {
        if needle.is_empty() {
            text
        } else {
            text.replace(needle.as_str(), "[check]")
        }
    })
}

fn crew_store_error(error: CoreError) -> CrewError {
    CrewError::new(ErrorCode::InvalidObject, error.public_message())
}

/// What the answer keys of a crew's tasks must never share with a worker (H1).
pub fn crew_key_needles(
    store: &Store,
    crew_id: &str,
) -> std::result::Result<Vec<String>, CrewError> {
    let mut needles = Vec::new();
    let ids = store
        .crew_scrub_task_ids(crew_id)
        .map_err(crew_store_error)?;
    for chunk in ids.chunks(orbyn_store::SQL_IN_CHUNK) {
        let keys = store
            .crew_answer_keys_of_tasks(chunk)
            .map_err(crew_store_error)?;
        let repros = store
            .crew_repros_of_tasks(chunk)
            .map_err(crew_store_error)?;
        // Preserve the original task order and, within each task, key before repros.
        for id in chunk {
            if let Some(key) = keys.get(id) {
                needles.extend(key_needles(key));
            }
            for repro in repros.get(id).into_iter().flatten() {
                if let Ok(check) = serde_json::from_str::<CrewCheck>(repro) {
                    needles.extend(check_needles(&[check]));
                }
            }
        }
    }
    Ok(needles)
}

/// Source providing read access to a [`Store`] for [`Scrub`] construction.
pub trait CrewNeedlesSource {
    fn store(&self) -> &Store;
}

impl CrewNeedlesSource for Store {
    fn store(&self) -> &Store {
        self
    }
}

impl<T: CrewNeedlesSource + ?Sized> CrewNeedlesSource for Arc<T> {
    fn store(&self) -> &Store {
        (**self).store()
    }
}

/// What a Flow or gate-history screen may read of a stored text: redacted, the answer key's text
/// withheld, the person's own redaction patterns applied, and cut to a length. A text that still
/// holds the key is replaced, never shown (H1, H2).
pub struct Scrub {
    needles: Vec<String>,
    /// The keys and repros of the crew's tasks that have not ended. A finished task's Run page may
    /// name its own commands, but never one that is still a live task's key.
    check_needles: Vec<String>,
    person: Arc<Redactor>,
}

impl Scrub {
    /// The scrub for one crew: the answer keys of all its tasks and the lead's stored repros are withheld, as everywhere
    /// else in Crew (`crew_key_needles`), because a lead's free-text reason can quote any of them. Read once per call.
    /// Fails when the redaction settings or the keys cannot be read, so a row is not shown unscrubbed.
    pub fn of_crew(
        source: &(impl CrewNeedlesSource + ?Sized),
        person: &Arc<Redactor>,
        crew_id: &str,
    ) -> Result<Self> {
        let needles = crew_key_needles(source.store(), crew_id)
            .map_err(|_| CoreError::Internal("the crew could not be read".into()))?;
        Ok(Self {
            needles,
            check_needles: Vec::new(),
            person: Arc::clone(person),
        })
    }

    /// `of_crew`, plus what a Run page's checks must still withhold: the keys and repros of every task of the crew that is
    /// not final, except this page's own task. A finished task names its own checks; a running sibling's key stays secret.
    pub fn of_run(
        source: &(impl CrewNeedlesSource + ?Sized),
        person: &Arc<Redactor>,
        crew_id: &str,
        task_id: &str,
    ) -> Result<Self> {
        let mut scrub = Self::of_crew(source, person, crew_id)?;
        scrub.check_needles = live_check_needles(source.store(), crew_id, task_id)?;
        Ok(scrub)
    }

    pub fn text(&self, text: &str, max: usize) -> String {
        self.marked(text, max).0
    }

    /// As [`Scrub::text`], and whether anything was hidden: the key's text, a built-in secret format or the person's own
    /// pattern. The Run page says so beside a text it quotes.
    pub fn marked(&self, text: &str, max: usize) -> (String, bool) {
        let safe = withhold(&redact(text), &self.needles);
        // The person's patterns run on the whole text: a cut first could leave the front of a value they no longer match.
        let trimmed = safe.trim();
        let hidden = self.person.labelled(trimmed);
        // The comparison is against the original text, not its trimmed form: trimming alone did not hide anything.
        let was_hidden = safe != text || hidden != trimmed;
        let cut = cut_safely(&hidden, max);
        if refuse_leak(&json!(cut), &self.needles).is_err() {
            return ("Withheld.".to_owned(), true);
        }
        (cut, was_hidden)
    }

    pub fn texts(&self, items: &[String], max: usize) -> Vec<String> {
        items.iter().map(|t| self.text(t, max)).collect()
    }

    /// A check's own record for the Run page: its command and what it proves, and whether the page cut either at `max`.
    /// The text is redacted and the person's patterns still run. It is the one place Crew names a finished task's own key
    /// text, so it withholds every key and repro of a task that has not ended ([`Scrub::of_run`]); a text that still holds
    /// one is replaced, never shown. Nothing here reaches a worker before the task is final, and the page is a Local read.
    pub fn check_text(&self, text: &str, max: usize) -> (String, bool) {
        let safe = withhold(&redact(text), &self.check_needles);
        let labelled = self.person.labelled(safe.trim());
        let truncated = labelled.chars().count() > max;
        let cut = cut_safely(&labelled, max);
        if refuse_leak(&json!(cut), &self.check_needles).is_err() {
            return ("Withheld.".to_owned(), false);
        }
        (cut, truncated)
    }

    /// A unified diff patch: redacted and with crew answer keys withheld, preserving diff line indentation.
    /// Returns `(scrubbed, truncated)`.
    pub fn patch(&self, text: &str, max: usize) -> (String, bool) {
        let safe = withhold(&redact(text), &self.needles);
        let hidden = self.person.labelled(&safe);
        let truncated = hidden.chars().count() > max;
        let cut = cut_safely(&hidden, max);
        if refuse_leak(&json!(cut), &self.needles).is_err() {
            return ("Withheld.".to_owned(), truncated);
        }
        (cut, truncated)
    }
}

/// The answer keys and repros of a crew's tasks that have not ended, except `task_id`'s own: what a finished task's Run
/// page must not name. It mirrors `crew_key_needles`, which cannot filter by state once it has flattened the crews.
fn live_check_needles(store: &Store, crew_id: &str, task_id: &str) -> Result<Vec<String>> {
    let mut needles = Vec::new();
    let tasks = store
        .crew_map_tasks(crew_id, u32::MAX)
        .map_err(|_| CoreError::Internal("the crew could not be read".into()))?;
    for task in tasks {
        if task.id == task_id || is_final(&task.state) {
            continue;
        }
        if let Some(key) = store
            .crew_answer_key(&task.id)
            .map_err(|_| CoreError::Internal("the crew could not be read".into()))?
        {
            needles.extend(key_needles(&key));
        }
        let repros = store
            .crew_repros_of(&task.id)
            .map_err(|_| CoreError::Internal("the crew could not be read".into()))?;
        for repro in repros {
            if let Ok(check) = serde_json::from_str::<CrewCheck>(&repro.repro) {
                needles.extend(check_needles(std::slice::from_ref(&check)));
            }
        }
    }
    Ok(needles)
}

#[cfg(test)]
mod tests {
    #[test]
    fn planner_token_is_redacted_even_without_a_bearer_header() {
        let token = format!("orbyn_planner_{}", "a".repeat(64));
        assert!(!super::redact(&format!("?token={token}")).contains(&token));
        assert!(!super::redact(&token).contains(&token));
    }
    use orbyn_contracts::PatternScope;
    use serde_json::json;

    use super::*;
    use crate::Custom;

    const TEXT_MAX: usize = 300;

    fn labeled(needle: &str, what: &str) -> Vec<Labeled> {
        vec![Labeled {
            needle: needle.to_owned(),
            what: what.to_owned(),
        }]
    }

    #[test]
    fn a_leak_names_the_field_and_the_check_and_never_the_command() {
        let needles = labeled("cargo test -p demo", "the command of check `test-script`");
        let value = json!({ "stop_when": ["done", "when cargo test -p demo passes"] });
        let error = refuse_leak_in(&value, "brief", &needles).unwrap_err();
        let text = error.to_string();
        assert!(text.contains("brief.stop_when[1]"), "{text}");
        assert!(text.contains("check `test-script`"), "{text}");
        assert!(!text.contains("cargo test"), "{text}");
        assert_eq!(error.code, ErrorCode::AnswerKeyForbidden);
    }

    #[test]
    fn a_needle_in_a_key_is_never_repeated_in_the_path() {
        let needles = labeled("cargo test -p demo", "the command of check `t`");
        for value in [
            json!({ "facts": [{}, {}, { "value": { "cargo test -p demo": 1 } }] }),
            json!({ "facts": [{ "value": { "cargo test -p demo": { "deep": "x" } } }] }),
            json!({ "cargo test -p demo": { "cargo test -p demo again": ["y"] } }),
        ] {
            let text = refuse_leak_in(&value, "brief", &needles)
                .unwrap_err()
                .to_string();
            assert!(!text.contains("cargo test"), "{text}");
            assert!(text.contains("<key>") || text.contains("brief."), "{text}");
        }
        let text = refuse_leak_in(
            &json!({ "facts": [{ "value": { "cargo test -p demo": 1 } }] }),
            "brief",
            &needles,
        )
        .unwrap_err()
        .to_string();
        assert!(text.contains("brief.facts[0].value.<key>"), "{text}");
    }

    #[test]
    fn a_clean_value_passes_and_the_plain_form_still_names_the_path() {
        let needles = vec!["cargo test -p demo".to_owned()];
        assert!(refuse_leak(&json!({ "a": ["fine"] }), &needles).is_ok());
        let error = refuse_leak(&json!({ "a": { "b": "x cargo test -p demo" } }), &needles)
            .unwrap_err()
            .to_string();
        assert!(error.contains("a.b"), "{error}");
        assert!(!error.contains("cargo test"), "{error}");
    }

    fn scrub_matching(pattern: &str) -> Scrub {
        let acme = Custom {
            name: "Acme key",
            regex: regex::Regex::new(pattern).unwrap(),
            applies_to: PatternScope::Anywhere,
        };
        Scrub {
            needles: Vec::new(),
            check_needles: Vec::new(),
            person: Arc::new(Redactor::only(vec![acme])),
        }
    }

    fn scrub() -> Scrub {
        scrub_matching("ACME-[A-Z0-9]{32}")
    }

    #[test]
    fn text_that_only_has_spaces_around_it_is_not_hidden() {
        let (shown, hidden) = scrub().marked("  plain text  ", TEXT_MAX);
        assert_eq!(shown, "plain text");
        assert!(!hidden);
    }

    #[test]
    fn the_persons_pattern_runs_before_the_cut_so_no_fragment_of_a_secret_is_shown() {
        let secret = format!("ACME-{}", "Q9Z8".repeat(8));
        // The secret starts before, at and after the cut, on both sides of 299/300.
        for lead in 270..=300 {
            let text = format!("{}{secret} and more words after it", "a".repeat(lead));
            let shown = scrub().text(&text, TEXT_MAX);
            assert!(
                !shown.contains("ACME") && !shown.contains("Q9Z8"),
                "{lead}: {shown}"
            );
            assert!(shown.chars().count() <= TEXT_MAX, "{lead}");
            assert_eq!(
                shown.matches("[hidden: ").count(),
                shown.matches(']').count(),
                "{lead}: a marker was cut in two: {shown}"
            );
        }
    }

    /// A value longer than the whole display cut: the cut lands inside the match in the
    /// stored text, so what the screen shows must be the marker, never the value's head.
    fn assert_no_value_fragment(shown: &str, value: &str) {
        assert!(!shown.contains("ACME"), "{shown}");
        let chars: Vec<char> = value.chars().collect();
        for window in chars.windows(16) {
            let window: String = window.iter().collect();
            assert!(!shown.contains(&window), "{window} survived in {shown}");
        }
        assert!(shown.chars().count() <= TEXT_MAX, "{shown}");
        assert_eq!(
            shown.matches("[hidden: ").count(),
            shown.matches(']').count(),
            "a marker was split: {shown}"
        );
    }

    #[test]
    fn a_person_value_longer_than_the_cut_never_shows_its_head() {
        // Dropping the run a cut lands in does not drop a word before it: a value whose
        // match crosses a space only stays out of the text if it was hidden before the cut.
        let spaced = format!("ACME KEY-{}", "Q9Z8".repeat(100));
        let spaced_scrub = scrub_matching("ACME KEY-[A-Z0-9]{400}");
        for lead in [0usize, 100, 290] {
            let text = format!(
                "{}{spaced} {} tail",
                "a ".repeat(lead / 2),
                "b".repeat(TEXT_MAX + 100)
            );
            let shown = spaced_scrub.text(&text, TEXT_MAX);
            assert_no_value_fragment(&shown, &spaced);
            assert!(shown.chars().count() <= TEXT_MAX, "{lead}: {shown}");
        }

        // Longer than TEXT_MAX itself, so even a cut at the cap falls inside the match
        // rather than after it.
        let secret = format!("ACME-{}", "Q9Z8".repeat(100));
        let other = format!("ACME-{}", "X7W6".repeat(100));
        assert!(secret.chars().count() > TEXT_MAX);
        let scrub = scrub_matching("ACME-[A-Z0-9]{400}");
        // The match starts at, before and just before the cut and runs past it; a second
        // value sits wholly after. At 290 the cut falls in the marker the match became,
        // and a split marker is dropped, never shown half.
        for (lead, marker_shown) in [(0usize, true), (100, true), (290, false)] {
            let text = format!(
                "{}{secret} {} {other} tail",
                "a ".repeat(lead / 2),
                "b".repeat(TEXT_MAX + 100)
            );
            let shown = scrub.text(&text, TEXT_MAX);
            assert_no_value_fragment(&shown, &secret);
            assert_no_value_fragment(&shown, &other);
            assert_eq!(
                shown.contains("[hidden: Acme key]"),
                marker_shown,
                "{lead}: {shown}"
            );
        }
    }

    #[test]
    fn a_checks_command_is_named_and_the_secret_scan_still_runs_on_it() {
        let secret = format!("ACME-{}", "Q9Z8".repeat(8));
        let shown = scrub()
            .check_text(&format!("curl -H x:{secret} example.test"), TEXT_MAX)
            .0;
        assert!(
            !shown.contains("ACME") && !shown.contains("Q9Z8"),
            "{shown}"
        );
        // The command is the key's own text, and naming it is what the Run page is for.
        assert_eq!(
            scrub().check_text("cargo test -p x", TEXT_MAX).0,
            "cargo test -p x"
        );
    }

    #[test]
    fn a_check_text_cut_at_its_cap_says_so() {
        let long = format!("cargo test {}", "a".repeat(TEXT_MAX));
        let (shown, truncated) = scrub().check_text(&long, TEXT_MAX);
        assert!(shown.chars().count() <= TEXT_MAX, "{shown}");
        assert!(truncated);
    }

    #[test]
    fn a_stored_text_that_is_the_keys_own_words_is_withheld() {
        let mut scrub = scrub();
        scrub.needles = vec!["cargo test -p x".to_owned()];
        assert_eq!(scrub.text("cargo test -p x", TEXT_MAX), "[check]");
    }

    #[test]
    fn a_checks_text_that_is_a_live_tasks_key_is_withheld() {
        let mut scrub = scrub();
        scrub.check_needles = vec!["cargo test -p x".to_owned()];
        assert_eq!(scrub.check_text("cargo test -p x", TEXT_MAX).0, "[check]");
    }
}
