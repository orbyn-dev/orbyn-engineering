//! The per-engine control matrix: what each engine truthfully supports for model,
//! reasoning and billing. Generated from the known engine catalog and the live registry.
//! Engines without recorded version evidence are marked unverified and claim no full support;
//! unknown adapters get a limited row that claims nothing.
//!
//! `tested_version` is an **adapter declaration baseline**, keyed by engine + tested_version from
//! the versions installed and probed in rounds 22–30 (Claude Code 2.1.351/SDK 0.3.321, Codex
//! 0.178.0, OpenCode 2.5.1, Antigravity 1.5.31, DeepSeek Harness 0.3.0-rc.4). It is not a
//! per-connection or backend-generation claim, and a different installed binary is not thereby
//! tested. The signed `TestedManifest` remains the compatibility/support source for Claude and
//! Codex; compatibility warnings can therefore differ from this adapter baseline.

use orbyn_contracts::{
    BillingMode, EngineControlMatrix, EngineControlMatrixEntry, EngineStatus, EngineTier,
    ModelOptionValue, ReadbackSupport, ReasoningControl, ReasoningControlKind,
};

use crate::agents::engines::known::KNOWN_ENGINES;
use crate::agents::providers::adapter::{self, KernelProviderSelector, ProviderAdapterRegistry};
use crate::app::Core;
use crate::error::Result;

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

/// Adapter-declaration baseline from the versions installed and probed in rounds 22–30, keyed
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
        // DeepSeek Harness 0.3.0-rc.4 (dsh-v0.3.0-rc.4): candidate pin plus real rc.3→rc.4 upgrade,
        // rollback and session rehearsal and offline ACP smoke (rounds 22–30). This is the
        // shipped candidate baseline (`production: null`), not a production qualification.
        "deepseek" => Some("0.3.0-rc.4".to_owned()),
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
            readback: ReadbackSupport::Unconfirmed,
            billing: BillingMode::Unknown,
            missing: vec!["service_tier".to_owned(), "numeric_budget".to_owned()],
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
                service_tier: Some(enumeration(
                    Some("service_tier"),
                    "Speed",
                    &[
                        ("standard", "Standard"),
                        ("fast", "Fast"),
                        ("priority", "Priority"),
                    ],
                    Some("standard"),
                )),
                readback: ReadbackSupport::Confirmed,
                billing: BillingMode::Unknown,
                missing: REASONING_MISSING.iter().map(|s| (*s).to_owned()).collect(),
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
        "cursor" | "grok-build" => entry(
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

fn catalog_row(
    id: &str,
    tier: EngineTier,
    engines: &[EngineStatus],
    registry: &ProviderAdapterRegistry,
) -> EngineControlMatrixEntry {
    if let Some(status) = engines.iter().find(|s| s.id == id)
        && let Some(adapter) = registry.resolve(id)
    {
        return adapter.capabilities(status);
    }
    declaration(id, Some(tier))
}

/// The capability matrix for the live registry plus every known engine. A known engine is
/// listed even when it is not installed; an unknown registered adapter gets a limited row.
pub fn capability_matrix(engines: &[EngineStatus]) -> EngineControlMatrix {
    let leg = ProviderAdapterRegistry::empty(KernelProviderSelector::Legacy);
    capability_matrix_with_registry(engines, &leg)
}

/// Opt-in registry-backed capability matrix; falls through unchanged to legacy `declaration`.
pub fn capability_matrix_with_registry(
    engines: &[EngineStatus],
    registry: &ProviderAdapterRegistry,
) -> EngineControlMatrix {
    let mut entries: Vec<EngineControlMatrixEntry> = Vec::new();
    for engine in BUILT_IN_NATIVE {
        entries.push(catalog_row(engine, EngineTier::Native, engines, registry));
    }
    for known in KNOWN_ENGINES {
        entries.push(catalog_row(known.id, EngineTier::Acp, engines, registry));
    }
    for status in engines {
        if entries.iter().any(|entry| entry.engine == status.id) {
            continue;
        }
        let family = status.instance_of.as_deref().unwrap_or(&status.id);
        let row = if let Some(adapter) = registry.resolve(family) {
            adapter.capabilities(status)
        } else {
            let mut row = declaration(family, Some(status.tier));
            row.engine = status.id.clone();
            row.tested_version = tested_version(family);
            row.unverified = row.tested_version.is_none();
            row
        };
        entries.push(row);
    }
    EngineControlMatrix { entries }
}

impl Core {
    /// The capability matrix for the live registry plus the known engine catalog. Read-only;
    /// never starts a process or sends a prompt.
    pub async fn engine_capabilities(&self) -> Result<EngineControlMatrix> {
        let statuses = self.engines.statuses(false).await?;
        let registry = self.engines.provider_registry();
        if !self.kernel_read_selected(adapter::kernel_read::QUERY_KEY) {
            return Ok(capability_matrix_with_registry(&statuses, registry));
        }
        let reader = adapter::kernel_read::CapabilityReader::for_device(&statuses, registry);
        static FALLBACK_WARNED: std::sync::Once = std::sync::Once::new();
        self.invoke_or_original::<adapter::kernel_read::CapabilityQuery>(
            reader,
            (),
            &FALLBACK_WARNED,
            || Ok(capability_matrix_with_registry(&statuses, registry)),
        )
    }
}

#[cfg(test)]
#[path = "capabilities_tests.rs"]
mod tests;
