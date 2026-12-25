//! Persistence and backward-compatibility tests for `VoiceConfig` routing fields.

use orbyn_contracts::{VoiceConfig, VoiceRoutingMode};
use serde_json::json;

use crate::tests::fixture;

#[test]
fn voice_config_persists_routing_mode_and_fast_talker_model_and_reads_legacy_rows() {
    let f = fixture();
    let put = |v| {
        f.store
            .upsert_plugin_state("streaming_voice", true, &v)
            .unwrap()
    };

    put(json!({ "enabled": true, "mode": "continuous" }));
    let legacy = f.store.voice_config().unwrap();
    assert_eq!(
        (legacy.routing_mode, legacy.fast_talker_model.as_deref()),
        (None, None)
    );
    assert_eq!(
        legacy.effective_routing_mode(),
        VoiceRoutingMode::FastCompanion
    );

    f.store
        .save_voice_config(&VoiceConfig {
            enabled: true,
            routing_mode: Some(VoiceRoutingMode::DirectThread),
            fast_talker_model: Some("  claude-haiku-4-5  ".into()),
            ..VoiceConfig::default()
        })
        .unwrap();
    let loaded = f.store.voice_config().unwrap();
    assert_eq!(
        loaded.effective_routing_mode(),
        VoiceRoutingMode::DirectThread
    );
    assert_eq!(
        loaded.effective_fast_talker_model(),
        Some("claude-haiku-4-5")
    );

    put(
        json!({ "enabled": true, "routing_mode": "unknown_future_mode", "fast_talker_model": "   " }),
    );
    let deg = f.store.voice_config().unwrap();
    assert_eq!(
        (deg.routing_mode, deg.fast_talker_model.as_deref()),
        (None, None)
    );
    assert_eq!(
        deg.effective_routing_mode(),
        VoiceRoutingMode::FastCompanion
    );
}
