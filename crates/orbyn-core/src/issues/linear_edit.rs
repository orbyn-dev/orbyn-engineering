//! Linear's issue edits: writes, state moves and the candidate reads a picker uses (docs/issues.md, "Issue writes
//! and list controls"). Every write is a fixed mutation string with values only in variables, and every set a write
//! replaces is checked against the cut its read applies before anything is sent.

use super::{
    Linear, MAX_BODY_BYTES, MAX_CURSOR_BYTES, MAX_ID, MAX_LABEL, MAX_LOGIN, actor, clip, issue_key,
    team_key, text, unreadable, uuid_ok,
};
use crate::error::{CoreError, Result};
use crate::issues::{IssueEdit, IssueSource};
use orbyn_contracts::{
    IssueAssigneeCandidate, IssueCandidateLabel, IssueCandidates, IssueCloseReason, IssueDetail,
    IssueState, IssueStateCategory,
};
use serde_json::{Value, json};

/// The most labels and the most people one candidates read answers (docs/issues.md, "Issue writes and list
/// controls"); the route caps the answer again, so a reader cannot exceed it.
const MAX_CANDIDATES: usize = 200;
/// The pages one candidates read takes: two pages of 100 cover the 200 the route keeps.
const CANDIDATE_PAGES: u32 = 2;
/// A label colour is a short hex word; anything longer is the tracker's text and is cut like the rest.
const MAX_COLOR: usize = 32;

/// The team's workflow states, which a detail offers and a state write moves between.
pub(crate) const TEAM_STATES_QUERY: &str = "query OrbynTeamStates($key:String!){teams(first:1,filter:{key:{eq:$key}}){nodes{states(first:250){nodes{id name type}}}}}";
/// The team's labels and members, one page at a time, for the candidates read.
pub(crate) const TEAM_LABELS_QUERY: &str = "query OrbynTeamLabels($key:String!,$after:String){teams(first:1,filter:{key:{eq:$key}}){nodes{labels(first:100,after:$after){nodes{id name color} pageInfo{hasNextPage endCursor}}}}}";
pub(crate) const TEAM_MEMBERS_QUERY: &str = "query OrbynTeamMembers($key:String!,$after:String){teams(first:1,filter:{key:{eq:$key}}){nodes{members(first:100,after:$after){nodes{id name displayName} pageInfo{hasNextPage endCursor}}}}}";
/// The read a write that replaces the description or the labels makes before the mutation: the stored text and
/// whether one read returns the whole label set.
pub(crate) const ISSUE_STORED_QUERY: &str = "query OrbynIssueStored($id:String!){issue(id:$id){description labels(first:100){pageInfo{hasNextPage}}}}";
pub(crate) const ISSUE_UPDATE_MUTATION: &str = "mutation OrbynIssueUpdate($id:ID!,$input:IssueUpdateInput!){issueUpdate(id:$id,input:$input){success}}";

/// One workflow state in Linear's own words. Linear's state types map to the two categories the contract has:
/// `completed`, `canceled` and `duplicate` are closed, every other type open. Linear keeps no close reason apart from
/// the state type, so `close_reason` stays `None`.
pub(crate) fn state_of(value: &Value) -> Option<IssueState> {
    let state_type = value.get("type")?.as_str()?;
    let name = value.get("name")?.as_str()?;
    Some(IssueState {
        category: if matches!(state_type, "completed" | "canceled" | "duplicate") {
            IssueStateCategory::Closed
        } else {
            IssueStateCategory::Open
        },
        name: clip(name, MAX_LABEL),
        close_reason: None,
    })
}

/// The workflow states the issue's team offers, as a detail read carries them. A read that carries none answers
/// no states, so the web keeps its Planned state controls instead of offering a menu with nothing in it.
pub(crate) fn states_from(issue: &Value) -> Result<Vec<IssueState>> {
    let rows = issue
        .pointer("/team/states/nodes")
        .and_then(Value::as_array)
        .ok_or_else(unreadable)?;
    Ok(rows.iter().filter_map(state_of).collect())
}

/// The cursor after one candidates page, when the tracker says another follows. A page whose page info is missing
/// or not a boolean is unreadable; so is a next page with no usable cursor.
fn candidate_cursor(connection: &Value) -> Result<Option<String>> {
    let info = connection.get("pageInfo").ok_or_else(unreadable)?;
    let has_next = info
        .get("hasNextPage")
        .and_then(Value::as_bool)
        .ok_or_else(unreadable)?;
    if !has_next {
        return Ok(None);
    }
    info.get("endCursor")
        .and_then(Value::as_str)
        .filter(|end| {
            !end.is_empty() && end.len() <= MAX_CURSOR_BYTES && !end.chars().any(char::is_control)
        })
        .map(|end| Some(end.to_owned()))
        .ok_or_else(unreadable)
}

/// The one assignee a Linear write sends, or `None` to clear it. Linear takes an assignee by user id and allows one
/// at most; anything else is refused before a request.
fn assignee_id(assignees: &[String]) -> Result<Option<String>> {
    if assignees.len() > 1 {
        return Err(CoreError::Invalid(
            "A Linear issue has one assignee at most.".into(),
        ));
    }
    let Some(id) = assignees.first() else {
        return Ok(None);
    };
    if !uuid_ok(id) {
        return Err(CoreError::Invalid("A Linear assignee is a user id.".into()));
    }
    Ok(Some(id.clone()))
}

/// The sets of a stored issue that one read returns only in part, so a write that replaces one of them would drop
/// what lies past the cut.
#[derive(Default)]
struct StoredClipped {
    /// The description is longer than [`MAX_BODY_BYTES`].
    description: bool,
    /// The issue carries more labels than one read returns.
    labels: bool,
}

impl Linear {
    /// The team's workflow states, id and name, as a state write moves between them.
    async fn team_states(&self, scope: &str) -> Result<Vec<(String, IssueState)>> {
        let value = self
            .graph(TEAM_STATES_QUERY, json!({ "key": scope }), false)
            .await?;
        let rows = value
            .pointer("/data/teams/nodes/0/states/nodes")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                CoreError::TrackerUnavailable("Linear has no team by that key.".into())
            })?;
        Ok(rows
            .iter()
            .filter_map(|row| {
                let id = row.get("id").and_then(Value::as_str)?;
                if id.is_empty() || id.chars().any(char::is_control) {
                    return None;
                }
                let state = state_of(row)?;
                Some((id.to_owned(), state))
            })
            .collect())
    }

    /// The sets of the issue Linear holds that are longer than one read returns, which is what makes every copy of
    /// it the app can hold the cut form (docs/issues.md, "Issue writes and list controls"). A detail read carries
    /// the description and the first 100 labels, so a write that would replace either reads the stored issue first.
    async fn stored_clipped(&self, issue: &str) -> Result<StoredClipped> {
        let value = self
            .graph(ISSUE_STORED_QUERY, json!({ "id": issue }), true)
            .await?;
        let node = value
            .pointer("/data/issue")
            .filter(|node| !node.is_null())
            .ok_or_else(|| CoreError::NotFound("issue".into()))?;
        Ok(StoredClipped {
            description: text(node, "description").len() > MAX_BODY_BYTES,
            labels: node
                .pointer("/labels/pageInfo/hasNextPage")
                .and_then(Value::as_bool)
                == Some(true),
        })
    }

    /// Writes the present fields in one `issueUpdate` and answers the issue as a detail read has it, so the reply
    /// carries the comments and the states a read does (docs/issues.md, "Issue writes and list controls"). Linear
    /// takes `title`, `description`, `labelIds` and `assigneeId`; labels are looked up by name and one assignee at
    /// most is sent by user id.
    pub(super) async fn update(
        &self,
        scope: &str,
        key: &str,
        edit: &IssueEdit<'_>,
    ) -> Result<IssueDetail> {
        team_key(scope)?;
        issue_key(key)?;
        // A write replaces a whole set, and every one of those sets is cut by the read: the description at 64 KiB and
        // the labels at 100. The checks that need no request run first, so a write refused on the text alone is
        // refused before anything is read.
        if let Some(body) = edit.body
            && body.len() + 4 > MAX_BODY_BYTES
        {
            // A body this close to the cap may be the cut form: writing it back would drop what Linear holds past the
            // cut, which cannot be recovered from here. Refused loudly; the description can be edited in Linear.
            return Err(CoreError::Invalid(
                "A Linear description of about 64 KiB cannot be written: the read may have cut it. Edit it in Linear."
                    .into(),
            ));
        }
        if let Some(labels) = edit.labels
            && labels.iter().any(|name| name.chars().count() == MAX_LABEL)
        {
            // The read cuts a longer stored name to 200 characters and the picker seeds its selection from those
            // names, so writing a name at that length could replace the real label with the cut form.
            return Err(CoreError::Invalid(
                "A Linear label of 200 characters cannot be written: the read may have cut it. Rename it in Linear."
                    .into(),
            ));
        }
        let assignee = edit.assignees.map(assignee_id).transpose()?;
        let issue = self.issue_internal_id(scope, key).await?;
        // A set shorter than the cap is no proof the read did not cut it: the person only ever saw what the read
        // returned, so whatever they send was derived from it, and replacing the set would drop the entries past the
        // cut. What Linear holds is read before anything is written, and a stored set past the cut refuses the write
        // whatever the values say or however much of them was edited. Linear holds one assignee, not a set, so only
        // the description and the labels need this read.
        if edit.body.is_some() || edit.labels.is_some() {
            let stored = self.stored_clipped(&issue).await?;
            if stored.description && edit.body.is_some() {
                return Err(CoreError::Invalid(
                    "This Linear description is longer than one read, so Orbyn only has its first 64 KiB: writing it back would drop the rest. Edit it in Linear."
                        .into(),
                ));
            }
            if stored.labels && edit.labels.is_some() {
                return Err(CoreError::Invalid(
                    "This Linear issue has more labels than one read, so Orbyn only has the first 100: writing the set back would drop the rest. Change them in Linear."
                        .into(),
                ));
            }
        }
        let mut input = serde_json::Map::new();
        if let Some(title) = edit.title {
            input.insert("title".into(), json!(title));
        }
        if let Some(body) = edit.body {
            input.insert("description".into(), json!(body));
        }
        if let Some(labels) = edit.labels {
            let ids = self.label_ids(scope, labels).await?;
            input.insert("labelIds".into(), json!(ids));
        }
        if let Some(assignee) = assignee {
            input.insert("assigneeId".into(), json!(assignee));
        }
        let value = self
            .graph(
                ISSUE_UPDATE_MUTATION,
                json!({ "id": issue, "input": Value::Object(input) }),
                false,
            )
            .await?;
        if value
            .pointer("/data/issueUpdate/success")
            .and_then(Value::as_bool)
            != Some(true)
        {
            return Err(CoreError::TrackerUnavailable(
                "Linear did not update the issue.".into(),
            ));
        }
        self.get(scope, key).await
    }

    /// Moves the issue to one of its team's workflow states and answers it as it is now stored. The state is looked
    /// up by name in the team's own list, so its id is the only value that reaches the mutation. Linear keeps no
    /// close reason apart from the state type, so the reason a person chose is not stored and the answer says so
    /// with `null`.
    pub(super) async fn set_state(
        &self,
        scope: &str,
        key: &str,
        state: &str,
        _close_reason: Option<IssueCloseReason>,
    ) -> Result<IssueDetail> {
        team_key(scope)?;
        issue_key(key)?;
        let offered = self.team_states(scope).await?;
        let state_id = offered
            .iter()
            .find(|(_, offered)| offered.name == state)
            .map(|(id, _)| id)
            .cloned()
            .ok_or_else(|| CoreError::Invalid("That state is not one Linear offers.".into()))?;
        let issue = self.issue_internal_id(scope, key).await?;
        let value = self
            .graph(
                ISSUE_UPDATE_MUTATION,
                json!({ "id": issue, "input": { "stateId": state_id } }),
                false,
            )
            .await?;
        if value
            .pointer("/data/issueUpdate/success")
            .and_then(Value::as_bool)
            != Some(true)
        {
            return Err(CoreError::TrackerUnavailable(
                "Linear did not change the issue's state.".into(),
            ));
        }
        self.get(scope, key).await
    }

    /// The team's labels and its members, at most 200 of each (docs/issues.md, "Issue writes and list controls").
    /// Linear addresses a person by workspace user id, so an assignee candidate's `id` is that id, which is what a
    /// write sends; its `login` is the same display name a read reports.
    pub(super) async fn candidates(&self, scope: &str) -> Result<IssueCandidates> {
        team_key(scope)?;
        let mut truncated = false;
        let mut labels: Vec<IssueCandidateLabel> = Vec::new();
        let mut after: Option<String> = None;
        for page in 1..=CANDIDATE_PAGES {
            let value = self
                .graph(
                    TEAM_LABELS_QUERY,
                    json!({ "key": scope, "after": after }),
                    false,
                )
                .await?;
            let connection = value
                .pointer("/data/teams/nodes/0/labels")
                .ok_or_else(unreadable)?;
            let rows = connection
                .get("nodes")
                .and_then(Value::as_array)
                .ok_or_else(unreadable)?;
            for row in rows {
                let Some(name) = row
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|name| !name.is_empty())
                else {
                    continue;
                };
                if labels.len() >= MAX_CANDIDATES {
                    truncated = true;
                    break;
                }
                labels.push(IssueCandidateLabel {
                    name: clip(name, MAX_LABEL),
                    color: row
                        .get("color")
                        .and_then(Value::as_str)
                        .filter(|color| !color.is_empty())
                        .map(|color| clip(color, MAX_COLOR)),
                });
            }
            if labels.len() >= MAX_CANDIDATES {
                truncated = true;
                break;
            }
            let next = candidate_cursor(connection)?;
            if page == CANDIDATE_PAGES {
                truncated |= next.is_some();
                break;
            }
            let Some(end) = next else {
                break;
            };
            after = Some(end);
        }
        let mut assignees: Vec<IssueAssigneeCandidate> = Vec::new();
        let mut after: Option<String> = None;
        for page in 1..=CANDIDATE_PAGES {
            let value = self
                .graph(
                    TEAM_MEMBERS_QUERY,
                    json!({ "key": scope, "after": after }),
                    false,
                )
                .await?;
            let connection = value
                .pointer("/data/teams/nodes/0/members")
                .ok_or_else(unreadable)?;
            let rows = connection
                .get("nodes")
                .and_then(Value::as_array)
                .ok_or_else(unreadable)?;
            for row in rows {
                let Some(who) = actor(row) else {
                    continue;
                };
                let Some(id) = row.get("id").and_then(Value::as_str) else {
                    continue;
                };
                if id.is_empty() || id.chars().any(char::is_control) || !uuid_ok(id) {
                    continue;
                }
                if assignees.len() >= MAX_CANDIDATES {
                    truncated = true;
                    break;
                }
                assignees.push(IssueAssigneeCandidate {
                    login: who.login,
                    name: row
                        .get("name")
                        .and_then(Value::as_str)
                        .filter(|name| !name.is_empty())
                        .map(|name| clip(name, MAX_LOGIN)),
                    id: clip(id, MAX_ID),
                });
            }
            if assignees.len() >= MAX_CANDIDATES {
                truncated = true;
                break;
            }
            let next = candidate_cursor(connection)?;
            if page == CANDIDATE_PAGES {
                truncated |= next.is_some();
                break;
            }
            let Some(end) = next else {
                break;
            };
            after = Some(end);
        }
        Ok(IssueCandidates {
            labels,
            assignees,
            truncated,
        })
    }
}
