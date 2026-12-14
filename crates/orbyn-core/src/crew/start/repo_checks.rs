use orbyn_contracts::{AnswerKey, Brief, CheckKind, CrewCheck, CrewError, CrewObject, Thread};
use serde_json::json;

use crate::crew::leases::is_reviewer;
use crate::crew::tool::invalid;

/// The check a start adds for the repository's own checks, and the label its log line carries.
const INHERITED_CHECK: &str = "chk-repo-required";
const INHERITED_LABEL: &str = "inherited";

/// Whether this start still has to inherit the repository's own checks (issue #795): every task that writes
/// gets them (docs/crew.md, "Verification without limits"), a review writes nothing so it runs none, and a key
/// that already runs them keeps its own rather than gaining a second.
pub(in crate::crew) fn needs_repo_checks(brief: &Brief, key: &AnswerKey) -> bool {
    !is_reviewer(brief)
        && !key.checks.iter().any(|check| {
            // The fix key's byte comparison is a `repo_required` kind too, but it runs no repository command.
            matches!(check.kind, CheckKind::RepoRequired)
                && check.id.as_str() != "chk-fix-touched"
                && check.params["name"] != "crew-fix-touched"
        })
}

/// Adds the repository's own checks to the key of a task that writes, at the commit it starts from
/// (issue #795). One `repo_required` check is added, marked [`INHERITED_LABEL`]; it reads the file at that
/// commit through [`crate::crew::autopilot::merge::repo_checks`], the reader the verifier and the merge queue also
/// use, so a worker's edit to the file cannot lower the bar. The file's lines are not copied into the key,
/// which is why the check reads them where they are trusted. A repository that declares no check, and a
/// checkout with no starting commit to read them at, add nothing.
pub(super) async fn inherit_repo_checks(
    thread: &Thread,
    brief: &Brief,
    key: &mut AnswerKey,
    base: Option<&str>,
) -> Result<(), CrewError> {
    if !needs_repo_checks(brief, key) {
        return Ok(());
    }
    // No starting commit is nothing to inherit, by decision rather than by omission: with no commit there is no
    // committed `.orbyn/crew.json`, so the checkout has declared no check and nothing is dropped. (An explicit
    // `repo_required` check reports that missing commit as an error when it runs.) A checkout that is not a Git
    // repository never reaches here, because the index check refuses that start.
    let Some(base) = base else {
        return Ok(());
    };
    let declared =
        crate::crew::autopilot::merge::repo_checks(std::path::Path::new(&thread.cwd), base)
            .await
            .map_err(|why| invalid(why.public_message()))?;
    if declared.is_empty() {
        return Ok(());
    }
    let inherited: CrewCheck = serde_json::from_value(json!({
        "id": free_check_id(key, INHERITED_CHECK),
        "kind": "repo_required",
        "params": { "name": INHERITED_LABEL },
        "proves": "The repository's own checks from .orbyn/crew.json pass at the commit this task started from.",
        "does_not_prove": "That the scripts those checks run were left as the worker found them.",
    }))
    .map_err(|why| invalid(format!("the inherited repository check: {why}")))?;
    inherited.validate()?;
    key.checks.push(inherited);
    // A key's id is its content's hash, taken again now that the start added a check to it.
    key.id = CrewObject::AnswerKey(key.clone()).computed_id()?;
    Ok(())
}

/// `base`, or the first free `base-N`: the lead's own key may already use the inherited check's id.
fn free_check_id(key: &AnswerKey, base: &str) -> String {
    let taken = |id: &str| key.checks.iter().any(|check| check.id.as_str() == id);
    if !taken(base) {
        return base.to_owned();
    }
    (2..=key.checks.len() + 2)
        .map(|n| format!("{base}-{n}"))
        .find(|id| !taken(id))
        .unwrap_or_else(|| format!("{base}-{}", key.checks.len() + 2))
}
