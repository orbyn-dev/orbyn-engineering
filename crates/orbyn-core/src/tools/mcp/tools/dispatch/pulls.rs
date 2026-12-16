use orbyn_contracts::{AddPullComment, MergePull, Thread};
use serde_json::{Value, json};

use super::super::guide::{guide_head, guide_stops};
use super::super::{
    PULL_NOTE, number, pull_check_name, pull_checks_value, pull_comment_body, pull_detail_value,
    pull_filter, pull_limit, pull_list_value, pull_merge_args, pull_merge_refusal, pull_number,
    pull_reply_to, pull_respond_args, pull_review, pull_update_args,
};
use crate::app::Core;
use crate::error::{CoreError, Result};

impl Core {
    pub(super) async fn run_pull_tool(
        &self,
        own: &Thread,
        actor: &str,
        name: &str,
        args: &Value,
    ) -> Result<Value> {
        Ok(match name {
            "orbyn_pull_list" => json!({
                "linked": self.store.linked_pulls(&own.id, &own.project_id)?,
                "watched": self.thread_watches(&own.id)?,
            }),
            "orbyn_pull_request_list" => {
                let filter = pull_filter(args)?;
                let limit = pull_limit(args)?;
                let pulls = self.project_pulls(&own.project_id, &filter, false).await?;
                pull_list_value(&pulls, limit)
            }
            "orbyn_pull_request_read" => {
                let number = pull_number(args)?;
                let detail = self.project_pull(&own.project_id, number, false).await?;
                pull_detail_value(&detail, self.issue_body_for_tool(&detail.body))
            }
            "orbyn_pull_request_checks" => {
                let number = pull_number(args)?;
                let checks = self.pull_checks(&own.project_id, number, false).await?;
                pull_checks_value(number, &checks)
            }
            "orbyn_pull_request_ci_logs" => {
                let number = pull_number(args)?;
                let check = pull_check_name(args)?;
                let log = self.pull_check_log(&own.project_id, number, check).await?;
                json!({
                    "number": number,
                    "check": check,
                    "log": log,
                    "note": PULL_NOTE,
                })
            }
            "orbyn_pull_request_comment" => {
                let number = pull_number(args)?;
                let request = AddPullComment {
                    expected_head: None,
                    body: pull_comment_body(args)?.to_owned(),
                    path: None,
                    line: None,
                    reply_to: pull_reply_to(args)?.map(str::to_owned),
                };
                self.comment_pull(&own.project_id, number, &request, actor)
                    .await?;
                json!({ "commented": true, "number": number })
            }
            "orbyn_pull_request_respond" => {
                let number = pull_number(args)?;
                let (thread, body, resolved) = pull_respond_args(args)?;
                self.respond_pull_thread(
                    &own.project_id,
                    number,
                    thread,
                    body.as_deref(),
                    resolved,
                    actor,
                )
                .await?;
                json!({
                    "number": number,
                    "thread": thread,
                    "replied": body.is_some(),
                    "resolved": resolved,
                })
            }
            "orbyn_pull_request_update" => {
                let number = pull_number(args)?;
                let update = pull_update_args(args)?;
                let detail = self
                    .update_pull(&own.project_id, number, &update, actor)
                    .await?;
                pull_detail_value(&detail, self.issue_body_for_tool(&detail.body))
            }
            "orbyn_pull_request_review" => {
                let number = pull_number(args)?;
                let review = pull_review(args)?;
                self.submit_pull_review(&own.project_id, number, &review, actor)
                    .await?;
                json!({ "reviewed": true, "number": number, "event": review.event })
            }
            "orbyn_pull_request_merge" => {
                let number = pull_number(args)?;
                let (method, head_sha, delete_branch) = pull_merge_args(args)?;
                let detail = self.project_pull(&own.project_id, number, true).await?;
                if let Some(refusal) = pull_merge_refusal(&detail, &head_sha) {
                    return Err(CoreError::Invalid(refusal.into()));
                }
                let options = MergePull {
                    method: method.clone(),
                    auto: false,
                    delete_branch,
                    subject: None,
                    body: None,
                    strip_credits: false,
                    remove_agent_credits: None,
                    expected_head: detail.head_sha.clone(),
                };
                self.merge_project_pull(&own.project_id, number, &options, actor)
                    .await?;
                json!({ "merged": true, "number": number, "method": method })
            }
            "orbyn_pull_request_ci_rerun" => {
                let number = pull_number(args)?;
                let check = pull_check_name(args)?;
                self.rerun_pull_checks(&own.project_id, number, check, actor)
                    .await?;
                json!({ "rerun": true, "number": number, "check": check })
            }
            "orbyn_pull_link" => json!(self.link_pull(&own.id, number(args, "number")?).await?),
            "orbyn_pull_unlink" => {
                self.unlink_pull(&own.id, number(args, "number")?)?;
                json!({ "unlinked": true })
            }
            "orbyn_pull_watch" => json!(self.watch_pull(&own.id, number(args, "number")?)?),
            "orbyn_pull_unwatch" => {
                self.unwatch_pull(&own.id, number(args, "number")?)?;
                json!({ "unwatched": true })
            }
            "orbyn_pull_guide_read" => {
                let number = pull_number(args)?;
                let repo = self
                    .store
                    .linked_pull_repo(&own.id, &own.project_id, number)?;
                json!({
                    "number": number,
                    "guide": self.store.pull_guide(&own.project_id, &repo, number)?,
                })
            }
            "orbyn_pull_guide_write" => {
                let number = pull_number(args)?;
                let head_sha = guide_head(args)?;
                let (stops, count) = guide_stops(args)?;
                if self.preference("review_guides_enabled", Some(&own.project_id))? != json!(true) {
                    return Err(CoreError::Invalid(
                        "Review guides are off for this project.".into(),
                    ));
                }
                let guide = crate::store::PullGuideWrite {
                    head_sha: head_sha.as_deref(),
                    stops: &stops,
                    thread_id: Some(&own.id),
                };
                let repo = self
                    .store
                    .linked_pull_repo(&own.id, &own.project_id, number)?;
                let written_at =
                    self.store
                        .write_pull_guide(&own.project_id, &repo, number, &guide)?;
                json!({
                    "number": number,
                    "head_sha": head_sha,
                    "stops": count,
                    "written_at": written_at,
                })
            }
            other => return Err(CoreError::NotFound(format!("tool {other}"))),
        })
    }
}
