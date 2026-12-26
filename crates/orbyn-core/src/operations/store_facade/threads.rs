//! Thread, queue, attachment, event-log and message-search store facades on `Core`.

use orbyn_contracts::{
    Attachment, Checkpoint, MessageSearch, PullRequest, QueuedMessage, Thread, ThreadEvent,
    ThreadFamily, ThreadItemRecord, ThreadMessage, ThreadUsage,
};
use tokio::sync::watch;

use crate::Core;
use crate::conversation::search::{SearchCursor, SearchPage, SearchScope};
use crate::error::Result;

impl Core {
    pub fn thread_permission_mode(&self, id: &str) -> Result<orbyn_contracts::PermissionMode> {
        self.store.thread_permission_mode(id)
    }

    pub fn thread(&self, id: &str) -> Result<Thread> {
        self.store.thread(id)
    }

    pub fn list_threads(&self, project_id: Option<&str>, archived: bool) -> Result<Vec<Thread>> {
        self.store.list_threads(project_id, archived)
    }

    pub fn project_thread_modes(
        &self,
        project: &str,
        ids: &[&str],
    ) -> Result<std::collections::BTreeMap<String, Option<orbyn_contracts::CrewThreadMode>>> {
        let mut modes = self.store.project_thread_modes(project, ids)?;
        // Do not offer a choice while a different channel mode is being saved.
        modes.retain(|id, saved| {
            self.runs
                .channel_mode(id)
                .live
                .is_none_or(|live| *saved == Some(live))
        });
        Ok(modes)
    }

    pub fn thread_family(&self, id: &str) -> Result<ThreadFamily> {
        self.store.thread_family(id)
    }

    pub fn reorder_threads(&self, ids: &[String]) -> Result<()> {
        self.store.reorder_threads(ids)
    }

    pub fn thread_items(&self, thread_id: &str, limit: u32) -> Result<Vec<ThreadItemRecord>> {
        self.store.items(thread_id, limit)
    }

    pub fn thread_item(&self, thread_id: &str, item_id: &str) -> Result<ThreadItemRecord> {
        self.store.item(thread_id, item_id)
    }

    pub fn thread_checkpoints(&self, thread_id: &str) -> Result<Vec<Checkpoint>> {
        self.store.checkpoints(thread_id)
    }

    pub fn thread_usage(&self, thread_id: &str) -> Result<Option<ThreadUsage>> {
        self.store.usage(thread_id)
    }

    pub fn preparation_retry_run(&self, thread: &str) -> Result<Option<String>> {
        self.store.preparation_retry_run(thread)
    }

    pub fn list_queue(&self, thread_id: &str) -> Result<Vec<QueuedMessage>> {
        self.store.list_queue(thread_id)
    }

    pub fn reorder_queue(
        &self,
        thread_id: &str,
        id: &str,
        before_id: Option<&str>,
        expected_ids: &[String],
    ) -> Result<Vec<QueuedMessage>> {
        crate::conversation::runs::check_person_thread(&self.store.thread(thread_id)?)?;
        self.store
            .reorder_queue(thread_id, id, before_id, expected_ids)
    }

    pub fn edit_queued(
        &self,
        id: &str,
        prompt: &str,
        expected_prompt: Option<&str>,
    ) -> Result<QueuedMessage> {
        let message = self.store.queued(id)?;
        crate::conversation::runs::check_person_thread(&self.store.thread(&message.thread_id)?)?;
        self.store.edit_queued_expected(id, prompt, expected_prompt)
    }

    pub fn remove_queued(&self, id: &str, expected_prompt_sha256: Option<&str>) -> Result<()> {
        self.store
            .remove_queued_expected_sha256(id, expected_prompt_sha256)
    }

    pub fn list_attachments(&self, thread_id: &str) -> Result<Vec<(Attachment, String)>> {
        self.store.list_attachments(thread_id)
    }

    pub fn attachment(&self, id: &str) -> Result<(Attachment, String)> {
        self.store.attachment(id)
    }

    fn check_linked_pull_repo(&self, id: &str, repo: &str) -> Result<()> {
        let t = self.store.thread(id)?;
        let row = self.store.repo(&t.project_id, repo)?;
        if repo != t.project_id && row.is_some_and(|r| !r.trusted) {
            return Err(crate::error::CoreError::RepoUntrusted(
                "Trust this repository before using it.".into(),
            ));
        }
        Ok(())
    }

    pub fn linked_pulls(&self, thread_id: &str, repo_id: &str) -> Result<Vec<PullRequest>> {
        self.check_linked_pull_repo(thread_id, repo_id)?;
        self.store.linked_pulls(thread_id, repo_id)
    }

    pub fn thread_events_after(
        &self,
        thread_id: &str,
        after: i64,
        limit: u32,
    ) -> Result<Vec<ThreadEvent>> {
        self.store.events_after(thread_id, after, limit)
    }

    pub fn thread_events_after_raw(
        &self,
        thread_id: &str,
        after: i64,
        limit: u32,
    ) -> Result<Vec<crate::RawThreadEvent>> {
        self.store.events_after_raw(thread_id, after, limit)
    }

    pub fn thread_latest_seq(&self, thread_id: &str) -> Result<i64> {
        self.store.latest_seq(thread_id)
    }

    pub fn subscribe_thread_events(&self, thread_id: &str) -> watch::Receiver<i64> {
        self.store.hub().subscribe(thread_id)
    }

    pub fn search_messages(&self, query: &str, scope: &SearchScope) -> Result<MessageSearch> {
        self.store.search_messages(query, scope)
    }

    pub fn search_messages_page(
        &self,
        query: &str,
        scope: &SearchScope,
        cursor: &mut SearchCursor,
        rows: usize,
    ) -> Result<SearchPage> {
        self.store.search_messages_page(query, scope, cursor, rows)
    }

    pub fn thread_messages(&self, thread_id: &str, limit: usize) -> Result<Vec<ThreadMessage>> {
        self.store.thread_messages(thread_id, limit)
    }
}
