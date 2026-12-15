//! Only a fresh, revision-bound Code request can use an owned checkout in application data.
use std::path::{Component, Path};

use super::{Core, Result, Target, missing};

/// A Git worktree record alone cannot grant access to the service's private directories.
/// Check the exact stored relationship again before effects and after asynchronous reads.
pub(super) fn owner(core: &Core, target: &Target, repo: Option<&str>) -> Result<Option<String>> {
    let data = &core.config.data_dir;
    let canonical = crate::util::canonicalize(data)?;
    let Ok(relative) = target.path.strip_prefix(&canonical) else {
        return Ok(None);
    };
    if !core.config.multi_repo || target.is_main || !target.member || !target.project.is_git {
        return Err(missing());
    }
    let mut parts = relative.components();
    if parts.next() != Some(Component::Normal("threads".as_ref())) {
        return Err(missing());
    }
    let (Some(Component::Normal(id)), Some(Component::Normal(name)), None) =
        (parts.next(), parts.next(), parts.next())
    else {
        return Err(missing());
    };
    let id = id.to_str().ok_or_else(missing)?;
    let folder = data.join("threads").join(id);
    let expected = folder.join(name);
    let thread = core.store.thread(id)?;
    let project = &target.project.id;
    if thread.project_id != *project
        || Path::new(&thread.cwd) != folder
        || crate::util::canonicalize(&expected)? != target.path
        || !core.store.thread_repos(id)?.iter().any(|record| {
            record.repo_id == repo.unwrap_or(project)
                && name == record.name.as_str()
                && Path::new(&record.worktree_path) == expected
        })
    {
        return Err(missing());
    }
    Ok(Some(id.to_owned()))
}
