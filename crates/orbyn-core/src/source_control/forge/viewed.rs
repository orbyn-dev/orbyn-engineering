//! Local review marks follow the authenticated account and the precise comparison.
//! Never expose account identifiers to the web client or accept a client-supplied
//! scope as the database key.
use super::{Forge, azure, forgejo, process};
use crate::error::{CoreError, Result};
use crate::util::sha256_hex;
use orbyn_contracts::PullFile;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::Path;

pub(crate) fn scoped(forge: Forge) -> bool {
    forge == Forge::Azure || (forge == Forge::Forgejo && process::use_gt())
}

fn scope(project_id: &str, repo_id: &str, number: u64, identity: &Value) -> String {
    let key = json!([project_id, repo_id, number, identity]);
    format!("viewed:v1:{}", sha256_hex(key.to_string().as_bytes()))
}

pub(crate) struct Read {
    pub files: Vec<PullFile>,
    pub scope: Option<String>,
}

impl Read {
    pub fn verified_scope(&self, submitted: Option<&str>, paths: &[String]) -> Result<&str> {
        let scope = self
            .scope
            .as_deref()
            .filter(|scope| Some(*scope) == submitted)
            .ok_or(CoreError::PullHeadChanged)?;
        let changed = self
            .files
            .iter()
            .map(|file| &file.path)
            .collect::<HashSet<_>>();
        if paths.iter().any(|path| !changed.contains(path)) {
            return Err(CoreError::Invalid(
                "Choose files from this pull request.".into(),
            ));
        }
        Ok(scope)
    }
}

pub(crate) async fn read(
    forge: Forge,
    cwd: &Path,
    project_id: &str,
    repo_id: &str,
    number: u64,
    expected_head: Option<&str>,
) -> Result<Read> {
    if expected_head.is_some_and(|head| !super::crew::is_commit(head)) {
        return Err(CoreError::Invalid(
            "expected_head must be a full commit SHA.".into(),
        ));
    }
    let (files, identity) = match forge {
        Forge::Azure => azure::scoped_files(cwd, number, expected_head).await?,
        Forge::Forgejo if process::use_gt() => {
            forgejo::scoped_files(cwd, number, expected_head).await?
        }
        _ => return Err(CoreError::PullHeadChanged),
    };
    Ok(Read {
        files,
        scope: identity.map(|id| scope(project_id, repo_id, number, &id)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_marks_require_the_current_repository_revision_and_viewer() {
        let identity = json!([
            "forgejo",
            "https://example.org",
            "org/repo",
            3,
            21,
            "fix",
            "main",
            "head",
            "base"
        ]);
        let original = scope("project", "repo", 12, &identity);
        assert_ne!(original, scope("other", "repo", 12, &identity));
        assert_ne!(original, scope("project", "other", 12, &identity));
        assert_ne!(original, scope("project", "repo", 13, &identity));
        for index in 0..identity.as_array().unwrap().len() {
            let mut changed = identity.clone();
            changed[index] = json!("different");
            assert_ne!(original, scope("project", "repo", 12, &changed));
        }
        let mut read = Read {
            files: vec![],
            scope: Some(original.clone()),
        };
        assert!(read.verified_scope(None, &[]).is_err());
        assert!(read.verified_scope(Some("stale"), &[]).is_err());
        assert!(
            read.verified_scope(Some(&original), &["missing".into()])
                .is_err()
        );
        assert_eq!(read.verified_scope(Some(&original), &[]).unwrap(), original);
        read.scope = None;
        assert!(read.verified_scope(None, &[]).is_err());
        assert!(read.verified_scope(Some(&original), &[]).is_err());
    }
}
