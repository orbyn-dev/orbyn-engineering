//! Native Azure Boards links. PR numbers and work item IDs are organization-wide.
//! Re-establish both identities at the selected origin before changing a link.
use super::{
    CoreError, Forge, Path, Result, Target, Value, field, guid, invalid, sha, viewer_account,
};
use crate::util::sha256_hex;
use orbyn_contracts::{PullWorkItem, PullWorkItems, SetPullWorkItem};
use serde_json::json;
use std::collections::BTreeSet;

fn valid_id(id: u64) -> bool {
    (1..=i32::MAX as u64).contains(&id)
}

async fn target(forge: Forge, cwd: &Path, number: u64) -> Result<Target> {
    if forge != Forge::Azure {
        return Err(CoreError::Unsupported(
            "Azure Boards links require an Azure DevOps Services pull request.".into(),
        ));
    }
    if !valid_id(number) {
        return Err(CoreError::Invalid(
            "Choose a valid Azure pull request.".into(),
        ));
    }
    Target::resolve(cwd).await
}

impl Target {
    async fn work_scope(&self, cwd: &Path, number: u64) -> String {
        let Some(account) = viewer_account(cwd, self).await else {
            return String::new();
        };
        let viewer = field(&account, "id");
        if !guid(viewer) || viewer == "00000000-0000-0000-0000-000000000000" {
            return String::new();
        }
        let identity = json!([
            self.organization,
            self.project,
            self.repository,
            number,
            viewer
        ]);
        format!("boards:v1:{}", sha256_hex(identity.to_string().as_bytes()))
    }

    fn work_item(&self, row: &Value) -> Result<PullWorkItem> {
        let id = row["id"]
            .as_u64()
            .filter(|id| valid_id(*id))
            .ok_or_else(|| invalid("work item ID"))?;
        let fields = &row["fields"];
        if !field(fields, "System.TeamProject").eq_ignore_ascii_case(&self.project_name) {
            return Err(CoreError::Invalid(
                "Only work items from this Azure project can be displayed or changed here. Open the pull request in Azure DevOps to inspect other links.".into(),
            ));
        }
        let title = field(fields, "System.Title");
        let state = field(fields, "System.State");
        if title.trim().is_empty() || state.trim().is_empty() {
            return Err(invalid("work item title or state"));
        }
        let mut url =
            reqwest::Url::parse(&self.organization).map_err(|_| invalid("organization"))?;
        url.path_segments_mut()
            .map_err(|_| invalid("organization"))?
            .extend([
                self.project_name.as_str(),
                "_workitems",
                "edit",
                &id.to_string(),
            ]);
        Ok(PullWorkItem {
            id: id as u32,
            title: title.into(),
            state: state.into(),
            url: url.into(),
        })
    }

    async fn linked_work(&self, cwd: &Path, number: u64) -> Result<PullWorkItems> {
        let pr = self.pull(cwd, number).await?;
        let head_sha = sha(&pr["lastMergeSourceCommit"]).unwrap_or_default();
        let rows = self
            .command(
                cwd,
                &["repos", "pr", "work-item", "list"],
                &["--id", &number.to_string()],
            )
            .await?;
        let mut seen = BTreeSet::new();
        let mut items = Vec::new();
        for row in rows.as_array().ok_or_else(|| invalid("work item list"))? {
            let item = self.work_item(row)?;
            if !seen.insert(item.id) {
                return Err(invalid("duplicate work item"));
            }
            items.push(item);
        }
        let scope = self.work_scope(cwd, number).await;
        Ok(PullWorkItems {
            items,
            can_edit: pr["status"] == "active" && !head_sha.is_empty() && !scope.is_empty(),
            head_sha,
            scope,
        })
    }
}

pub(crate) async fn pull_work_items(
    forge: Forge,
    cwd: &Path,
    number: u64,
) -> Result<PullWorkItems> {
    target(forge, cwd, number)
        .await?
        .linked_work(cwd, number)
        .await
}

fn unconfirmed() -> CoreError {
    CoreError::Refused {
        status: 502,
        code: "work_item_unconfirmed",
        message:
            "Azure did not confirm the work item link change. Refresh linked work before retrying."
                .into(),
        detail: Value::Null,
    }
}

fn check_scope(current: &str, change: &SetPullWorkItem) -> Result<()> {
    if current.is_empty() || current != change.scope {
        return Err(CoreError::Invalid(
            "The Azure account, repository or pull request could not be verified. Refresh linked work.".into(),
        ));
    }
    Ok(())
}

pub(crate) async fn set_pull_work_item(
    forge: Forge,
    cwd: &Path,
    number: u64,
    change: &SetPullWorkItem,
) -> Result<PullWorkItems> {
    if !valid_id(change.id.into()) {
        return Err(CoreError::Invalid(
            "Choose a valid Azure work item ID.".into(),
        ));
    }
    let target = target(forge, cwd, number).await?;
    let before = target.linked_work(cwd, number).await?;
    check_scope(&before.scope, change)?;
    if before.head_sha != change.head_sha || before.head_sha.is_empty() {
        return Err(CoreError::PullHeadChanged);
    }
    if !before.can_edit {
        return Err(CoreError::Invalid(
            "Only active pull requests can change linked work.".into(),
        ));
    }
    let confirmed =
        |list: &PullWorkItems| list.items.iter().any(|item| item.id == change.id) == change.linked;
    if confirmed(&before) {
        return Ok(before);
    }

    let id = change.id.to_string();
    let item = target
        .command(cwd, &["boards", "work-item", "show"], &["--id", &id])
        .await?;
    if target.work_item(&item)?.id != change.id {
        return Err(invalid("work item identity"));
    }
    // Azure's link command has no conditional PR head argument. Narrow the
    // race by rechecking after reading Boards, immediately before the effect.
    check_scope(&target.work_scope(cwd, number).await, change)?;
    let current = target.pull(cwd, number).await?;
    if current["status"] != "active"
        || sha(&current["lastMergeSourceCommit"]).as_ref() != Some(&change.head_sha)
    {
        return Err(CoreError::PullHeadChanged);
    }
    let action = if change.linked { "add" } else { "remove" };
    target
        .command(
            cwd,
            &["repos", "pr", "work-item", action],
            &["--id", &number.to_string(), "--work-items", &id],
        )
        .await
        .map_err(|_| unconfirmed())?;
    // The CLI can return no body after removing the final link. Read back
    // membership without repeating a mutation on any uncertain outcome.
    let after = target
        .linked_work(cwd, number)
        .await
        .map_err(|_| unconfirmed())?;
    if !confirmed(&after) || after.head_sha != change.head_sha || after.scope != change.scope {
        return Err(unconfirmed());
    }
    Ok(after)
}
