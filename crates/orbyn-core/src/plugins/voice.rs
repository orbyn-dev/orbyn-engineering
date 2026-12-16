//! Streaming Voice readiness and engine model inspection.

use orbyn_contracts::{VoiceEngineKind, VoiceStatus};

use crate::app::Core;
use crate::error::Result;

const SHERPA_MODEL_NAME: &str = "sherpa-onnx-streaming-zipformer-en";
const OS_NATIVE_MODEL_NAME: &str = "os-native-speech";

/// Computes current voice status from persisted config and local model availability.
pub(super) fn voice_status(core: &Core) -> Result<VoiceStatus> {
    let cfg = core.voice_config()?;
    let (model_name, model_installed) = match cfg.engine {
        VoiceEngineKind::BuiltinSherpa => {
            let installed = core
                .config
                .data_dir
                .join("voice-models")
                .join(SHERPA_MODEL_NAME)
                .is_dir();
            (Some(SHERPA_MODEL_NAME.to_owned()), installed)
        }
        VoiceEngineKind::OsNative => (
            Some(OS_NATIVE_MODEL_NAME.to_owned()),
            cfg!(target_os = "macos"),
        ),
    };
    Ok(VoiceStatus {
        ready: cfg.enabled && model_installed,
        engine: cfg.engine,
        model_installed,
        model_name,
        listening: false,
        error: None,
    })
}
