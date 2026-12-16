use super::{SkillObligationSpec, SkillTriggers};
use crate::crew::skills::stack::{StackFramework, StackMarker};

pub const SKILLS: &[SkillObligationSpec] = &[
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
];
