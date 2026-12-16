//! Reviewed obligation overrides and language sub-guides. The live profile owns
//! discovery, so adding a skill does not require a new entry here. Skill prose is never executed; each entry declares
//! triggers, concise verifiable obligations, non-conclusions, and a token-cost hint.

use super::stack::{StackLanguage, StackMarker};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SkillTriggers {
    pub extensions: &'static [&'static str],
    pub path_patterns: &'static [&'static str],
    pub stack_markers: &'static [StackMarker],
    pub keywords: &'static [&'static str],
}

impl SkillTriggers {
    pub const EMPTY: Self = Self {
        extensions: &[],
        path_patterns: &[],
        stack_markers: &[],
        keywords: &[],
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SkillObligationSpec {
    pub skill_name: &'static str,
    pub category: &'static str,
    /// `true` when the skill may be auto-selected by deterministic routing;
    /// `false` when it requires an explicit request (`explicit_only`).
    pub auto_eligible: bool,
    pub triggers: SkillTriggers,
    pub obligations: &'static [&'static str],
    pub non_conclusions: &'static [&'static str],
    pub token_cost_hint: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LanguageGuideSpec {
    pub guide_name: &'static str,
    pub extensions: &'static [&'static str],
    pub stack_language: Option<StackLanguage>,
    pub obligation: &'static str,
    pub token_cost_hint: u32,
}

pub const LANGUAGE_GUIDES: &[LanguageGuideSpec] = &[
    LanguageGuideSpec {
        guide_name: "rust",
        extensions: &[".rs"],
        stack_language: Some(StackLanguage::Rust),
        obligation: "Avoid unwrap/expect in production paths and keep error/ownership boundaries explicit",
        token_cost_hint: 180,
    },
    LanguageGuideSpec {
        guide_name: "typescript",
        extensions: &[".ts", ".tsx", ".mts", ".cts"],
        stack_language: Some(StackLanguage::TypeScript),
        obligation: "Keep wire contracts typed with strict null/narrowing and no unsafe casts",
        token_cost_hint: 180,
    },
    LanguageGuideSpec {
        guide_name: "javascript",
        extensions: &[".js", ".jsx", ".mjs", ".cjs"],
        stack_language: Some(StackLanguage::JavaScript),
        obligation: "Validate boundary inputs and keep module lifecycle cleanup explicit",
        token_cost_hint: 160,
    },
    LanguageGuideSpec {
        guide_name: "python",
        extensions: &[".py"],
        stack_language: Some(StackLanguage::Python),
        obligation: "Use explicit types, bounded I/O, and deterministic exception handling",
        token_cost_hint: 160,
    },
    LanguageGuideSpec {
        guide_name: "go",
        extensions: &[".go"],
        stack_language: Some(StackLanguage::Go),
        obligation: "Propagate context cancellation and check every returned error",
        token_cost_hint: 160,
    },
    LanguageGuideSpec {
        guide_name: "sql",
        extensions: &[".sql"],
        stack_language: Some(StackLanguage::Sql),
        obligation: "Use parameterized queries, deterministic ordering, and transactional migrations",
        token_cost_hint: 150,
    },
    LanguageGuideSpec {
        guide_name: "shell",
        extensions: &[".sh", ".bash", ".zsh"],
        stack_language: Some(StackLanguage::Shell),
        obligation: "Quote expansions, fail on errors, and avoid platform-only assumptions",
        token_cost_hint: 140,
    },
    LanguageGuideSpec {
        guide_name: "java",
        extensions: &[".java"],
        stack_language: None,
        obligation: "Keep resource closing deterministic and avoid swallowed exceptions",
        token_cost_hint: 150,
    },
    LanguageGuideSpec {
        guide_name: "kotlin",
        extensions: &[".kt", ".kts"],
        stack_language: None,
        obligation: "Respect nullability and structured coroutine cancellation",
        token_cost_hint: 150,
    },
    LanguageGuideSpec {
        guide_name: "csharp",
        extensions: &[".cs"],
        stack_language: None,
        obligation: "Dispose managed handles and honor CancellationToken propagation",
        token_cost_hint: 150,
    },
    LanguageGuideSpec {
        guide_name: "swift",
        extensions: &[".swift"],
        stack_language: None,
        obligation: "Honor actor isolation and avoid force unwraps in production code",
        token_cost_hint: 150,
    },
    LanguageGuideSpec {
        guide_name: "c",
        extensions: &[".c", ".h"],
        stack_language: None,
        obligation: "Check buffer bounds, ownership, and error returns on every call",
        token_cost_hint: 150,
    },
    LanguageGuideSpec {
        guide_name: "cpp",
        extensions: &[".cc", ".cpp", ".cxx", ".hpp"],
        stack_language: None,
        obligation: "Use RAII ownership and validate bounds at module edges",
        token_cost_hint: 150,
    },
];

mod part1;
mod part2;
mod part3;

/// Complete deterministic obligation manifest covering all 50 catalog skills,
/// partitioned across three reviewed data modules.
pub const SKILL_MANIFEST_PARTS: [&[SkillObligationSpec]; 3] =
    [part1::SKILLS, part2::SKILLS, part3::SKILLS];

pub fn all_skills() -> impl Iterator<Item = &'static SkillObligationSpec> {
    SKILL_MANIFEST_PARTS.iter().flat_map(|part| part.iter())
}

pub fn lookup_skill(name: &str) -> Option<&'static SkillObligationSpec> {
    all_skills().find(|spec| spec.skill_name == name)
}

pub fn lookup_language_guide_by_ext(ext: &str) -> Option<&'static LanguageGuideSpec> {
    let lower = ext.to_ascii_lowercase();
    LANGUAGE_GUIDES
        .iter()
        .find(|g| g.extensions.iter().any(|e| *e == lower))
}

pub fn lookup_language_guide_by_lang(lang: StackLanguage) -> Option<&'static LanguageGuideSpec> {
    LANGUAGE_GUIDES
        .iter()
        .find(|g| g.stack_language == Some(lang))
}
