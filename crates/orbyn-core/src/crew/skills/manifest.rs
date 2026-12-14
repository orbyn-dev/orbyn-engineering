//! Reviewed, non-executable, deterministic obligation manifest covering all 50 catalog
//! skills plus language sub-guides. Skill prose is never executed; each entry declares
//! triggers, concise verifiable obligations, non-conclusions, and a token-cost hint.

use super::stack::{StackFramework, StackLanguage, StackMarker};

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

/// Complete deterministic obligation manifest covering all 50 catalog skills.
pub const SKILL_MANIFEST: &[SkillObligationSpec] = &[
    // 1
    SkillObligationSpec {
        skill_name: "architect",
        category: "Engineering practice",
        auto_eligible: true,
        triggers: SkillTriggers {
            extensions: &[],
            path_patterns: &["docs/architecture", "crates/orbyn-contracts"],
            stack_markers: &[],
            keywords: &[
                "architecture",
                "statechart",
                "lifecycle",
                "boundary",
                "ownership",
                "refactor",
                "module",
            ],
        },
        obligations: &[
            "Define ownership, state transitions, and module boundaries before coding",
            "Compare candidate designs under the same future change",
        ],
        non_conclusions: &["Architecture review does not replace runtime verification"],
        token_cost_hint: 420,
    },
    // 2
    SkillObligationSpec {
        skill_name: "arena",
        category: "Engineering practice",
        auto_eligible: false,
        triggers: SkillTriggers {
            extensions: &[],
            path_patterns: &[],
            stack_markers: &[],
            keywords: &["arena", "competing", "bakeoff"],
        },
        obligations: &["Compare competing designs against the same acceptance criteria"],
        non_conclusions: &["Comparison sketches do not prove production readiness"],
        token_cost_hint: 360,
    },
    // 3
    SkillObligationSpec {
        skill_name: "automate-me",
        category: "Workflow and planning",
        auto_eligible: false,
        triggers: SkillTriggers {
            extensions: &[],
            path_patterns: &[],
            stack_markers: &[],
            keywords: &["automate-me", "working preference"],
        },
        obligations: &["Capture only explicitly requested recurring preferences as a local skill"],
        non_conclusions: &["Does not alter shared repository skills"],
        token_cost_hint: 280,
    },
    // 4
    SkillObligationSpec {
        skill_name: "figure-it-out",
        category: "Workflow and planning",
        auto_eligible: false,
        triggers: SkillTriggers {
            extensions: &[],
            path_patterns: &[],
            stack_markers: &[],
            keywords: &["figure-it-out", "large migration", "cross-cutting"],
        },
        obligations: &["Track every migration unit to a measurable end state"],
        non_conclusions: &["Unit tracking does not bypass independent verification"],
        token_cost_hint: 340,
    },
    // 5
    SkillObligationSpec {
        skill_name: "how",
        category: "Engineering practice",
        auto_eligible: true,
        triggers: SkillTriggers {
            extensions: &[],
            path_patterns: &[],
            stack_markers: &[],
            keywords: &[
                "debug",
                "trace",
                "reproduce",
                "root cause",
                "investigate",
                "bug",
            ],
        },
        obligations: &[
            "Trace the actual source behavior and reproduce the failure before changing code",
            "Verify data flow and dependency impact across build and runtime boundaries",
        ],
        non_conclusions: &["Tracing one path does not prove other callers are unaffected"],
        token_cost_hint: 320,
    },
    // 6
    SkillObligationSpec {
        skill_name: "interrogate",
        category: "Engineering practice",
        auto_eligible: true,
        triggers: SkillTriggers {
            extensions: &[],
            path_patterns: &[],
            stack_markers: &[],
            keywords: &[
                "review",
                "interrogate",
                "adversarial",
                "audit diff",
                "pr review",
            ],
        },
        obligations: &["Challenge correctness, ownership, and evidence gaps file by file"],
        non_conclusions: &["Review findings require code or test proof before approval"],
        token_cost_hint: 340,
    },
    // 7
    SkillObligationSpec {
        skill_name: "language-best-practices",
        category: "Engineering practice",
        auto_eligible: true,
        triggers: SkillTriggers {
            extensions: &[
                ".rs", ".ts", ".tsx", ".js", ".jsx", ".py", ".go", ".sql", ".sh", ".java", ".kt",
                ".cs", ".swift", ".c", ".cpp",
            ],
            path_patterns: &["src/", "crates/", "web/src/"],
            stack_markers: &[
                StackMarker::Language(StackLanguage::Rust),
                StackMarker::Language(StackLanguage::TypeScript),
                StackMarker::Language(StackLanguage::JavaScript),
                StackMarker::Language(StackLanguage::Python),
                StackMarker::Language(StackLanguage::Go),
            ],
            keywords: &["contract", "types", "schema", "error handling", "ownership"],
        },
        obligations: &[
            "Check changed contracts, error paths, and callers against language runtime rules",
        ],
        non_conclusions: &["Type checks alone do not prove behavioral correctness"],
        token_cost_hint: 300,
    },
    // 8
    SkillObligationSpec {
        skill_name: "rust-migration",
        category: "Engineering practice",
        auto_eligible: false,
        triggers: SkillTriggers {
            extensions: &[],
            path_patterns: &[],
            stack_markers: &[],
            keywords: &["rust-migration", "port to rust", "rewrite in rust"],
        },
        obligations: &["Record a parity baseline before porting slices and measure after"],
        non_conclusions: &["Compilation in Rust does not prove behavioral parity"],
        token_cost_hint: 420,
    },
    // 9
    SkillObligationSpec {
        skill_name: "motion-match",
        category: "Product design",
        auto_eligible: false,
        triggers: SkillTriggers {
            extensions: &[],
            path_patterns: &[],
            stack_markers: &[],
            keywords: &["motion-match", "match motion", "clone animation"],
        },
        obligations: &["Measure timing and easing against the reference before declaring a match"],
        non_conclusions: &["Visual similarity at one frame does not prove curve parity"],
        token_cost_hint: 360,
    },
    // 10
    SkillObligationSpec {
        skill_name: "orbyn-ai-application",
        category: "Fullstack contracts and delivery",
        auto_eligible: true,
        triggers: SkillTriggers {
            extensions: &[],
            path_patterns: &["agents/", "prompts/", "evals/"],
            stack_markers: &[StackMarker::Framework(StackFramework::AiSdk)],
            keywords: &[
                "llm",
                "prompt",
                "rag",
                "retrieval",
                "structured output",
                "tool workflow",
                "eval",
            ],
        },
        obligations: &[
            "Ground model outputs with explicit schemas, tool boundaries, and bounded cost",
        ],
        non_conclusions: &["Prompt edits do not guarantee deterministic output without evals"],
        token_cost_hint: 420,
    },
    // 11
    SkillObligationSpec {
        skill_name: "orbyn-backend-design",
        category: "Fullstack contracts and delivery",
        auto_eligible: true,
        triggers: SkillTriggers {
            extensions: &[],
            path_patterns: &["routes/", "api/", "store/", "server/", "backend/"],
            stack_markers: &[],
            keywords: &[
                "api",
                "backend",
                "database",
                "endpoint",
                "route",
                "concurrency",
                "authorization",
                "idempotent",
                "persistence",
            ],
        },
        obligations: &[
            "Check API contracts, authorization, persistence, and errors at both boundaries",
        ],
        non_conclusions: &["Handler unit tests do not replace end-to-end persistence checks"],
        token_cost_hint: 380,
    },
    // 12
    SkillObligationSpec {
        skill_name: "orbyn-ci-design",
        category: "Fullstack contracts and delivery",
        auto_eligible: true,
        triggers: SkillTriggers {
            extensions: &[".yml", ".yaml"],
            path_patterns: &[".github/workflows/", "scripts/check", "ci/"],
            stack_markers: &[StackMarker::CiWorkflows],
            keywords: &[
                "ci",
                "workflow",
                "pipeline",
                "release",
                "rollout",
                "github actions",
            ],
        },
        obligations: &[
            "Keep affected CI checks deterministic and separate artifact readiness from deploy health",
        ],
        non_conclusions: &["Green CI on one OS does not prove cross-platform matrix parity"],
        token_cost_hint: 340,
    },
    // 13
    SkillObligationSpec {
        skill_name: "orbyn-content-design",
        category: "Product design",
        auto_eligible: true,
        triggers: SkillTriggers {
            extensions: &[".md", ".mdx"],
            path_patterns: &["locales/", "i18n/", "copy/"],
            stack_markers: &[],
            keywords: &[
                "microcopy",
                "error message",
                "empty state",
                "localization",
                "i18n",
                "wording",
            ],
        },
        obligations: &["Keep interface labels, status, and errors concise and action-oriented"],
        non_conclusions: &["Copy review does not validate underlying state transitions"],
        token_cost_hint: 260,
    },
    // 14
    SkillObligationSpec {
        skill_name: "orbyn-data-migration",
        category: "Fullstack contracts and delivery",
        auto_eligible: true,
        triggers: SkillTriggers {
            extensions: &[".sql"],
            path_patterns: &["migrations/", "store/", "persistence/", "schema"],
            stack_markers: &[StackMarker::Language(StackLanguage::Sql)],
            keywords: &[
                "migration",
                "migrations",
                "schema",
                "backfill",
                "sqlite",
                "postgres",
                "rollback",
            ],
        },
        obligations: &[
            "Verify upgrade, existing-record compatibility, and recovery on stored data",
        ],
        non_conclusions: &["Fresh-database tests do not prove upgrade compatibility"],
        token_cost_hint: 420,
    },
    // 15
    SkillObligationSpec {
        skill_name: "orbyn-plan",
        category: "Workflow and planning",
        auto_eligible: true,
        triggers: SkillTriggers {
            extensions: &[],
            path_patterns: &[],
            stack_markers: &[],
            keywords: &["roadmap", "milestone", "execution plan"],
        },
        obligations: &["Sequence verifiable units with explicit acceptance criteria and scope"],
        non_conclusions: &["A plan does not authorize execution or prove feasibility"],
        token_cost_hint: 280,
    },
    // 16
    SkillObligationSpec {
        skill_name: "orbyn-research",
        category: "Workflow and planning",
        auto_eligible: true,
        triggers: SkillTriggers {
            extensions: &[],
            path_patterns: &[],
            stack_markers: &[],
            keywords: &[
                "research",
                "benchmark",
                "investigate options",
                "primary evidence",
            ],
        },
        obligations: &["Separate primary evidence from assumptions before choosing a design"],
        non_conclusions: &["External docs do not prove local runtime behavior"],
        token_cost_hint: 320,
    },
    // 17
    SkillObligationSpec {
        skill_name: "orbyn-security-audit",
        category: "Fullstack contracts and delivery",
        auto_eligible: false,
        triggers: SkillTriggers {
            extensions: &[],
            path_patterns: &[],
            stack_markers: &[],
            keywords: &["security audit", "threat model", "pentest"],
        },
        obligations: &["Document path:line evidence and independent validation read-only"],
        non_conclusions: &["An audit pass does not guarantee absence of undiscovered flaws"],
        token_cost_hint: 480,
    },
    // 18
    SkillObligationSpec {
        skill_name: "orbyn-security-remediation",
        category: "Fullstack contracts and delivery",
        auto_eligible: true,
        triggers: SkillTriggers {
            extensions: &[],
            path_patterns: &["governance/", "auth/", "credentials/", "security/"],
            stack_markers: &[],
            keywords: &[
                "vulnerability",
                "cve",
                "xss",
                "csrf",
                "injection",
                "secret",
                "remediate",
                "sanitize",
                "auth bypass",
            ],
        },
        obligations: &[
            "Fix security findings at the owning boundary and add a failing-before regression test",
        ],
        non_conclusions: &["Patching one sink does not eliminate other entry paths"],
        token_cost_hint: 440,
    },
    // 19
    SkillObligationSpec {
        skill_name: "orbyn-setup",
        category: "Workflow and planning",
        auto_eligible: false,
        triggers: SkillTriggers {
            extensions: &[],
            path_patterns: &[],
            stack_markers: &[],
            keywords: &["orbyn-setup", "bootstrap workspace", "setup harness"],
        },
        obligations: &[
            "Verify workspace isolation without copying shared skills into target repos",
        ],
        non_conclusions: &["Setup verification does not test target application behavior"],
        token_cost_hint: 300,
    },
    // 20
    SkillObligationSpec {
        skill_name: "orbyn-skill-creator",
        category: "Workflow and planning",
        auto_eligible: false,
        triggers: SkillTriggers {
            extensions: &[],
            path_patterns: &["skills/", "SKILL.md"],
            stack_markers: &[],
            keywords: &["skill-creator", "new skill", "edit skill"],
        },
        obligations: &["Keep skill triggers, routing boundaries, and catalog metadata consistent"],
        non_conclusions: &["Authoring a skill does not prove eval pass rates"],
        token_cost_hint: 360,
    },
    // 21
    SkillObligationSpec {
        skill_name: "orbyn-stack-selection",
        category: "Engineering practice",
        auto_eligible: false,
        triggers: SkillTriggers {
            extensions: &[],
            path_patterns: &[],
            stack_markers: &[],
            keywords: &[
                "stack selection",
                "choose database",
                "choose framework",
                "build vs buy",
            ],
        },
        obligations: &["Document operating and migration costs from primary evidence"],
        non_conclusions: &["Selection rationale does not benchmark target workload"],
        token_cost_hint: 380,
    },
    // 22
    SkillObligationSpec {
        skill_name: "orbyn-ui-design",
        category: "Product design",
        auto_eligible: true,
        triggers: SkillTriggers {
            extensions: &[".tsx", ".jsx", ".vue", ".svelte", ".css", ".scss"],
            path_patterns: &["web/src/", "components/", "pages/", "ui/"],
            stack_markers: &[
                StackMarker::Framework(StackFramework::React),
                StackMarker::OrbynDesigns,
            ],
            keywords: &[
                "ui",
                "frontend",
                "layout",
                "modal",
                "dialog",
                "responsive",
                "accessibility",
                "dark mode",
            ],
        },
        obligations: &[
            "Check visible states, keyboard navigation, and design-source parity across themes",
        ],
        non_conclusions: &["Static markup review does not prove rendered layout or focus order"],
        token_cost_hint: 380,
    },
    // 23
    SkillObligationSpec {
        skill_name: "orbyn-upstream-review",
        category: "Workflow and planning",
        auto_eligible: false,
        triggers: SkillTriggers {
            extensions: &[],
            path_patterns: &["orbyn-references/"],
            stack_markers: &[],
            keywords: &["upstream review", "sync upstream", "vendored"],
        },
        obligations: &["Compare pinned upstream revisions before adapting local owners"],
        non_conclusions: &["Upstream freshness does not guarantee local compatibility"],
        token_cost_hint: 320,
    },
    // 24
    SkillObligationSpec {
        skill_name: "orbyn-workflow",
        category: "Workflow and planning",
        auto_eligible: true,
        triggers: SkillTriggers {
            extensions: &[],
            path_patterns: &[],
            stack_markers: &[],
            keywords: &["pull request", "closeout"],
        },
        obligations: &["Verify affected checks, inspect the diff, and report actual git state"],
        non_conclusions: &["Workflow completion does not grant merge or publish authority"],
        token_cost_hint: 260,
    },
    // 25
    SkillObligationSpec {
        skill_name: "orbyn-worktree",
        category: "Workflow and planning",
        auto_eligible: false,
        triggers: SkillTriggers {
            extensions: &[],
            path_patterns: &[],
            stack_markers: &[],
            keywords: &["worktree", "wt cleanup", "task branch"],
        },
        obligations: &["Keep worktrees isolated in sibling <repo>-wt folders and preserve state"],
        non_conclusions: &["Worktree isolation does not isolate shared external services"],
        token_cost_hint: 240,
    },
    // 26
    SkillObligationSpec {
        skill_name: "product-illustration",
        category: "Product design",
        auto_eligible: false,
        triggers: SkillTriggers {
            extensions: &[],
            path_patterns: &[],
            stack_markers: &[],
            keywords: &[
                "product-illustration",
                "faux ui",
                "bento grid",
                "cursor demo",
            ],
        },
        obligations: &["Keep faux UI assets self-contained and separate from real product screens"],
        non_conclusions: &["Faux UI illustrations do not verify real product behavior"],
        token_cost_hint: 340,
    },
    // 27
    SkillObligationSpec {
        skill_name: "rea-analysis-optimization",
        category: "Artifact investigation and REA maintenance",
        auto_eligible: false,
        triggers: SkillTriggers::EMPTY,
        obligations: &["Optimize only measured REA bottlenecks while preserving evidence"],
        non_conclusions: &["Microbenchmarks do not replace full REA corpus checks"],
        token_cost_hint: 380,
    },
    // 28
    SkillObligationSpec {
        skill_name: "rea-changelog-update",
        category: "Artifact investigation and REA maintenance",
        auto_eligible: false,
        triggers: SkillTriggers::EMPTY,
        obligations: &["Derive REA release notes strictly from pinned upstream history"],
        non_conclusions: &["Does not authorize publishing a release"],
        token_cost_hint: 240,
    },
    // 29
    SkillObligationSpec {
        skill_name: "rea-ci-tests-audit",
        category: "Artifact investigation and REA maintenance",
        auto_eligible: false,
        triggers: SkillTriggers::EMPTY,
        obligations: &["Audit REA test and CI signal only when explicitly requested"],
        non_conclusions: &["Audit report does not modify CI configuration"],
        token_cost_hint: 320,
    },
    // 30
    SkillObligationSpec {
        skill_name: "rea-tool-design",
        category: "Artifact investigation and REA maintenance",
        auto_eligible: false,
        triggers: SkillTriggers::EMPTY,
        obligations: &["Keep REA CLI and MCP tool contracts explicit and evidence-preserving"],
        non_conclusions: &["Does not apply to ordinary non-REA services"],
        token_cost_hint: 340,
    },
    // 31
    SkillObligationSpec {
        skill_name: "reflect",
        category: "Workflow and planning",
        auto_eligible: false,
        triggers: SkillTriggers {
            extensions: &[],
            path_patterns: &[],
            stack_markers: &[],
            keywords: &["reflect", "engineering memory"],
        },
        obligations: &["Record only explicitly authorized engineering memory with evidence"],
        non_conclusions: &["Reflections do not override repository rules"],
        token_cost_hint: 260,
    },
    // 32
    SkillObligationSpec {
        skill_name: "reverse-engineer-anything",
        category: "Artifact investigation and REA maintenance",
        auto_eligible: false,
        triggers: SkillTriggers::EMPTY,
        obligations: &["Preserve captured binary/artifact evidence before deeper analysis"],
        non_conclusions: &["Static disassembly does not prove runtime behavior"],
        token_cost_hint: 420,
    },
    // 33
    SkillObligationSpec {
        skill_name: "show-me-your-work",
        category: "Workflow and planning",
        auto_eligible: false,
        triggers: SkillTriggers {
            extensions: &[],
            path_patterns: &[],
            stack_markers: &[],
            keywords: &["show-me-your-work", "decision trail"],
        },
        obligations: &["Keep a compact decision and evidence trail for unattended work"],
        non_conclusions: &["A trail supplements but never replaces tests"],
        token_cost_hint: 240,
    },
    // 34
    SkillObligationSpec {
        skill_name: "social-content",
        category: "Social content and visuals",
        auto_eligible: false,
        triggers: SkillTriggers::EMPTY,
        obligations: &["Draft social copy strictly from supplied evidence without publishing"],
        non_conclusions: &["Drafting copy does not authorize posting"],
        token_cost_hint: 260,
    },
    // 35
    SkillObligationSpec {
        skill_name: "social-preview",
        category: "Social content and visuals",
        auto_eligible: false,
        triggers: SkillTriggers::EMPTY,
        obligations: &["Inspect exported preview assets locally without altering product UI"],
        non_conclusions: &["Preview mockups do not verify shipped product screens"],
        token_cost_hint: 300,
    },
    // 36
    SkillObligationSpec {
        skill_name: "stack-diagram",
        category: "Product design",
        auto_eligible: false,
        triggers: SkillTriggers {
            extensions: &[],
            path_patterns: &[],
            stack_markers: &[],
            keywords: &["stack-diagram", "architecture diagram"],
        },
        obligations: &["Render grouped nodes and typed edges accurately from verified stack facts"],
        non_conclusions: &["A diagram does not enforce module boundaries"],
        token_cost_hint: 300,
    },
    // 37
    SkillObligationSpec {
        skill_name: "tdd",
        category: "Engineering practice",
        auto_eligible: true,
        triggers: SkillTriggers {
            extensions: &[],
            path_patterns: &["tests/", "_test.", ".test.", ".spec."],
            stack_markers: &[],
            keywords: &[
                "test",
                "tests",
                "tdd",
                "regression",
                "coverage",
                "verify",
                "acceptance",
            ],
        },
        obligations: &[
            "Add deterministic boundary or failing-before regression tests for changed behavior",
        ],
        non_conclusions: &["Mocked unit tests do not prove real integration paths"],
        token_cost_hint: 320,
    },
    // 38
    SkillObligationSpec {
        skill_name: "technical-illustration",
        category: "Product design",
        auto_eligible: false,
        triggers: SkillTriggers {
            extensions: &[],
            path_patterns: &[],
            stack_markers: &[],
            keywords: &["technical-illustration", "motion film", "svg illustration"],
        },
        obligations: &["Keep illustrations deterministic, accessible, and visually inspected"],
        non_conclusions: &["Code-only visuals do not validate product runtime logic"],
        token_cost_hint: 360,
    },
    // 39
    SkillObligationSpec {
        skill_name: "unslop",
        category: "Engineering practice",
        auto_eligible: false,
        triggers: SkillTriggers {
            extensions: &[],
            path_patterns: &[],
            stack_markers: &[],
            keywords: &["unslop", "tighten prose", "edit docs"],
        },
        obligations: &["Keep technical prose short, factual, and free of filler"],
        non_conclusions: &["Editing prose does not verify technical accuracy"],
        token_cost_hint: 200,
    },
    // 40
    SkillObligationSpec {
        skill_name: "why",
        category: "Engineering practice",
        auto_eligible: true,
        triggers: SkillTriggers {
            extensions: &[],
            path_patterns: &[],
            stack_markers: &[],
            keywords: &["why", "rationale", "history", "blame", "regression history"],
        },
        obligations: &["Distinguish documented Git/ADR intent from inference"],
        non_conclusions: &["Historical rationale does not prove current validity"],
        token_cost_hint: 260,
    },
    // 41
    SkillObligationSpec {
        skill_name: "orbyn-documents",
        category: "Documents and files",
        auto_eligible: false,
        triggers: SkillTriggers {
            extensions: &[".docx", ".pptx", ".xlsx", ".pdf"],
            path_patterns: &[],
            stack_markers: &[],
            keywords: &["docx", "pptx", "xlsx", "pdf", "spreadsheet", "presentation"],
        },
        obligations: &["Verify generated office/PDF documents render cleanly without corruption"],
        non_conclusions: &["File creation does not prove visual layout without inspection"],
        token_cost_hint: 340,
    },
    // 42
    SkillObligationSpec {
        skill_name: "orbyn-webapp-testing",
        category: "Engineering practice",
        auto_eligible: true,
        triggers: SkillTriggers {
            extensions: &[".spec.ts", ".e2e.ts"],
            path_patterns: &["e2e/", "playwright/", "web/src/"],
            stack_markers: &[StackMarker::Framework(StackFramework::Playwright)],
            keywords: &["playwright", "e2e", "browser test", "screenshot", "reload"],
        },
        obligations: &[
            "Verify the changed web flow in a real browser across reload and check console errors",
        ],
        non_conclusions: &["DOM assertions do not prove visual contrast or native OS behavior"],
        token_cost_hint: 360,
    },
    // 43
    SkillObligationSpec {
        skill_name: "orbyn-mcp-builder",
        category: "Fullstack contracts and delivery",
        auto_eligible: true,
        triggers: SkillTriggers {
            extensions: &[],
            path_patterns: &["mcp/", "tools/mcp"],
            stack_markers: &[StackMarker::Framework(StackFramework::McpSdk)],
            keywords: &["mcp", "mcp server", "tool schema", "json-rpc"],
        },
        obligations: &["Validate MCP tool schemas, input bounds, and structured error handling"],
        non_conclusions: &["Schema validation does not guarantee downstream side-effect safety"],
        token_cost_hint: 380,
    },
    // 44
    SkillObligationSpec {
        skill_name: "orbyn-astryx",
        category: "Product design",
        auto_eligible: true,
        triggers: SkillTriggers {
            extensions: &[],
            path_patterns: &["theme/", "tokens/"],
            stack_markers: &[StackMarker::Framework(StackFramework::Astryx)],
            keywords: &["astryx", "@astryxdesign", "design tokens"],
        },
        obligations: &["Use Astryx tokens and components without hand-editing pinned versions"],
        non_conclusions: &["Token usage does not replace Light/Dark/Dim visual verification"],
        token_cost_hint: 340,
    },
    // 45
    SkillObligationSpec {
        skill_name: "orbyn-modern-web",
        category: "Product design",
        auto_eligible: true,
        triggers: SkillTriggers {
            extensions: &[".html", ".css"],
            path_patterns: &["web/index.html", "public/"],
            stack_markers: &[],
            keywords: &[
                "popover",
                "view transition",
                "web vitals",
                "passkey",
                "offline",
                "disconnected",
                "dialog",
            ],
        },
        obligations: &[
            "Prefer native web platform primitives and verify offline/disconnected boundaries",
        ],
        non_conclusions: &["Modern platform support requires checking target browser versions"],
        token_cost_hint: 320,
    },
    // 46
    SkillObligationSpec {
        skill_name: "orbyn-chrome-extensions",
        category: "Fullstack contracts and delivery",
        auto_eligible: true,
        triggers: SkillTriggers {
            extensions: &[],
            path_patterns: &["extension/", "chrome-extension/", "manifest.json"],
            stack_markers: &[StackMarker::Framework(StackFramework::ChromeMv3)],
            keywords: &[
                "chrome extension",
                "manifest v3",
                "mv3",
                "service worker",
                "side panel",
            ],
        },
        obligations: &[
            "Enforce MV3 permissions minimization, service-worker lifecycle, and host boundaries",
        ],
        non_conclusions: &["Local unpacked load does not guarantee Web Store policy approval"],
        token_cost_hint: 380,
    },
    // 47
    SkillObligationSpec {
        skill_name: "orbyn-affectui",
        category: "Product design",
        auto_eligible: true,
        triggers: SkillTriggers {
            extensions: &[],
            path_patterns: &["affectui/"],
            stack_markers: &[StackMarker::Framework(StackFramework::AffectUi)],
            keywords: &[
                "affectui",
                "tool-call card",
                "decision inbox",
                "thinking loader",
            ],
        },
        obligations: &["Restyle pinned AffectUI components strictly to project design tokens"],
        non_conclusions: &["Component adoption does not verify keyboard or screen-reader flow"],
        token_cost_hint: 320,
    },
    // 48
    SkillObligationSpec {
        skill_name: "orbyn-seo",
        category: "Fullstack contracts and delivery",
        auto_eligible: true,
        triggers: SkillTriggers {
            extensions: &[],
            path_patterns: &["robots.txt", "sitemap", "redirects"],
            stack_markers: &[],
            keywords: &[
                "seo",
                "sitemap",
                "robots.txt",
                "canonical",
                "redirect",
                "crawl",
            ],
        },
        obligations: &["Verify crawlability, canonical URLs, and checked redirects"],
        non_conclusions: &["Metadata checks do not guarantee search ranking outcomes"],
        token_cost_hint: 300,
    },
    // 49
    SkillObligationSpec {
        skill_name: "orbyn-scripted-motion",
        category: "Product design",
        auto_eligible: true,
        triggers: SkillTriggers {
            extensions: &[],
            path_patterns: &["motion/", "animations/"],
            stack_markers: &[StackMarker::Framework(StackFramework::Gsap)],
            keywords: &[
                "gsap",
                "scrolltrigger",
                "timeline",
                "reduced motion",
                "flip animation",
            ],
        },
        obligations: &["Clean up GSAP timelines on unmount and honor prefers-reduced-motion"],
        non_conclusions: &["Timeline setup does not prove 60fps performance on low-end devices"],
        token_cost_hint: 340,
    },
    // 50
    SkillObligationSpec {
        skill_name: "orbyn-opengrep",
        category: "Fullstack contracts and delivery",
        auto_eligible: false,
        triggers: SkillTriggers {
            extensions: &[],
            path_patterns: &["opengrep/", "semgrep/"],
            stack_markers: &[],
            keywords: &["opengrep", "semgrep", "taint rule", "static analysis rule"],
        },
        obligations: &["Test structural/taint rules against positive and negative fixtures"],
        non_conclusions: &["Opengrep findings are leads, not confirmed vulnerabilities"],
        token_cost_hint: 360,
    },
];

pub fn lookup_skill(name: &str) -> Option<&'static SkillObligationSpec> {
    SKILL_MANIFEST.iter().find(|spec| spec.skill_name == name)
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
