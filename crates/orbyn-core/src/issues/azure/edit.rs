//! The Azure DevOps work item writes: the edits, state moves and candidate lists an issue write needs, with the
//! reads and checks they make before a write.

use super::client::{Azure, parse, unreadable};
use super::parse::{
    CLOSED_STATES, MAX_BODY_BYTES, MAX_LABEL, MAX_LABELS, MAX_LOGIN, MAX_STATE, clip, html_to_text,
};
use super::remote::{encode_segment, key_ok, plain_segment, scope_parts};
use crate::error::{CoreError, Result};
use crate::issues::{IssueEdit, IssueSource};
use orbyn_contracts::{
    IssueAssigneeCandidate, IssueCandidateLabel, IssueCandidates, IssueCloseReason, IssueDetail,
    IssueState, IssueStateCategory, IssueSummary,
};
use reqwest::Method;
use serde_json::{Value, json};

/// The work item type's state categories that mean the work item is closed; every other category is open.
/// `Resolved` is closed here because the reader has always counted a `Resolved` work item as closed.
const CLOSED_CATEGORIES: [&str; 3] = ["Resolved", "Completed", "Removed"];
/// The most labels and the most people one candidates read answers (docs/issues.md, "Issue writes and list
/// controls"); the route caps the answer again, so a reader cannot exceed it.
const MAX_CANDIDATES: usize = 200;
/// Azure DevOps' own page size for team members, and the pages one team's member read takes (two cover the 200).
const CANDIDATE_PAGE: usize = 100;
const CANDIDATE_PAGES: u32 = 2;
/// The most project teams one candidates read walks: each team costs its own member reads, so a picker open is
/// bounded. A full page may hide more.
const MAX_TEAMS: usize = 20;

/// The state as the beta shows it: trimmed, the category from the documented names, and the tracker's own state
/// name beside it. An unknown name is open and keeps its name.
pub(super) fn state_of(name: &str) -> IssueState {
    let name = name.trim();
    let name = if name.is_empty() { "Open" } else { name };
    let closed = CLOSED_STATES
        .iter()
        .any(|closed| closed.eq_ignore_ascii_case(name));
    IssueState {
        category: if closed {
            IssueStateCategory::Closed
        } else {
            IssueStateCategory::Open
        },
        name: clip(name, MAX_STATE),
        close_reason: None,
    }
}

/// One work item type state's category: the categories Azure DevOps documents as done are closed, the two it
/// documents as open are open, and a missing or unknown category falls back to the state name the reader has
/// always classified (so a type answer that omits the category still reads its closed state as closed).
pub(crate) fn state_category(category: &str, name: &str) -> IssueStateCategory {
    if CLOSED_CATEGORIES
        .iter()
        .any(|closed| closed.eq_ignore_ascii_case(category))
    {
        IssueStateCategory::Closed
    } else if category.eq_ignore_ascii_case("Proposed")
        || category.eq_ignore_ascii_case("InProgress")
    {
        IssueStateCategory::Open
    } else {
        state_of(name).category
    }
}

/// A detail's own state takes the category of the offered state it names. The offered list comes from the work
/// item type, so a custom closed state (a category Azure DevOps documents as done, with a name the reader has
/// never seen) reads as closed in the detail, as the state the menu marks closed does.
fn align_state(summary: &mut IssueSummary, states: &[IssueState]) {
    if let Some(offered) = states
        .iter()
        .find(|state| state.name.as_str() == summary.state.name.as_str())
    {
        summary.state.category = offered.category;
    }
}

/// The rows of an Azure DevOps list answer: the documented array, or the `{ count, value }` wrapper some of its
/// endpoints (and their samples) use, including the tags sample that wraps that wrapper in a one-row array.
/// Anything else is refused, never half read.
fn list_rows(value: &Value) -> Result<&[Value]> {
    if let Some(rows) = value.as_array() {
        // The tags list's sample is `[{ "count": n, "value": [...] }]`; a row with no name would otherwise be
        // skipped as a tag without one. None of these lists has a row with a `value` array of its own.
        if rows.len() == 1
            && let Some(inner) = rows[0].get("value").and_then(Value::as_array)
        {
            return Ok(inner);
        }
        return Ok(rows);
    }
    value
        .get("value")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .ok_or_else(unreadable)
}

/// A team id as a path segment: the GUID Azure DevOps reports, never a name or a client value. Anything else is
/// skipped rather than put in a path.
fn team_id_ok(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

/// The address a team member's identity is written to, and the display name beside it. `uniqueName` is the login
/// the issue read shows, so it is what a write sends; a missing one falls back to `displayName`, as the issue's
/// own assignee read does. An identity with neither is left out.
fn member_address(identity: &Value) -> Option<(String, Option<String>)> {
    let unique = identity
        .get("uniqueName")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty() && !name.chars().any(char::is_control));
    let display = identity
        .get("displayName")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty() && !name.chars().any(char::is_control));
    let address = unique.or(display)?.to_owned();
    Some((address, display.map(str::to_owned)))
}

/// The person's text as an Azure DevOps HTML description: every character is text, so it is escaped and its line
/// breaks become `<br>`; the tracker renders it, this side never does.
pub(super) fn html_body(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("<br>"),
            '\r' => {}
            other => out.push(other),
        }
    }
    out
}

/// The sets of a stored work item that one read returns only in part, so a write that replaces one of them would
/// drop what lies past the cut.
#[derive(Default)]
struct StoredClipped {
    /// The description is longer than [`MAX_BODY_BYTES`] once its HTML is read as text.
    description: bool,
    /// The work item carries more than [`MAX_LABELS`] labels.
    labels: bool,
}

impl Azure {
    /// `/{org}` on a `dev.azure.com` host, or nothing on a `{org}.visualstudio.com` host, whose organization is
    /// the subdomain. The project teams read is an organization-level path, so it does not use `project_base`.
    fn organization_base(&self, org: &str) -> Result<String> {
        if let Some(host_org) = &self.host_org
            && !host_org.eq_ignore_ascii_case(org)
        {
            return Err(CoreError::Invalid(
                "That scope is not part of this connection.".into(),
            ));
        }
        if self.legacy {
            Ok(String::new())
        } else {
            Ok(format!("/{}", encode_segment(org)))
        }
    }

    /// One `PATCH` of the work item's own fields as a JSON Patch document. The person's text travels in the
    /// operations' values, never in the address, and the answer is not read here: the caller reads the work item
    /// back for the shape a detail read has.
    async fn patch_work_item(&self, base: &str, key: &str, operations: &Value) -> Result<()> {
        self.send(
            Method::PATCH,
            &format!("{base}/_apis/wit/workitems/{key}"),
            &[("api-version", "7.1".to_owned())],
            Some(operations.to_string()),
            "application/json-patch+json",
            "work item",
        )
        .await?;
        Ok(())
    }

    /// The states of one work item type, in the type's own order, each with the category Azure DevOps documents
    /// for it. A type name is a path segment, so it must be one this reader could address; a state without a name
    /// is skipped, and the rest still answer.
    async fn work_item_states(&self, base: &str, kind: &str) -> Result<Vec<IssueState>> {
        if !plain_segment(kind) {
            return Err(unreadable());
        }
        let got = self
            .fetch(
                Method::GET,
                &format!(
                    "{base}/_apis/wit/workitemtypes/{}/states",
                    encode_segment(kind)
                ),
                &[("api-version", "7.1".to_owned())],
                None,
                "work item type",
            )
            .await?;
        let value = parse(&got.body)?;
        let rows = list_rows(&value)?;
        let mut states = Vec::new();
        for row in rows {
            let Some(name) = row
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|name| !name.is_empty())
            else {
                continue;
            };
            states.push(IssueState {
                category: state_category(
                    row.get("category")
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                    name,
                ),
                name: clip(name, MAX_STATE),
                close_reason: None,
            });
        }
        Ok(states)
    }

    /// The states of the type this work item is filed as, read from the item itself. The fields read asks for
    /// the type alone, so a large description is not fetched to validate one state name.
    async fn states_of_work_item(&self, base: &str, key: &str) -> Result<Vec<IssueState>> {
        let got = self
            .fetch(
                Method::GET,
                &format!("{base}/_apis/wit/workitems/{key}"),
                &[
                    ("fields", "System.WorkItemType".to_owned()),
                    ("api-version", "7.1".to_owned()),
                ],
                None,
                "work item",
            )
            .await?;
        let value = parse(&got.body)?;
        let kind = value
            .get("fields")
            .and_then(|fields| fields.get("System.WorkItemType"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        if kind.is_empty() {
            return Err(unreadable());
        }
        self.work_item_states(base, kind).await
    }

    /// The sets of the work item Azure DevOps holds that are longer than one read returns, which is what makes every
    /// copy of it the app can hold the cut form (docs/issues.md, "Issue writes and list controls"). A detail read
    /// carries the description but not these answers, so a write that would replace the description or the labels
    /// reads the stored work item first.
    async fn stored_clipped(&self, base: &str, key: &str) -> Result<StoredClipped> {
        let got = self
            .fetch(
                Method::GET,
                &format!("{base}/_apis/wit/workitems/{key}"),
                &[("api-version", "7.1".to_owned())],
                None,
                "work item",
            )
            .await?;
        let value = parse(&got.body)?;
        let fields = value.get("fields").ok_or_else(unreadable)?;
        // The detail read reduces the HTML to text and cuts that, so this compares the same form.
        let description = html_to_text(
            fields
                .get("System.Description")
                .and_then(Value::as_str)
                .unwrap_or_default(),
        );
        let label_count = fields
            .get("System.Tags")
            .and_then(Value::as_str)
            .map(|tags| {
                tags.split(';')
                    .map(str::trim)
                    .filter(|tag| !tag.is_empty())
                    .count()
            })
            .unwrap_or(0);
        Ok(StoredClipped {
            description: description.len() > MAX_BODY_BYTES,
            labels: label_count > MAX_LABELS,
        })
    }

    /// The states a work item's type offers, read after a create or beside a detail. A failed read leaves the
    /// states absent rather than failing the read the tracker already answered.
    pub(super) async fn states_for_item(
        &self,
        base: &str,
        fields: &Value,
        summary: &mut IssueSummary,
        fallback: Option<&str>,
    ) -> Option<Vec<IssueState>> {
        let kind = fields
            .get("System.WorkItemType")
            .and_then(Value::as_str)
            .filter(|kind| !kind.is_empty())
            .or(fallback)
            .unwrap_or_default();
        let states = self.work_item_states(base, kind).await.ok();
        if let Some(states) = &states {
            align_state(summary, states);
        }
        states
    }
}

impl Azure {
    /// Writes the present fields in one JSON Patch and answers the work item as a detail read has it, so the
    /// reply carries the comments and the states a read does (docs/issues.md, "Issue writes and list controls").
    /// Azure DevOps takes one assignee and a semicolon-separated tag set; an empty set clears both.
    pub(super) async fn update_work_item(
        &self,
        scope: &str,
        key: &str,
        edit: &IssueEdit<'_>,
    ) -> Result<IssueDetail> {
        let (org, project) = scope_parts(scope)?;
        key_ok(key)?;
        let base = self.project_base(&org, &project)?;
        // A write replaces a whole set, and every set is cut by the read: the description at 64 KiB and the labels
        // at 100, with each label name at 200 characters. The checks that need no request run first, so a write
        // refused on the text alone is refused before anything is read.
        if let Some(body) = edit.body
            && body.len() + 4 > MAX_BODY_BYTES
        {
            // A body this close to the cap may be the cut form: writing it back would drop what Azure DevOps holds
            // past the cut, which cannot be recovered from here. Refused loudly; the description can be edited in
            // Azure DevOps.
            return Err(CoreError::Invalid(
                "An Azure DevOps description of about 64 KiB cannot be written: the read may have cut it. Edit it in Azure DevOps."
                    .into(),
            ));
        }
        if let Some(labels) = edit.labels {
            // Azure DevOps joins tags with semicolons, so a name with one would silently become two.
            if labels.iter().any(|label| label.contains(';')) {
                return Err(CoreError::Invalid(
                    "Azure DevOps cannot use a label with a semicolon in it.".into(),
                ));
            }
            // The read cuts a longer stored name to 200 characters and the picker seeds its selection from those
            // names, so writing a name at that length could replace the real label with the cut form.
            if labels
                .iter()
                .any(|label| label.chars().count() == MAX_LABEL)
            {
                return Err(CoreError::Invalid(
                    "An Azure DevOps label of 200 characters cannot be written: the read may have cut it. Rename it in Azure DevOps."
                        .into(),
                ));
            }
        }
        if let Some(assignees) = edit.assignees
            && assignees.len() > 1
        {
            return Err(CoreError::Invalid(
                "Azure DevOps assigns one person to a work item.".into(),
            ));
        }
        // A set shorter than the cap is no proof the read did not cut it: the person only ever saw what the read
        // returned, so whatever they send was derived from it, and replacing the set would drop the entries past the
        // cut. What Azure DevOps holds is read before anything is written, and a stored set past the cut refuses the
        // write whatever the values say or however much of them was edited.
        if edit.body.is_some() || edit.labels.is_some() {
            let stored = self.stored_clipped(&base, key).await?;
            if stored.description && edit.body.is_some() {
                return Err(CoreError::Invalid(
                    "This Azure DevOps description is longer than one read, so Orbyn only has its first 64 KiB: writing it back would drop the rest. Edit it in Azure DevOps."
                        .into(),
                ));
            }
            if stored.labels && edit.labels.is_some() {
                return Err(CoreError::Invalid(
                    "This Azure DevOps work item has more labels than one read, so Orbyn only has the first 100: writing the set back would drop the rest. Change them in Azure DevOps."
                        .into(),
                ));
            }
        }
        let mut operations: Vec<Value> = Vec::new();
        if let Some(title) = edit.title {
            operations.push(json!({
                "op": "add",
                "path": "/fields/System.Title",
                "value": title,
            }));
        }
        if let Some(body) = edit.body {
            operations.push(json!({
                "op": "add",
                "path": "/fields/System.Description",
                "value": html_body(body),
            }));
        }
        if let Some(labels) = edit.labels {
            operations.push(json!({
                "op": "add",
                "path": "/fields/System.Tags",
                "value": labels.join("; "),
            }));
        }
        if let Some(assignees) = edit.assignees {
            let assignee = assignees.first().map(String::as_str).unwrap_or_default();
            operations.push(json!({
                "op": "add",
                "path": "/fields/System.AssignedTo",
                "value": assignee,
            }));
        }
        self.patch_work_item(&base, key, &Value::Array(operations))
            .await?;
        self.get(scope, key).await
    }

    /// Moves the work item to one of the states its type offers and answers it as it is now stored. Azure DevOps
    /// keeps no close reason, so the reason a person chose is not stored and the answer's
    /// `IssueState.close_reason` is `null`. The type's states are read before the write, so a name the type does
    /// not offer is `400 invalid_input` with nothing written.
    pub(super) async fn set_work_item_state(
        &self,
        scope: &str,
        key: &str,
        state: &str,
        _close_reason: Option<IssueCloseReason>,
    ) -> Result<IssueDetail> {
        let (org, project) = scope_parts(scope)?;
        key_ok(key)?;
        let base = self.project_base(&org, &project)?;
        let state = state.trim();
        if state.is_empty()
            || state.chars().count() > MAX_STATE
            || state.chars().any(char::is_control)
        {
            return Err(CoreError::Invalid(
                "That state is not one Azure DevOps offers.".into(),
            ));
        }
        let states = self.states_of_work_item(&base, key).await?;
        if !states.iter().any(|offered| offered.name.as_str() == state) {
            return Err(CoreError::Invalid(
                "That state is not one Azure DevOps offers.".into(),
            ));
        }
        self.patch_work_item(
            &base,
            key,
            &json!([{
                "op": "add",
                "path": "/fields/System.State",
                "value": state,
            }]),
        )
        .await?;
        self.get(scope, key).await
    }

    /// The project's tags and the people its teams list, at most 200 of each (docs/issues.md, "Issue writes and
    /// list controls"). A tag has no colour in Azure DevOps. The issue read addresses a person by `uniqueName`,
    /// so an assignee candidate's `id` is that name, which is what a write sends.
    pub(super) async fn work_item_candidates(&self, scope: &str) -> Result<IssueCandidates> {
        let (org, project) = scope_parts(scope)?;
        let base = self.project_base(&org, &project)?;
        let mut truncated = false;
        let mut labels: Vec<IssueCandidateLabel> = Vec::new();
        let got = self
            .fetch(
                Method::GET,
                &format!("{base}/_apis/wit/tags"),
                &[("api-version", "7.1".to_owned())],
                None,
                "project",
            )
            .await?;
        let value = parse(&got.body)?;
        let rows = list_rows(&value)?;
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
                // Azure DevOps tags carry no colour.
                color: None,
            });
        }
        let mut assignees: Vec<IssueAssigneeCandidate> = Vec::new();
        let teams_path = format!(
            "{}/_apis/projects/{}/teams",
            self.organization_base(&org)?,
            encode_segment(&project)
        );
        let got = self
            .fetch(
                Method::GET,
                &teams_path,
                &[
                    ("$top", MAX_TEAMS.to_string()),
                    ("api-version", "7.1".to_owned()),
                ],
                None,
                "project",
            )
            .await?;
        let value = parse(&got.body)?;
        let teams = list_rows(&value)?;
        if teams.len() >= MAX_TEAMS {
            truncated = true;
        }
        for team in teams.iter().take(MAX_TEAMS) {
            // A team id is a tracker value on its way into a path, so only the GUID shape is accepted. A row
            // this reader cannot address may hide people, so the answer says it is partial.
            let Some(team_id) = team
                .get("id")
                .and_then(Value::as_str)
                .filter(|id| team_id_ok(id))
            else {
                truncated = true;
                continue;
            };
            for page in 1..=CANDIDATE_PAGES {
                let skip = (page - 1) as usize * CANDIDATE_PAGE;
                let got = self
                    .fetch(
                        Method::GET,
                        &format!("{teams_path}/{}/members", encode_segment(team_id)),
                        &[
                            ("$top", CANDIDATE_PAGE.to_string()),
                            ("$skip", skip.to_string()),
                            ("api-version", "7.1".to_owned()),
                        ],
                        None,
                        "project",
                    )
                    .await?;
                let value = parse(&got.body)?;
                let rows = list_rows(&value)?;
                for row in rows {
                    let identity = row.get("identity").unwrap_or(row);
                    let Some((id, name)) = member_address(identity) else {
                        continue;
                    };
                    if assignees.iter().any(|kept| kept.id.as_str() == id.as_str()) {
                        continue;
                    }
                    if assignees.len() >= MAX_CANDIDATES {
                        truncated = true;
                        break;
                    }
                    assignees.push(IssueAssigneeCandidate {
                        login: clip(&id, MAX_LOGIN),
                        name: name.map(|name| clip(&name, MAX_LOGIN)),
                        id,
                    });
                }
                if rows.len() < CANDIDATE_PAGE {
                    break;
                }
                if page == CANDIDATE_PAGES {
                    truncated = true;
                }
                if assignees.len() >= MAX_CANDIDATES {
                    break;
                }
            }
            if assignees.len() >= MAX_CANDIDATES {
                truncated = true;
                break;
            }
        }
        Ok(IssueCandidates {
            labels,
            assignees,
            truncated,
        })
    }
}
