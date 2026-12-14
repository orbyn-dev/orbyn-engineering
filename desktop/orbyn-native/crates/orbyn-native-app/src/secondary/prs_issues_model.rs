//! Pure data model and filter presets for the unified PRs & Issues secondary view.

use orbyn_native_theme::RgbaColor;
use orbyn_native_ui::{OrbynThemeContext, StatusTone};

/// Distinguishes pull requests from repository issues.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ItemKind {
    PullRequest,
    Issue,
}

impl ItemKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::PullRequest => "PR",
            Self::Issue => "Issue",
        }
    }

    pub const fn icon_name(self) -> &'static str {
        match self {
            Self::PullRequest => "git-pull-request",
            Self::Issue => "circle-dot",
        }
    }
}

/// Lifecycle state for a PR or Issue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ItemStatus {
    Open,
    Draft,
    Merged,
    Closed,
}

impl ItemStatus {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Draft => "Draft",
            Self::Merged => "Merged",
            Self::Closed => "Closed",
        }
    }

    pub const fn is_open(self) -> bool {
        matches!(self, Self::Open | Self::Draft)
    }

    pub const fn status_tone(self) -> StatusTone {
        match self {
            Self::Open => StatusTone::Done,
            Self::Draft => StatusTone::Idle,
            Self::Merged => StatusTone::Preview,
            Self::Closed => StatusTone::Failed,
        }
    }

    pub fn colors(self, theme: &OrbynThemeContext) -> (RgbaColor, RgbaColor, RgbaColor) {
        let s = theme.tokens.colors.semantic;
        let c = theme.tokens.colors;
        match self {
            Self::Open => (s.green, s.green_bg, s.green_border),
            Self::Draft => (c.text.t2, c.surfaces.raise, c.borders.line2),
            Self::Merged => (s.purple, s.purple_bg, s.purple),
            Self::Closed => (s.red, s.red_bg, s.red_border),
        }
    }
}

/// Aggregate CI check outcome for a pull request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CiStatus {
    Passing,
    Failing,
    Pending,
}

impl CiStatus {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Passing => "Passing",
            Self::Failing => "Failing",
            Self::Pending => "Pending",
        }
    }

    pub const fn status_tone(self) -> StatusTone {
        match self {
            Self::Passing => StatusTone::Done,
            Self::Failing => StatusTone::Failed,
            Self::Pending => StatusTone::Waiting,
        }
    }

    pub const fn icon_name(self) -> &'static str {
        match self {
            Self::Passing => "check",
            Self::Failing => "x",
            Self::Pending => "activity",
        }
    }

    pub fn colors(self, theme: &OrbynThemeContext) -> (RgbaColor, RgbaColor, RgbaColor) {
        let s = theme.tokens.colors.semantic;
        match self {
            Self::Passing => (s.green, s.green_bg, s.green_border),
            Self::Failing => (s.red, s.red_bg, s.red_border),
            Self::Pending => (s.amber, s.amber_bg, s.amber_border),
        }
    }
}

/// Center detail pane tab for `PrsIssuesView`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PrDetailTab {
    #[default]
    Summary,
    Changes,
}

impl PrDetailTab {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Summary => "summary",
            Self::Changes => "changes",
        }
    }
}

/// Model representing a single PR or Issue entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrIssueItem {
    pub id: String,
    pub number: u32,
    pub kind: ItemKind,
    pub title: String,
    pub repo: String,
    pub branch: Option<String>,
    pub author: String,
    pub status: ItemStatus,
    pub ci: Option<CiStatus>,
    pub updated_ago: String,
    pub summary: String,
    pub thread_id: Option<String>,
}

impl PrIssueItem {
    /// Deterministic `(additions, deletions)` diff stats for pull requests.
    pub fn diff_stats(&self) -> Option<(u32, u32)> {
        if self.kind != ItemKind::PullRequest {
            return None;
        }
        match self.number {
            3402 => Some((184, 42)),
            3388 => Some((96, 19)),
            n => Some((48 + (n % 90), 12 + (n % 25))),
        }
    }

    /// Representative CI check breakdown derived from `self.ci`.
    pub fn ci_checks(&self) -> Vec<(&'static str, CiStatus)> {
        let Some(ci) = self.ci else {
            return Vec::new();
        };
        match ci {
            CiStatus::Passing => vec![
                ("cargo fmt & clippy", CiStatus::Passing),
                ("workspace unit tests", CiStatus::Passing),
                ("visual snapshots", CiStatus::Passing),
            ],
            CiStatus::Failing => vec![
                ("cargo fmt & clippy", CiStatus::Passing),
                ("workspace unit tests", CiStatus::Failing),
                ("visual snapshots", CiStatus::Pending),
            ],
            CiStatus::Pending => vec![
                ("cargo fmt & clippy", CiStatus::Passing),
                ("workspace unit tests", CiStatus::Pending),
            ],
        }
    }

    /// Semantic label pills displayed in the right Checks & Labels rail.
    pub fn labels(&self) -> Vec<&'static str> {
        match self.kind {
            ItemKind::PullRequest => vec!["gpui", "native-ui", "a11y"],
            ItemKind::Issue => vec!["workbench", "perf-120fps"],
        }
    }

    /// File-level diff summary rows rendered in the `Changes` detail tab.
    pub fn changed_files(&self) -> Vec<(&'static str, u32, u32)> {
        if self.kind != ItemKind::PullRequest {
            return Vec::new();
        }
        vec![
            ("crates/orbyn-native-theme/src/tokens.rs", 92, 18),
            (
                "crates/orbyn-native-ui/src/components/status_pill.rs",
                54,
                14,
            ),
            ("crates/orbyn-native-app/src/secondary/settings.rs", 38, 10),
        ]
    }
}

/// Filter presets for the unified PRs & Issues list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PrsIssuesFilter {
    #[default]
    All,
    Prs,
    Issues,
    Open,
    ClosedOrMerged,
}

impl PrsIssuesFilter {
    pub const ALL: [Self; 5] = [
        Self::All,
        Self::Prs,
        Self::Issues,
        Self::Open,
        Self::ClosedOrMerged,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Prs => "PRs",
            Self::Issues => "Issues",
            Self::Open => "Open",
            Self::ClosedOrMerged => "Merged/Closed",
        }
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Prs => "prs",
            Self::Issues => "issues",
            Self::Open => "open",
            Self::ClosedOrMerged => "closed-merged",
        }
    }

    pub fn matches(self, item: &PrIssueItem) -> bool {
        match self {
            Self::All => true,
            Self::Prs => item.kind == ItemKind::PullRequest,
            Self::Issues => item.kind == ItemKind::Issue,
            Self::Open => item.status.is_open(),
            Self::ClosedOrMerged => !item.status.is_open(),
        }
    }
}
