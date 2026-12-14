//! Pure data model and filter presets for the unified PRs & Issues secondary view.

use orbyn_native_theme::RgbaColor;
use orbyn_native_ui::OrbynThemeContext;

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
            Self::Passing => "CI Passing",
            Self::Failing => "CI Failing",
            Self::Pending => "CI Pending",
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
