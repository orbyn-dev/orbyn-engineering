//! A whole Crew worker turn from one directive: `[crew-worker:<file>:<summary>]`.
//!
//! The core writes the worker's prompt around the brief, so a JSON directive cannot reach
//! it; this directive is plain text inside the brief's `outcome`. It runs only in that
//! prompt, never in a lead's `[mcp-call:crew_start]` arguments that carry the same brief.
//! The worker writes the file in `ORBYN_FAKE_CHECKOUT`, commits it with the trailer line
//! the prompt asks for, calls `crew_report` with the new commit, and answers with the
//! tool's own reply. Without the directive every engine turn behaves as it did.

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

/// Runs the directive in `prompt`, if this is a worker prompt that carries one, and
/// returns the text `crew_report` answered with. `None` leaves the engine's answer alone.
pub(crate) fn run(prompt: &str, mcp_url: Option<&str>) -> Option<String> {
    if !prompt.contains(WORKER_PROMPT) {
        return None;
    }
    let (file, summary) = directive(prompt)?;
    let trailer = trailer(prompt)?;
    let checkout = std::env::var("ORBYN_FAKE_CHECKOUT")
        .expect("a crew worker directive needs ORBYN_FAKE_CHECKOUT");
    let path = Path::new(&checkout).join(file);
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent).expect("create the crew worker file's folder");
    }
    std::fs::write(&path, CONTENT).expect("write the crew worker's file");
    git(&checkout, &["add", "--", file]);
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
            "arguments": { "summary": summary, "commit": commit },
        }),
    );
    Some(
        reply
            .pointer("/result/content/0/text")
            .and_then(Value::as_str)
            .map_or_else(|| reply.to_string(), str::to_owned),
    )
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
