//! Azure comment IDs are only unique within their thread.
use super::{Path, Result, Target, Value, array, field, identity, invalid, optional};
use orbyn_contracts::{PullComment, PullConversation, PullThread, PullTimelineEvent};

pub(super) fn project(rows: &[Value]) -> Result<(PullConversation, Vec<PullTimelineEvent>)> {
    let mut result = PullConversation {
        comments: Vec::new(),
        threads: Vec::new(),
    };
    let mut timeline = Vec::new();
    for row in rows {
        if row["isDeleted"] == true {
            continue;
        }
        let thread = row["id"]
            .as_u64()
            .filter(|id| *id > 0)
            .ok_or_else(|| invalid("thread ID"))?;
        let context = &row["threadContext"];
        let path = context["filePath"]
            .as_str()
            .map(super::changes::path_of)
            .transpose()?
            .map(str::to_owned);
        let line = context["rightFileStart"]["line"]
            .as_u64()
            .or_else(|| context["leftFileStart"]["line"].as_u64());
        let mut comments = Vec::new();
        for note in array(row, "comments")? {
            if note["isDeleted"] == true {
                continue;
            }
            let comment = note["id"]
                .as_u64()
                .filter(|id| *id > 0)
                .ok_or_else(|| invalid("comment ID"))?;
            let system = field(note, "commentType") == "system";
            let id = format!("{thread}-{comment}");
            let author = identity(&note["author"]);
            let created_at = optional(note, "publishedDate");
            let body = field(note, "content").to_owned();
            timeline.push(PullTimelineEvent {
                id: id.clone(),
                kind: if system { "system" } else { "commented" }.into(),
                actor: author.clone(),
                created_at: created_at.clone(),
                text: Some(body.clone()),
            });
            if !system {
                comments.push(PullComment {
                    id,
                    kind: "note".into(),
                    author,
                    body,
                    created_at,
                    path: path.clone(),
                    line,
                });
            }
        }
        if comments.is_empty() {
            continue;
        }
        let status = field(row, "status");
        if path.is_none() && matches!(status, "" | "unknown") && comments.len() == 1 {
            result.comments.extend(comments);
        } else {
            result.threads.push(PullThread {
                id: thread.to_string(),
                resolved: matches!(status, "fixed" | "wontFix" | "closed" | "byDesign"),
                path,
                line,
                comments,
            });
        }
    }
    timeline.sort_by(|a, b| a.created_at.cmp(&b.created_at));
    Ok((result, timeline))
}

async fn read(cwd: &Path, number: u64) -> Result<(PullConversation, Vec<PullTimelineEvent>)> {
    let target = Target::resolve(cwd).await?;
    let page = target
        .get(
            cwd,
            "pullRequestThreads",
            &[format!("pullRequestId={number}")],
            &[],
        )
        .await?;
    project(array(&page, "value")?)
}
pub(in crate::source_control::forge) async fn conversation(
    cwd: &Path,
    number: u64,
) -> Result<PullConversation> {
    Ok(read(cwd, number).await?.0)
}
pub(in crate::source_control::forge) async fn timeline(
    cwd: &Path,
    number: u64,
) -> Result<Vec<PullTimelineEvent>> {
    Ok(read(cwd, number).await?.1)
}
