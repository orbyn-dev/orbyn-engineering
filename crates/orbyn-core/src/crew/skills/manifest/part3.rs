use super::{SkillObligationSpec, SkillTriggers};
use crate::crew::skills::stack::{StackFramework, StackMarker};

pub const SKILLS: &[SkillObligationSpec] = &[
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
