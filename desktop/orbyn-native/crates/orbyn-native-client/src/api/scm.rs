//! Explorer, files, Git status/diff/actions, pull requests, and issues endpoints.

use orbyn_contracts::{
    BranchInfo, CommitInfo, CreateIssue, ExplorerFile, ExplorerTree, ExplorerWorktrees,
    FileContent, FileDiff, FileEntry, GitAction, GitActionResult, IssueDetail, IssueList, PullList,
    PullRequest, PullRequestDetail, ResolveThreadPath, ResolvedThreadPath, TrackerRow, VcsBranch,
    VcsStatus, WriteFile,
};

use crate::api::{DiffScope, UnstagePatchRequest};
use crate::client::{ClientError, OrbyndClient};

impl OrbyndClient {
    /// `GET /api/projects/{project_id}/worktrees`
    pub async fn explorer_worktrees(
        &self,
        project_id: &str,
        thread_id: Option<&str>,
        refresh: bool,
    ) -> Result<ExplorerWorktrees, ClientError> {
        let mut url = self.endpoint_segments("/api/projects", &[project_id, "worktrees"])?;
        {
            let mut pairs = url.query_pairs_mut();
            if let Some(thread_id) = thread_id {
                pairs.append_pair("thread", thread_id);
            }
            if refresh {
                pairs.append_pair("refresh", "true");
            }
        }
        self.get_json(url).await
    }

    /// `GET /api/projects/{project_id}/worktrees/{worktree_id}/tree`
    pub async fn explorer_tree(
        &self,
        project_id: &str,
        worktree_id: &str,
        path: Option<&str>,
        filter: Option<&str>,
        refresh: bool,
        repo_id: Option<&str>,
    ) -> Result<ExplorerTree, ClientError> {
        let mut url = self.endpoint_segments(
            "/api/projects",
            &[project_id, "worktrees", worktree_id, "tree"],
        )?;
        {
            let mut pairs = url.query_pairs_mut();
            if let Some(path) = path {
                pairs.append_pair("path", path);
            }
            if let Some(filter) = filter {
                pairs.append_pair("filter", filter);
            }
            if refresh {
                pairs.append_pair("refresh", "true");
            }
            if let Some(repo_id) = repo_id {
                pairs.append_pair("repo_id", repo_id);
            }
        }
        self.get_json(url).await
    }

    /// `GET /api/projects/{project_id}/worktrees/{worktree_id}/file`
    pub async fn explorer_file(
        &self,
        project_id: &str,
        worktree_id: &str,
        path: &str,
        repo_id: Option<&str>,
    ) -> Result<ExplorerFile, ClientError> {
        let mut url = self.endpoint_segments(
            "/api/projects",
            &[project_id, "worktrees", worktree_id, "file"],
        )?;
        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("path", path);
            if let Some(repo_id) = repo_id {
                pairs.append_pair("repo_id", repo_id);
            }
        }
        self.get_json(url).await
    }

    /// `GET /api/threads/{thread_id}/files`
    pub async fn thread_files(
        &self,
        thread_id: &str,
        path: Option<&str>,
        repo_id: Option<&str>,
    ) -> Result<Vec<FileEntry>, ClientError> {
        let mut url = self.endpoint_segments("/api/threads", &[thread_id, "files"])?;
        {
            let mut pairs = url.query_pairs_mut();
            if let Some(path) = path {
                pairs.append_pair("path", path);
            }
            if let Some(repo_id) = repo_id {
                pairs.append_pair("repo_id", repo_id);
            }
        }
        self.get_json(url).await
    }

    /// `GET /api/threads/{thread_id}/files/content`
    pub async fn read_thread_file(
        &self,
        thread_id: &str,
        path: &str,
        repo_id: Option<&str>,
        full: bool,
    ) -> Result<FileContent, ClientError> {
        let mut url = self.endpoint_segments("/api/threads", &[thread_id, "files", "content"])?;
        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("path", path);
            if let Some(repo_id) = repo_id {
                pairs.append_pair("repo_id", repo_id);
            }
            if full {
                pairs.append_pair("full", "true");
            }
        }
        self.get_json(url).await
    }

    /// `PUT /api/threads/{thread_id}/files/content`
    pub async fn write_thread_file(
        &self,
        thread_id: &str,
        body: &WriteFile,
    ) -> Result<FileContent, ClientError> {
        let url = self.endpoint_segments("/api/threads", &[thread_id, "files", "content"])?;
        self.put_json(url, body).await
    }

    /// `POST /api/threads/{thread_id}/paths/resolve`
    pub async fn resolve_thread_path(
        &self,
        thread_id: &str,
        body: &ResolveThreadPath,
    ) -> Result<ResolvedThreadPath, ClientError> {
        let url = self.endpoint_segments("/api/threads", &[thread_id, "paths", "resolve"])?;
        self.post_json(url, body).await
    }

    /// `POST /api/threads/{thread_id}/vcs/refresh-status`
    pub async fn git_refresh_status(&self, thread_id: &str) -> Result<VcsStatus, ClientError> {
        let url = self.endpoint_segments("/api/threads", &[thread_id, "vcs", "refresh-status"])?;
        self.post_empty(url).await
    }

    /// `POST /api/threads/{thread_id}/vcs/refresh-branch`
    pub async fn git_refresh_branch(&self, thread_id: &str) -> Result<VcsBranch, ClientError> {
        let url = self.endpoint_segments("/api/threads", &[thread_id, "vcs", "refresh-branch"])?;
        self.post_empty(url).await
    }

    /// `GET /api/threads/{thread_id}/diff`
    pub async fn thread_diff(
        &self,
        thread_id: &str,
        scope: DiffScope,
        repo_id: Option<&str>,
    ) -> Result<Vec<FileDiff>, ClientError> {
        let mut url = self.endpoint_segments("/api/threads", &[thread_id, "diff"])?;
        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("scope", scope.as_query_value());
            match &scope {
                DiffScope::Turn { run } => {
                    pairs.append_pair("run", run);
                }
                DiffScope::Branch { base } => {
                    pairs.append_pair("base", base);
                }
                DiffScope::Commit { sha } => {
                    pairs.append_pair("sha", sha);
                }
                DiffScope::Worktree | DiffScope::Staged | DiffScope::Thread => {}
            }
            if let Some(repo_id) = repo_id {
                pairs.append_pair("repo_id", repo_id);
            }
        }
        self.get_json(url).await
    }

    /// `POST /api/threads/{thread_id}/git/action`
    pub async fn git_action(
        &self,
        thread_id: &str,
        body: &GitAction,
    ) -> Result<GitActionResult, ClientError> {
        let url = self.endpoint_segments("/api/threads", &[thread_id, "git", "action"])?;
        self.post_json(url, body).await
    }

    /// `POST /api/threads/{thread_id}/diff/unstage`
    pub async fn unstage_patch(
        &self,
        thread_id: &str,
        body: &UnstagePatchRequest,
    ) -> Result<(), ClientError> {
        let url = self.endpoint_segments("/api/threads", &[thread_id, "diff", "unstage"])?;
        self.post_json_no_content(url, body).await
    }

    /// `GET /api/threads/{thread_id}/branches`
    pub async fn list_branches(
        &self,
        thread_id: &str,
        repo_id: Option<&str>,
    ) -> Result<Vec<BranchInfo>, ClientError> {
        let mut url = self.endpoint_segments("/api/threads", &[thread_id, "branches"])?;
        if let Some(repo_id) = repo_id {
            url.query_pairs_mut().append_pair("repo_id", repo_id);
        }
        self.get_json(url).await
    }

    /// `GET /api/threads/{thread_id}/commits`
    pub async fn list_commits(
        &self,
        thread_id: &str,
        repo_id: Option<&str>,
    ) -> Result<Vec<CommitInfo>, ClientError> {
        let mut url = self.endpoint_segments("/api/threads", &[thread_id, "commits"])?;
        if let Some(repo_id) = repo_id {
            url.query_pairs_mut().append_pair("repo_id", repo_id);
        }
        self.get_json(url).await
    }

    /// `GET /api/pulls`
    pub async fn list_pulls(
        &self,
        state: Option<&str>,
        q: Option<&str>,
        refresh: bool,
    ) -> Result<PullList, ClientError> {
        let mut url = self.endpoint("/api/pulls")?;
        {
            let mut pairs = url.query_pairs_mut();
            if let Some(state) = state {
                pairs.append_pair("state", state);
            }
            if let Some(q) = q {
                pairs.append_pair("q", q);
            }
            if refresh {
                pairs.append_pair("refresh", "true");
            }
        }
        self.get_json(url).await
    }

    /// `GET /api/projects/{project_id}/pulls`
    pub async fn project_pulls(
        &self,
        project_id: &str,
        state: Option<&str>,
        q: Option<&str>,
        refresh: bool,
        repo_id: Option<&str>,
    ) -> Result<Vec<PullRequest>, ClientError> {
        let mut url = self.endpoint_segments("/api/projects", &[project_id, "pulls"])?;
        {
            let mut pairs = url.query_pairs_mut();
            if let Some(state) = state {
                pairs.append_pair("state", state);
            }
            if let Some(q) = q {
                pairs.append_pair("q", q);
            }
            if refresh {
                pairs.append_pair("refresh", "true");
            }
            if let Some(repo_id) = repo_id {
                pairs.append_pair("repo_id", repo_id);
            }
        }
        self.get_json(url).await
    }

    /// `GET /api/projects/{project_id}/pulls/{number}`
    pub async fn pull_detail(
        &self,
        project_id: &str,
        number: u64,
    ) -> Result<PullRequestDetail, ClientError> {
        let num = number.to_string();
        let url = self.endpoint_segments("/api/projects", &[project_id, "pulls", &num])?;
        self.get_json(url).await
    }

    /// `GET /api/issues`
    pub async fn list_issues(
        &self,
        tracker: Option<&str>,
        state: Option<&str>,
        q: Option<&str>,
    ) -> Result<IssueList, ClientError> {
        let mut url = self.endpoint("/api/issues")?;
        {
            let mut pairs = url.query_pairs_mut();
            if let Some(tracker) = tracker {
                pairs.append_pair("tracker", tracker);
            }
            if let Some(state) = state {
                pairs.append_pair("state", state);
            }
            if let Some(q) = q {
                pairs.append_pair("q", q);
            }
        }
        self.get_json(url).await
    }

    /// `GET /api/issues/item`
    pub async fn issue_detail(
        &self,
        tracker: &str,
        scope: &str,
        key: &str,
    ) -> Result<IssueDetail, ClientError> {
        let mut url = self.endpoint("/api/issues/item")?;
        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("tracker", tracker);
            pairs.append_pair("scope", scope);
            pairs.append_pair("key", key);
        }
        self.get_json(url).await
    }

    /// `GET /api/issues/trackers`
    pub async fn list_issue_trackers(&self) -> Result<Vec<TrackerRow>, ClientError> {
        let url = self.endpoint("/api/issues/trackers")?;
        self.get_json(url).await
    }

    /// `POST /api/issues/item/create`
    pub async fn create_issue(&self, body: &CreateIssue) -> Result<IssueDetail, ClientError> {
        let url = self.endpoint("/api/issues/item/create")?;
        self.post_json(url, body).await
    }
}
