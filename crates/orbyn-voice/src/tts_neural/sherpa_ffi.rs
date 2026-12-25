//! Optional dynamic `dlopen` loader for Sherpa-ONNX local neural TTS (Kokoro / VITS).
//! Never links at build time and never searches writable user model directories for libraries.

use std::ffi::{CString, c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::asr::sherpa::{SHERPA_LIB_ENV_VAR, SHERPA_LIB_FILENAME};
use crate::error::{VoiceError, VoiceResult};
use crate::models::ModelDirResolver;
use crate::tts_neural::NeuralTtsSynthesizer;

pub const KOKORO_TTS_PACK_DIR: &str = "kokoro-tts-int8";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NeuralTtsPackPaths {
    pub root_dir: PathBuf,
    pub model: PathBuf,
    pub tokens: PathBuf,
    pub voices: Option<PathBuf>,
    pub data_dir: Option<PathBuf>,
    pub lexicon: Option<PathBuf>,
}

impl NeuralTtsPackPaths {
    pub fn discover(resolver: &ModelDirResolver) -> Option<Self> {
        resolver
            .candidate_dirs()
            .into_iter()
            .find_map(|d| Self::from_dir(&d.join(KOKORO_TTS_PACK_DIR)))
    }
    pub fn from_dir(dir: &Path) -> Option<Self> {
        let pick = |ns: &[&str]| ns.iter().map(|n| dir.join(n)).find(|p| p.is_file());
        Some(Self {
            root_dir: dir.to_path_buf(),
            model: pick(&["model.int8.onnx", "model.onnx"])?,
            tokens: pick(&["tokens.txt"])?,
            voices: pick(&["voices.bin"]),
            data_dir: Some(dir.join("espeak-ng-data")).filter(|p| p.is_dir()),
            lexicon: pick(&["lexicon.txt", "lexicon-us-en.txt"]),
        })
    }
}

pub fn parse_speaker_id(voice: Option<&str>) -> i32 {
    let raw = voice.map(str::trim).unwrap_or("");
    if let Ok(id) = raw.parse::<i32>()
        && id >= 0
    {
        return id;
    }
    match raw.to_ascii_lowercase().as_str() {
        "af_bella" | "echo" | "puck" => 1,
        "af_nicole" | "fable" | "charon" => 2,
        "af_sarah" | "onyx" | "kore" => 3,
        "am_adam" | "nova" | "fenrir" => 4,
        "am_michael" | "shimmer" | "leda" => 5,
        _ => 0,
    }
}

fn candidate_lib_paths(res_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::env::var_os(SHERPA_LIB_ENV_VAR)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .into_iter()
        .collect();
    if let Some(r) = res_dir {
        out.push(r.join("lib").join(SHERPA_LIB_FILENAME));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(d) = exe.parent()
    {
        out.extend([
            d.join(SHERPA_LIB_FILENAME),
            d.join("lib").join(SHERPA_LIB_FILENAME),
        ]);
    }
    out.push(PathBuf::from(SHERPA_LIB_FILENAME));
    out
}

#[repr(C)]
struct OfflineTts([u8; 0]);
#[repr(C)]
struct GeneratedAudio([u8; 0]);
#[repr(C)]
pub(crate) struct SherpaOnnxOfflineTtsVitsModelConfig {
    pub model: *const c_char,
    pub lexicon: *const c_char,
    pub tokens: *const c_char,
    pub data_dir: *const c_char,
    pub noise_scale: f32,
    pub noise_scale_w: f32,
    pub length_scale: f32,
    pub dict_dir: *const c_char,
}
#[repr(C)]
pub(crate) struct SherpaOnnxOfflineTtsMatchaModelConfig {
    pub acoustic_model: *const c_char,
    pub vocoder: *const c_char,
    pub lexicon: *const c_char,
    pub tokens: *const c_char,
    pub data_dir: *const c_char,
    pub noise_scale: f32,
    pub length_scale: f32,
    pub dict_dir: *const c_char,
}
#[repr(C)]
pub(crate) struct SherpaOnnxOfflineTtsKokoroModelConfig {
    pub model: *const c_char,
    pub voices: *const c_char,
    pub tokens: *const c_char,
    pub data_dir: *const c_char,
    pub length_scale: f32,
    pub dict_dir: *const c_char,
    pub lexicon: *const c_char,
    pub lang: *const c_char,
}
#[repr(C)]
pub(crate) struct SherpaOnnxOfflineTtsKittenModelConfig {
    pub model: *const c_char,
    pub voices: *const c_char,
    pub tokens: *const c_char,
    pub data_dir: *const c_char,
    pub length_scale: f32,
}
#[repr(C)]
pub(crate) struct SherpaOnnxOfflineTtsZipvoiceModelConfig {
    pub tokens: *const c_char,
    pub encoder: *const c_char,
    pub decoder: *const c_char,
    pub vocoder: *const c_char,
    pub data_dir: *const c_char,
    pub lexicon: *const c_char,
    pub feat_scale: f32,
    pub t_shift: f32,
    pub target_rms: f32,
    pub guidance_scale: f32,
}
#[repr(C)]
pub(crate) struct SherpaOnnxOfflineTtsPocketModelConfig {
    pub lm_flow: *const c_char,
    pub lm_main: *const c_char,
    pub encoder: *const c_char,
    pub decoder: *const c_char,
    pub text_conditioner: *const c_char,
    pub vocab_json: *const c_char,
    pub token_scores_json: *const c_char,
    pub voice_embedding_cache_capacity: i32,
}
#[repr(C)]
pub(crate) struct SherpaOnnxOfflineTtsSupertonicModelConfig {
    pub duration_predictor: *const c_char,
    pub text_encoder: *const c_char,
    pub vector_estimator: *const c_char,
    pub vocoder: *const c_char,
    pub tts_json: *const c_char,
    pub unicode_indexer: *const c_char,
    pub voice_style: *const c_char,
}
#[repr(C)]
pub(crate) struct SherpaOnnxOfflineTtsModelConfig {
    pub vits: SherpaOnnxOfflineTtsVitsModelConfig,
    pub num_threads: i32,
    pub debug: i32,
    pub provider: *const c_char,
    pub matcha: SherpaOnnxOfflineTtsMatchaModelConfig,
    pub kokoro: SherpaOnnxOfflineTtsKokoroModelConfig,
    pub kitten: SherpaOnnxOfflineTtsKittenModelConfig,
    pub zipvoice: SherpaOnnxOfflineTtsZipvoiceModelConfig,
    pub pocket: SherpaOnnxOfflineTtsPocketModelConfig,
    pub supertonic: SherpaOnnxOfflineTtsSupertonicModelConfig,
}
#[repr(C)]
pub(crate) struct SherpaOnnxOfflineTtsConfig {
    pub model: SherpaOnnxOfflineTtsModelConfig,
    pub rule_fsts: *const c_char,
    pub max_num_sentences: i32,
    pub rule_fars: *const c_char,
    pub silence_scale: f32,
}

type ChunkCb = unsafe extern "C" fn(*const f32, i32, *mut c_void) -> i32;
struct SherpaTtsLib {
    #[cfg(unix)]
    handle: *mut c_void,
    create_tts: unsafe extern "C" fn(*const SherpaOnnxOfflineTtsConfig) -> *const OfflineTts,
    destroy_tts: unsafe extern "C" fn(*const OfflineTts),
    sample_rate: unsafe extern "C" fn(*const OfflineTts) -> i32,
    generate_with_cb: unsafe extern "C" fn(
        *const OfflineTts,
        *const c_char,
        i32,
        f32,
        ChunkCb,
        *mut c_void,
    ) -> *const GeneratedAudio,
    destroy_audio: unsafe extern "C" fn(*const GeneratedAudio),
}
unsafe impl Send for SherpaTtsLib {}
unsafe impl Sync for SherpaTtsLib {}
#[cfg(unix)]
impl Drop for SherpaTtsLib {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe { libc::dlclose(self.handle) };
        }
    }
}

impl SherpaTtsLib {
    #[cfg(not(unix))]
    fn load(_: &Path) -> Option<Self> {
        None
    }
    #[cfg(unix)]
    fn load(path: &Path) -> Option<Self> {
        let raw = unsafe {
            libc::dlopen(
                path_to_cstr(path)?.as_ptr(),
                libc::RTLD_LAZY | libc::RTLD_LOCAL,
            )
        };
        if raw.is_null() {
            return None;
        }
        unsafe fn sym<T: Copy>(raw: *mut c_void, name: &'static [u8]) -> Option<T> {
            const { assert!(std::mem::size_of::<T>() == std::mem::size_of::<*mut c_void>()) };
            let p = unsafe { libc::dlsym(raw, name.as_ptr().cast()) };
            (!p.is_null()).then(|| unsafe { std::mem::transmute_copy::<*mut c_void, T>(&p) })
        }
        let loaded = (|| -> Option<Self> {
            let vf: unsafe extern "C" fn() -> *const c_char =
                unsafe { sym(raw, b"SherpaOnnxGetVersionStr\0")? };
            let vp = unsafe { vf() };
            let ver = if vp.is_null() {
                ""
            } else {
                unsafe { std::ffi::CStr::from_ptr(vp) }
                    .to_str()
                    .unwrap_or("")
            };
            if !crate::asr::sherpa_ffi::is_supported_sherpa_version(ver) {
                return None;
            }
            unsafe {
                Some(Self {
                    handle: raw,
                    create_tts: sym(raw, b"SherpaOnnxCreateOfflineTts\0")?,
                    destroy_tts: sym(raw, b"SherpaOnnxDestroyOfflineTts\0")?,
                    sample_rate: sym(raw, b"SherpaOnnxOfflineTtsSampleRate\0")?,
                    generate_with_cb: sym(
                        raw,
                        b"SherpaOnnxOfflineTtsGenerateWithCallbackWithArg\0",
                    )?,
                    destroy_audio: sym(raw, b"SherpaOnnxDestroyOfflineTtsGeneratedAudio\0")?,
                })
            }
        })();
        if loaded.is_none() {
            unsafe { libc::dlclose(raw) };
        }
        loaded
    }
}

struct SendTtsPtr(*const OfflineTts);
unsafe impl Send for SendTtsPtr {}

/// Optional local neural TTS synthesizer backed by `libsherpa-onnx-c-api` and `kokoro-tts-int8`.
pub struct SherpaOnnxNeuralTts {
    tts: Mutex<SendTtsPtr>,
    sample_rate_hz: u32,
    lib: SherpaTtsLib,
}

impl SherpaOnnxNeuralTts {
    pub fn try_load(resolver: &ModelDirResolver, res_dir: Option<&Path>) -> Option<Self> {
        let pack = NeuralTtsPackPaths::discover(resolver)?;
        let lib = candidate_lib_paths(res_dir).into_iter().find_map(|c| {
            let bare = c.parent().is_none_or(|p| p.as_os_str().is_empty());
            (bare || c.is_file())
                .then(|| SherpaTtsLib::load(&c))
                .flatten()
        })?;
        let (m, tok) = (path_to_cstr(&pack.model)?, path_to_cstr(&pack.tokens)?);
        let opt = |p: &Option<PathBuf>| p.as_deref().and_then(path_to_cstr);
        let (voices, data, lex) = (opt(&pack.voices), opt(&pack.data_dir), opt(&pack.lexicon));
        let (prov, emp) = (CString::new("cpu").ok()?, CString::new("").ok()?);
        let e = emp.as_ptr();
        let ptr = |c: &Option<CString>| c.as_ref().map_or(e, |s| s.as_ptr());
        let (dp, lp) = (ptr(&data), ptr(&lex));
        let mut cfg: SherpaOnnxOfflineTtsConfig = unsafe { std::mem::zeroed() };
        (cfg.model.num_threads, cfg.model.provider) = (2, prov.as_ptr());
        (cfg.max_num_sentences, cfg.silence_scale) = (1, 0.2);
        (cfg.rule_fsts, cfg.rule_fars) = (e, e);
        if let Some(ref vc) = voices {
            let k = &mut cfg.model.kokoro;
            (k.model, k.voices, k.tokens, k.data_dir) = (m.as_ptr(), vc.as_ptr(), tok.as_ptr(), dp);
            (k.length_scale, k.dict_dir, k.lexicon, k.lang) = (1.0, e, lp, e);
        } else {
            let v = &mut cfg.model.vits;
            (v.model, v.lexicon, v.tokens, v.data_dir) = (m.as_ptr(), lp, tok.as_ptr(), dp);
            (v.noise_scale, v.noise_scale_w, v.length_scale, v.dict_dir) = (0.667, 0.8, 1.0, e);
        }
        let raw = unsafe { (lib.create_tts)(&cfg) };
        if raw.is_null() {
            return None;
        }
        let sr = unsafe { (lib.sample_rate)(raw) };
        let (tts, sample_rate_hz) = (
            Mutex::new(SendTtsPtr(raw)),
            if sr > 0 { sr as u32 } else { 24_000 },
        );
        Some(Self {
            tts,
            sample_rate_hz,
            lib,
        })
    }
}

impl Drop for SherpaOnnxNeuralTts {
    fn drop(&mut self) {
        if let Ok(mut g) = self.tts.lock()
            && !g.0.is_null()
        {
            unsafe { (self.lib.destroy_tts)(g.0) };
            g.0 = std::ptr::null();
        }
    }
}

struct ChunkCbState<'a>(&'a mut dyn FnMut(&[f32], u32) -> bool, u32, bool);

unsafe extern "C" fn chunk_trampoline(samples: *const f32, n: i32, arg: *mut c_void) -> i32 {
    if samples.is_null() || n <= 0 || arg.is_null() {
        return 1;
    }
    if let Ok(code) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let st = unsafe { &mut *(arg as *mut ChunkCbState<'_>) };
        let keep = (st.0)(
            unsafe { std::slice::from_raw_parts(samples, n as usize) },
            st.1,
        );
        st.2 |= !keep;
        i32::from(keep)
    })) {
        return code;
    }
    unsafe { (*(arg as *mut ChunkCbState<'_>)).2 = true };
    0
}

impl NeuralTtsSynthesizer for SherpaOnnxNeuralTts {
    fn synthesize_chunks(
        &self,
        text: &str,
        voice: Option<&str>,
        speed: f32,
        on_chunk: &mut dyn FnMut(&[f32], u32) -> bool,
    ) -> VoiceResult<()> {
        let ct =
            CString::new(text).map_err(|_| VoiceError::Tts("TTS input contains NUL".into()))?;
        let g = self
            .tts
            .lock()
            .map_err(|_| VoiceError::Tts("Sherpa TTS lock poisoned".into()))?;
        let mut st = ChunkCbState(on_chunk, self.sample_rate_hz, false);
        let p: *mut c_void = (&raw mut st).cast();
        let audio = unsafe {
            (self.lib.generate_with_cb)(
                g.0,
                ct.as_ptr(),
                parse_speaker_id(voice),
                speed,
                chunk_trampoline,
                p,
            )
        };
        if !audio.is_null() {
            unsafe { (self.lib.destroy_audio)(audio) };
            return Ok(());
        }
        st.2.then_some(())
            .ok_or_else(|| VoiceError::Tts("Sherpa-ONNX neural TTS returned null audio".into()))
    }
}

fn path_to_cstr(path: &Path) -> Option<CString> {
    #[cfg(unix)]
    let bytes = std::os::unix::ffi::OsStrExt::as_bytes(path.as_os_str());
    #[cfg(not(unix))]
    let owned = path.to_string_lossy();
    #[cfg(not(unix))]
    let bytes = owned.as_bytes();
    CString::new(bytes).ok()
}
