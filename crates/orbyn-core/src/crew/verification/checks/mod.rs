//! The check runners of the verifier (docs/crew.md, "Verification without limits"). Each runs
//! one check of the answer key in the task's checkout and says what happened. It is code, not a
//! model, and it never decides pass or fail for the whole key: `verify` does that.
//!
//! This version runs the command kinds (`command`, `test`, `lint`, `typecheck`,
//! `custom_script`), `file_scope`, `diff_size`, `schema`, `secret_scan`, `repo_required`,
//! `http_probe`, `licence_scan` and the page kinds (`preview`, `visual_compare`, `screenshot_only`,
//! `performance_budget`, `accessibility_audit`) where the desktop app registers its page host;
//! `manual` is a person's decision, taken in the verifier itself. Without that host a page kind
//! reports `skipped` with the accepted limit it records (#793), as does `licence_scan` when the
//! project's `.orbyn/crew.json` lists no allowed licences (it reads licences offline from the checkout
//! and runs when it does): the limit names what the kind needs and the decision that has to come
//! first, so the result lists it as not verified and says why rather than passing or failing on a guess.

mod command;
mod content;
mod git_scope;

use std::path::Path;
use std::time::{Duration, Instant};

use orbyn_contracts::{CheckKind, CheckOutcome, CheckParams, CrewCheck, CrewPathPattern};

#[cfg(test)]
pub use command::failing_names;
use command::run_command;
pub use command::{COULD_NOT_START, RAN_OUT_OF_TIME, TOO_MUCH_OUTPUT, tail, tail_lines_bytes};
pub(crate) use command::{run_line, run_line_capped};
use content::{schema, secret_scan};
pub(in crate::crew) use git_scope::changed;
pub use git_scope::covers;
use git_scope::{diff_size, file_scope, repo_required};

/// No check runs longer than this.
pub(super) const TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// What one check did.
#[derive(Clone, Debug)]
pub struct Ran {
    pub outcome: CheckOutcome,
    pub exit_code: Option<u32>,
    /// The exact command, or the check's own description when nothing ran.
    pub command: String,
    pub log: String,
    pub duration_ms: u64,
    /// Why it failed, in words a worker may read. It never holds the check itself.
    pub reason: Option<String>,
    /// What failed, by name: the failing tests, or the files outside the lease. The loop guard
    /// compares these, not the output, which changes between runs.
    pub names: Vec<String>,
    /// What a page check observed, before the core caps it for storage. None for every other check.
    pub page: Option<orbyn_contracts::PageDetail>,
    /// Metadata for actual retained files, never paths or check text.
    pub artifacts: Vec<orbyn_contracts::EvidenceArtifact>,
}

/// Where the checks run.
pub struct Site<'a> {
    pub worktree: &'a Path,
    /// When the task's time budget ends: no check runs past it.
    pub deadline: Instant,
    /// The commit the worker started from, for the diff checks.
    pub base: Option<&'a str>,
}

pub(in crate::crew) fn ran(
    outcome: CheckOutcome,
    command: String,
    log: String,
    started: Instant,
) -> Ran {
    Ran {
        outcome,
        exit_code: None,
        command,
        log,
        duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        reason: None,
        names: Vec::new(),
        page: None,
        artifacts: Vec::new(),
    }
}

pub(super) fn error(command: String, why: &str, started: Instant) -> Ran {
    let mut result = ran(CheckOutcome::Error, command, why.to_owned(), started);
    result.reason = Some(why.to_owned());
    result
}

fn kind_name(check: &CrewCheck) -> String {
    crate::crew::wire_name(&check.kind)
}

/// The core's fix guard. Only the verifier of a recorded fix task calls this; an ordinary
/// `repo_required` check runs the repository's own checks instead.
pub(in crate::crew) fn fix_touched(path: &str, digest: &str, site: &Site<'_>) -> Ran {
    let started = Instant::now();
    let description = "byte comparison: chk-fix-touched".to_owned();
    if Instant::now() >= site.deadline {
        return error(
            description,
            "The task's time budget ran out before this check could run.",
            started,
        );
    }
    let Ok(pattern) = CrewPathPattern::new(path) else {
        return error(description, "The finding's path is invalid.", started);
    };
    if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
        return error(
            description,
            "The fix's original bytes were not recorded.",
            started,
        );
    }
    let snapshot = crate::crew::protect::snapshot(site.worktree, &[pattern]);
    if Instant::now() >= site.deadline {
        return error(
            description,
            "The task's time budget ran out during the byte check.",
            started,
        );
    }
    let Some(now) = snapshot.get(path).filter(|entry| entry.kind == "file") else {
        return error(
            description,
            "The finding's file cannot be read as a regular file.",
            started,
        );
    };
    let mut result = ran(
        if now.sha256 == digest {
            CheckOutcome::Fail
        } else {
            CheckOutcome::Pass
        },
        description,
        String::new(),
        started,
    );
    if now.sha256 == digest {
        result.reason = Some("The finding's file has not changed.".to_owned());
        result.names.push(path.to_owned());
    }
    result
}

/// Runs one check.
pub async fn run_check(check: &CrewCheck, site: &Site<'_>) -> Ran {
    run_check_with(check, site, None).await
}

/// Runs one check, with the desktop browser for the page kinds when this device has one. Without it a page kind reports
/// `skipped` with its recorded limit, as before.
pub(in crate::crew) async fn run_check_with(
    check: &CrewCheck,
    site: &Site<'_>,
    page: Option<&crate::crew::browser::PageHost>,
) -> Ran {
    let started = Instant::now();
    let description = format!("{}: {}", kind_name(check), check.id);
    match check.typed_params() {
        Ok(CheckParams::Run(params)) => {
            run_command(
                &params.run,
                params.expect_exit.unwrap_or(0),
                site,
                started,
                None,
            )
            .await
        }
        Ok(CheckParams::FileScope(params)) => {
            file_scope(&params.only, site, description, started).await
        }
        Ok(CheckParams::DiffSize(params)) => {
            diff_size(
                params.max_files,
                params.max_lines,
                site,
                description,
                started,
            )
            .await
        }
        Ok(CheckParams::Schema(params)) => schema(&params, site, description, started),
        Ok(CheckParams::HttpProbe(params)) => {
            let allowed = TIMEOUT.min(site.deadline.saturating_duration_since(Instant::now()));
            crate::crew::http_probe::probe(&params, allowed, description, started).await
        }
        Ok(CheckParams::Named(params)) => {
            if check.kind == CheckKind::RepoRequired {
                repo_required(&params, site, description, started).await
            } else {
                skipped(check, started)
            }
        }
        Ok(CheckParams::Empty(_)) => {
            if check.kind == CheckKind::SecretScan {
                secret_scan(site, description, started).await
            } else if check.kind == CheckKind::LicenceScan {
                let allowed = TIMEOUT.min(site.deadline.saturating_duration_since(Instant::now()));
                match crate::crew::licence::scan(site, allowed, description, started).await {
                    crate::crew::licence::Scan::Done(result) => *result,
                    crate::crew::licence::Scan::NotConfigured => skipped(check, started),
                }
            } else {
                skipped(check, started)
            }
        }
        Ok(CheckParams::Visual(params)) => match page {
            Some(page) => {
                crate::crew::visual::visual(
                    check.id.as_str(),
                    &params,
                    page,
                    site,
                    description,
                    started,
                )
                .await
            }
            None => skipped(check, started),
        },
        Ok(CheckParams::Budget(params)) => match page {
            Some(page) => {
                crate::crew::budget::budget(&params, page, site, description, started).await
            }
            None => skipped(check, started),
        },
        Ok(CheckParams::Preview(params)) => match page {
            Some(page) => {
                crate::crew::preview::preview(&params, page, site, description, started).await
            }
            None => skipped(check, started),
        },
        Ok(CheckParams::Page(params)) => match (&check.kind, page) {
            (CheckKind::ScreenshotOnly, Some(page)) => {
                crate::crew::browser::screenshot_only(
                    &params,
                    page,
                    site.deadline,
                    description,
                    started,
                )
                .await
            }
            (CheckKind::AccessibilityAudit, Some(page)) => {
                crate::crew::accessibility::audit(
                    &params,
                    page,
                    site.deadline,
                    description,
                    started,
                )
                .await
            }
            _ => skipped(check, started),
        },
        Err(why) => error(description, &why.message, started),
    }
}

/// The result of a kind this version does not run: it says so, says what it needs, and it passes
/// and fails nothing. A skip is never silent: the limit travels as the reason, the log (the
/// Evidence excerpt) and the result's not-verified line, which comes from `command`.
fn skipped(check: &CrewCheck, started: Instant) -> Ran {
    let why = skip_reason(&check.kind);
    let mut result = ran(
        CheckOutcome::Skipped,
        format!("{}: not run by this version. {why}", kind_name(check)),
        why.to_owned(),
        started,
    );
    result.reason = Some(why.to_owned());
    result
}

/// The kinds that still have an accepted limit where their host or decision is absent, each with
/// what the kind needs and the decision that has to come before it can run (#793). A page kind runs
/// where the desktop host can make it and falls back to this sentence without one. The sentence is
/// also the result's not-verified line, which the run page cuts at 200 characters, so each one stays
/// well under that. The same sentences are recorded in docs/crew.md, "Check kinds this version does
/// not run", and a test compares the two.
const ACCEPTED_LIMITS: [(CheckKind, &str); 6] = [
    (
        CheckKind::Preview,
        "A preview needs the desktop app's browser engine, and this device offers none. The decision is made: the key's serve command serves the page, and an error-level console message fails it.",
    ),
    (
        CheckKind::VisualCompare,
        "A visual compare needs the desktop app's browser engine, and this device offers none. The decision is made: a protected baseline, 0.1% of pixels, images kept in the run's evidence.",
    ),
    (
        CheckKind::ScreenshotOnly,
        "A screenshot needs the desktop app's browser engine, and this device offers none. The decision on storage is made: the image stays in the run's evidence.",
    ),
    (
        CheckKind::AccessibilityAudit,
        "An accessibility audit needs the desktop app's browser engine and a rendered page. The decision is made: our own probe set, no axe, no third-party script. Colour contrast is not checked.",
    ),
    (
        CheckKind::PerformanceBudget,
        "A performance budget needs the desktop app's browser engine, and this device offers none. The decision is made: the key names the metric and its maximum.",
    ),
    (
        CheckKind::LicenceScan,
        "A licence scan is not configured: .orbyn/crew.json lists no allowed licences, and Orbyn ships no default list. The decision is the project's: set licences.allowed.",
    ),
];

/// A kind whose limit is in [`ACCEPTED_LIMITS`] but whose sentence was not found there: the list is
/// the record, so this is only reachable if the two disagree.
const NO_LIMIT_RECORDED: &str =
    "This kind has no runner in this version and no accepted limit recorded for it.";

/// A kind that does have a runner reached `skipped`, which is a bug here rather than a limit.
const HAS_A_RUNNER: &str =
    "This kind has a runner in this version, so a skip is a bug and not a limit.";

/// Why one kind without its host or decision stays skipped, in one sentence: its accepted limit, or
/// `manual`'s own answer (a person decides it in the verifier). Every kind is listed, so a kind
/// added later has to be classified here rather than skipping without a word.
fn skip_reason(kind: &CheckKind) -> &'static str {
    match kind {
        CheckKind::Preview
        | CheckKind::VisualCompare
        | CheckKind::ScreenshotOnly
        | CheckKind::AccessibilityAudit
        | CheckKind::PerformanceBudget
        | CheckKind::LicenceScan => ACCEPTED_LIMITS
            .iter()
            .find(|(listed, _)| listed == kind)
            .map_or(NO_LIMIT_RECORDED, |(_, why)| *why),
        CheckKind::Manual => {
            "A manual check is decided by a person in the verifier, so no runner runs it."
        }
        CheckKind::Command
        | CheckKind::Test
        | CheckKind::Lint
        | CheckKind::Typecheck
        | CheckKind::CustomScript
        | CheckKind::FileScope
        | CheckKind::DiffSize
        | CheckKind::Schema
        | CheckKind::HttpProbe
        | CheckKind::RepoRequired
        | CheckKind::SecretScan => HAS_A_RUNNER,
    }
}
