//! A whole Crew worker turn from one directive: `[crew-worker:<file>:<summary>]`.
//!
//! The core writes the worker's prompt around the brief, so a JSON directive cannot reach
//! it; this directive is plain text inside the brief's `outcome`. It runs only in that
//! prompt, never in a lead's `[mcp-call:crew_start]` arguments that carry the same brief.
//! The worker writes the file in its current checkout (or `ORBYN_FAKE_CHECKOUT`), commits it with the trailer line
//! the prompt asks for, calls `crew_report` with the new commit, and answers with the
//! tool's own reply. Without the directive every engine turn behaves as it did.
//!
//! `[crew-worker-call:<tool>]<json args>[/crew-worker-call]` (one or more) is a worker turn
//! that only calls those tools over its own MCP and answers with what each replied, so a spec
//! can read what a worker is refused. It writes, commits and reports nothing. The core writes
//! the brief into the prompt as JSON, so the arguments may arrive with escaped quotes.
//!
//! `[crew-approvals:<input> ;; <input> ...]` makes the worker send those Bash commands, in order, to the
//! approval tool the same way a real engine does, before anything else. The core decides each one (a hard
//! rule, the injection scan, the denial counts), so a spec can trip `too_many_denials` with refused commands
//! or `injection_suspected` with a command whose text reads as injected instructions. The marker works
//! alone or with a `[crew-worker:...]` directive; the worker then goes on to its commit and report.
//!
//! A real worker remembers its brief, so the core's retry and change-of-approach prompts
//! (`retry_prompt`, `change_prompt` in the core's `crew/settle.rs`) carry no brief and no
//! directive. The fake remembers it the same way: the first turn saves its file, summary and
//! trailer in the checkout's Git folder, and each of those two prompts runs one more turn from
//! that record, writing a new round's change, committing it and reporting it again. The record
//! is one per checkout, so the fake supports one worker at a time on a checkout.
//!
//! `[crew-ask:<question text>]` (one or more) makes the worker ask the person that question through `AskUserQuestion`, the way
//! a real engine does, after its approvals and before anything else, and wait for the answer (it blocks until the person
//! answers, dismisses it or the run ends). The text may not hold a `]`. Alone it ends the turn with the answer; with a
//! `[crew-worker:...]` directive the worker goes on to its commit and report once it is answered.

use std::path::{Component, Path};
use std::process::Output;

use serde_json::{Value, json};

use crate::shared::{command, mcp_call};

const DIRECTIVE: &str = "[crew-worker:";
const CALL: &str = "[crew-worker-call:";
const CALL_END: &str = "[/crew-worker-call]";
pub(crate) const APPROVALS: &str = "[crew-approvals:";
pub(crate) const ASK: &str = "[crew-ask:";
/// In a `[crew-ask:...]` text: replaced, when the worker asks, by `FAKE_TOKEN`.
const TOKEN_MARK: &str = "{ghp-token}";
/// Shaped like a GitHub personal access token; not one.
const FAKE_TOKEN: &str = "ghp_a1B2c3D4e5a1B2c3D4e5a1B2c3D4e5a1B2c3D4e5";
const APPROVAL_SEPARATOR: &str = ";;";
const WORKER_PROMPT: &str = "<crew-brief trust=\"data\">";
const CONTEXT_OPEN: &str = "<orbyn_context>";
const CONTEXT_CLOSE: &str = "</orbyn_context>";
const TRAILER: &str = "Orbyn-Task: ";
const AUTHOR_NAME: &str = "Orbyn Fake Worker";
const AUTHOR_EMAIL: &str = "fake-worker@example.invalid";
const CONTENT: &str = "written by the crew worker\n";
/// Where the worker's record of its first turn lives, inside the checkout's Git folder.
const RECORD: &str = "orbyn-fake-crew-worker.json";
/// How the core's follow-up prompts after a failed check begin (`retry_prompt`, `change_prompt` and
/// the withheld-details message, all in the core's `crew/settle.rs`). They name no brief.
/// They are matched at the start, so a lead's `crew_start` arguments that only quote these words
/// are never taken for one.
const RETRY_PROMPTS: [&str; 3] = [
    "Verification failed. Fix this and call crew_report again.",
    "Verification failed. The details are withheld; fix your work and call crew_report again.",
    "The same failure happened twice, so repeating the same approach will not help.",
];

/// One worker turn: what the first prompt's directive and trailer said, and which round this is.
struct Turn {
    file: String,
    summary: String,
    trailer: String,
    round: u32,
}

/// Strips the core's leading `<orbyn_context>...</orbyn_context>` block when present.
fn strip_context(prompt: &str) -> &str {
    let trimmed = prompt.trim_start();
    let Some(rest) = trimmed.strip_prefix(CONTEXT_OPEN) else {
        return trimmed;
    };
    rest.split_once(CONTEXT_CLOSE)
        .map_or(trimmed, |(_, body)| body.trim_start())
}

/// Whether `prompt` is one of the core's follow-up prompts to a worker after a failed check.
fn is_retry(prompt: &str) -> bool {
    let body = strip_context(prompt);
    RETRY_PROMPTS.iter().any(|words| body.starts_with(words))
}

/// Whether `prompt` is a turn this worker takes: a first prompt with a directive, a tool-call or
/// approval marker, or the core's retry or change-of-approach prompt to a worker that already
/// took a turn.
pub(crate) fn applies(prompt: &str) -> bool {
    prompt.contains(DIRECTIVE)
        || prompt.contains(CALL)
        || prompt.contains(APPROVALS)
        || prompt.contains(ASK)
        || is_retry(prompt)
}

/// Runs the directive in `prompt`, if this is a worker prompt that carries one, and
/// returns the text `crew_report` answered with. `None` leaves the engine's answer alone.
pub(crate) fn run(prompt: &str, mcp_url: Option<&str>) -> Option<String> {
    let turn = if prompt.contains(WORKER_PROMPT) {
        let calls = calls(prompt);
        if !calls.is_empty() {
            let url = mcp_url.expect("a crew worker directive needs the run's MCP URL");
            return Some(run_calls(&calls, url));
        }
        let requests = approvals(prompt);
        let mut asked = if requests.is_empty() {
            None
        } else {
            let url = mcp_url.expect("a crew worker approval list needs the run's MCP URL");
            Some(send_approvals(url, &requests))
        };
        let questions = asks(prompt);
        if !questions.is_empty() {
            let url = mcp_url.expect("a crew worker question needs the run's MCP URL");
            let heard = send_asks(url, &questions);
            asked = Some(match asked {
                Some(before) => format!("{before}\n{heard}"),
                None => heard,
            });
        }
        let Some((file, summary)) = directive(prompt) else {
            return asked;
        };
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
    } else if is_retry(prompt) {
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
    if let Ok(cwd) = std::env::current_dir()
        && cwd.join(".git").exists()
    {
        return cwd.to_string_lossy().into_owned();
    }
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

/// Calls each tool in turn and returns one line per call, `<tool>: <reply text>`, which is
/// the tool's own answer whether it ran or was refused.
fn run_calls(calls: &[(&str, Value)], url: &str) -> String {
    let mut lines = Vec::new();
    for (id, (tool, arguments)) in calls.iter().enumerate() {
        let (_, reply) = mcp_call(
            url,
            id as u64 + 1,
            "tools/call",
            json!({ "name": tool, "arguments": arguments }),
        );
        let text = reply
            .pointer("/result/content/0/text")
            .and_then(Value::as_str)
            .map_or_else(|| reply.to_string(), str::to_owned);
        let failed = reply
            .pointer("/result/isError")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        lines.push(format!("{tool} error={failed}: {text}"));
    }
    lines.join("\n")
}

/// The inputs in `[crew-approvals:a ;; b]`, in order, trimmed, empty ones dropped.
pub(crate) fn approvals(prompt: &str) -> Vec<String> {
    let Some(rest) = prompt.split(APPROVALS).nth(1) else {
        return Vec::new();
    };
    let Some((body, _)) = rest.split_once(']') else {
        return Vec::new();
    };
    body.split(APPROVAL_SEPARATOR)
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Sends each command as a `Bash` approval request, one after the other, and answers with the decisions
/// the core gave (`allow` or `deny`, and its words), one line per request.
fn send_approvals(url: &str, requests: &[String]) -> String {
    let mut lines = Vec::new();
    for (index, command) in requests.iter().enumerate() {
        let id = 100 + index as u64;
        let (_, reply) = mcp_call(
            url,
            id,
            "tools/call",
            json!({
                "name": "approve",
                "arguments": {
                    "tool_name": "Bash",
                    "input": { "command": command },
                    "tool_use_id": format!("toolu_approval_{index}"),
                },
            }),
        );
        let text = reply
            .pointer("/result/content/0/text")
            .and_then(Value::as_str)
            .unwrap_or("{}");
        let decision: Value = serde_json::from_str(text).unwrap_or(Value::Null);
        lines.push(format!(
            "{}: {}",
            decision["behavior"].as_str().unwrap_or("none"),
            decision["message"].as_str().unwrap_or("")
        ));
    }
    lines.join("\n")
}

/// The questions in `[crew-ask:text]`, in order, trimmed, empty ones dropped.
pub(crate) fn asks(prompt: &str) -> Vec<String> {
    prompt
        .split(ASK)
        .skip(1)
        .filter_map(|rest| rest.split_once(']'))
        .map(|(text, _)| text.trim())
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Expands the token placeholder in an ask prompt right before sending the approval request.
fn expand_ask_question(question: &str) -> String {
    question.replace(TOKEN_MARK, FAKE_TOKEN)
}

/// Asks each question as an `AskUserQuestion` approval request, one after the other, each blocking until the person
/// answers it, and answers with what came back (`allow` and the answer, or `deny` and its words), one line per question.
fn send_asks(url: &str, questions: &[String]) -> String {
    let mut lines = Vec::new();
    for (index, question) in questions.iter().enumerate() {
        let question = expand_ask_question(question);
        let (_, reply) = mcp_call(
            url,
            200 + index as u64,
            "tools/call",
            json!({
                "name": "approve",
                "arguments": {
                    "tool_name": "AskUserQuestion",
                    "tool_use_id": format!("toolu_ask_{index}"),
                    "input": { "questions": [{
                        "question": &question,
                        "header": "Question",
                        "multiSelect": false,
                        "options": [
                            { "label": "Yes", "description": "Go ahead" },
                            { "label": "No", "description": "Do not" },
                        ],
                    }]},
                },
            }),
        );
        let text = reply
            .pointer("/result/content/0/text")
            .and_then(Value::as_str)
            .unwrap_or("{}");
        let decision: Value = serde_json::from_str(text).unwrap_or(Value::Null);
        lines.push(format!(
            "ask {}: {}",
            decision["behavior"].as_str().unwrap_or("none"),
            decision["updatedInput"]["answers"][question.as_str()]
                .as_str()
                .or_else(|| decision["message"].as_str())
                .unwrap_or("-")
        ));
    }
    lines.join("\n")
}

/// The tool and JSON arguments of every `[crew-worker-call:<tool>]<json>[/crew-worker-call]`.
/// A call whose arguments are not JSON is left out.
fn calls(prompt: &str) -> Vec<(&str, Value)> {
    prompt
        .split(CALL)
        .skip(1)
        .filter_map(|rest| {
            let (tool, rest) = rest.split_once(']')?;
            let (arguments, _) = rest.split_once(CALL_END)?;
            let parsed = serde_json::from_str(arguments)
                .or_else(|_| serde_json::from_str(&arguments.replace("\\\"", "\"")))
                .ok()?;
            Some((tool.trim(), parsed))
        })
        .collect()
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
    fn a_retry_is_the_core_prompt_itself_never_text_a_lead_quotes() {
        for words in RETRY_PROMPTS {
            assert!(is_retry(&format!("{words}\n\nwhy it failed")));
            assert!(is_retry(&format!(
                "{CONTEXT_OPEN}\nCheckout: /tmp/repo.\n{CONTEXT_CLOSE}\n\n{words}\n\nwhy it failed"
            )));
        }
        let lead = format!(
            "[mcp-call:crew_start]{{\"brief\":{{\"outcome\":\"{}\"}}}}[/mcp-call]",
            RETRY_PROMPTS[0]
        );
        assert!(!is_retry(&lead));
        assert!(!is_retry(&format!(
            "{CONTEXT_OPEN}\nCheckout: /tmp/repo.\n{CONTEXT_CLOSE}\n\n{lead}"
        )));
    }

    #[test]
    fn a_call_directive_names_its_tool_and_arguments() {
        let prompt = format!(
            "{WORKER_PROMPT}\n{CALL}orbyn_issue_create]{{\"title\":\"x\"}}{CALL_END} {CALL}b]not json{CALL_END}"
        );
        assert_eq!(
            calls(&prompt),
            vec![("orbyn_issue_create", json!({ "title": "x" }))]
        );
        assert!(directive(&prompt).is_none());

        let escaped = format!("{CALL}t]{{\\\"a\\\":1}}{CALL_END}");
        assert_eq!(calls(&escaped), vec![("t", json!({ "a": 1 }))]);
    }

    #[test]
    fn the_approval_list_keeps_its_order_and_drops_empty_items() {
        let prompt = format!(
            "{WORKER_PROMPT}\nGo. {APPROVALS}git push origin main ;; ;; echo hi]\nafter ] here"
        );
        assert_eq!(approvals(&prompt), ["git push origin main", "echo hi"]);
        assert!(approvals(&format!("{WORKER_PROMPT}\nno list")).is_empty());
        assert!(approvals(&format!("{APPROVALS}unterminated")).is_empty());
    }

    #[test]
    fn the_ask_marker_keeps_its_order_and_drops_empty_ones() {
        let prompt = format!("{WORKER_PROMPT}\nGo. {ASK}Which color?] and {ASK}  ] {ASK}Keep it?]");
        assert_eq!(asks(&prompt), ["Which color?", "Keep it?"]);
        assert!(asks(&format!("{WORKER_PROMPT}\nnone")).is_empty());
        assert!(asks(&format!("{ASK}unterminated")).is_empty());
        // It is not a file directive, so the turn that carries only a question writes and reports nothing.
        assert_eq!(directive(&prompt), None);
    }

    #[test]
    fn the_token_mark_is_kept_in_the_prompt_for_the_worker_to_expand() {
        let prompt = format!("{WORKER_PROMPT}\n{ASK}Use {TOKEN_MARK} here?]");
        let parsed = asks(&prompt);
        assert_eq!(parsed, [format!("Use {TOKEN_MARK} here?")]);
        let expanded = expand_ask_question(&parsed[0]);
        assert_eq!(expanded, format!("Use {FAKE_TOKEN} here?"));
        assert!(expanded.contains("ghp_"), "{expanded}");
        assert!(!expanded.contains(TOKEN_MARK));
    }

    #[test]
    fn an_approval_list_alone_is_not_a_file_directive() {
        let prompt = format!("{WORKER_PROMPT}\n{APPROVALS}ls]");
        assert_eq!(directive(&prompt), None);
        assert_eq!(approvals(&prompt), ["ls"]);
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
