//! Deterministic live-profile obligation routing, stack auto-detection, and tiered
//! token-cost gating for Crew planning and verification.
//!
//! Zero LLM calls. Skill prose is never executed; only reviewed obligation metadata
//! enters engine context, bounded by `TaskComplexityTier`.

mod discovery;
pub mod manifest;
pub mod stack;

pub(crate) use discovery::requested_skills;

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet, HashSet};

use orbyn_contracts::CrewBotRole;

pub use manifest::{
    LANGUAGE_GUIDES, LanguageGuideSpec, SKILL_MANIFEST_PARTS, SkillObligationSpec, SkillTriggers,
    all_skills, lookup_language_guide_by_ext, lookup_language_guide_by_lang, lookup_skill,
};
pub use stack::{RepoStackProfile, StackFramework, StackLanguage, StackMarker};

/// Tiered token-cost and skill-count budget for deterministic skill selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TaskComplexityTier {
    /// Simple question or tiny single-focus change: <= 400 tokens, 0-1 skill.
    Simple,
    /// Standard feature/fix across 1-2 layers: <= 1,500 tokens, 2-4 skills.
    Standard,
    /// Complex multi-layer, migration, security, or architectural change: <= 3,000 tokens, up to 6 skills.
    Complex,
}

impl TaskComplexityTier {
    pub const fn max_tokens(self) -> u32 {
        match self {
            Self::Simple => 400,
            Self::Standard => 1_500,
            Self::Complex => 3_000,
        }
    }

    pub const fn max_skills(self) -> usize {
        match self {
            Self::Simple => 1,
            Self::Standard => 4,
            Self::Complex => 6,
        }
    }
}

/// Input to deterministic skill-obligation selection.
pub struct SkillSelectionInput<'a> {
    pub task_text: &'a str,
    pub role: Option<CrewBotRole>,
    pub owned_paths: &'a [String],
    /// Additional paths observed in the live diff; merged with `owned_paths` so
    /// obligations re-evaluate dynamically when a task expands into new layers.
    pub diff_paths: &'a [String],
    pub stack: Option<&'a RepoStackProfile>,
    /// Skills explicitly requested by the person or caller (may unlock `explicit_only` skills).
    pub explicit_skills: &'a [String],
}

/// One selected skill obligation bounded by the active complexity tier.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectedSkillObligation {
    pub skill_name: &'static str,
    pub obligation: &'static str,
    pub token_cost_hint: u32,
    pub reason: String,
}

/// Output of deterministic skill-obligation selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillSelectionPlan {
    pub tier: TaskComplexityTier,
    pub token_budget: u32,
    pub estimated_tokens: u32,
    pub skills: Vec<SelectedSkillObligation>,
    pub language_guides: Vec<&'static str>,
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
        .filter(|word| !word.is_empty())
}

fn negated_clause(terms: &[&str]) -> bool {
    terms.iter().any(|term| {
        matches!(
            *term,
            "not" | "never" | "without" | "avoid" | "ignore" | "don" | "dont" | "no"
        )
    })
}

fn substantive_clause(terms: &[&str]) -> bool {
    terms.iter().any(|term| {
        matches!(
            *term,
            "add"
                | "adjust"
                | "apply"
                | "build"
                | "change"
                | "compare"
                | "configure"
                | "create"
                | "debug"
                | "delete"
                | "design"
                | "edit"
                | "enforce"
                | "fix"
                | "harden"
                | "implement"
                | "investigate"
                | "migrate"
                | "modify"
                | "optimize"
                | "patch"
                | "plan"
                | "preserve"
                | "refactor"
                | "remediate"
                | "remove"
                | "replace"
                | "restore"
                | "review"
                | "sanitize"
                | "save"
                | "ship"
                | "support"
                | "test"
                | "update"
                | "verify"
                | "wire"
        )
    })
}

fn normalize_path(path: &str) -> String {
    path.trim().replace('\\', "/").to_ascii_lowercase()
}

fn role_default_skill(role: CrewBotRole) -> Option<(&'static str, &'static str)> {
    match role {
        CrewBotRole::Builder => Some((
            "language-best-practices",
            "Check changed contracts and callers",
        )),
        CrewBotRole::Reviewer => Some((
            "how",
            "Trace the integrated diff for conflicting assumptions",
        )),
        CrewBotRole::Tester => Some(("tdd", "Verify acceptance on the integrated revision")),
        CrewBotRole::Architect => Some((
            "architect",
            "Compare alternatives on the same future change",
        )),
        CrewBotRole::Designer => {
            Some(("orbyn-ui-design", "Verify states against the design source"))
        }
        CrewBotRole::Researcher => Some(("orbyn-research", "Separate evidence from assumptions")),
        CrewBotRole::Custom => None,
    }
}

fn is_complex_signal(
    positive_tokens: &HashSet<String>,
    all_paths: &[String],
    candidate_count: usize,
) -> bool {
    let has_complex_keyword = positive_tokens.iter().any(|t| {
        matches!(
            t.as_str(),
            "migration"
                | "migrations"
                | "security"
                | "vulnerability"
                | "remediate"
                | "architecture"
                | "refactor"
                | "rollback"
                | "schema"
                | "cve"
                | "xss"
                | "csrf"
                | "injection"
        )
    });
    let distinct_layers = count_distinct_layers(all_paths);
    all_paths.len() >= 5 || distinct_layers >= 3 || (has_complex_keyword && candidate_count >= 2)
}

fn count_distinct_layers(paths: &[String]) -> usize {
    let mut layers = BTreeSet::new();
    for p in paths {
        if p.ends_with(".sql") || p.contains("migrations/") || p.contains("store/") {
            layers.insert("data");
        } else if p.ends_with(".tsx")
            || p.ends_with(".jsx")
            || p.ends_with(".vue")
            || p.ends_with(".css")
            || p.starts_with("web/")
        {
            layers.insert("ui");
        } else if p.starts_with(".github/workflows/") {
            layers.insert("ci");
        } else if p.ends_with(".md") || p.ends_with(".mdx") || p.contains("locales/") {
            layers.insert("content");
        } else if p.ends_with(".rs")
            || p.ends_with(".go")
            || p.ends_with(".py")
            || p.ends_with(".ts")
            || p.ends_with(".js")
        {
            layers.insert("code");
        }
    }
    layers.len()
}

struct CandidateScan {
    all_paths: Vec<String>,
    positive_tokens: HashSet<String>,
    candidates: BTreeMap<&'static str, (u32, Option<&'static str>, String)>,
    has_substantive: bool,
}

fn scan_candidates(input: &SkillSelectionInput<'_>) -> CandidateScan {
    let capped: String = input.task_text.chars().take(4096).collect();
    let lower = capped.to_ascii_lowercase();

    let mut all_paths: Vec<String> = Vec::with_capacity(
        input
            .owned_paths
            .len()
            .saturating_add(input.diff_paths.len()),
    );
    let mut seen_paths = HashSet::new();
    for raw in input.owned_paths.iter().chain(input.diff_paths.iter()) {
        let norm = normalize_path(raw);
        if !norm.is_empty() && seen_paths.insert(norm.clone()) {
            all_paths.push(norm);
        }
    }

    let mut positive_tokens = HashSet::new();
    let mut excluded_tokens = HashSet::new();
    let mut positive_text = String::new();
    let mut has_substantive = !all_paths.is_empty()
        || input.role.is_some()
        || lower.starts_with("run as a crew goal\n")
        || !input.explicit_skills.is_empty();

    for clause in lower.split(['.', '!', '?', '\n', ';']) {
        let terms: Vec<&str> = words(clause).collect();
        if terms.is_empty() {
            continue;
        }
        if negated_clause(&terms) {
            excluded_tokens.extend(terms.into_iter().map(str::to_owned));
        } else {
            if substantive_clause(&terms) {
                has_substantive = true;
            }
            positive_text.push_str(clause);
            positive_text.push(' ');
            positive_tokens.extend(terms.into_iter().map(str::to_owned));
        }
    }

    // Pure non-actionable question with no paths, no worker role, and no explicit skills -> 0 skills.
    if !has_substantive {
        return CandidateScan {
            all_paths,
            positive_tokens,
            candidates: BTreeMap::new(),
            has_substantive,
        };
    }

    let explicit_set: HashSet<String> = input
        .explicit_skills
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();

    // Candidate map: skill_name -> (priority_score, custom_obligation_override, reason)
    let mut candidates: BTreeMap<&'static str, (u32, Option<&'static str>, String)> =
        BTreeMap::new();

    let mut add_candidate = |skill: &'static str,
                             score: u32,
                             obligation_override: Option<&'static str>,
                             reason: String| {
        candidates
            .entry(skill)
            .and_modify(|(existing_score, existing_ob, existing_reason)| {
                if score > *existing_score {
                    *existing_score = score;
                    *existing_reason = reason.clone();
                }
                if existing_ob.is_none() && obligation_override.is_some() {
                    *existing_ob = obligation_override;
                }
            })
            .or_insert((score, obligation_override, reason));
    };

    // 1. Explicit skills always get highest priority when present in manifest.
    for name in &explicit_set {
        if let Some(spec) = lookup_skill(name) {
            add_candidate(
                spec.skill_name,
                1000,
                None,
                "explicitly requested".to_owned(),
            );
        }
    }

    // 2. Role default skill.
    if let Some(role) = input.role
        && let Some((skill, obligation)) = role_default_skill(role)
    {
        add_candidate(skill, 700, Some(obligation), format!("role:{role:?}"));
    }

    // 3. Evaluate all 50 manifest entries deterministically.
    for spec in all_skills() {
        if !spec.auto_eligible && !explicit_set.contains(spec.skill_name) {
            continue;
        }

        let mut score: u32 = 0;
        let mut reason = String::new();

        // Path extension match (strongest structural signal from owned/diff paths)
        for path in &all_paths {
            if spec
                .triggers
                .extensions
                .iter()
                .any(|ext| path.ends_with(ext))
            {
                score = score.max(600);
                if reason.is_empty() {
                    reason = "matched changed file extension".to_owned();
                }
            }
            if spec
                .triggers
                .path_patterns
                .iter()
                .any(|pat| path.contains(pat))
            {
                score = score.max(650);
                reason = "matched changed path pattern".to_owned();
            }
        }

        // Keyword match in positive (non-negated) clauses
        for kw in spec.triggers.keywords {
            let matched = if kw.contains(' ') {
                positive_text.contains(kw)
            } else {
                positive_tokens.contains(*kw) && !excluded_tokens.contains(*kw)
            };
            if matched {
                score = score.max(500);
                if reason.is_empty() {
                    reason = format!("matched keyword:{kw}");
                }
                break;
            }
        }

        // Stack marker boost: only activates framework-specific skills when the task
        // also touches UI/code/CI or already matched a path/keyword, so simple tasks
        // don't pull every repo framework unnecessarily.
        if let Some(stack) = input.stack {
            let stack_hit = spec
                .triggers
                .stack_markers
                .iter()
                .any(|marker| stack.has_marker(*marker));
            if stack_hit {
                if score > 0 {
                    score = score.saturating_add(80);
                } else if !all_paths.is_empty() {
                    let relevant_to_paths = match spec.skill_name {
                        "orbyn-astryx" | "orbyn-affectui" | "orbyn-scripted-motion" => {
                            all_paths.iter().any(|p| {
                                p.ends_with(".tsx") || p.ends_with(".css") || p.ends_with(".jsx")
                            })
                        }
                        "orbyn-webapp-testing" => all_paths.iter().any(|p| {
                            p.ends_with(".tsx") || p.ends_with(".jsx") || p.contains("web/")
                        }),
                        "orbyn-chrome-extensions" => all_paths
                            .iter()
                            .any(|p| p.contains("extension") || p.ends_with("manifest.json")),
                        "orbyn-mcp-builder" => all_paths.iter().any(|p| p.contains("mcp")),
                        "orbyn-ci-design" => all_paths
                            .iter()
                            .any(|p| p.starts_with(".github/workflows/")),
                        _ => false,
                    };
                    if relevant_to_paths {
                        score = 450;
                        reason = "matched repo stack + changed paths".to_owned();
                    }
                }
            }
        }

        if score > 0 {
            add_candidate(spec.skill_name, score, None, reason);
        }
    }

    CandidateScan {
        all_paths,
        positive_tokens,
        candidates,
        has_substantive,
    }
}

/// Matches every reviewed manifest skill (all 50) against the task and changed paths,
/// returning each matched skill's reviewed obligation. Unlike `select_skill_obligations`
/// this returns the complete matching set for guidance inventories and check lists.
pub fn manifest_obligations(
    input: &SkillSelectionInput<'_>,
) -> BTreeMap<&'static str, &'static str> {
    let scan = scan_candidates(input);
    if !scan.has_substantive {
        return BTreeMap::new();
    }
    scan.candidates
        .into_iter()
        .filter_map(|(name, (_score, obligation_override, _reason))| {
            let spec = lookup_skill(name)?;
            let obligation = obligation_override
                .or_else(|| spec.obligations.first().copied())
                .unwrap_or("Verify skill obligations on the changed scope");
            Some((spec.skill_name, obligation))
        })
        .collect()
}

/// Deterministically classifies task complexity and selects bounded skill obligations.
pub fn select_skill_obligations(input: &SkillSelectionInput<'_>) -> SkillSelectionPlan {
    let scan = scan_candidates(input);
    if !scan.has_substantive {
        return SkillSelectionPlan {
            tier: TaskComplexityTier::Simple,
            token_budget: TaskComplexityTier::Simple.max_tokens(),
            estimated_tokens: 0,
            skills: Vec::new(),
            language_guides: Vec::new(),
        };
    }
    let all_paths = scan.all_paths;
    let positive_tokens = scan.positive_tokens;
    let candidates = scan.candidates;

    // Determine complexity tier
    let tier = if candidates.is_empty() {
        TaskComplexityTier::Simple
    } else if is_complex_signal(&positive_tokens, &all_paths, candidates.len()) {
        TaskComplexityTier::Complex
    } else if candidates.len() <= 1 && all_paths.len() <= 1 && input.role.is_none() {
        TaskComplexityTier::Simple
    } else {
        TaskComplexityTier::Standard
    };

    let token_budget = tier.max_tokens();
    let max_skills = tier.max_skills();

    // Sort candidates deterministically: highest score first, then skill_name ascending.
    let mut ranked: Vec<(&'static str, u32, Option<&'static str>, String)> = candidates
        .into_iter()
        .map(|(name, (score, ob, reason))| (name, score, ob, reason))
        .collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));

    let mut selected = Vec::new();
    let mut estimated_tokens: u32 = 0;

    for (name, _score, obligation_override, reason) in ranked {
        if selected.len() >= max_skills {
            break;
        }
        let Some(spec) = lookup_skill(name) else {
            continue;
        };
        if estimated_tokens.saturating_add(spec.token_cost_hint) > token_budget {
            continue;
        }
        let obligation = obligation_override
            .or_else(|| spec.obligations.first().copied())
            .unwrap_or("Verify skill obligations on the changed scope");
        estimated_tokens = estimated_tokens.saturating_add(spec.token_cost_hint);
        selected.push(SelectedSkillObligation {
            skill_name: spec.skill_name,
            obligation,
            token_cost_hint: spec.token_cost_hint,
            reason,
        });
    }

    // Select applicable language sub-guides when `language-best-practices` is active.
    let mut language_guides = Vec::new();
    if selected
        .iter()
        .any(|s| s.skill_name == "language-best-practices")
    {
        let mut guides = BTreeSet::new();
        for path in &all_paths {
            if let Some(dot) = path.rfind('.')
                && let Some(guide) = lookup_language_guide_by_ext(&path[dot..])
            {
                guides.insert(guide.guide_name);
            }
        }
        if guides.is_empty()
            && let Some(stack) = input.stack
        {
            for &lang in &stack.languages {
                if let Some(guide) = lookup_language_guide_by_lang(lang) {
                    guides.insert(guide.guide_name);
                }
            }
        }
        language_guides.extend(guides);
    }

    SkillSelectionPlan {
        tier,
        token_budget,
        estimated_tokens,
        skills: selected,
        language_guides,
    }
}

/// Resolves the effective skill profile for a delegated Crew worker: prefers the bot's
/// configured non-empty profile, falling back to the parent thread's profile.
pub(crate) fn effective_skill_profile(
    bot_profile: Option<&str>,
    parent_profile: Option<&str>,
) -> Option<String> {
    bot_profile
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| parent_profile.map(str::to_owned))
}

/// Validates and trims an optional per-bot `skill_profile` against the store.
pub(crate) fn validate_bot_skill_profile(
    store: &crate::store::Store,
    skill_profile: &mut Option<String>,
    bot_id: &str,
) -> crate::error::Result<()> {
    let Some(raw) = skill_profile.as_deref() else {
        return Ok(());
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(crate::error::CoreError::Invalid(format!(
            "bot '{bot_id}' skill_profile must not be empty"
        )));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(crate::error::CoreError::Invalid(format!(
            "bot '{bot_id}' skill_profile contains unsupported control characters"
        )));
    }
    if trimmed != crate::tools::skills::DEFAULT_PROFILE && store.profile(trimmed)?.is_none() {
        return Err(crate::error::CoreError::Invalid(format!(
            "bot '{bot_id}' references unknown skill_profile '{trimmed}'"
        )));
    }
    *skill_profile = Some(trimmed.to_owned());
    Ok(())
}
