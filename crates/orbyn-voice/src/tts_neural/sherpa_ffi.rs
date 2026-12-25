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
        let pick = |names: &[&str]| names.iter().map(|n| dir.join(n)).find(|p| p.is_file());
        let model = pick(&["model.int8.onnx", "model.onnx"])?;
        let tokens = pick(&["tokens.txt"])?;
        Some(Self {
            root_dir: dir.to_path_buf(),
            model,
            tokens,
            voices: pick(&["voices.bin"]),
            data_dir: Some(dir.join("espeak-ng-data")).filter(|p| p.is_dir()),
            lexicon: pick(&["lexicon.txt", "lexicon-us-en.txt"]),
        })
    }
}

pub fn parse_speaker_id(voice: Option<&str>) -> i32 {
    let Some(raw) = voice.map(str::trim).filter(|v| !v.is_empty()) else {
        return 0;
    };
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

fn candidate_lib_paths(app_resources_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::env::var_os(SHERPA_LIB_ENV_VAR)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .into_iter()
        .collect();
    if let Some(r) = app_resources_dir {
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
struct OfflineTtsCfg {
    vits: ([*const c_char; 4], [f32; 3], *const c_char),
    num_threads: i32,
    debug: i32,
    provider: *const c_char,
    _matcha: ([*const c_char; 5], [f32; 2], *const c_char),
    kokoro: ([*const c_char; 4], f32, [*const c_char; 3]),
    _kitten: ([*const c_char; 4], f32),
    _zipvoice: ([*const c_char; 6], [f32; 4]),
    _pocket: [*const c_char; 7],
    _supertonic: [*const c_char; 7],
    rule_fsts: *const c_char,
    max_num_sentences: i32,
    rule_fars: *const c_char,
    silence_scale: f32,
}

type ChunkCb = unsafe extern "C" fn(*const f32, i32, *mut c_void) -> i32;
type CreateTtsFn = unsafe extern "C" fn(*const OfflineTtsCfg) -> *const OfflineTts;
type DestroyTtsFn = unsafe extern "C" fn(*const OfflineTts);
type SampleRateFn = unsafe extern "C" fn(*const OfflineTts) -> i32;
type GenCbFn = unsafe extern "C" fn(
    *const OfflineTts,
    *const c_char,
    i32,
    f32,
    ChunkCb,
    *mut c_void,
) -> *const GeneratedAudio;
type DestroyAudioFn = unsafe extern "C" fn(*const GeneratedAudio);

struct SherpaTtsLib {
    #[cfg(unix)]
    handle: *mut c_void,
    create_tts: CreateTtsFn,
    destroy_tts: DestroyTtsFn,
    sample_rate: SampleRateFn,
    generate_with_cb: GenCbFn,
    destroy_audio: DestroyAudioFn,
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

#[cfg(unix)]
impl SherpaTtsLib {
    fn load(path: &Path) -> Option<Self> {
        use std::ffi::CStr;
        use std::os::unix::ffi::OsStrExt;
        let c_path = CString::new(path.as_os_str().as_bytes()).ok()?;
        let raw = unsafe { libc::dlopen(c_path.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL) };
        if raw.is_null() {
            return None;
        }
        let sym = |name: &'static [u8]| -> Option<*mut c_void> {
            let p = unsafe { libc::dlsym(raw, name.as_ptr().cast()) };
            (!p.is_null()).then_some(p)
        };
        let loaded = (|| -> Option<Self> {
            let get_ver: unsafe extern "C" fn() -> *const c_char =
                unsafe { std::mem::transmute(sym(b"SherpaOnnxGetVersionStr\0")?) };
            let vp = unsafe { get_ver() };
            let ver = if vp.is_null() {
                ""
            } else {
                unsafe { CStr::from_ptr(vp) }.to_str().unwrap_or("")
            };
            if !crate::asr::sherpa_ffi::is_supported_sherpa_version(ver) {
                return None;
            }
            macro_rules! s {
                ($t:ty, $n:literal) => {
                    unsafe { std::mem::transmute::<*mut c_void, $t>(sym($n)?) }
                };
            }
            Some(Self {
                handle: raw,
                create_tts: s!(CreateTtsFn, b"SherpaOnnxCreateOfflineTts\0"),
                destroy_tts: s!(DestroyTtsFn, b"SherpaOnnxDestroyOfflineTts\0"),
                sample_rate: s!(SampleRateFn, b"SherpaOnnxOfflineTtsSampleRate\0"),
                generate_with_cb: s!(
                    GenCbFn,
                    b"SherpaOnnxOfflineTtsGenerateWithCallbackWithArg\0"
                ),
                destroy_audio: s!(
                    DestroyAudioFn,
                    b"SherpaOnnxDestroyOfflineTtsGeneratedAudio\0"
                ),
            })
        })();
        if loaded.is_none() {
            unsafe { libc::dlclose(raw) };
        }
        loaded
    }
}

#[cfg(not(unix))]
impl SherpaTtsLib {
    fn load(_path: &Path) -> Option<Self> {
        None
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
    pub fn try_load(resolver: &ModelDirResolver, app_resources_dir: Option<&Path>) -> Option<Self> {
        let pack = NeuralTtsPackPaths::discover(resolver)?;
        let lib = candidate_lib_paths(app_resources_dir)
            .into_iter()
            .find_map(|c| {
                let bare = c.parent().is_none_or(|p| p.as_os_str().is_empty());
                (bare || c.is_file())
                    .then(|| SherpaTtsLib::load(&c))
                    .flatten()
            })?;
        let (model, tokens) = (path_to_cstr(&pack.model)?, path_to_cstr(&pack.tokens)?);
        let (voices, data_dir, lexicon) = (
            pack.voices.as_deref().and_then(path_to_cstr),
            pack.data_dir.as_deref().and_then(path_to_cstr),
            pack.lexicon.as_deref().and_then(path_to_cstr),
        );
        let (provider, empty) = (CString::new("cpu").ok()?, CString::new("").ok()?);
        let (e, dp, lp) = (
            empty.as_ptr(),
            data_dir.as_ref().map_or(empty.as_ptr(), |c| c.as_ptr()),
            lexicon.as_ref().map_or(empty.as_ptr(), |c| c.as_ptr()),
        );
        let mut cfg: OfflineTtsCfg = unsafe { std::mem::zeroed() };
        cfg.num_threads = 2;
        cfg.provider = provider.as_ptr();
        cfg.max_num_sentences = 1;
        cfg.silence_scale = 0.2;
        cfg.rule_fsts = e;
        cfg.rule_fars = e;
        if let Some(ref vc) = voices {
            cfg.kokoro = (
                [model.as_ptr(), vc.as_ptr(), tokens.as_ptr(), dp],
                1.0,
                [e, lp, e],
            );
        } else {
            cfg.vits = (
                [model.as_ptr(), lp, tokens.as_ptr(), dp],
                [0.667, 0.8, 1.0],
                e,
            );
        }
        let raw_tts = unsafe { (lib.create_tts)(&cfg) };
        if raw_tts.is_null() {
            return None;
        }
        let sr = unsafe { (lib.sample_rate)(raw_tts) };
        Some(Self {
            tts: Mutex::new(SendTtsPtr(raw_tts)),
            sample_rate_hz: if sr > 0 { sr as u32 } else { 24_000 },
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

struct ChunkCbState<'a>(&'a mut dyn FnMut(&[f32], u32) -> bool, u32);

unsafe extern "C" fn chunk_trampoline(samples: *const f32, n: i32, arg: *mut c_void) -> i32 {
    if samples.is_null() || n <= 0 || arg.is_null() {
        return 1;
    }
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let st = unsafe { &mut *(arg as *mut ChunkCbState<'_>) };
        let slice = unsafe { std::slice::from_raw_parts(samples, n as usize) };
        i32::from((st.0)(slice, st.1))
    }))
    .unwrap_or(0)
}

impl NeuralTtsSynthesizer for SherpaOnnxNeuralTts {
    fn synthesize_chunks(
        &self,
        text: &str,
        voice: Option<&str>,
        speed: f32,
        on_chunk: &mut dyn FnMut(&[f32], u32) -> bool,
    ) -> VoiceResult<()> {
        let c_text =
            CString::new(text).map_err(|_| VoiceError::Tts("TTS input contains NUL".into()))?;
        let guard = self
            .tts
            .lock()
            .map_err(|_| VoiceError::Tts("Sherpa TTS lock poisoned".into()))?;
        let mut st = ChunkCbState(on_chunk, self.sample_rate_hz);
        let audio = unsafe {
            (self.lib.generate_with_cb)(
                guard.0,
                c_text.as_ptr(),
                parse_speaker_id(voice),
                speed,
                chunk_trampoline,
                (&raw mut st).cast(),
            )
        };
        if !audio.is_null() {
            unsafe { (self.lib.destroy_audio)(audio) };
        }
        Ok(())
    }
}

fn path_to_cstr(path: &Path) -> Option<CString> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        CString::new(path.as_os_str().as_bytes()).ok()
    }
    #[cfg(not(unix))]
    {
        CString::new(path.to_string_lossy().as_bytes()).ok()
    }
}
