use std::path::Path;

use orbyn_scm::git::{git_hardened, text};
use orbyn_util::error::{CoreError, Result};
use serde::Deserialize;

#[derive(Default, Deserialize)]
struct Rules {
    #[serde(default)]
    checks: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    run: String,
    /// Advertised by `docs/crew.md`: `checks` hold a `run` and a `when`. The condition is not implemented
    /// (issue #795), and a verdict that ignores it would run the check unconditionally, so it is read here
    /// only to refuse it by name rather than let it vanish.
    /// `Some(None)` is an explicit `"when": null`: declared, so refused like any other value.
    #[serde(default, deserialize_with = "declared")]
    when: Option<Option<serde_json::Value>>,
}

/// Keeps a present key apart from an absent one: serde reads `null` as `None`, which would let a declared `when` pass.
fn declared<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<Option<serde_json::Value>>, D::Error> {
    Option::<serde_json::Value>::deserialize(deserializer).map(Some)
}

/// The `checks` of `.orbyn/crew.json` at `commit`: the repository's own checks, trusted at a commit the crew did not write.
/// A missing file or key is none; a file that cannot be read is an error, never an empty list.
pub async fn repo_checks(repo: &Path, commit: &str) -> Result<Vec<String>> {
    let file = crate::RULES_FILE;
    if git_hardened(repo, &["ls-tree", commit, "--", file])
        .await?
        .is_empty()
    {
        return Ok(Vec::new());
    }
    let shown = git_hardened(repo, &["show", &format!("{commit}:{file}")]).await?;
    if shown.len() > 64 * 1024 {
        return Err(CoreError::Invalid(format!("{file} is over 64 KiB")));
    }
    let rules: Rules = serde_json::from_str(&text(&shown))
        .map_err(|e| CoreError::Invalid(format!("{file} is not valid: {e}")))?;
    // A condition this version does not read is refused, never ignored: running the check regardless is the one
    // outcome the repository did not ask for, and it would look enforced.
    if rules.checks.iter().any(|entry| entry.when.is_some()) {
        return Err(CoreError::Invalid(format!(
            "{file}: checks[].when is not implemented yet, so a conditional check would run unconditionally; \
             remove the condition, or wait for the merge queue and the verifier to read it"
        )));
    }
    Ok(rules.checks.into_iter().map(|c| c.run).collect())
}
