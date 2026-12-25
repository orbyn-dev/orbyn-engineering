//! Optional Tier 2 local Pipecat Smart Turn v3 ONNX turn detector with zero-compile-time
//! dynamic `dlopen` of `libonnxruntime` and seamless fallback to Tier 1 `HeuristicTurnDetector`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
#[cfg(unix)]
use std::sync::Mutex;

use crate::error::{VoiceError, VoiceResult};
use crate::live::LiveTurnEagerness;
use crate::models::{ModelDirResolver, SMART_TURN_V3_PACK_ID, VoiceModelManifest};
use crate::vad::{TURN_END_SILENCE_MAX_MS, TURN_END_SILENCE_MIN_MS};

use super::heuristic::HeuristicTurnDetector;
use super::mel::extract_whisper_mel_80x800;
#[cfg(unix)]
use super::ort_ffi;
use super::{TurnContext, TurnDecision, TurnDetector};

pub const ONNXRUNTIME_LIB_ENV_VAR: &str = "ORBYN_ONNXRUNTIME_LIB";
pub const TURN_BACKEND_SMART_TURN_ONNX: &str = "smart_turn_v3_onnx";
pub const TURN_BACKEND_HEURISTIC: &str = "heuristic";

/// Trait abstracting Smart Turn v3 turn-completion scoring over `[1, 80, 800]` log-mel features.
pub trait SmartTurnModel: Send + Sync {
    fn predict_complete_prob(&self, mel_80x800: &[f32]) -> VoiceResult<f32>;
}

pub(crate) fn rt_err(detail: impl Into<String>) -> VoiceError {
    VoiceError::RuntimeUnavailable {
        engine: TURN_BACKEND_SMART_TURN_ONNX.to_owned(),
        detail: detail.into(),
    }
}

pub(crate) fn normalize_completion_score(raw: f32) -> VoiceResult<f32> {
    if !raw.is_finite() {
        return Err(rt_err("Smart Turn ONNX model returned a non-finite score"));
    }
    Ok(if (0.0..=1.0).contains(&raw) {
        raw
    } else {
        1.0 / (1.0 + (-raw).exp())
    })
}

#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) fn candidate_onnxruntime_paths(model_path: &Path) -> Vec<PathBuf> {
    #[cfg(target_os = "macos")]
    const NAMES: &[&str] = &["libonnxruntime.dylib", "libonnxruntime.1.dylib"];
    #[cfg(all(unix, not(target_os = "macos")))]
    const NAMES: &[&str] = &["libonnxruntime.so", "libonnxruntime.so.1"];
    #[cfg(not(unix))]
    const NAMES: &[&str] = &["onnxruntime.dll"];

    let mut out: Vec<PathBuf> = std::env::var_os(ONNXRUNTIME_LIB_ENV_VAR)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .into_iter()
        .collect();
    for dir in [
        model_path.parent(),
        model_path.parent().and_then(Path::parent),
    ]
    .into_iter()
    .flatten()
    {
        out.extend(NAMES.iter().map(|n| dir.join(n)));
    }
    out.extend(NAMES.iter().map(PathBuf::from));
    out
}

/// Dynamically loaded Smart Turn v3 ONNX model using runtime `dlopen` of `libonnxruntime`.
pub struct DynamicOnnxSmartTurn {
    #[cfg(unix)]
    session: Mutex<ort_ffi::OrtRuntimeSession>,
}

impl DynamicOnnxSmartTurn {
    pub fn load(model_path: &Path) -> VoiceResult<Self> {
        #[cfg(unix)]
        {
            Ok(Self {
                session: Mutex::new(ort_ffi::OrtRuntimeSession::load(model_path)?),
            })
        }
        #[cfg(not(unix))]
        {
            Err(rt_err(format!(
                "libonnxruntime unsupported ({})",
                model_path.display()
            )))
        }
    }
}

impl SmartTurnModel for DynamicOnnxSmartTurn {
    fn predict_complete_prob(&self, mel_80x800: &[f32]) -> VoiceResult<f32> {
        #[cfg(unix)]
        {
            self.session
                .lock()
                .map_err(|_| rt_err("Smart Turn ONNX session mutex poisoned"))?
                .run_mel(mel_80x800)
        }
        #[cfg(not(unix))]
        {
            let _ = mel_80x800;
            Err(rt_err("dynamic ONNX runtime unsupported on this platform"))
        }
    }
}

/// Tier 1 + optional Tier 2 hybrid turn detector wrapping `Option<Arc<dyn SmartTurnModel>>`
/// and `HeuristicTurnDetector`.
#[derive(Default)]
pub struct HybridTurnDetector {
    model: Option<Arc<dyn SmartTurnModel>>,
    heuristic: HeuristicTurnDetector,
}

impl HybridTurnDetector {
    pub fn heuristic_only() -> Self {
        Self::default()
    }

    pub fn with_model(model: Option<Arc<dyn SmartTurnModel>>) -> Self {
        Self {
            model,
            heuristic: HeuristicTurnDetector::new(),
        }
    }

    pub fn from_resolver(resolver: &ModelDirResolver) -> Self {
        let loaded = (|| -> VoiceResult<Arc<dyn SmartTurnModel>> {
            let verified = VoiceModelManifest::load_embedded()?
                .resolve_pack(SMART_TURN_V3_PACK_ID, resolver)?;
            let path = verified.file_by_role("turn_detector").ok_or_else(|| {
                VoiceError::Manifest("Smart Turn pack missing turn_detector".into())
            })?;
            Ok(Arc::new(DynamicOnnxSmartTurn::load(path)?))
        })();
        match loaded {
            Ok(m) => {
                tracing::debug!("loaded Smart Turn v3 ONNX turn detector");
                Self::with_model(Some(m))
            }
            Err(err) => {
                tracing::debug!(error = %err, "Smart Turn v3 unavailable; falling back to heuristic");
                Self::heuristic_only()
            }
        }
    }

    pub fn from_default_dirs() -> Self {
        Self::from_resolver(&ModelDirResolver::default())
    }

    pub fn active_backend(&self) -> &'static str {
        if self.model.is_some() {
            TURN_BACKEND_SMART_TURN_ONNX
        } else {
            TURN_BACKEND_HEURISTIC
        }
    }

    pub fn has_acoustic_model(&self) -> bool {
        self.model.is_some()
    }
}

impl TurnDetector for HybridTurnDetector {
    fn evaluate(&self, ctx: &TurnContext<'_>) -> TurnDecision {
        if ctx.silence_ms >= u64::from(TURN_END_SILENCE_MAX_MS) {
            return TurnDecision::Finished;
        }
        let heur = self.heuristic.evaluate(ctx);
        let (Some(model), Some(audio)) = (&self.model, ctx.audio_ring_16k) else {
            return heur;
        };
        if audio.is_empty() {
            return heur;
        }
        let p = match model.predict_complete_prob(&extract_whisper_mel_80x800(audio)) {
            Ok(v) if v.is_finite() => v.clamp(0.0, 1.0),
            _ => {
                tracing::debug!("Smart Turn inference failed; falling back to heuristic");
                return heur;
            }
        };
        let threshold = match ctx.eagerness {
            LiveTurnEagerness::High => 0.45,
            LiveTurnEagerness::Auto | LiveTurnEagerness::Medium => 0.50,
            LiveTurnEagerness::Low => 0.65,
        };
        let base = HeuristicTurnDetector::base_target_ms(ctx.base_silence_ms, ctx.eagerness);
        let (wait_ms, unfinished) = if p >= threshold {
            let snappy = if p >= 0.80 {
                (base.saturating_mul(75) / 100)
                    .clamp(TURN_END_SILENCE_MIN_MS, TURN_END_SILENCE_MAX_MS)
            } else {
                base
            };
            (snappy, false)
        } else {
            let hold = match (p < 0.25, ctx.eagerness) {
                (true, _) => TURN_END_SILENCE_MAX_MS,
                (false, LiveTurnEagerness::High) => 1_950,
                (false, LiveTurnEagerness::Auto | LiveTurnEagerness::Medium) => 2_200,
                (false, LiveTurnEagerness::Low) => 2_450,
            };
            let w = heur.wait_ms().max(hold).min(TURN_END_SILENCE_MAX_MS);
            (
                w,
                p < 0.25 || matches!(heur, TurnDecision::Unfinished { .. }),
            )
        };
        if ctx.silence_ms >= u64::from(wait_ms) {
            TurnDecision::Finished
        } else if unfinished {
            TurnDecision::Unfinished { wait_ms }
        } else {
            TurnDecision::HoldOpen { wait_ms }
        }
    }

    fn name(&self) -> &'static str {
        self.active_backend()
    }
}
