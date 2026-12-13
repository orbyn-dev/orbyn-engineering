//! Engine-agnostic post-run forge link scanner (#3259).
//!
//! Scans assistant replies and tool outputs for unambiguous PR / issue URLs and records
//! unlinked, undismissed targets in `thread_link_suggestions`.

use std::collections::HashSet;

use orbyn_contracts::{AgUiEvent, LinkSuggestionKind};

use crate::app::Core;
use crate::store::Store;

/// Maximum number of unique links recorded from a single turn.
pub const MAX_LINKS_PER_TURN: usize = 20;

/// Maximum bytes buffered per turn for URL scanning.
const MAX_SCAN_BYTES: usize = 512 * 1024;

/// One unambiguous PR or issue link extracted from turn output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetectedLink {
    pub kind: LinkSuggestionKind,
    pub target_key: String,
    pub url: String,
}

/// Collects assistant text and tool results during a run's event loop.
#[derive(Default)]
pub(crate) struct LinkCollector {
    buffer: String,
    user_messages: HashSet<String>,
    last_message_id: Option<String>,
}

impl LinkCollector {
    pub(crate) fn observe(&mut self, event: &AgUiEvent) {
        match event {
            AgUiEvent::TextMessageStart { message_id, role } => {
                if role == "user" {
                    self.user_messages.insert(message_id.clone());
                }
            }
            AgUiEvent::TextMessageContent { message_id, delta } => {
                if !self.user_messages.contains(message_id) {
                    let separate = self.last_message_id.as_deref() != Some(message_id.as_str());
                    self.push_text(delta, separate);
                    self.last_message_id = Some(message_id.clone());
                }
            }
            AgUiEvent::ToolCallResult { content, .. } => {
                self.last_message_id = None;
                self.push_text(content, true);
            }
            _ => {}
        }
    }

    fn push_text(&mut self, text: &str, separate: bool) {
        if self.buffer.len() >= MAX_SCAN_BYTES || text.is_empty() {
            return;
        }
        if separate && !self.buffer.is_empty() && !self.buffer.ends_with('\n') {
            self.buffer.push('\n');
        }
        let remaining = MAX_SCAN_BYTES.saturating_sub(self.buffer.len());
        if text.len() <= remaining {
            self.buffer.push_str(text);
        } else {
            let mut end = remaining;
            while end > 0 && !text.is_char_boundary(end) {
                end -= 1;
            }
            self.buffer.push_str(&text[..end]);
        }
    }

    pub(crate) fn finish(self) -> Vec<DetectedLink> {
        extract_forge_links(&self.buffer)
    }
}

/// Extracts unambiguous forge PR and issue URLs from arbitrary text.
///
/// Recognizes:
/// - PRs:
///   - `https://<host>/<owner>/<repo>/pull/<num>` (GitHub)
///   - `https://<host>/<owner>/<repo>/pulls/<num>` (Forgejo / Gitea)
///   - `https://<host>/<group...>/<repo>/-/merge_requests/<num>` (GitLab)
///   - `https://<host>/<owner>/<repo>/pull-requests/<num>` (Bitbucket)
/// - Issues:
///   - `https://<host>/<owner>/<repo>/issues/<num>` (GitHub / Bitbucket / Forgejo)
///   - `https://<host>/<group...>/<repo>/-/issues/<num>` (GitLab)
///
/// Deduplicates per `(kind, target_key)` (case-insensitive) and caps at [`MAX_LINKS_PER_TURN`].
pub fn extract_forge_links(text: &str) -> Vec<DetectedLink> {
    let mut out = Vec::new();
    let mut seen: HashSet<(LinkSuggestionKind, String)> = HashSet::new();
    let mut rest = text;

    while let Some(idx) = rest.find("https://") {
        let candidate = &rest[idx..];
        let end = candidate
            .find(|ch: char| {
                ch.is_whitespace()
                    || matches!(
                        ch,
                        '"' | '\'' | '<' | '>' | '`' | '(' | ')' | '[' | ']' | '{' | '}'
                    )
            })
            .unwrap_or(candidate.len());
        let raw_url = &candidate[..end];
        let trimmed = raw_url.trim_end_matches(|ch: char| {
            matches!(
                ch,
                '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}' | '\''
            )
        });

        if let Some(link) = parse_forge_url(trimmed) {
            let dedup_key = (link.kind, link.target_key.to_ascii_lowercase());
            if seen.insert(dedup_key) {
                out.push(link);
                if out.len() >= MAX_LINKS_PER_TURN {
                    break;
                }
            }
        }

        let advance = idx + end.max("https://".len());
        rest = &rest[advance..];
    }

    out
}

fn parse_forge_url(raw: &str) -> Option<DetectedLink> {
    let without_scheme = raw.strip_prefix("https://")?;
    let without_fragment = without_scheme.split('#').next().unwrap_or(without_scheme);
    let without_query = without_fragment
        .split('?')
        .next()
        .unwrap_or(without_fragment);
    let trimmed = without_query.trim_end_matches('/');
    let mut parts = trimmed.split('/');
    let host = parts.next()?;
    if host.is_empty() || !host.contains('.') || host.contains('@') {
        return None;
    }
    let segments: Vec<&str> = parts.collect();
    if segments.len() < 4 || segments.iter().any(|s| s.is_empty()) {
        return None;
    }

    // Check GitLab `/-/<kind>/<num>` (supports nested groups: `group/subgroup/repo/-/issues/12`).
    if let Some(dash_idx) = segments.iter().position(|&s| s == "-")
        && dash_idx >= 2
        && segments.len() >= dash_idx + 3
    {
        let kind = match segments[dash_idx + 1] {
            "merge_requests" => LinkSuggestionKind::Pull,
            "issues" => LinkSuggestionKind::Issue,
            _ => return None,
        };
        let num = parse_positive_number(segments[dash_idx + 2])?;
        let scope = segments[..dash_idx].join("/");
        let kind_seg = segments[dash_idx + 1];
        return Some(DetectedLink {
            kind,
            target_key: format!("{scope}#{num}"),
            url: format!("https://{host}/{scope}/-/{kind_seg}/{num}"),
        });
    }

    // Standard `<owner>/<repo>/<kind>/<num>` (GitHub, Forgejo/Gitea, Bitbucket).
    let owner = segments[0];
    let repo = segments[1];
    let kind_seg = segments[2];
    let num = parse_positive_number(segments[3])?;
    let kind = match kind_seg {
        "pull" | "pulls" | "pull-requests" => LinkSuggestionKind::Pull,
        "issues" => LinkSuggestionKind::Issue,
        _ => return None,
    };
    let scope = format!("{owner}/{repo}");
    Some(DetectedLink {
        kind,
        target_key: format!("{scope}#{num}"),
        url: format!("https://{host}/{scope}/{kind_seg}/{num}"),
    })
}

fn parse_positive_number(segment: &str) -> Option<u64> {
    if segment.is_empty() || !segment.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let num: u64 = segment.parse().ok()?;
    (num > 0).then_some(num)
}

/// Records detected links via `Core`, skipping already-linked PRs/issues and already-dismissed suggestions.
#[allow(dead_code)]
pub fn record_detected_links(
    core: &Core,
    thread_id: &str,
    run_id: &str,
    detected: &[DetectedLink],
) {
    record_detected_links_in_store(&core.store, thread_id, run_id, detected);
}

/// Records detected links directly into `Store`, skipping already-linked PRs/issues
/// and preserving any previously dismissed rows.
pub(crate) fn record_detected_links_in_store(
    store: &Store,
    thread_id: &str,
    run_id: &str,
    detected: &[DetectedLink],
) {
    if detected.is_empty() {
        return;
    }
    let linked_pull_keys: HashSet<String> = store
        .thread_linked_pull_urls(thread_id)
        .unwrap_or_default()
        .into_iter()
        .flat_map(|(_num, url)| {
            extract_forge_links(&url)
                .into_iter()
                .filter(|link| link.kind == LinkSuggestionKind::Pull)
                .map(|link| link.target_key.to_ascii_lowercase())
        })
        .collect();

    let linked_issue_keys: HashSet<String> = store
        .issue_links()
        .ok()
        .and_then(|mut map| map.remove(thread_id))
        .unwrap_or_default()
        .into_iter()
        .map(|issue| format!("{}#{}", issue.scope, issue.key).to_ascii_lowercase())
        .collect();

    for link in detected {
        let lower_key = link.target_key.to_ascii_lowercase();
        let already_linked = match link.kind {
            LinkSuggestionKind::Pull => linked_pull_keys.contains(&lower_key),
            LinkSuggestionKind::Issue => linked_issue_keys.contains(&lower_key),
        };
        if already_linked {
            continue;
        }
        if let Err(error) = store.record_link_suggestion(
            thread_id,
            link.kind,
            &link.target_key,
            &link.url,
            None,
            Some(run_id),
        ) {
            tracing::debug!(%error, thread = %thread_id, "could not record link suggestion");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;
    use orbyn_contracts::{
        ConnectTracker, EngineCapabilities, EngineTier, IssueActor, IssueComment, IssueDetail,
        IssueKey, IssueState, IssueStateCategory, IssueSummary, PermissionMode, PullRequest,
        TrackerKind,
    };
    use tokio::sync::mpsc;
    use tokio_util::sync::CancellationToken;

    use super::*;
    use crate::agents::driver::{
        EngineDescriptor, EngineDriver, EngineEvent, EngineProbe, RunHandle, RunSpec,
    };
    use crate::app::CoreConfig;
    use crate::conversation::runs::{RunContext, run_context};
    use crate::credentials::{Credentials, MemoryBackend};
    use crate::issues::{IssueQuery, IssueSource, ScopeList};
    use crate::store::{Admission, NewProject, NewThread};
    use crate::testing::TempDir;
    use crate::tools::skills::SkillRoute;

    #[test]
    fn extracts_github_gitlab_bitbucket_and_forgejo_links() {
        let text = "\
            Created PR: https://github.com/acme/app/pull/123.\n\
            See also [MR](https://gitlab.com/org/sub/repo/-/merge_requests/45?tab=diffs#note_1)\n\
            Bitbucket: https://bitbucket.org/team/svc/pull-requests/78/diff\n\
            Forgejo PR: https://codeberg.org/dev/tool/pulls/9\n\
            GitHub issue: https://github.com/acme/app/issues/3259,\n\
            GitLab issue: https://gitlab.example.com/team/core/-/issues/18!\n\
            Not a link: https://github.com/acme/app/tree/main https://example.com/pull/1\n";

        let links = extract_forge_links(text);
        assert_eq!(
            links,
            vec![
                DetectedLink {
                    kind: LinkSuggestionKind::Pull,
                    target_key: "acme/app#123".into(),
                    url: "https://github.com/acme/app/pull/123".into(),
                },
                DetectedLink {
                    kind: LinkSuggestionKind::Pull,
                    target_key: "org/sub/repo#45".into(),
                    url: "https://gitlab.com/org/sub/repo/-/merge_requests/45".into(),
                },
                DetectedLink {
                    kind: LinkSuggestionKind::Pull,
                    target_key: "team/svc#78".into(),
                    url: "https://bitbucket.org/team/svc/pull-requests/78".into(),
                },
                DetectedLink {
                    kind: LinkSuggestionKind::Pull,
                    target_key: "dev/tool#9".into(),
                    url: "https://codeberg.org/dev/tool/pulls/9".into(),
                },
                DetectedLink {
                    kind: LinkSuggestionKind::Issue,
                    target_key: "acme/app#3259".into(),
                    url: "https://github.com/acme/app/issues/3259".into(),
                },
                DetectedLink {
                    kind: LinkSuggestionKind::Issue,
                    target_key: "team/core#18".into(),
                    url: "https://gitlab.example.com/team/core/-/issues/18".into(),
                },
            ]
        );
    }

    #[test]
    fn collector_joins_streaming_deltas_within_same_message_and_separates_messages() {
        let mut collector = LinkCollector::default();
        collector.observe(&AgUiEvent::TextMessageStart {
            message_id: "m1".into(),
            role: "assistant".into(),
        });
        // URL split across three consecutive streaming deltas in the same message.
        for chunk in ["Opened https://github.com/acme/", "app/pull/", "123"] {
            collector.observe(&AgUiEvent::TextMessageContent {
                message_id: "m1".into(),
                delta: chunk.into(),
            });
        }
        // A second message immediately starting with another URL must be separated by '\n'.
        collector.observe(&AgUiEvent::TextMessageStart {
            message_id: "m2".into(),
            role: "assistant".into(),
        });
        collector.observe(&AgUiEvent::TextMessageContent {
            message_id: "m2".into(),
            delta: "https://github.com/acme/app/issues/456".into(),
        });
        // Tool result after assistant text is also separated.
        collector.observe(&AgUiEvent::ToolCallResult {
            message_id: "t1".into(),
            tool_call_id: "tc1".into(),
            content: "https://gitlab.com/org/repo/-/merge_requests/7".into(),
            role: Some("tool".into()),
        });

        let links = collector.finish();
        assert_eq!(
            links,
            vec![
                DetectedLink {
                    kind: LinkSuggestionKind::Pull,
                    target_key: "acme/app#123".into(),
                    url: "https://github.com/acme/app/pull/123".into(),
                },
                DetectedLink {
                    kind: LinkSuggestionKind::Issue,
                    target_key: "acme/app#456".into(),
                    url: "https://github.com/acme/app/issues/456".into(),
                },
                DetectedLink {
                    kind: LinkSuggestionKind::Pull,
                    target_key: "org/repo#7".into(),
                    url: "https://gitlab.com/org/repo/-/merge_requests/7".into(),
                },
            ]
        );
    }

    #[test]
    fn deduplicates_and_caps_at_twenty_per_turn() {
        let mut text = String::new();
        // Repeat #1 in different forms — should count once.
        text.push_str("https://github.com/acme/app/pull/1 ");
        text.push_str("https://github.com/ACME/APP/pull/1/files ");
        for n in 2..=30 {
            text.push_str(&format!("https://github.com/acme/app/issues/{n}\n"));
        }
        let links = extract_forge_links(&text);
        assert_eq!(links.len(), MAX_LINKS_PER_TURN);
        assert_eq!(links[0].kind, LinkSuggestionKind::Pull);
        assert_eq!(links[0].target_key, "acme/app#1");
        assert_eq!(links[1].target_key, "acme/app#2");
        assert_eq!(links[19].target_key, "acme/app#20");
    }

    #[test]
    fn skips_linked_and_dismissed_suggestions() {
        let dir = TempDir::new();
        let store = Store::open(&dir.path().join("t.sqlite3"), "test").unwrap();
        let project = store
            .add_project(NewProject {
                path: "/tmp/demo",
                name: "demo",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        let thread = store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "Scan test".into(),
                engine: "claude".into(),
                model: None,
                cwd: "/tmp/demo".into(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();

        // Already linked PR #10.
        store
            .link_pull(
                &thread.id,
                &project.id,
                &PullRequest {
                    number: 10,
                    title: "Linked".into(),
                    url: "https://github.com/acme/app/pull/10".into(),
                    state: "open".into(),
                    head: "feat".into(),
                    base: "main".into(),
                    author: None,
                    draft: false,
                    updated_at: None,
                    labels: vec![],
                    review_state: None,
                    checks_state: None,
                    checks: None,
                },
            )
            .unwrap();

        let detected = extract_forge_links(
            "https://github.com/acme/app/pull/10 https://github.com/acme/app/pull/11 https://github.com/acme/app/issues/5",
        );
        record_detected_links_in_store(&store, &thread.id, "run-1", &detected);

        let suggestions = store.list_link_suggestions(&thread.id).unwrap();
        assert_eq!(suggestions.len(), 2);
        assert_eq!(suggestions[0].target_key, "acme/app#11");
        assert_eq!(suggestions[1].target_key, "acme/app#5");

        // Dismiss #11 and re-scan: must stay dismissed.
        store
            .dismiss_link_suggestion(&thread.id, LinkSuggestionKind::Pull, "acme/app#11")
            .unwrap();
        record_detected_links_in_store(&store, &thread.id, "run-2", &detected);
        let remaining = store.list_link_suggestions(&thread.id).unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].target_key, "acme/app#5");
    }

    struct StubIssueSource {
        detail: Mutex<IssueDetail>,
    }

    #[async_trait]
    impl IssueSource for StubIssueSource {
        async fn list(&self, _scope: &str, _query: &IssueQuery) -> crate::error::Result<ScopeList> {
            Ok(ScopeList {
                issues: Vec::new(),
                counts: None,
                next: None,
            })
        }

        async fn get(&self, _scope: &str, _key: &str) -> crate::error::Result<IssueDetail> {
            Ok(self.detail.lock().unwrap().clone())
        }
    }

    struct StubDriver {
        id: String,
    }

    #[async_trait]
    impl EngineDriver for StubDriver {
        fn descriptor(&self) -> EngineDescriptor {
            EngineDescriptor {
                id: self.id.clone(),
                name: self.id.clone(),
                tier: EngineTier::Terminal,
                capabilities: EngineCapabilities {
                    streaming: true,
                    approvals: true,
                    resume: true,
                    mcp: true,
                    sandbox: false,
                    managed: true,
                    skill_delivery: Vec::new(),
                    goal_control: false,
                    decline_feedback: false,
                    permission_modes: PermissionMode::ALL.to_vec(),
                },
            }
        }

        async fn probe(&self) -> EngineProbe {
            EngineProbe {
                path: Some("/bin/echo".into()),
                version: Some("1.0.0".into()),
                ..EngineProbe::default()
            }
        }

        async fn start_run(
            &self,
            _spec: RunSpec,
            _events: mpsc::Sender<EngineEvent>,
        ) -> crate::error::Result<RunHandle> {
            Ok(RunHandle {
                cancel: CancellationToken::new(),
                task: tokio::spawn(async {}),
                input: None,
                control: None,
            })
        }
    }

    /// Cross-harness acceptance test (#3259): proves that for every engine family
    /// (`claude`, `codex`, `cursor`, `opencode`, `pi`, `acp`), the shared `run_context`
    /// includes the linking guidance, post-run `link_scan` records suggestions from tool
    /// results, and `watch_issue` -> `watch_issues` enqueues a wake run on the thread.
    #[tokio::test]
    async fn cross_harness_acceptance_context_scan_and_issue_watch() {
        let engines = ["claude", "codex", "cursor", "opencode", "pi", "acp"];
        let dir = TempDir::new();
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.issues = true;
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        for extra in ["pi", "acp"] {
            core.engines.register(Arc::new(StubDriver {
                id: extra.to_owned(),
            }));
        }
        let project = core
            .store
            .add_project(NewProject {
                path: &dir.path().to_string_lossy(),
                name: "demo",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core.store.trust_project(&project.id, "test").unwrap();

        let base_detail = IssueDetail {
            summary: IssueSummary {
                tracker: TrackerKind::Gitlab,
                scope: "acme/app".into(),
                key: "3259".into(),
                display_key: "#3259".into(),
                title: "Link and monitor".into(),
                url: "https://gitlab.example.test/acme/app/-/issues/3259".into(),
                author: Some(IssueActor {
                    login: "alice".into(),
                }),
                state: IssueState {
                    category: IssueStateCategory::Open,
                    name: "Open".into(),
                    close_reason: None,
                },
                created_at: "2026-11-01T00:00:00Z".into(),
                updated_at: "2026-11-01T00:00:00Z".into(),
                closed_at: None,
                assignees: Vec::new(),
                labels: Vec::new(),
                comment_count: 0,
            },
            body: "Track PRs and issues".into(),
            comments: Vec::new(),
            activity: Vec::new(),
            linked_pull_requests: Vec::new(),
            linked_threads: Vec::new(),
            reactions: None,
            states: None,
        };
        let source = Arc::new(StubIssueSource {
            detail: Mutex::new(base_detail.clone()),
        });
        core.issues
            .set_credentials(Credentials::new(Arc::new(MemoryBackend::default()), "test"));
        core.issues.set_source(TrackerKind::Gitlab, source.clone());
        core.connect_issue_tracker(
            TrackerKind::Gitlab,
            ConnectTracker {
                host: Some("https://gitlab.example.test".into()),
                scope: Some("acme/app".into()),
                token: Some("glpat-test-token".into()),
            },
        )
        .await
        .unwrap();

        let route = SkillRoute {
            native: false,
            limited: false,
            selection: vec![],
        };
        let prompt_ctx = run_context(&RunContext {
            library: Path::new("/lib"),
            revision: "abc123",
            dirty: false,
            target_root: Path::new("/repo"),
            checkout: Path::new("/repo"),
            branch: Some("main"),
            checkout_revision: Some("def456"),
            runs_at_library: false,
            library_thread: false,
            route: &route,
            skill_tools: true,
            coauthor_attribution: true,
            files: &[],
            handoff: None,
            crew_coordinator: None,
        });
        assert!(prompt_ctx.contains("orbyn_pull_link"));
        assert!(prompt_ctx.contains("orbyn_issue_link"));
        assert!(prompt_ctx.contains("orbyn_pull_watch"));
        assert!(prompt_ctx.contains("orbyn_issue_watch"));

        let key = IssueKey {
            tracker: TrackerKind::Gitlab,
            scope: "acme/app".into(),
            key: "3259".into(),
        };

        let mut thread_ids = Vec::new();
        for (idx, engine) in engines.iter().enumerate() {
            let thread = core
                .store
                .create_thread(NewThread {
                    project_id: project.id.clone(),
                    title: format!("Harness {engine}"),
                    engine: (*engine).to_owned(),
                    model: None,
                    cwd: dir.path().to_string_lossy().into_owned(),
                    worktree: None,
                    skill_profile: None,
                    parent_thread_id: None,
                    relation: None,
                    scratch: false,
                })
                .unwrap();
            // Hold a run active so watch_issues enqueues deterministically without spawning a CLI.
            core.store
                .admit_run(Admission {
                    thread_id: &thread.id,
                    prompt: "hold",
                    actor: "test",
                })
                .unwrap();

            // Simulate post-run tool output scan for this engine family.
            let mut collector = LinkCollector::default();
            collector.observe(&AgUiEvent::ToolCallResult {
                message_id: format!("m-{idx}"),
                tool_call_id: format!("tc-{idx}"),
                content: format!(
                    "Created https://github.com/acme/app/pull/{} and https://github.com/acme/app/issues/3259",
                    100 + idx
                ),
                role: Some("tool".into()),
            });
            let detected = collector.finish();
            record_detected_links(&core, &thread.id, &format!("run-{engine}"), &detected);
            let suggestions = core.list_link_suggestions(&thread.id).unwrap();
            assert_eq!(suggestions.len(), 2, "engine {engine}");

            // Start watching issue #3259 on this engine's thread.
            core.watch_issue(&thread.id, &key).await.unwrap();
            thread_ids.push((engine, thread.id));
        }

        // Simulate a new comment arriving on issue #3259.
        let mut updated = base_detail;
        updated.summary.comment_count = 1;
        updated.comments.push(IssueComment {
            id: "c-new".into(),
            author: Some(IssueActor {
                login: "reviewer".into(),
            }),
            body: "Looks good!".into(),
            created_at: "2026-11-01T02:00:00Z".into(),
        });
        *source.detail.lock().unwrap() = updated;

        core.watch_issues().await;

        for (engine, thread_id) in thread_ids {
            let queued = core.store.list_queue(&thread_id).unwrap();
            assert_eq!(queued.len(), 1, "engine {engine} should have 1 wake queued");
            assert!(
                queued[0].prompt.contains("1 new comment(s)"),
                "engine {engine} wake prompt: {}",
                queued[0].prompt
            );
        }
    }
}
