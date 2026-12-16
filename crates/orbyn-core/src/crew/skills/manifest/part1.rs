use super::{SkillObligationSpec, SkillTriggers};
use crate::crew::skills::stack::{StackFramework, StackLanguage, StackMarker};

pub const SKILLS: &[SkillObligationSpec] = &[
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
];
