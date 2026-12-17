use super::*;

mod lease;
mod lifecycle;
mod queue_edit;
mod recovery_and_persistence;

pub fn item(
    task_id: &str,
    thread_id: &str,
    project_id: &str,
    bot_id: &str,
    is_writer: bool,
    owned_paths: Vec<&str>,
    worktree_path: Option<&str>,
) -> BotQueueItem {
    BotQueueItem {
        task_id: task_id.to_owned(),
        thread_id: thread_id.to_owned(),
        project_id: project_id.to_owned(),
        bot_id: bot_id.to_owned(),
        prompt: format!("do {task_id}"),
        cursor: 1,
        owned_paths: owned_paths.into_iter().map(str::to_owned).collect(),
        worktree_path: worktree_path.map(str::to_owned),
        is_writer,
        depth: 0,
        origin: orbyn_contracts::DelegationOrigin::Human,
        batch_run_id: None,
        provider: None,
        model: None,
        effort: None,
        enqueued_at: "2026-12-08T00:00:00Z".to_owned(),
    }
}
