use orbyn_contracts::CrewEvalSample;

use super::{
    BRIEF_CHARS_MAX, BRIEF_CLOSE, BRIEF_INTRO, BRIEF_LESSONS_MAX, BRIEF_OPEN, LessonBrief,
    REVERT_DEFAULT_REASON, SECRET_REFUSAL, TEXT_MAX, WINDOW_SECS,
};
use crate::crew::guard::{refuse_leak, refuse_secret};
use crate::crew::verify::Failed;
use crate::error::{CoreError, Result};
use crate::store::{CrewLesson, LessonEvidence};
use crate::util::{parse_time, sha256_hex};

/// The wire copy of one stored sample: ids, enums and counts only, never text.
pub(super) fn sample_view(sample: crate::store::CrewEvalSample) -> CrewEvalSample {
    CrewEvalSample {
        task_id: sample.task_id,
        project_id: sample.project_id,
        kind: sample.kind,
        had_lessons: sample.had_lessons,
        lesson_ids: sample.lesson_ids,
        left_out_ids: sample.left_out_ids,
        outcome: sample.outcome,
        stop_reason: sample.stop_reason,
        engine: sample.engine,
        created_at: sample.created_at,
        finished_at: sample.finished_at,
    }
}

/// The grouping columns of a repeated failure: every failing check kind, sorted and deduped and joined with `+`, and
/// the smallest path area the failure names. Both are derived from what a lesson may say, never from the key.
pub(super) fn failure_group(failures: &[Failed]) -> (Option<String>, Option<String>) {
    let mut kinds: Vec<String> = failures
        .iter()
        .map(|failure| one_line(&failure.kind.word()))
        .filter(|kind| !kind.is_empty())
        .collect();
    kinds.sort_unstable();
    kinds.dedup();
    let check_kind = (!kinds.is_empty()).then(|| kinds.join("+"));
    let path_class = failures
        .iter()
        .flat_map(|failure| failure.names.iter())
        .filter_map(|name| path_area(name))
        .min();
    (check_kind, path_class)
}

/// The grouping path class of an escape: its first non-empty area, as the lesson's sentence names it.
pub(super) fn escape_path_class(areas: &[String]) -> Option<String> {
    areas
        .iter()
        .map(|area| one_line(area))
        .find(|area| !area.is_empty())
}

/// Source 1's sentence: the failing checks by kind, where they failed and the guard's safe failure sentence.
/// A check's id, its command or any other part of the key never enters the text (H1); only its kind does.
pub(super) fn fingerprint_text(failures: &[Failed]) -> Option<String> {
    let mut kinds: Vec<String> = failures
        .iter()
        .map(|failure| one_line(&failure.kind.word()))
        .collect();
    kinds.sort_unstable();
    kinds.dedup();
    if kinds.is_empty() {
        return None;
    }
    let kinds: Vec<String> = kinds
        .iter()
        .take(3)
        .map(|kind| format!("`{kind}`"))
        .collect();
    let area = failures
        .iter()
        .flat_map(|failure| failure.names.iter())
        .filter_map(|name| path_area(name))
        .min();
    let where_it_failed = match (
        area,
        failures.iter().any(|failure| !failure.names.is_empty()),
    ) {
        (Some(area), _) => format!("files under `{area}`"),
        (None, true) => "the tests".to_owned(),
        (None, false) => "the checks".to_owned(),
    };
    let sentence = one_line(&failures[0].reason);
    clean_generated(&format!(
        "Checks like {} failed on {where_it_failed} before: {sentence}",
        kinds.join(", ")
    ))
}

/// Source 2's sentence: where it was, whether it escaped or was reverted, and the recorded reason.
pub(super) fn escape_text(reason: &str, areas: &[String], reverted: bool) -> String {
    let area = areas
        .iter()
        .map(|area| one_line(area))
        .find(|area| !area.is_empty())
        .map(|area| format!(" in `{area}`"))
        .unwrap_or_default();
    let verb = if reverted { "was reverted" } else { "escaped" };
    let reason = one_line(reason);
    let reason = if reverted && reason == REVERT_DEFAULT_REASON {
        String::new()
    } else {
        reason
    };
    let text = if reason.is_empty() {
        format!("A change{area} {verb}.")
    } else {
        format!("A change{area} {verb}: {reason}")
    };
    clean_generated(&text).unwrap_or_else(|| format!("A change{area} {verb}."))
}

/// The dedupe key of a repeated failure: one repository's one fingerprint.
pub(super) fn fingerprint_key(project: &str, fingerprint: &str) -> String {
    sha256_hex(format!("fingerprint:{project}:{fingerprint}").as_bytes())
}

/// The dedupe key of a confirmed escape that is not a revert.
pub(super) fn escape_key(id: &str) -> String {
    sha256_hex(format!("escape:{id}").as_bytes())
}

/// The dedupe key of a reverted merge: the person's revert and a later confirm of its escape are one lesson.
pub(super) fn merge_key(merge_task: &str) -> String {
    sha256_hex(format!("merge:{merge_task}").as_bytes())
}

pub(super) fn escape_evidence(escape_id: &str, merge_task: &str) -> Vec<LessonEvidence> {
    vec![
        LessonEvidence {
            kind: "escape".to_owned(),
            id: escape_id.to_owned(),
        },
        LessonEvidence {
            kind: "merge".to_owned(),
            id: merge_task.to_owned(),
        },
    ]
}

/// The loop guard's fingerprint, and nothing like the no-report sentinel.
pub(super) fn is_guard_fingerprint(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Whether a task created then is inside the 60-day window ending now.
pub(super) fn within_window(created_at: &str, now: i64) -> bool {
    parse_time(created_at).is_some_and(|at| at >= now - WINDOW_SECS)
}

/// The lesson ids that are now a skill, by that skill's name. A read failure is no skills, so the lessons stay normal.
pub(in crate::crew) type LessonSkills = std::collections::HashMap<String, String>;

/// The block one brief carries, from the reads it makes. Lessons are an enhancement, never a rule: a read
/// failure shows no lesson and the start goes on. A lesson the brief's key check leaves out is counted, not shown,
/// and one that is now a skill is left out until that skill is removed.
pub(in crate::crew) fn lessons_brief(
    use_lessons: Result<bool>,
    repo: Result<Vec<CrewLesson>>,
    global: Result<Vec<CrewLesson>>,
    skills: Result<LessonSkills>,
    needles: &[String],
) -> LessonBrief {
    match use_lessons {
        Ok(true) => {}
        Ok(false) => return LessonBrief::none(),
        Err(error) => {
            tracing::warn!(%error, "the use-lessons switch could not be read, so no lesson is shown");
            return LessonBrief::none();
        }
    }
    let repo = match repo {
        Ok(lessons) => lessons,
        Err(error) => {
            tracing::warn!(%error, "lessons could not be read, so none is shown");
            return LessonBrief::none();
        }
    };
    let global = match global {
        Ok(lessons) => lessons,
        Err(error) => {
            tracing::warn!(%error, "global lessons could not be read, so none is shown");
            return LessonBrief::none();
        }
    };
    // Failing to read what is now a skill shows the lessons as usual: a proposal is an offer, and a missing skill
    // check never hides a lesson that is still data.
    let skills = match skills {
        Ok(skills) => skills,
        Err(error) => {
            tracing::warn!(%error, "the skills a lesson became could not be read, so lessons stay normal");
            LessonSkills::new()
        }
    };
    let (chosen, left_out) = choose_lessons(&repo, &global, needles, &skills);
    if chosen.is_empty() {
        return LessonBrief {
            block: None,
            used: Vec::new(),
            left_out,
        };
    }
    let block = format!("{BRIEF_INTRO}\n{}", lesson_block(&chosen));
    LessonBrief {
        block: Some(block),
        used: chosen.iter().map(|lesson| lesson.id.clone()).collect(),
        left_out,
    }
}

/// The lessons one brief carries, in order, and the ids its key check left out. A lesson outside the caps is not
/// chosen; one the key's text appears in is left out and counted; one that looks like a secret is never shown; one
/// that is now a skill is left out until that skill is removed.
pub(in crate::crew) fn choose_lessons<'a>(
    repo: &'a [CrewLesson],
    global: &'a [CrewLesson],
    needles: &[String],
    skills: &LessonSkills,
) -> (Vec<&'a CrewLesson>, Vec<String>) {
    let mut chosen: Vec<&CrewLesson> = Vec::new();
    let mut left_out: Vec<String> = Vec::new();
    let mut characters = 0;
    for lesson in repo.iter().chain(global) {
        if chosen.len() >= BRIEF_LESSONS_MAX {
            break;
        }
        if lesson.state != "active" || lesson.hidden_by_cap {
            continue;
        }
        // It is now a skill: the skill carries it, so the brief leaves it out while the skill exists.
        if skills.contains_key(&lesson.id) {
            continue;
        }
        let value = serde_json::json!({ "lesson": lesson.text });
        // A lesson is secret-scanned when it is written, so this only guards a damaged row: it is never shown.
        if refuse_secret(&value).is_err() {
            continue;
        }
        // A key written after the lesson can repeat its text: that lesson leaves this brief, and is counted.
        if refuse_leak(&value, needles).is_err() {
            left_out.push(lesson.id.clone());
            continue;
        }
        let length = lesson.text.chars().count();
        if characters + length > BRIEF_CHARS_MAX {
            break;
        }
        characters += length;
        chosen.push(lesson);
    }
    (chosen, left_out)
}

/// The block a worker reads: the wrapper with one line per lesson, escaped so a lesson can never close it.
fn lesson_block(chosen: &[&CrewLesson]) -> String {
    let lines: Vec<String> = chosen
        .iter()
        .map(|lesson| format!("- {}", escape(&lesson.text)))
        .collect();
    format!("{BRIEF_OPEN}\n{}\n{BRIEF_CLOSE}", lines.join("\n"))
}

/// `&` and `<` are written as entities, so a lesson can never close the wrapper; the bus does the same.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;")
}

/// A person's own words: trimmed, 1 to 300 characters, no character that hides text, secret-scanned before any
/// redaction so a secret is refused rather than quietly masked.
pub(in crate::crew) fn person_text(words: &str) -> Result<String> {
    refuse_secret_text(words)?;
    crate::crew::background::text("lesson", words, TEXT_MAX)
        .map_err(|error| CoreError::Invalid(error.public_message()))
}

/// The secret scan of a lesson's text: a secret is refused, never stored.
pub(in crate::crew) fn refuse_secret_text(text: &str) -> Result<()> {
    if crate::crew::guard::find_secret(&serde_json::json!({ "text": text })).is_some() {
        return Err(CoreError::Refused {
            status: 400,
            code: "secret_refused",
            message: SECRET_REFUSAL.to_owned(),
            detail: serde_json::Value::Null,
        });
    }
    Ok(())
}

/// Whether a lesson's text names a repository-relative path: a `/` path that `path_problem` accepts, or a file name
/// with an alphabetic extension of at least two letters. A URL is not a path.
pub(in crate::crew) fn names_path(text: &str) -> bool {
    text.split_whitespace()
        .map(token)
        .filter(|token| !token.is_empty())
        .any(|token| {
            if token.contains("://") {
                return false;
            }
            if token.contains('/') {
                // Path syntax of any kind names a path: a rejected one (absolute, `..`) is still not path-free text,
                // and a global lesson may not carry it.
                return true;
            }
            file_name(token)
        })
}

fn token(text: &str) -> &str {
    text.trim_matches(|c: char| !(c.is_alphanumeric() || matches!(c, '/' | '.' | '_' | '-')))
        // A file name at the end of a sentence keeps no full stop.
        .trim_end_matches('.')
}

fn file_name(token: &str) -> bool {
    let Some((stem, extension)) = token.rsplit_once('.') else {
        return false;
    };
    let letters = extension.chars().count();
    // One letter is an extension only after a stem of two or more (`parser.c`), which keeps `e.g.` and `i.e.` out.
    !stem.is_empty()
        && (2..=10).contains(&letters) | (letters == 1 && stem.chars().count() >= 2)
        && extension.chars().all(|c| c.is_ascii_alphabetic())
}

/// The folder class of a name that is a repository-relative path, if it is one: the area
/// `area_of` names, and the folder itself when that area is the file.
fn path_area(name: &str) -> Option<String> {
    let token = token(name.trim());
    (token.contains('/')
        && !token.contains(char::is_whitespace)
        && crate::crew::classes::path_problem(token).is_none())
    .then(|| {
        let area = crate::crew::autopilot::area_of(token);
        if area == token {
            token
                .rsplit_once('/')
                .map_or(area.clone(), |(folder, _)| folder.to_owned())
        } else {
            area
        }
    })
}

/// Text a person can read: one line of at most 300 characters, no control or hidden characters.
pub(super) fn clean_generated(text: &str) -> Option<String> {
    let one_line = one_line(text);
    let cleaned: String = one_line
        .chars()
        .filter(|c| !c.is_control() && !crate::crew::background::invisible(*c))
        .collect();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        return None;
    }
    Some(cap_chars(cleaned, TEXT_MAX))
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn cap_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut cut: String = text.chars().take(max.saturating_sub(3)).collect();
    cut.push_str("...");
    cut
}
