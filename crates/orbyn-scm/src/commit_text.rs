//! Structured commit and pull-request text reply parsing and validation.

use orbyn_contracts::PullGuideStop;
use orbyn_util::error::{CoreError, Result};
use serde::Deserialize;

use crate::branch_names::{generated_name, is_valid_branch_name};

pub const REPLY_BYTES: usize = 32 * 1024;
pub const MAX_REVIEW_GUIDE_STOPS: usize = 30;

fn invalid(message: &str) -> CoreError {
    CoreError::Invalid(message.into())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommitText {
    pub subject: String,
    pub body: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PullText {
    pub title: String,
    pub body: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BranchNameText {
    pub branch: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewGuideReply {
    pub stops: Vec<PullGuideStop>,
}

pub fn subject(value: &str) -> Result<()> {
    if value.trim().is_empty() || value.chars().count() > 72 || value.chars().any(char::is_control)
    {
        return Err(invalid(
            "The engine returned an invalid subject. Enter text manually.",
        ));
    }
    Ok(())
}

/// The JSON inside a reply. Claude often wraps it in one Markdown fence, with
/// or without a `json` tag. Only a fence around the whole reply is unwrapped;
/// text around it, or a second block, leaves what JSON parsing then refuses. A
/// fence inside a JSON string, such as a code block in a description, stays.
pub fn unfenced(reply: &str) -> &str {
    let trimmed = reply.trim();
    let Some(rest) = trimmed.strip_prefix("```") else {
        return trimmed;
    };
    let Some((tag, body)) = rest.split_once('\n') else {
        return trimmed;
    };
    let tag = tag.trim();
    if !(tag.is_empty() || tag.eq_ignore_ascii_case("json")) {
        return trimmed;
    }
    let Some(body) = body.trim_end().strip_suffix("```") else {
        return trimmed;
    };
    body.trim()
}

pub fn commit_reply(reply: &str) -> Result<String> {
    if reply.len() > REPLY_BYTES {
        return Err(invalid("The engine returned too much text."));
    }
    let text: CommitText = serde_json::from_str(unfenced(reply))
        .map_err(|_| invalid("The engine returned invalid commit text. Enter text manually."))?;
    subject(&text.subject)?;
    if text.body.contains('\0') {
        return Err(invalid("The engine returned invalid commit text."));
    }
    Ok(if text.body.trim().is_empty() {
        text.subject
    } else {
        format!("{}\n\n{}", text.subject, text.body)
    })
}

pub fn pull_reply(reply: &str) -> Result<PullText> {
    if reply.len() > REPLY_BYTES {
        return Err(invalid("The engine returned too much text."));
    }
    let text: PullText = serde_json::from_str(unfenced(reply)).map_err(|_| {
        invalid("The engine returned invalid pull request text. Enter text manually.")
    })?;
    subject(&text.title)?;
    if text.body.trim().is_empty() || text.body.contains('\0') {
        return Err(invalid(
            "The engine returned an empty or invalid description.",
        ));
    }
    Ok(text)
}

pub fn branch_reply(reply: &str) -> Result<String> {
    if reply.len() > REPLY_BYTES {
        return Err(invalid("The engine returned too much text."));
    }
    let candidate = if let Ok(text) = serde_json::from_str::<BranchNameText>(unfenced(reply)) {
        let trimmed = text.branch.trim();
        is_valid_branch_name(trimmed).then(|| trimmed.to_owned())
    } else {
        generated_name(reply)
    };
    candidate.ok_or_else(|| invalid("The engine returned an invalid branch name."))
}

pub fn review_guide_reply(reply: &str) -> Result<Vec<PullGuideStop>> {
    if reply.len() > REPLY_BYTES {
        return Err(invalid("The engine returned too much text."));
    }
    let parsed: ReviewGuideReply = serde_json::from_str(unfenced(reply))
        .map_err(|_| invalid("The engine returned an invalid review guide."))?;
    if parsed.stops.is_empty() || parsed.stops.len() > MAX_REVIEW_GUIDE_STOPS {
        return Err(invalid("The engine returned an invalid review guide."));
    }
    for stop in &parsed.stops {
        if stop.title.trim().is_empty()
            || stop.summary.trim().is_empty()
            || stop.title.contains('\0')
            || stop.summary.contains('\0')
            || stop
                .files
                .iter()
                .any(|file| file.path.contains('\0') || file.note.contains('\0'))
            || stop.questions.iter().any(|q| q.contains('\0'))
        {
            return Err(invalid("The engine returned an invalid review guide."));
        }
    }
    Ok(parsed.stops)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn structured_replies_are_validated_before_effects() {
        assert_eq!(
            commit_reply(r#"{"subject":"fix: preserve unicode é","body":"Why"}"#).unwrap(),
            "fix: preserve unicode é\n\nWhy"
        );
        for value in [
            "",
            "```json\n{}\n```",
            "Here it is:\n```json\n{\"subject\":\"fix: x\",\"body\":\"\"}\n```",
            "```json\n{\"subject\":\"fix: x\",\"body\":\"\"}\n```\n```json\n{}\n```",
            "```yaml\nsubject: fix\n```",
            r#"{"subject":"bad\nsubject","body":""}"#,
            r#"{"subject":"","body":"x"}"#,
        ] {
            assert!(commit_reply(value).is_err());
        }
        assert!(pull_reply(r#"{"title":"Valid","body":""}"#).is_err());
        // Claude's usual reply: one fenced block, tagged or not, with blank lines around.
        assert_eq!(
            commit_reply("```json\n{\"subject\":\"fix: keep fences\",\"body\":\"Why\"}\n```\n")
                .unwrap(),
            "fix: keep fences\n\nWhy"
        );
        assert_eq!(
            commit_reply("\n```\n{\"subject\":\"fix: bare fence\",\"body\":\"\"}\n```").unwrap(),
            "fix: bare fence"
        );
        // A code block inside the description is part of the JSON string.
        let pull = pull_reply(
            "```JSON\n{\"title\":\"Add fences\",\"body\":\"## Summary\\n\\n```rust\\nfn x() {}\\n```\"}\n```",
        )
        .unwrap();
        assert_eq!(pull.title, "Add fences");
        assert_eq!(pull.body, "## Summary\n\n```rust\nfn x() {}\n```");
        assert!(commit_reply(&"x".repeat(REPLY_BYTES + 1)).is_err());
    }

    #[test]
    fn branch_reply_parses_json_fenced_and_plain_fallback() {
        assert_eq!(
            branch_reply(r#"{"branch":"feat/add-oauth"}"#).unwrap(),
            "feat/add-oauth"
        );
        assert_eq!(
            branch_reply("```json\n{\"branch\":\" fix/race-condition \"}\n```").unwrap(),
            "fix/race-condition"
        );
        assert_eq!(
            branch_reply("`release/login-42`\nextra line").unwrap(),
            "release/login-42"
        );
        for bad in [
            "",
            r#"{"branch":""}"#,
            r#"{"branch":"HEAD"}"#,
            r#"{"branch":"has spaces"}"#,
            r#"{"branch":"-leading"}"#,
            r#"{"branch":"feat/a","extra":true}"#,
            "not a valid ref",
        ] {
            assert!(branch_reply(bad).is_err(), "{bad}");
        }
        assert!(branch_reply(&"a".repeat(REPLY_BYTES + 1)).is_err());
    }

    #[test]
    fn review_guide_reply_validates_stops_bounds_and_nuls() {
        let valid = r#"```json
{"stops":[{"title":"Entry point","summary":"Wires the route.","files":[{"path":"src/main.rs","note":"check auth"}],"questions":["Is timeout bounded?"]}]}
```"#;
        let stops = review_guide_reply(valid).unwrap();
        assert_eq!(stops.len(), 1);
        assert_eq!(stops[0].title, "Entry point");
        assert_eq!(stops[0].files[0].path, "src/main.rs");

        // Empty stops rejected.
        assert!(review_guide_reply(r#"{"stops":[]}"#).is_err());
        // Blank title or summary rejected.
        assert!(
            review_guide_reply(
                r#"{"stops":[{"title":"  ","summary":"Ok","files":[],"questions":[]}]}"#
            )
            .is_err()
        );
        assert!(
            review_guide_reply(
                r#"{"stops":[{"title":"Ok","summary":"","files":[],"questions":[]}]}"#
            )
            .is_err()
        );
        // NUL byte rejected.
        assert!(
            review_guide_reply(
                r#"{"stops":[{"title":"Ok\u0000","summary":"Good","files":[],"questions":[]}]}"#
            )
            .is_err()
        );
        // Over 30 stops rejected.
        let too_many: Vec<_> = (0..=MAX_REVIEW_GUIDE_STOPS)
            .map(|i| {
                serde_json::json!({
                    "title": format!("Stop {i}"),
                    "summary": "Summary",
                    "files": [],
                    "questions": []
                })
            })
            .collect();
        let payload = serde_json::json!({ "stops": too_many }).to_string();
        assert!(review_guide_reply(&payload).is_err());
        assert!(review_guide_reply(&"x".repeat(REPLY_BYTES + 1)).is_err());
    }
}
