//! Optional Tier 2 local Pipecat Smart Turn v3 ONNX turn detector with zero-compile-time
//! dynamic `dlopen` of `libonnxruntime` and seamless fallback to Tier 1 `HeuristicTurnDetector`.

#[cfg(any(unix, test))]
use std::collections::HashSet;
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

#[cfg(any(unix, test))]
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

/// Trusted `libonnxruntime` search paths mirroring `sherpa::candidate_library_paths`.
/// Never searches writable user model directories.
#[cfg(any(unix, test))]
pub(crate) fn candidate_onnxruntime_paths(res_dir: Option<&Path>) -> Vec<PathBuf> {
    #[cfg(target_os = "macos")]
    const NAMES: &[&str] = &["libonnxruntime.dylib", "libonnxruntime.1.dylib"];
    #[cfg(all(unix, not(target_os = "macos")))]
    const NAMES: &[&str] = &["libonnxruntime.so", "libonnxruntime.so.1"];
    #[cfg(not(unix))]
    const NAMES: &[&str] = &["onnxruntime.dll"];

    let (mut out, mut seen) = (Vec::new(), HashSet::new());
    let mut add = |p: PathBuf| {
        if !p.as_os_str().is_empty() && seen.insert(p.clone()) {
            out.push(p);
        }
    };
    if let Some(p) = std::env::var_os(ONNXRUNTIME_LIB_ENV_VAR).filter(|v| !v.is_empty()) {
        add(PathBuf::from(p));
    }
    if let Some(r) = res_dir {
        NAMES.iter().for_each(|n| add(r.join("lib").join(n)));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(d) = exe.parent()
    {
        for n in NAMES {
            add(d.join(n));
            add(d.join("lib").join(n));
        }
    }
    NAMES.iter().for_each(|n| add(PathBuf::from(n)));
    out
}

fn resolve_turn_model_path(resolver: &ModelDirResolver) -> VoiceResult<PathBuf> {
    VoiceModelManifest::load_embedded()?
        .resolve_pack(SMART_TURN_V3_PACK_ID, resolver)?
        .file_by_role("turn_detector")
        .map(Path::to_path_buf)
        .ok_or_else(|| VoiceError::Manifest("missing turn_detector".into()))
}

/// Lightweight readiness probe returning `"smart_turn_v3_onnx"` when the pinned Smart Turn v3
/// pack passes SHA-256 verification and `libonnxruntime` is loadable (without building a session).
pub fn probe_active_turn_backend(
    resolver: &ModelDirResolver,
    res_dir: Option<&Path>,
) -> &'static str {
    let ok = resolve_turn_model_path(resolver).is_ok();
    #[cfg(unix)]
    let ready = ok && ort_ffi::is_onnxruntime_available(res_dir);
    #[cfg(not(unix))]
    let ready = {
        let _ = (ok, res_dir);
        false
    };
    if ready {
        TURN_BACKEND_SMART_TURN_ONNX
    } else {
        TURN_BACKEND_HEURISTIC
    }
}

/// Dynamically loaded Smart Turn v3 ONNX model using runtime `dlopen` of `libonnxruntime`.
pub struct DynamicOnnxSmartTurn {
    #[cfg(unix)]
    session: Mutex<ort_ffi::OrtRuntimeSession>,
}

#[cfg(unix)]
impl DynamicOnnxSmartTurn {
    pub fn load(model_path: &Path, res_dir: Option<&Path>) -> VoiceResult<Self> {
        Ok(Self {
            session: Mutex::new(ort_ffi::OrtRuntimeSession::load(model_path, res_dir)?),
        })
    }
}

#[cfg(not(unix))]
impl DynamicOnnxSmartTurn {
    pub fn load(_model_path: &Path, _res_dir: Option<&Path>) -> VoiceResult<Self> {
        Err(rt_err("libonnxruntime unsupported on this platform"))
    }
}

impl SmartTurnModel for DynamicOnnxSmartTurn {
    fn predict_complete_prob(&self, mel: &[f32]) -> VoiceResult<f32> {
        #[cfg(unix)]
        return self
            .session
            .lock()
            .map_err(|_| rt_err("mutex poisoned"))?
            .run_mel(mel);
        #[cfg(not(unix))]
        {
            let _ = mel;
            Err(rt_err("libonnxruntime unsupported on this platform"))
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
    pub fn with_model(model: Option<Arc<dyn SmartTurnModel>>) -> Self {
        Self {
            model,
            heuristic: HeuristicTurnDetector::new(),
        }
    }
    pub fn from_resolver(resolver: &ModelDirResolver) -> Self {
        Self::from_resolver_with_resources(resolver, None)
    }
    pub fn from_default_dirs() -> Self {
        Self::from_resolver(&ModelDirResolver::default())
    }
    pub fn has_acoustic_model(&self) -> bool {
        self.model.is_some()
    }
    pub fn active_backend(&self) -> &'static str {
        if self.model.is_some() {
            TURN_BACKEND_SMART_TURN_ONNX
        } else {
            TURN_BACKEND_HEURISTIC
        }
    }

    pub fn from_resolver_with_resources(
        resolver: &ModelDirResolver,
        res_dir: Option<&Path>,
    ) -> Self {
        match resolve_turn_model_path(resolver)
            .and_then(|p| DynamicOnnxSmartTurn::load(&p, res_dir))
        {
            Ok(m) => {
                tracing::debug!("loaded Smart Turn v3 ONNX turn detector");
                Self::with_model(Some(Arc::new(m)))
            }
            Err(e) => {
                tracing::debug!(error = %e, "Smart Turn v3 unavailable; falling back to heuristic");
                Self::default()
            }
        }
    }
}

impl TurnDetector for HybridTurnDetector {
    fn evaluate(&self, ctx: &TurnContext<'_>) -> TurnDecision {
        let max_ms = TURN_END_SILENCE_MAX_MS;
        if ctx.silence_ms >= u64::from(max_ms) {
            return TurnDecision::Finished;
        }
        let heur = self.heuristic.evaluate(ctx);
        let (Some(model), Some(audio)) = (&self.model, ctx.audio_ring_16k) else {
            return heur;
        };
        // Do not let a pause score override a request still missing its object.
        if ctx.silence_ms < u64::from(TURN_END_SILENCE_MIN_MS)
            || audio.is_empty()
            || (matches!(heur, TurnDecision::Unfinished { .. })
                && super::heuristic::missing_request_object(ctx.transcript))
        {
            return heur;
        }
        let Ok(p) = model.predict_complete_prob(&extract_whisper_mel_80x800(audio)) else {
            tracing::debug!("Smart Turn inference failed; falling back to heuristic");
            return heur;
        };
        if !p.is_finite() {
            return heur;
        }
        let p = p.clamp(0.0, 1.0);
        let (thr, hold_mid) = match ctx.eagerness {
            LiveTurnEagerness::High => (0.45, 1_950),
            LiveTurnEagerness::Auto | LiveTurnEagerness::Medium => (0.50, 2_200),
            LiveTurnEagerness::Low => (0.65, 2_450),
        };
        let base = HeuristicTurnDetector::base_target_ms(ctx.base_silence_ms, ctx.eagerness);
        let (wait_ms, unfinished) = if p >= thr {
            let w = if p >= 0.80 {
                (base.saturating_mul(75) / 100).clamp(TURN_END_SILENCE_MIN_MS, max_ms)
            } else {
                base
            };
            (w, false)
        } else {
            let hold = if p < 0.25 { max_ms } else { hold_mid };
            let w = heur.wait_ms().max(hold).min(max_ms);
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
