//! The GitHub JSON field decoders: a field that is missing or the wrong type becomes empty, never an
//! error that hides the other issues (docs/issues.md).

use orbyn_contracts::{
    IssueActor, IssueCloseReason, IssueLabel, IssueReactionCount, IssueState, IssueStateCategory,
};
use orbyn_util::error::{CoreError, Result};
use serde_json::Value;

pub(super) fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

pub(super) fn actor(value: &Value) -> Option<IssueActor> {
    value
        .get("login")
        .and_then(Value::as_str)
        .filter(|l| !l.is_empty())
        .map(|login| IssueActor {
            login: login.to_owned(),
        })
}

/// One state from the words the tracker gave: `gh`'s JSON spells the reason `stateReason` and the REST API
/// `state_reason`, so both callers share this.
pub(super) fn named_state(closed: bool, reason: &str) -> IssueState {
    let close_reason = closed
        .then(|| match reason.to_ascii_uppercase().as_str() {
            "NOT_PLANNED" => Some(IssueCloseReason::NotPlanned),
            "COMPLETED" => Some(IssueCloseReason::Completed),
            _ => None,
        })
        .flatten();
    let name = match (closed, close_reason) {
        (false, _) => "Open",
        (true, Some(IssueCloseReason::NotPlanned)) => "Closed as not planned",
        (true, _) => "Closed",
    };
    IssueState {
        category: if closed {
            IssueStateCategory::Closed
        } else {
            IssueStateCategory::Open
        },
        name: name.to_owned(),
        close_reason,
    }
}

pub(super) fn state(value: &Value) -> IssueState {
    named_state(
        text(value, "state").eq_ignore_ascii_case("closed"),
        &text(value, "stateReason"),
    )
}

/// The states a GitHub issue can move to, in GitHub's own words (docs/issues.md, "Issue writes and list
/// controls"). GitHub has one closed state with two reasons, and the two are named apart here so a closed issue's
/// row reads as the state it is in: `Closed` for a completed close, `Closed as not planned` for the other.
pub(super) fn github_states() -> Vec<IssueState> {
    vec![
        IssueState {
            category: IssueStateCategory::Open,
            name: "Open".into(),
            close_reason: None,
        },
        IssueState {
            category: IssueStateCategory::Closed,
            name: "Closed".into(),
            close_reason: Some(IssueCloseReason::Completed),
        },
        IssueState {
            category: IssueStateCategory::Closed,
            name: "Closed as not planned".into(),
            close_reason: Some(IssueCloseReason::NotPlanned),
        },
    ]
}

/// The close GitHub is asked for, from the state name the issue offered it (`None` reopens). A name GitHub does
/// not offer is refused rather than guessed at.
pub(super) fn closing(
    state: &str,
    close_reason: Option<IssueCloseReason>,
) -> Result<Option<IssueCloseReason>> {
    match state {
        "Open" => Ok(None),
        "Closed as not planned" => Ok(Some(IssueCloseReason::NotPlanned)),
        "Closed" => Ok(Some(close_reason.unwrap_or(IssueCloseReason::Completed))),
        _ => Err(CoreError::Invalid(
            "That state is not one GitHub offers.".into(),
        )),
    }
}

pub(super) fn rest_state(value: &Value) -> IssueState {
    named_state(
        text(value, "state").eq_ignore_ascii_case("closed"),
        &text(value, "state_reason"),
    )
}

pub(super) fn labels_of(value: &Value) -> Vec<IssueLabel> {
    value
        .get("labels")
        .and_then(Value::as_array)
        .map(|labels| {
            labels
                .iter()
                .filter_map(|label| label.get("name").and_then(Value::as_str))
                .map(|name| IssueLabel {
                    name: name.to_owned(),
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn assignees_of(value: &Value) -> Vec<IssueActor> {
    value
        .get("assignees")
        .and_then(Value::as_array)
        .map(|assignees| assignees.iter().filter_map(actor).collect())
        .unwrap_or_default()
}

/// The reactions `gh issue view --json reactionGroups` reports: each group's own word (`THUMBS_UP`) and how many
/// people used it. A group nobody used is dropped, so the answer is the counts the person can see, not every enum
/// value. `None` when the answer carries no groups at all, so a reader that cannot report them says so rather than
/// guessing zero.
pub(super) fn reaction_counts(value: &Value) -> Option<Vec<IssueReactionCount>> {
    let groups = value.get("reactionGroups").and_then(Value::as_array)?;
    Some(
        groups
            .iter()
            .filter_map(|group| {
                let content = group
                    .get("content")
                    .and_then(Value::as_str)?
                    .trim()
                    .to_owned();
                if content.is_empty() {
                    return None;
                }
                let count = group
                    .get("users")
                    .and_then(|users| users.get("totalCount"))
                    .and_then(Value::as_u64)
                    .or_else(|| {
                        group
                            .get("users")
                            .and_then(|users| users.get("nodes"))
                            .and_then(Value::as_array)
                            .map(|nodes| nodes.len() as u64)
                    })
                    .unwrap_or(0);
                (count > 0).then(|| IssueReactionCount {
                    content,
                    count: u32::try_from(count).unwrap_or(u32::MAX),
                })
            })
            .collect(),
    )
}
