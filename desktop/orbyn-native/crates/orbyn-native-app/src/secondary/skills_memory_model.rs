//! Data models and sample entries for the Skills & Memory secondary view.

/// Scope ownership tag for installed skills and memory files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScopeTag {
    Global,
    Project,
}

impl ScopeTag {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Global => "Global",
            Self::Project => "Project",
        }
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Project => "project",
        }
    }
}

/// Metadata for an installed Orbyn skill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillEntry {
    pub id: String,
    pub name: String,
    pub scope: ScopeTag,
    pub source: String,
    pub enabled: bool,
    pub description: String,
}

/// Metadata and content preview for a local memory document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryEntry {
    pub id: String,
    pub title: String,
    pub scope: ScopeTag,
    pub path: String,
    pub updated_ago: String,
    pub content: String,
}

/// Currently inspected item in the Skills & Memory detail pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillsMemorySelection {
    Skill(String),
    Memory(String),
}

pub(crate) fn sample_skills() -> Vec<SkillEntry> {
    vec![
        SkillEntry {
            id: "skill-ui-design".into(),
            name: "orbyn-ui-design".into(),
            scope: ScopeTag::Global,
            source: "orbyn-engineering/.agents/skills".into(),
            enabled: true,
            description: "Design, implement, and review calm native & web product UI.".into(),
        },
        SkillEntry {
            id: "skill-rust-gpui".into(),
            name: "rust-gpui".into(),
            scope: ScopeTag::Project,
            source: "desktop/orbyn-native/.skills".into(),
            enabled: true,
            description: "GPUI 0.3 layout, theme token mapping, and 120fps motion rules.".into(),
        },
        SkillEntry {
            id: "skill-tdd".into(),
            name: "tdd".into(),
            scope: ScopeTag::Global,
            source: "orbyn-engineering/.agents/skills".into(),
            enabled: false,
            description: "Black-box edge testing and regression verification discipline.".into(),
        },
    ]
}

pub(crate) fn sample_memories() -> Vec<MemoryEntry> {
    vec![
        MemoryEntry {
            id: "mem-tokens".into(),
            title: "Unified Native Design Tokens".into(),
            scope: ScopeTag::Project,
            path: "desktop/orbyn-native/tokens/native-tokens.json".into(),
            updated_ago: "12m ago".into(),
            content: "tokens/native-tokens.json drives GPUI, Web/PWA, iOS SwiftUI, and Android Compose palettes and motion springs.".into(),
        },
        MemoryEntry {
            id: "mem-prefs".into(),
            title: "Workspace Preferences".into(),
            scope: ScopeTag::Global,
            path: "~/.orbyn/memory/preferences.md".into(),
            updated_ago: "2d ago".into(),
            content: "Prefer isolated worktrees and supervised approval mode for shell commands.".into(),
        },
    ]
}
