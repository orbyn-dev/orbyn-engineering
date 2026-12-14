use super::Forgejo;
use super::parse::parse_value;
use crate::error::{CoreError, Result};
use crate::issues::MAX_TEMPLATE_BODY_BYTES;
use crate::issues::frame::cut;
use crate::issues::template::{MAX_TEMPLATE_NAME_CHARS, decoded, escaped_path, markdown_template};
use orbyn_contracts::IssueTemplate;
use serde_json::Value;

/// one read: the list and the per-id read both resolve the folder here, so they answer the same folder.
pub(super) const TEMPLATE_FOLDERS: [&str; 8] = [
    ".forgejo/ISSUE_TEMPLATE",
    ".forgejo/issue_template",
    ".gitea/ISSUE_TEMPLATE",
    ".gitea/issue_template",
    ".github/ISSUE_TEMPLATE",
    ".github/issue_template",
    "docs/ISSUE_TEMPLATE",
    "docs/issue_template",
];
/// The most labels and the most people one candidates read answers (docs/issues.md, "Issue writes and list
/// controls"); the route caps the answer again, so a reader cannot exceed it.

/// this reader can carry, so the list keeps the templates it can read rather than failing on the one it cannot.
pub(super) fn read_template(name: &str, file: &Value) -> Option<IssueTemplate> {
    if file.get("encoding").and_then(Value::as_str) != Some("base64") {
        return None;
    }
    let bytes = decoded(file.get("content").and_then(Value::as_str)?)?;
    let text = String::from_utf8_lossy(&bytes);
    let (header, body) = markdown_template(&text);
    Some(IssueTemplate {
        // The template's id is its file name: it is what a create names, and the same file answers the same id on
        // every read.
        id: name.to_owned(),
        name: header
            .name
            .unwrap_or_else(|| name.chars().take(MAX_TEMPLATE_NAME_CHARS).collect()),
        description: header.about,
        body: cut(body, MAX_TEMPLATE_BODY_BYTES).to_owned(),
        labels: header.labels,
    })
}

impl Forgejo {
    /// One folder's contents listing, or `None` when the repository has no such folder (docs/issues.md, "As built
    /// (#1548)"). A `404` for a folder the repository does not have is no folder, and neither is anything else at
    /// that path: a file named `ISSUE_TEMPLATE` holds no templates. Any other refusal is the read's own.
    pub(super) async fn folder_listing(
        &self,
        owner: &str,
        repo: &str,
        folder: &str,
    ) -> Result<Option<Vec<Value>>> {
        let path = format!(
            "/api/v1/repos/{owner}/{repo}/contents/{}",
            escaped_path(folder)
        );
        match self.fetch(&path, &[], "templates").await {
            Ok(listed) => Ok(match parse_value(&listed.body)? {
                Value::Array(entries) => Some(entries),
                _ => None,
            }),
            Err(CoreError::NotFound(_)) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// The one folder a repository's issue templates are read from, with its listing: the first of
    /// [`TEMPLATE_FOLDERS`] that exists, which is the first whose listing answers, in Forgejo's own order
    /// (docs/issues.md, "As built (#1548)").
    ///
    /// Both reads of these templates resolve the folder here, so they can only answer the same folder: the list
    /// offers the markdown files this folder holds, and the per-id read answers no id it does not hold.
    pub(super) async fn template_folder(
        &self,
        owner: &str,
        repo: &str,
    ) -> Result<Option<(&'static str, Vec<Value>)>> {
        for folder in TEMPLATE_FOLDERS {
            if let Some(entries) = self.folder_listing(owner, repo, folder).await? {
                return Ok(Some((folder, entries)));
            }
        }
        Ok(None)
    }
}
