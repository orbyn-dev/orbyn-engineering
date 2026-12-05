//! A whole Crew worker turn from one directive: `[crew-worker:<file>:<summary>]`.
//!
//! The core writes the worker's prompt around the brief, so a JSON directive cannot reach
//! it; this directive is plain text inside the brief's `outcome`. It runs only in that
//! prompt, never in a lead's `[mcp-call:crew_start]` arguments that carry the same brief.
//! The worker writes the file in `ORBYN_FAKE_CHECKOUT`, commits it with the trailer line
//! the prompt asks for, calls `crew_report` with the new commit, and answers with the
//! tool's own reply. Without the directive every engine turn behaves as it did.
//!
//! A real worker remembers its brief, so the core's retry and change-of-approach prompts
//! (`retry_prompt`, `change_prompt` in the core's `crew/settle.rs`) carry no brief and no
//! directive. The fake remembers it the same way: the first turn saves its file, summary and
//! trailer in the checkout's Git folder, and each of those two prompts runs one more turn from
//! that record, writing a new round's change, committing it and reporting it again. The record
//! is one per checkout, so the fake supports one worker at a time on a checkout.

use std::path::{Component, Path};
use std::process::Output;

use serde_json::{Value, json};

use crate::shared::{command, mcp_call};

const DIRECTIVE: &str = "[crew-worker:";
const WORKER_PROMPT: &str = "<crew-brief trust=\"data\">";
const TRAILER: &str = "Orbyn-Task: ";
const AUTHOR_NAME: &str = "Orbyn Fake Worker";
const AUTHOR_EMAIL: &str = "fake-worker@example.invalid";
const CONTENT: &str = "written by the crew worker\n";
/// Where the worker's record of its first turn lives, inside the checkout's Git folder.
const RECORD: &str = "orbyn-fake-crew-worker.json";
/// The words of the core's two follow-up prompts after a failed check, which name no brief.
const RETRY_PROMPTS: [&str; 3] = [
    "Verification failed. Fix this and call crew_report again.",
    "Verification failed. The details are withheld; fix your work and call crew_report again.",
    "Take a different approach, then call crew_report again.",
];

/// One worker turn: what the first prompt's directive and trailer said, and which round this is.
struct Turn {
    file: String,
    summary: String,
    trailer: String,
    round: u32,
}

/// Whether `prompt` is a turn this worker takes: a first prompt with a directive, or the core's
/// retry or change-of-approach prompt to a worker that already took one.
pub(crate) fn applies(prompt: &str) -> bool {
    prompt.contains(DIRECTIVE) || RETRY_PROMPTS.iter().any(|words| prompt.contains(words))
}

/// Runs the directive in `prompt`, if this is a worker prompt that carries one, and
/// returns the text `crew_report` answered with. `None` leaves the engine's answer alone.
pub(crate) fn run(prompt: &str, mcp_url: Option<&str>) -> Option<String> {
    let turn = if prompt.contains(WORKER_PROMPT) {
        let (file, summary) = directive(prompt)?;
        let trailer = trailer(prompt)?;
        let checkout = checkout();
        let turn = Turn {
            file: file.to_owned(),
            summary: summary.to_owned(),
            trailer: trailer.to_owned(),
            round: 1,
        };
        save(&checkout, &turn);
        turn
    } else if RETRY_PROMPTS.iter().any(|words| prompt.contains(words)) {
        // The core's retry words: the worker's own record says what it was asked to do. A lead
        // prompt that only carries the directive text has neither this wording nor a worker.
        let checkout = checkout();
        let mut turn = load(&checkout)?;
        turn.round += 1;
        save(&checkout, &turn);
        turn
    } else {
        return None;
    };
    let (file, summary) = (turn.file.as_str(), turn.summary.as_str());
    let trailer = turn.trailer.as_str();
    let checkout = checkout();
    let path = Path::new(&checkout).join(file);
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent).expect("create the crew worker file's folder");
    }
    // Each task and round writes its own line, so a commit is never empty and two tasks that
    // write the same file never commit the same bytes.
    let content = format!("{CONTENT}{trailer}, round {}\n", turn.round);
    std::fs::write(&path, content).expect("write the crew worker's file");
    git(&checkout, &["add", "--", file]);
    let summary = if turn.round > 1 {
        format!("{summary}, round {}", turn.round)
    } else {
        summary.to_owned()
    };
    let message = format!("crew worker: {summary}\n\n{trailer}");
    let name = format!("user.name={AUTHOR_NAME}");
    let email = format!("user.email={AUTHOR_EMAIL}");
    git(
        &checkout,
        &[
            "-c",
            name.as_str(),
            "-c",
            email.as_str(),
            "-c",
            "commit.gpgsign=false",
            "-c",
            // No hook from a global config can change the fixed turn.
            "core.hooksPath=.git/orbyn-no-hooks",
            "commit",
            "-q",
            "-m",
            message.as_str(),
            "--",
            file,
        ],
    );
    let commit = String::from_utf8_lossy(&git(&checkout, &["rev-parse", "HEAD"]).stdout)
        .trim()
        .to_owned();
    let url = mcp_url.expect("a crew worker directive needs the run's MCP URL");
    let (_, reply) = mcp_call(
        url,
        1,
        "tools/call",
        json!({
            "name": "crew_report",
            "arguments": { "summary": summary.as_str(), "commit": commit },
        }),
    );
    Some(
        reply
            .pointer("/result/content/0/text")
            .and_then(Value::as_str)
            .map_or_else(|| reply.to_string(), str::to_owned),
    )
}

fn checkout() -> String {
    std::env::var("ORBYN_FAKE_CHECKOUT").expect("a crew worker directive needs ORBYN_FAKE_CHECKOUT")
}

/// The record file of a checkout's worker: `<git dir>/orbyn-fake-crew-worker.json`.
fn record_path(checkout: &str) -> std::path::PathBuf {
    let dir = String::from_utf8_lossy(&git(checkout, &["rev-parse", "--absolute-git-dir"]).stdout)
        .trim()
        .to_owned();
    Path::new(&dir).join(RECORD)
}

fn save(checkout: &str, turn: &Turn) {
    let record = json!({
        "file": turn.file, "summary": turn.summary, "trailer": turn.trailer, "round": turn.round,
    });
    std::fs::write(record_path(checkout), record.to_string())
        .expect("write the crew worker's record");
}

/// The worker's record of its last turn, or `None` when it never took a first turn here.
fn load(checkout: &str) -> Option<Turn> {
    let record: Value =
        serde_json::from_str(&std::fs::read_to_string(record_path(checkout)).ok()?).ok()?;
    Some(Turn {
        file: record["file"].as_str()?.to_owned(),
        summary: record["summary"].as_str()?.to_owned(),
        trailer: record["trailer"].as_str()?.to_owned(),
        round: u32::try_from(record["round"].as_u64()?).ok()?,
    })
}

/// The file and summary in `[crew-worker:<file>:<summary>]`. The file stays a relative
/// path inside the checkout, and both parts are non-empty.
fn directive(prompt: &str) -> Option<(&str, &str)> {
    let rest = prompt.split(DIRECTIVE).nth(1)?;
    let (body, _) = rest.split_once(']')?;
    let (file, summary) = body.split_once(':')?;
    let (file, summary) = (file.trim(), summary.trim());
    if file.is_empty() || summary.is_empty() {
        return None;
    }
    let mut parts = Path::new(file).components();
    if !matches!(parts.next(), Some(Component::Normal(_)))
        || parts.any(|part| !matches!(part, Component::Normal(_)))
    {
        return None;
    }
    Some((file, summary))
}

/// The backticked `<trailer>: <task id>` line the core's worker prompt asks the commit to end with.
fn trailer(prompt: &str) -> Option<&str> {
    prompt
        .split('`')
        .skip(1)
        .step_by(2)
        .map(str::trim)
        .find(|line| line.starts_with(TRAILER) && line.len() > TRAILER.len())
}

/// Runs Git in the checkout with a fixed author, so no global Git config is needed.
fn git(checkout: &str, args: &[&str]) -> Output {
    let output = command("git")
        .args(args)
        .current_dir(checkout)
        .env("GIT_AUTHOR_NAME", AUTHOR_NAME)
        .env("GIT_AUTHOR_EMAIL", AUTHOR_EMAIL)
        .env("GIT_COMMITTER_NAME", AUTHOR_NAME)
        .env("GIT_COMMITTER_EMAIL", AUTHOR_EMAIL)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .expect("run git");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_directive_is_opt_in_and_never_runs_in_a_lead_prompt() {
        let lead = format!(
            "[mcp-call:crew_start]{{\"brief\":{{\"outcome\":\"{DIRECTIVE}note\"}}}}[/mcp-call]"
        );
        assert!(run(&lead, Some("http://127.0.0.1:1/mcp/token")).is_none());

        let worker = format!("{WORKER_PROMPT}\nplain worker prompt");
        assert!(run(&worker, Some("http://127.0.0.1:1/mcp/token")).is_none());
    }

    #[test]
    fn the_directive_reads_its_file_summary_and_the_prompt_trailer() {
        let task = format!("sha256:{}", "a".repeat(64));
        let prompt = format!(
            "{WORKER_PROMPT}\nDo it. [crew-worker:notes/a.txt:all done]\n`Orbyn-Task: {task}`"
        );
        assert_eq!(directive(&prompt), Some(("notes/a.txt", "all done")));
        let expected = format!("Orbyn-Task: {task}");
        assert_eq!(trailer(&prompt), Some(expected.as_str()));
    }
}
