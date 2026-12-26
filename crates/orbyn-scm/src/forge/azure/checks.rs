//! PR statuses can outlive a push. Count only the current iteration and
//! PR-wide contexts, and evaluate branch policies independently.
use super::{
    MAX_PAGES, PAGE, Path, Result, Target, Value, array, field, invalid, optional, too_many,
};
use orbyn_contracts::PullCheck;
use std::collections::BTreeMap;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

fn link(row: &Value) -> Option<String> {
    optional(row, "targetUrl").filter(|s| {
        reqwest::Url::parse(s).is_ok_and(|u| {
            u.scheme() == "https" && u.username().is_empty() && u.password().is_none()
        })
    })
}

fn latest_status<'a>(rows: &[(Option<OffsetDateTime>, &'a Value)]) -> Result<&'a Value> {
    let &(latest_time, latest) = rows
        .iter()
        .max_by_key(|(time, row)| (*time, row["id"].as_u64()))
        .ok_or_else(|| invalid("status history"))?;
    for &(time, row) in rows {
        // A missing timestamp cannot be ordered against a dated update. For
        // ties (including undated histories), require a decisive ID or a repeat.
        if time.is_some() != latest_time.is_some()
            || (time == latest_time
                && row != latest
                && (row["id"].as_u64().is_none() || row["id"] == latest["id"]))
        {
            return Err(invalid("status history"));
        }
    }
    Ok(latest)
}

pub(super) fn statuses(rows: &[Value], iteration: u64) -> Result<Vec<PullCheck>> {
    let mut histories = BTreeMap::<_, Vec<_>>::new();
    for row in rows {
        // An omitted iteration is PR-wide. Never widen a malformed scope.
        let id = match &row["iterationId"] {
            Value::Null => 0,
            value => value.as_u64().ok_or_else(|| invalid("status iteration"))?,
        };
        if id != 0 && id != iteration {
            continue;
        }
        let name = optional(&row["context"], "name").ok_or_else(|| invalid("status context"))?;
        let genre = optional(&row["context"], "genre");
        let key = (genre, name, id);
        // Fractional seconds and offsets make lexical order unreliable.
        let updated = match &row["updatedDate"] {
            Value::Null => None,
            value => Some(
                value
                    .as_str()
                    .and_then(|text| OffsetDateTime::parse(text, &Rfc3339).ok())
                    .ok_or_else(|| invalid("status update time"))?,
            ),
        };
        histories.entry(key).or_default().push((updated, row));
    }
    let mut checks = Vec::with_capacity(histories.len());
    for ((genre, name, _), history) in histories {
        let row = latest_status(&history)?;
        let state = match field(row, "state") {
            "succeeded" => "pass",
            "failed" | "error" => "fail",
            "notApplicable" => "skipped",
            _ => "pending",
        };
        checks.push(PullCheck {
            blocking: None,
            action_selector: None,
            can_view_log: None,
            can_rerun: None,
            name,
            state: state.into(),
            url: link(row),
            workflow: genre,
            description: optional(row, "description"),
        });
    }
    Ok(checks)
}

pub(super) fn policy(row: &Value) -> Result<PullCheck> {
    let config = &row["configuration"];
    let name = optional(&config["type"], "displayName")
        .or_else(|| optional(&config["settings"], "displayName"))
        .ok_or_else(|| invalid("policy name"))?;
    let state = match field(row, "status") {
        "approved" => "pass",
        "rejected" | "broken" => "fail",
        "notApplicable" => "skipped",
        _ => "pending",
    };
    let label = match config["isBlocking"].as_bool() {
        Some(true) => "Required policy",
        Some(false) => "Optional policy",
        None => "Policy",
    };
    Ok(PullCheck {
        blocking: config["isBlocking"].as_bool(),
        action_selector: None,
        can_view_log: None,
        can_rerun: None,
        name,
        state: state.into(),
        workflow: Some(label.into()),
        description: optional(&row["context"], "message"),
        url: None,
    })
}

pub(in crate::forge) async fn pull_checks(
    cwd: &Path,
    number: u64,
    expected_head: Option<&str>,
) -> Result<Vec<PullCheck>> {
    let target = Target::resolve(cwd).await?;
    let latest = target.latest(cwd, number).await?;
    if expected_head.is_some_and(|sha| !sha.eq_ignore_ascii_case(&latest.head)) {
        return Err(super::CoreError::PullHeadChanged);
    }
    let status = target
        .get(
            cwd,
            "pullRequestStatuses",
            &[format!("pullRequestId={number}")],
            &[],
        )
        .await?;
    let mut checks = statuses(array(&status, "value")?, latest.id)?;
    let mut builds = BTreeMap::new();
    let artifact = format!(
        "artifactId=vstfs:///CodeReview/CodeReviewId/{}/{number}",
        target.project
    );
    for page in 0..MAX_PAGES {
        let policies = target
            .get(
                cwd,
                "evaluations",
                &[],
                &[
                    artifact.clone(),
                    format!("$top={PAGE}"),
                    format!("$skip={}", page * PAGE),
                ],
            )
            .await?;
        let rows = array(&policies, "value")?;
        if rows.len() > PAGE {
            return Err(too_many());
        }
        for row in rows {
            let evidence = policy(row)?;
            if let Some(build_id) = row["context"]["buildId"]
                .as_u64()
                .filter(|&id| id > 0 && id <= i32::MAX as u64)
            {
                // A shared build is advisory only if every linked policy says so.
                builds
                    .entry(build_id)
                    .and_modify(|existing| {
                        *existing = match (*existing, evidence.blocking) {
                            (Some(true), _) | (_, Some(true)) => Some(true),
                            (Some(false), Some(false)) => Some(false),
                            _ => None,
                        };
                    })
                    .or_insert(evidence.blocking);
            }
            checks.push(evidence);
        }
        if rows.len() < PAGE {
            if !builds.is_empty() {
                // Keep the policy visible when access to the corresponding build
                // is restricted. Never synthesize a green result or infer a build
                // from a status URL supplied by an external integration.
                let pull = target.pull(cwd, number).await?;
                if field(&pull["lastMergeSourceCommit"], "commitId") != latest.head {
                    return Err(super::CoreError::PullHeadChanged);
                }
                if builds.len() > 20 {
                    return Err(too_many());
                }
                for (id, blocking) in builds {
                    let Ok(build) = target
                        .get(cwd, "builds", &[format!("buildId={id}")], &[])
                        .await
                    else {
                        continue;
                    };
                    if let Some(check) = build_check(&target, &pull, number, id, &build, blocking) {
                        checks.push(check);
                    }
                }
                let refreshed = target.pull(cwd, number).await?;
                if field(&refreshed["lastMergeSourceCommit"], "commitId") != latest.head {
                    return Err(super::CoreError::PullHeadChanged);
                }
                for key in ["lastMergeCommit", "lastMergeTargetCommit"] {
                    if refreshed[key]["commitId"] != pull[key]["commitId"] {
                        return Err(invalid("merge revision changed during build lookup"));
                    }
                }
            }
            let current = target.latest(cwd, number).await?;
            if current.id != latest.id || current.head != latest.head {
                return Err(super::CoreError::PullHeadChanged);
            }
            return Ok(checks);
        }
    }
    Err(too_many())
}

/// Azure validates PRs against a synthetic merge commit. A build from another
/// repo, an earlier merge, or even the same SHA on a different PR must not count.
fn build_check(
    target: &Target,
    pull: &Value,
    number: u64,
    id: u64,
    build: &Value,
    blocking: Option<bool>,
) -> Option<PullCheck> {
    let merge = super::sha(&pull["lastMergeCommit"])?;
    if build["id"] != id
        || !field(&build["project"], "id").eq_ignore_ascii_case(&target.project)
        || !field(&build["repository"], "id").eq_ignore_ascii_case(&target.repository)
        || build["repository"]["type"] != "TfsGit"
        || build["reason"] != "pullRequest"
        || build["sourceVersion"] != merge
        || build["sourceBranch"] != format!("refs/pull/{number}/merge")
        || !pull["forkSource"].is_null()
    {
        return None;
    }
    let state = match (field(build, "status"), field(build, "result")) {
        ("completed", "succeeded") => "pass",
        ("completed", "failed" | "canceled") => "fail",
        ("completed", "partiallySucceeded") => "neutral",
        _ => "pending",
    };
    let definition = optional(&build["definition"], "name")?;
    Some(PullCheck {
        name: format!("{definition} · #{id}"),
        state: state.into(),
        workflow: Some("Azure Pipelines".into()),
        url: Some(format!(
            "{}/{}/_build/results?buildId={id}",
            target.organization, target.project
        )),
        description: optional(build, "buildNumber"),
        blocking,
        action_selector: None,
        can_view_log: Some(false),
        can_rerun: Some(false),
    })
}

#[cfg(test)]
mod status_tests {
    use super::statuses;
    use serde_json::json;

    #[test]
    fn newest_status_uses_the_instant_then_the_id() {
        for (old_date, new_date, old_id, new_id) in [
            ("2026-01-01T00:00:00Z", "2026-01-01T00:00:00.5Z", 8, 7),
            ("2026-01-01T03:00:00+03:00", "2026-01-01T00:00:00Z", 7, 8),
        ] {
            let mut rows = [
                json!({"id":old_id,"updatedDate":old_date,"context":{"name":"CI"},"state":"succeeded"}),
                json!({"id":new_id,"updatedDate":new_date,"context":{"name":"CI"},"state":"failed"}),
            ];
            for _ in 0..2 {
                let checks = statuses(&rows, 3).unwrap();
                assert_eq!(checks.len(), 1);
                assert_eq!(checks[0].state, "fail");
                rows.reverse();
            }
        }
    }

    #[test]
    fn undated_pr_wide_status_uses_id_and_preserves_unknown_state_as_pending() {
        let checks = statuses(
            &[
                json!({"id":8,"iterationId":0,"context":{"name":"CI"},"state":"unrecognized"}),
                json!({"id":7,"context":{"name":"CI"},"state":"succeeded"}),
            ],
            3,
        )
        .unwrap();
        assert_eq!(checks.len(), 1);
        assert_eq!(checks[0].state, "pending");
    }

    #[test]
    fn ambiguous_status_histories_cannot_contribute_a_pass_in_either_order() {
        let pass = json!({"id":7,"updatedDate":"2026-01-01T00:00:00Z","context":{"name":"CI"},"state":"succeeded"});
        for failure in [
            json!({"id":8,"context":{"name":"CI"},"state":"failed"}),
            json!({"id":7,"updatedDate":"2026-01-01T00:00:00Z","context":{"name":"CI"},"state":"failed"}),
            json!({"updatedDate":"2026-01-01T00:00:00Z","context":{"name":"CI"},"state":"failed"}),
        ] {
            let mut rows = [pass.clone(), failure];
            assert!(statuses(&rows, 3).is_err());
            rows.reverse();
            assert!(statuses(&rows, 3).is_err());
        }
        assert_eq!(statuses(&[pass.clone(), pass], 3).unwrap().len(), 1);
    }

    #[test]
    fn malformed_scope_or_timestamp_cannot_contribute_a_pass() {
        for row in [
            json!({"iterationId":"2","context":{"name":"CI"},"state":"succeeded"}),
            json!({"iterationId":-1,"context":{"name":"CI"},"state":"succeeded"}),
            json!({"updatedDate":"invalid","context":{"name":"CI"},"state":"succeeded"}),
        ] {
            assert!(statuses(&[row], 3).is_err());
        }
    }
}

#[cfg(test)]
mod build_tests {
    use super::*;
    use crate::forge::with_crew_fixture;
    use orbyn_util::testing::{TempDir, run_git};
    use serde_json::json;
    use std::sync::Arc;

    const MERGE: &str = "1111111111111111111111111111111111111111";
    const HEAD: &str = "2222222222222222222222222222222222222222";
    const PROJECT: &str = "11111111-1111-1111-1111-111111111111";
    const REPO: &str = "22222222-2222-2222-2222-222222222222";

    #[tokio::test]
    async fn a_build_is_evidence_only_for_the_current_pr_and_repository() {
        let dir = TempDir::new();
        run_git(dir.path(), &["init", "-q"]);
        run_git(
            dir.path(),
            &[
                "remote",
                "add",
                "origin",
                "https://dev.azure.com/org/project/_git/repo",
            ],
        );
        for invalid in ["", "repo", "project", "sha", "branch", "fork", "run"] {
            let checks=with_crew_fixture(Arc::new(move |_,_,args|{
                let arg=|name:&str|args.windows(2).find(|a| a[0]==name).map(|p|p[1]);
                let repository=json!({"name":"repo","id":REPO,"project":{"id":PROJECT,"name":"project"}});
                let response=match arg("--resource") {
                    Some("repositories")=>repository,
                    Some("pullRequestIterations")=>json!({"value":[{"id":2,"sourceRefCommit":{"commitId":HEAD}}]}),
                    Some("pullRequestStatuses")=>json!({"value":[]}),
                    Some("evaluations")=>json!({"value":[{"configuration":{"type":{"displayName":"Build"},"isBlocking":false},"status":"rejected","context":{"buildId":42}}]}),
                    None if args.starts_with(&["repos","pr","show"])=>json!({"pullRequestId":8,"repository":repository,"lastMergeCommit":{"commitId":MERGE},"lastMergeSourceCommit":{"commitId":HEAD},"forkSource":if invalid=="fork"{json!({})}else{Value::Null}}),
                    Some("builds")=>{
                        assert_eq!(arg("--area"),Some("build"));
                        assert!(args.contains(&"buildId=42"));
                        assert!(args.contains(&format!("project={PROJECT}").as_str()));
                        assert!(!args.iter().any(|s|s.starts_with("repositoryId=")));
                        json!({"id":if invalid=="run"{41}else{42},"project":{"id":if invalid=="project"{REPO}else{PROJECT}},
                        "repository":{"id":if invalid=="repo"{PROJECT}else{REPO},"type":"TfsGit"},
                        "sourceVersion":if invalid=="sha"{HEAD}else{MERGE},"sourceBranch":if invalid=="branch"{"refs/pull/9/merge"}else{"refs/pull/8/merge"},
                        "reason":"pullRequest","status":"completed","result":"failed","definition":{"name":"Linux"}})
                    }
                    _=>panic!("unexpected Azure command {args:?}")
                };
                Ok(response.to_string())
            }),pull_checks(dir.path(),8,Some(HEAD))).await.unwrap();
            assert_eq!(
                checks.len(),
                if invalid.is_empty() { 2 } else { 1 },
                "{invalid}"
            );
            assert_eq!(checks[0].state, "fail");
            assert!(checks.iter().all(|check| check.blocking == Some(false)));
            if invalid.is_empty() {
                assert_eq!(checks[1].name, "Linux · #42");
                assert_eq!(checks[1].can_rerun, Some(false));
                assert_eq!(
                    checks[1].url,
                    Some(format!(
                        "https://dev.azure.com/org/{PROJECT}/_build/results?buildId=42"
                    ))
                );
            }
        }
    }
}
