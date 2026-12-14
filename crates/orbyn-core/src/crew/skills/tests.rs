use std::collections::BTreeSet;
use std::fs;

use orbyn_contracts::CrewBotRole;

use super::{
    LANGUAGE_GUIDES, RepoStackProfile, SKILL_MANIFEST, SkillSelectionInput, StackFramework,
    StackLanguage, TaskComplexityTier, lookup_skill, select_skill_obligations,
};
use crate::testing::TempDir;

const PINNED_CATALOG_SKILLS: [&str; 50] = [
    "architect",
    "arena",
    "automate-me",
    "figure-it-out",
    "how",
    "interrogate",
    "language-best-practices",
    "rust-migration",
    "motion-match",
    "orbyn-ai-application",
    "orbyn-backend-design",
    "orbyn-ci-design",
    "orbyn-content-design",
    "orbyn-data-migration",
    "orbyn-plan",
    "orbyn-research",
    "orbyn-security-audit",
    "orbyn-security-remediation",
    "orbyn-setup",
    "orbyn-skill-creator",
    "orbyn-stack-selection",
    "orbyn-ui-design",
    "orbyn-upstream-review",
    "orbyn-workflow",
    "orbyn-worktree",
    "product-illustration",
    "rea-analysis-optimization",
    "rea-changelog-update",
    "rea-ci-tests-audit",
    "rea-tool-design",
    "reflect",
    "reverse-engineer-anything",
    "show-me-your-work",
    "social-content",
    "social-preview",
    "stack-diagram",
    "tdd",
    "technical-illustration",
    "unslop",
    "why",
    "orbyn-documents",
    "orbyn-webapp-testing",
    "orbyn-mcp-builder",
    "orbyn-astryx",
    "orbyn-modern-web",
    "orbyn-chrome-extensions",
    "orbyn-affectui",
    "orbyn-seo",
    "orbyn-scripted-motion",
    "orbyn-opengrep",
];

#[test]
fn manifest_covers_all_50_catalog_skills_and_language_guides() {
    assert_eq!(SKILL_MANIFEST.len(), 50);
    let manifest_names: BTreeSet<&str> = SKILL_MANIFEST.iter().map(|s| s.skill_name).collect();
    let pinned_names: BTreeSet<&str> = PINNED_CATALOG_SKILLS.into_iter().collect();
    assert_eq!(manifest_names, pinned_names);

    for spec in SKILL_MANIFEST {
        assert!(!spec.category.is_empty(), "{}", spec.skill_name);
        assert!(!spec.obligations.is_empty(), "{}", spec.skill_name);
        assert!(!spec.non_conclusions.is_empty(), "{}", spec.skill_name);
        assert!(spec.token_cost_hint > 0, "{}", spec.skill_name);
    }

    // Specialist/audit skills must remain explicit-only.
    for explicit in [
        "orbyn-security-audit",
        "rea-analysis-optimization",
        "rea-changelog-update",
        "rea-ci-tests-audit",
        "rea-tool-design",
        "reverse-engineer-anything",
        "social-content",
        "social-preview",
    ] {
        let spec = lookup_skill(explicit).unwrap();
        assert!(!spec.auto_eligible, "{explicit} must be explicit-only");
    }

    // Core language guides exist.
    let guides: BTreeSet<&str> = LANGUAGE_GUIDES.iter().map(|g| g.guide_name).collect();
    for expected in [
        "rust",
        "typescript",
        "javascript",
        "python",
        "go",
        "sql",
        "shell",
    ] {
        assert!(guides.contains(expected), "missing guide {expected}");
    }
}

#[test]
fn stack_detection_identifies_rust_react_astryx_playwright_ci_and_designs() {
    let dir = TempDir::new();
    let root = dir.path();

    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\n[dependencies]\nrusqlite = \"0.31\"\n",
    )
    .unwrap();
    fs::create_dir_all(root.join("web")).unwrap();
    fs::write(
        root.join("web/package.json"),
        r#"{
            "dependencies": {
                "react": "^19.0.0",
                "@astryxdesign/components": "^1.0.0",
                "@affectui/core": "^0.1.0",
                "gsap": "^3.12.0",
                "@modelcontextprotocol/sdk": "^1.0.0",
                "@ai-sdk/openai": "^1.0.0"
            },
            "devDependencies": {
                "typescript": "^5.7.0",
                "@playwright/test": "^1.50.0",
                "@tauri-apps/api": "^2.0.0"
            }
        }"#,
    )
    .unwrap();
    fs::create_dir_all(root.join(".github/workflows")).unwrap();
    fs::write(root.join(".github/workflows/ci.yml"), "name: CI\n").unwrap();
    fs::create_dir_all(root.join("orbyn-designs")).unwrap();
    fs::create_dir_all(root.join("scripts")).unwrap();
    fs::write(root.join("scripts/check.sh"), "#!/usr/bin/env sh\n").unwrap();

    let stack = RepoStackProfile::detect(root);
    assert!(stack.languages.contains(&StackLanguage::Rust));
    assert!(stack.languages.contains(&StackLanguage::TypeScript));
    assert!(stack.languages.contains(&StackLanguage::JavaScript));
    assert!(stack.languages.contains(&StackLanguage::Sql));
    assert!(stack.languages.contains(&StackLanguage::Shell));

    assert!(stack.frameworks.contains(&StackFramework::React));
    assert!(stack.frameworks.contains(&StackFramework::Tauri));
    assert!(stack.frameworks.contains(&StackFramework::Astryx));
    assert!(stack.frameworks.contains(&StackFramework::AffectUi));
    assert!(stack.frameworks.contains(&StackFramework::Gsap));
    assert!(stack.frameworks.contains(&StackFramework::Playwright));
    assert!(stack.frameworks.contains(&StackFramework::McpSdk));
    assert!(stack.frameworks.contains(&StackFramework::AiSdk));

    assert!(stack.has_ci_workflows);
    assert!(stack.has_orbyn_designs);

    // Cached call returns identical deterministic profile, and invalidates when manifests change.
    assert_eq!(RepoStackProfile::detect_cached(root), stack);
    assert!(!stack.languages.contains(&StackLanguage::Go));
    fs::write(root.join("go.mod"), "module example.com/demo\n\ngo 1.23\n").unwrap();
    let refreshed = RepoStackProfile::detect_cached(root);
    assert!(refreshed.languages.contains(&StackLanguage::Go));
}

#[test]
fn tiered_token_budget_gating_and_dynamic_diff_expansion() {
    // 1. Simple non-actionable question -> 0 skills.
    let simple_q = select_skill_obligations(&SkillSelectionInput {
        task_text: "What is an API?",
        role: None,
        owned_paths: &[],
        diff_paths: &[],
        stack: None,
        explicit_skills: &[],
    });
    assert_eq!(simple_q.tier, TaskComplexityTier::Simple);
    assert!(simple_q.skills.is_empty());
    assert_eq!(simple_q.estimated_tokens, 0);

    // 2. Standard UI + API task -> bounded <= 1,500 tokens and <= 4 skills.
    let standard = select_skill_obligations(&SkillSelectionInput {
        task_text: "Implement a new backend API and frontend settings dialog",
        role: Some(CrewBotRole::Builder),
        owned_paths: &[
            "crates/orbynd/src/routes/settings.rs".into(),
            "web/src/Settings.tsx".into(),
        ],
        diff_paths: &[],
        stack: None,
        explicit_skills: &[],
    });
    assert_eq!(standard.tier, TaskComplexityTier::Standard);
    assert!(!standard.skills.is_empty());
    assert!(standard.skills.len() <= TaskComplexityTier::Standard.max_skills());
    assert!(standard.estimated_tokens <= TaskComplexityTier::Standard.max_tokens());
    assert!(standard.language_guides.contains(&"rust"));
    assert!(standard.language_guides.contains(&"typescript"));

    // 3. Complex migration + security + multi-layer -> Complex tier <= 3,000 tokens / 6 skills.
    let complex = select_skill_obligations(&SkillSelectionInput {
        task_text: "Refactor authentication architecture, remediate XSS vulnerability, add SQL migration and UI tests",
        role: Some(CrewBotRole::Builder),
        owned_paths: &[
            "crates/orbyn-core/src/store/migrations/123.sql".into(),
            "crates/orbyn-core/src/governance/auth.rs".into(),
            "web/src/AuthModal.tsx".into(),
            ".github/workflows/ci.yml".into(),
            "docs/architecture.md".into(),
        ],
        diff_paths: &[],
        stack: None,
        explicit_skills: &[],
    });
    assert_eq!(complex.tier, TaskComplexityTier::Complex);
    assert!(complex.skills.len() <= TaskComplexityTier::Complex.max_skills());
    assert!(complex.estimated_tokens <= TaskComplexityTier::Complex.max_tokens());
    let names: Vec<&str> = complex.skills.iter().map(|s| s.skill_name).collect();
    assert!(names.contains(&"orbyn-data-migration"), "{names:?}");
    assert!(names.contains(&"orbyn-security-remediation"), "{names:?}");
    // Explicit-only audit skill is never auto-selected.
    assert!(!names.contains(&"orbyn-security-audit"), "{names:?}");

    // 4. Dynamic expansion: `.tsx` task expanding to `.sql` in diff_paths brings in `orbyn-data-migration`.
    let before = select_skill_obligations(&SkillSelectionInput {
        task_text: "Update settings toggle",
        role: Some(CrewBotRole::Builder),
        owned_paths: &["web/src/SettingsToggle.tsx".into()],
        diff_paths: &[],
        stack: None,
        explicit_skills: &[],
    });
    assert!(
        !before
            .skills
            .iter()
            .any(|s| s.skill_name == "orbyn-data-migration")
    );
    let after = select_skill_obligations(&SkillSelectionInput {
        task_text: "Update settings toggle",
        role: Some(CrewBotRole::Builder),
        owned_paths: &["web/src/SettingsToggle.tsx".into()],
        diff_paths: &["crates/orbyn-core/src/store/migrations/124_toggle.sql".into()],
        stack: None,
        explicit_skills: &[],
    });
    assert!(
        after
            .skills
            .iter()
            .any(|s| s.skill_name == "orbyn-data-migration")
    );
}
