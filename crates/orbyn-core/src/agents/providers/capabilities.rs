//! The per-engine control matrix: what each engine truthfully supports for model,
//! reasoning and billing. Generated from the known engine catalog and the live registry.
//! Engines without recorded version evidence are marked unverified and claim no full support;
//! unknown adapters get a limited row that claims nothing.
//!
//! `tested_version` is an **adapter declaration baseline**, keyed by engine + tested_version from
//! the versions installed and probed in rounds 22–26 (Claude Code 2.1.351/SDK 0.3.321, Codex
//! 0.178.0, OpenCode 2.5.1, Antigravity 1.5.31, DeepSeek Harness 0.3.0-rc.3). It is not a
//! per-connection or backend-generation claim, and a different installed binary is not thereby
//! tested. The signed `TestedManifest` remains the compatibility/support source for Claude and
//! Codex; compatibility warnings can therefore differ from this adapter baseline.

use orbyn_contracts::{
    BillingMode, EngineControlMatrix, EngineControlMatrixEntry, EngineStatus, EngineTier,
    ModelOptionValue, ReadbackSupport, ReasoningControl, ReasoningControlKind,
};

use crate::agents::engines::known::KNOWN_ENGINES;

const REASONING_MISSING: &[&str] = &["numeric_budget"];

fn level(id: &str, label: &str, default: bool) -> ModelOptionValue {
    ModelOptionValue {
        id: id.to_owned(),
        label: label.to_owned(),
        default,
        description: None,
    }
}

fn levels(pairs: &[(&str, &str)], default: Option<&str>) -> Vec<ModelOptionValue> {
    pairs
        .iter()
        .map(|(id, label)| level(id, label, default == Some(*id)))
        .collect()
}

fn enumeration(
    option_id: Option<&str>,
    label: &str,
    pairs: &[(&str, &str)],
    default: Option<&str>,
) -> ReasoningControl {
    ReasoningControl {
        kind: ReasoningControlKind::Enumeration,
        option_id: option_id.map(str::to_owned),
        label: label.to_owned(),
        values: levels(pairs, default),
        default: default.map(str::to_owned),
        minimum: None,
        maximum: None,
        step: None,
    }
}

fn named_variant(option_id: Option<&str>, label: &str) -> ReasoningControl {
    ReasoningControl {
        kind: ReasoningControlKind::NamedVariant,
        option_id: option_id.map(str::to_owned),
        label: label.to_owned(),
        ..ReasoningControl::none()
    }
}

const CODEX_EFFORTS: &[(&str, &str)] = &[
    ("none", "None"),
    ("minimal", "Minimal"),
    ("low", "Low"),
    ("medium", "Medium"),
    ("high", "High"),
    ("xhigh", "Extra High"),
    ("max", "Max"),
    ("ultra", "Ultra"),
];

const CLAUDE_EFFORTS: &[(&str, &str)] = &[
    ("low", "Low"),
    ("medium", "Medium"),
    ("high", "High"),
    ("xhigh", "Extra high"),
    ("max", "Max"),
    ("ultracode", "Ultracode"),
];

const PI_THINKING: &[(&str, &str)] = &[
    ("off", "Off"),
    ("minimal", "Minimal"),
    ("low", "Low"),
    ("medium", "Medium"),
    ("high", "High"),
    ("xhigh", "Extra High"),
    ("max", "Max"),
];

const DEEPSEEK_EFFORTS: &[(&str, &str)] = &[
    ("off", "Off"),
    ("low", "Low"),
    ("medium", "Medium"),
    ("high", "High"),
    ("max", "Max"),
];

const MUSE_EFFORTS: &[(&str, &str)] = &[
    ("low", "Low"),
    ("medium", "Medium"),
    ("high", "High"),
    ("xhigh", "Extra High"),
    ("max", "Max"),
];

const CLINE_THINKING: &[(&str, &str)] = &[
    ("none", "None"),
    ("low", "Low"),
    ("medium", "Medium"),
    ("high", "High"),
    ("xhigh", "Extra High"),
];

/// Adapter-declaration baseline from the versions installed and probed in rounds 22–26, keyed
/// engine + tested_version. This is not a per-connection or backend-generation claim; no other
/// engine gets a version claim, and the signed `TestedManifest` still governs compatibility
/// support for Claude and Codex. Update this baseline only with new probe evidence.
fn tested_version(engine: &str) -> Option<String> {
    match engine {
        // Claude Code 2.1.351 / bundled Agent SDK 0.3.321: round-24 probes (installed binary and
        // SDK shape/schema inspection; rounds 19–26 version probes). Historical live evidence ran
        // on 2.1.150, and the signed TestedManifest still records 2.1.150 for compatibility.
        "claude" => Some("2.1.351".to_owned()),
        // codex-cli 0.178.0: round-22 config-ownership probes and round-24 schema generation.
        // Historical real-turn/schema fixtures are 0.166.0; signed TestedManifest stays 0.166.0.
        "codex" => Some("0.178.0".to_owned()),
        // OpenCode 2.5.1: rounds 16–19 real ACP model/effort probes and round-24 compaction schema.
        // Historical real turns through orbynd ran on 2.2.5.
        "opencode" => Some("2.5.1".to_owned()),
        // Antigravity 1.5.31: real-install ACP/usage probes (rounds 19 and 24); unchanged.
        "antigravity" => Some("1.5.31".to_owned()),
        // DeepSeek Harness 0.3.0-rc.3 (dsh-v0.3.0-rc.3): candidate pin plus real rc.2→rc.3 upgrade,
        // rollback and session rehearsal and offline ACP smoke (rounds 22–26). This is the
        // shipped candidate baseline (`production: null`), not a production qualification.
        "deepseek" => Some("0.3.0-rc.3".to_owned()),
        _ => None,
    }
}

fn entry(engine: &str, mut row: EngineControlMatrixEntry) -> EngineControlMatrixEntry {
    row.engine = engine.to_owned();
    row.tested_version = tested_version(engine);
    row.unverified = row.tested_version.is_none();
    row
}

fn generic_acp(engine: &str) -> EngineControlMatrixEntry {
    entry(
        engine,
        EngineControlMatrixEntry {
            engine: engine.to_owned(),
            tested_version: None,
            // An ACP agent advertises its config options at session start; the kind is an
            // enumeration until a confirmed adapter says otherwise.
            reasoning: enumeration(None, "Effort", &[], None),
            service_tier: None,
            readback: ReadbackSupport::Confirmed,
            billing: BillingMode::Unknown,
            missing: REASONING_MISSING.iter().map(|s| (*s).to_owned()).collect(),
            unverified: true,
        },
    )
}

fn unknown(engine: &str) -> EngineControlMatrixEntry {
    entry(
        engine,
        EngineControlMatrixEntry {
            engine: engine.to_owned(),
            tested_version: None,
            reasoning: ReasoningControl::none(),
            service_tier: None,
            readback: ReadbackSupport::None,
            billing: BillingMode::Unknown,
            missing: vec![
                "reasoning".to_owned(),
                "service_tier".to_owned(),
                "model_readback".to_owned(),
            ],
            unverified: true,
        },
    )
}

/// The truthful declaration for one engine family. Unknown families claim nothing.
pub fn declaration(engine: &str, _tier: Option<EngineTier>) -> EngineControlMatrixEntry {
    match engine {
        "codex" => entry(
            engine,
            EngineControlMatrixEntry {
                engine: engine.to_owned(),
                tested_version: None,
                reasoning: enumeration(Some("effort"), "Effort", CODEX_EFFORTS, None),
                service_tier: Some(enumeration(
                    Some("service_tier"),
                    "Speed",
                    &[
                        ("default", "Standard"),
                        ("fast", "Fast"),
                        ("priority", "Priority"),
                        ("ultrafast", "Ultrafast"),
                    ],
                    Some("default"),
                )),
                readback: ReadbackSupport::Confirmed,
                billing: BillingMode::Unknown,
                missing: REASONING_MISSING.iter().map(|s| (*s).to_owned()).collect(),
                unverified: true,
            },
        ),
        "claude" => entry(
            engine,
            EngineControlMatrixEntry {
                engine: engine.to_owned(),
                tested_version: None,
                reasoning: enumeration(Some("effort"), "Effort", CLAUDE_EFFORTS, None),
                service_tier: None,
                readback: ReadbackSupport::Unconfirmed,
                billing: BillingMode::Unknown,
                missing: vec!["service_tier".to_owned(), "numeric_budget".to_owned()],
                unverified: true,
            },
        ),
        "pi" => entry(
            engine,
            EngineControlMatrixEntry {
                engine: engine.to_owned(),
                tested_version: None,
                reasoning: enumeration(Some("effort"), "Thinking", PI_THINKING, None),
                service_tier: None,
                readback: ReadbackSupport::Confirmed,
                billing: BillingMode::Unknown,
                missing: vec!["service_tier".to_owned(), "numeric_budget".to_owned()],
                unverified: true,
            },
        ),
        "deepseek" => entry(
            engine,
            EngineControlMatrixEntry {
                engine: engine.to_owned(),
                tested_version: None,
                // DeepSeek's `reasoning_effort` session config option is exposed by the ACP
                // catalog as the canonical `effort` offer (see acp/models.rs).
                reasoning: enumeration(Some("effort"), "Reasoning effort", DEEPSEEK_EFFORTS, None),
                service_tier: None,
                readback: ReadbackSupport::Confirmed,
                billing: BillingMode::Unknown,
                missing: vec!["service_tier".to_owned(), "numeric_budget".to_owned()],
                unverified: true,
            },
        ),
        "antigravity" => entry(
            engine,
            EngineControlMatrixEntry {
                engine: engine.to_owned(),
                tested_version: None,
                // Thought level is scoped to the current model; the config id is agent-defined.
                reasoning: enumeration(None, "Thought level", &[], None),
                service_tier: None,
                readback: ReadbackSupport::Confirmed,
                billing: BillingMode::Subscription,
                missing: vec!["service_tier".to_owned(), "numeric_budget".to_owned()],
                unverified: true,
            },
        ),
        "opencode" => entry(
            engine,
            EngineControlMatrixEntry {
                engine: engine.to_owned(),
                tested_version: None,
                // Variant ids are user-defined per model; they are not a fixed effort map.
                reasoning: named_variant(Some("effort"), "Variant"),
                service_tier: None,
                readback: ReadbackSupport::Confirmed,
                billing: BillingMode::Unknown,
                missing: vec!["service_tier".to_owned(), "numeric_budget".to_owned()],
                unverified: true,
            },
        ),
        "cursor" => entry(
            engine,
            EngineControlMatrixEntry {
                engine: engine.to_owned(),
                tested_version: None,
                reasoning: named_variant(None, "Variant"),
                service_tier: None,
                readback: ReadbackSupport::Confirmed,
                billing: BillingMode::Unknown,
                missing: vec!["service_tier".to_owned(), "numeric_budget".to_owned()],
                unverified: true,
            },
        ),
        "kiro" => entry(
            engine,
            EngineControlMatrixEntry {
                engine: engine.to_owned(),
                tested_version: None,
                reasoning: enumeration(Some("config:effortLevel"), "Effort", &[], None),
                service_tier: None,
                readback: ReadbackSupport::Confirmed,
                billing: BillingMode::Unknown,
                missing: vec!["service_tier".to_owned(), "numeric_budget".to_owned()],
                unverified: true,
            },
        ),
        "muse" => entry(
            engine,
            EngineControlMatrixEntry {
                engine: engine.to_owned(),
                tested_version: None,
                reasoning: enumeration(Some("effort"), "Effort", MUSE_EFFORTS, None),
                service_tier: None,
                readback: ReadbackSupport::Confirmed,
                billing: BillingMode::Subscription,
                missing: vec!["service_tier".to_owned(), "numeric_budget".to_owned()],
                unverified: true,
            },
        ),
        "fx" => entry(
            engine,
            EngineControlMatrixEntry {
                engine: engine.to_owned(),
                tested_version: None,
                reasoning: enumeration(
                    Some("effort"),
                    "Effort",
                    &[("medium", "Medium"), ("auto", "Auto")],
                    Some("medium"),
                ),
                service_tier: None,
                readback: ReadbackSupport::Confirmed,
                billing: BillingMode::Unknown,
                missing: vec!["service_tier".to_owned(), "numeric_budget".to_owned()],
                unverified: true,
            },
        ),
        "cline" => entry(
            engine,
            EngineControlMatrixEntry {
                engine: engine.to_owned(),
                tested_version: None,
                // Cline takes its thinking level as a launch flag; no readback exists.
                reasoning: enumeration(None, "Thinking", CLINE_THINKING, None),
                service_tier: None,
                readback: ReadbackSupport::Unconfirmed,
                billing: BillingMode::Unknown,
                missing: vec![
                    "service_tier".to_owned(),
                    "numeric_budget".to_owned(),
                    "model_readback".to_owned(),
                ],
                unverified: true,
            },
        ),
        // ACP agents that only advertise their options at session start.
        "gemini" | "copilot" | "grok" | "glm" | "devin" | "kimi" | "kilo" | "hermes" | "omp"
        | "mistral-vibe" | "commandcode" | "droid" => generic_acp(engine),
        // A custom or unknown ACP engine has no confirmed adapter evidence: it gets the limited
        // row rather than inferred controls, so the UI shows only what the agent itself advertises.
        _ => unknown(engine),
    }
}

/// Built-in native drivers that are not in the known-engine catalog.
const BUILT_IN_NATIVE: &[&str] = &["claude", "codex"];

/// The capability matrix for the live registry plus every known engine. A known engine is
/// listed even when it is not installed; an unknown registered adapter gets a limited row.
pub fn capability_matrix(engines: &[EngineStatus]) -> EngineControlMatrix {
    let mut entries: Vec<EngineControlMatrixEntry> = Vec::new();
    for engine in BUILT_IN_NATIVE {
        entries.push(declaration(engine, Some(EngineTier::Native)));
    }
    for known in KNOWN_ENGINES {
        entries.push(declaration(known.id, Some(EngineTier::Acp)));
    }
    for status in engines {
        if entries.iter().any(|entry| entry.engine == status.id) {
            continue;
        }
        let family = status.instance_of.as_deref().unwrap_or(&status.id);
        let mut row = declaration(family, Some(status.tier));
        row.engine = status.id.clone();
        row.tested_version = tested_version(family);
        row.unverified = row.tested_version.is_none();
        entries.push(row);
    }
    EngineControlMatrix { entries }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbyn_contracts::{AuthState, EngineCapabilities, PermissionMode};
    use serde_json::json;

    fn status(id: &str, tier: &str, instance_of: Option<&str>) -> EngineStatus {
        let capabilities = EngineCapabilities {
            streaming: true,
            approvals: true,
            resume: true,
            mcp: true,
            sandbox: false,
            managed: true,
            skill_delivery: Vec::new(),
            permission_modes: PermissionMode::ALL.to_vec(),
            ..Default::default()
        };
        serde_json::from_value(json!({
            "id": id, "name": id, "tier": tier, "capabilities": capabilities,
            "installed": false, "path": null, "version": null, "auth": AuthState::Unknown,
            "installer": "unknown", "latest": null, "support": "unknown",
            "compatibility": null, "update_command": null, "manual_hint": null,
            "sign_in_command": null, "updating": false, "problem": null,
            "instance_of": instance_of,
        }))
        .unwrap()
    }

    fn entry<'a>(matrix: &'a EngineControlMatrix, engine: &str) -> &'a EngineControlMatrixEntry {
        matrix
            .entries
            .iter()
            .find(|entry| entry.engine == engine)
            .unwrap_or_else(|| panic!("missing matrix row for {engine}"))
    }

    #[test]
    fn every_known_engine_has_a_row_and_only_evidence_backs_a_version_claim() {
        let matrix = capability_matrix(&[]);
        for known in KNOWN_ENGINES {
            let row = entry(&matrix, known.id);
            assert!(
                row.unverified == row.tested_version.is_none(),
                "{} truthfulness",
                known.id
            );
            assert!(
                !row.missing.is_empty() || row.service_tier.is_some() || !row.unverified,
                "{} must declare what it lacks or carry evidence",
                known.id
            );
        }
        let claude = entry(&matrix, "claude");
        assert_eq!(claude.tested_version.as_deref(), Some("2.1.351"));
        assert!(!claude.unverified);
        let codex = entry(&matrix, "codex");
        assert_eq!(codex.tested_version.as_deref(), Some("0.178.0"));
        assert!(!codex.unverified);
        let opencode = entry(&matrix, "opencode");
        assert_eq!(opencode.tested_version.as_deref(), Some("2.5.1"));
        assert!(!opencode.unverified);
        let antigravity = entry(&matrix, "antigravity");
        assert_eq!(antigravity.tested_version.as_deref(), Some("1.5.31"));
        assert!(!antigravity.unverified);
        let deepseek = entry(&matrix, "deepseek");
        assert_eq!(deepseek.tested_version.as_deref(), Some("0.3.0-rc.3"));
        assert_eq!(
            deepseek.tested_version.as_deref(),
            Some(crate::agents::deepseek::runtime::UPSTREAM_VERSION),
            "the DeepSeek baseline must track the bundled candidate pin; refresh it with the pin"
        );
        assert!(!deepseek.unverified);
        for engine in [
            "gemini", "copilot", "cursor", "kiro", "muse", "fx", "cline", "pi",
        ] {
            let row = entry(&matrix, engine);
            assert_eq!(
                row.tested_version, None,
                "{engine} has no recorded tested version"
            );
            assert!(row.unverified, "{engine} claims no version evidence");
        }
    }

    #[test]
    fn unknown_adapters_get_a_truthful_limited_row_that_claims_nothing() {
        let matrix = capability_matrix(&[
            status("mystery-acp", "acp", None),
            status("mystery-native", "native", None),
        ]);
        // Both an unknown ACP adapter and an unknown native engine claim no controls: no
        // reasoning shape, no service tier, no readback and no billing mode.
        for id in ["mystery-acp", "mystery-native"] {
            let row = entry(&matrix, id);
            assert!(row.unverified, "{id}");
            assert_eq!(row.tested_version, None, "{id}");
            assert_eq!(row.billing, BillingMode::Unknown, "{id}");
            assert_eq!(
                row.reasoning.kind,
                ReasoningControlKind::None,
                "{id} must claim no reasoning control"
            );
            assert!(row.reasoning.values.is_empty(), "{id} hard-codes no values");
            assert_eq!(row.service_tier, None, "{id}");
            assert_eq!(row.readback, ReadbackSupport::None, "{id}");
            assert!(row.missing.contains(&"reasoning".to_owned()), "{id}");
            assert!(row.missing.contains(&"service_tier".to_owned()), "{id}");
            assert!(row.missing.contains(&"model_readback".to_owned()), "{id}");
        }
    }

    #[test]
    fn tested_version_is_an_adapter_baseline_not_a_connection_or_generation_claim() {
        // The matrix receives statuses with no installed version and no backend generation; two
        // connections of the same family inherit the same adapter baseline, and a family without
        // probe evidence stays unverified no matter how many live connections exist.
        let matrix = capability_matrix(&[
            status("work-opencode-a", "acp", Some("opencode")),
            status("work-opencode-b", "acp", Some("opencode")),
            status("work-claude-a", "acp", Some("claude")),
            status("work-pi-a", "acp", Some("pi")),
        ]);
        for id in ["work-opencode-a", "work-opencode-b"] {
            let row = entry(&matrix, id);
            assert_eq!(row.tested_version.as_deref(), Some("2.5.1"), "{id}");
            assert!(!row.unverified, "{id}");
        }
        let claude = entry(&matrix, "work-claude-a");
        assert_eq!(claude.tested_version.as_deref(), Some("2.1.351"));
        assert!(!claude.unverified);
        let pi = entry(&matrix, "work-pi-a");
        assert_eq!(pi.tested_version, None);
        assert!(pi.unverified);
    }

    #[test]
    fn reasoning_shapes_are_distinct_and_service_tier_is_separate() {
        let codex = declaration("codex", Some(EngineTier::Native));
        assert_eq!(codex.reasoning.kind, ReasoningControlKind::Enumeration);
        assert_eq!(codex.reasoning.option_id.as_deref(), Some("effort"));
        let tier = codex
            .service_tier
            .expect("Codex service tier is its own control");
        assert_eq!(tier.option_id.as_deref(), Some("service_tier"));
        assert_eq!(tier.default.as_deref(), Some("default"));
        assert_eq!(codex.readback, ReadbackSupport::Confirmed);

        let opencode = declaration("opencode", Some(EngineTier::Acp));
        assert_eq!(opencode.reasoning.kind, ReasoningControlKind::NamedVariant);
        assert!(
            opencode.reasoning.values.is_empty(),
            "user-defined variants are discovered, not hard-coded"
        );

        let pi = declaration("pi", Some(EngineTier::Acp));
        let ids: Vec<&str> = pi
            .reasoning
            .values
            .iter()
            .map(|value| value.id.as_str())
            .collect();
        assert_eq!(
            ids,
            ["off", "minimal", "low", "medium", "high", "xhigh", "max"]
        );

        let claude = declaration("claude", Some(EngineTier::Native));
        let effort: Vec<&str> = claude
            .reasoning
            .values
            .iter()
            .map(|value| value.id.as_str())
            .collect();
        assert!(
            effort.contains(&"ultracode"),
            "ultracode is a native effort value"
        );
        assert!(
            !effort.contains(&"ultrathink"),
            "ultrathink is prompt text, not an effort setting"
        );
        assert_eq!(claude.readback, ReadbackSupport::Unconfirmed);
    }

    #[test]
    fn live_registry_instances_keep_their_own_row_and_inherit_family_controls() {
        let matrix = capability_matrix(&[
            status("work-claude", "acp", Some("claude")),
            status("unregistered-instance", "acp", Some("muse")),
        ]);
        let work = entry(&matrix, "work-claude");
        assert_eq!(work.tested_version.as_deref(), Some("2.1.351"));
        assert_eq!(work.reasoning.kind, ReasoningControlKind::Enumeration);
        assert!(work.reasoning.values.iter().any(|value| value.id == "max"));
        let muse = entry(&matrix, "unregistered-instance");
        assert_eq!(muse.tested_version, None);
        assert!(muse.unverified);
        assert_eq!(muse.reasoning.option_id.as_deref(), Some("effort"));
    }
}
