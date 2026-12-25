//! Dynamic `dlopen`/`dlsym` ONNX Runtime C API v1 (`onnxruntime_c_api.h`) session wrapper.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::Path;

use crate::error::VoiceResult;

use super::mel::{WHISPER_MEL_LEN, WHISPER_N_FRAMES, WHISPER_N_MELS};
use super::smart_turn_onnx::{candidate_onnxruntime_paths, normalize_completion_score, rt_err};

type Ptr = *mut c_void;
type CPtr = *const c_void;
type RelFn = unsafe extern "C" fn(Ptr);
type ErrFn = unsafe extern "C" fn(CPtr) -> *const c_char;
type BaseFn = unsafe extern "C" fn() -> *const OrtApiBase;
type EnvFn = unsafe extern "C" fn(c_int, *const c_char, *mut Ptr) -> Ptr;
type OptsFn = unsafe extern "C" fn(*mut Ptr) -> Ptr;
type ThrFn = unsafe extern "C" fn(Ptr, c_int) -> Ptr;
type SessFn = unsafe extern "C" fn(CPtr, *const c_char, CPtr, *mut Ptr) -> Ptr;
type MemFn = unsafe extern "C" fn(c_int, c_int, *mut Ptr) -> Ptr;
type NameFn = unsafe extern "C" fn(CPtr, usize, Ptr, *mut *mut c_char) -> Ptr;
type FreeFn = unsafe extern "C" fn(Ptr, Ptr) -> Ptr;
type TensorFn = unsafe extern "C" fn(CPtr, Ptr, usize, *const i64, usize, c_int, *mut Ptr) -> Ptr;
type RunFn = unsafe extern "C" fn(
    Ptr,
    CPtr,
    *const *const c_char,
    *const CPtr,
    usize,
    *const *const c_char,
    usize,
    *mut Ptr,
) -> Ptr;
type ShapeFn = unsafe extern "C" fn(CPtr, *mut Ptr) -> Ptr;
type CountFn = unsafe extern "C" fn(CPtr, *mut usize) -> Ptr;
type DataFn = unsafe extern "C" fn(Ptr, *mut Ptr) -> Ptr;

// Verified `struct OrtApi` slot indices in `onnxruntime_c_api.h` API v1 (append-only ABI).
const SLOTS: &[usize] = &[
    2, 3, 7, 9, 10, 24, 37, 49, 51, 64, 65, 69, 76, 78, 92, 93, 94, 95, 96, 99, 100,
];

#[repr(C)]
struct OrtApiBase {
    get_api: unsafe extern "C" fn(u32) -> *const CPtr,
    _ver: unsafe extern "C" fn() -> *const c_char,
}

pub(crate) struct OrtRuntimeSession {
    dl: Ptr,
    tbl: *const CPtr,
    env: Ptr,
    sess: Ptr,
    mem: Ptr,
    in_name: CString,
    out_name: CString,
}

// SAFETY: Serialized behind a `Mutex` in `DynamicOnnxSmartTurn`; all handles released in `Drop`.
unsafe impl Send for OrtRuntimeSession {}

impl Drop for OrtRuntimeSession {
    fn drop(&mut self) {
        unsafe {
            for (p, s) in [(self.mem, 94), (self.sess, 95), (self.env, 92)] {
                if !p.is_null() {
                    (self.f::<RelFn>(s))(p);
                }
            }
            if !self.dl.is_null() {
                libc::dlclose(self.dl);
            }
        }
    }
}

impl OrtRuntimeSession {
    unsafe fn f<T: Copy>(&self, idx: usize) -> T {
        unsafe { std::mem::transmute_copy(&*self.tbl.add(idx)) }
    }

    fn rel_status(&self, st: Ptr) {
        if !st.is_null() {
            unsafe { (self.f::<RelFn>(93))(st) };
        }
    }

    fn check(&self, st: Ptr, ctx: &str) -> VoiceResult<()> {
        if st.is_null() {
            return Ok(());
        }
        let msg = unsafe {
            let p = (self.f::<ErrFn>(2))(st);
            let s = if p.is_null() {
                "unknown".into()
            } else {
                CStr::from_ptr(p).to_string_lossy().into_owned()
            };
            self.rel_status(st);
            s
        };
        Err(rt_err(format!("ONNX Runtime {ctx}: {msg}")))
    }

    pub(crate) fn load(model_path: &Path) -> VoiceResult<Self> {
        use std::os::unix::ffi::OsStrExt;
        let c_model = CString::new(model_path.as_os_str().as_bytes())
            .map_err(|_| rt_err("model path contains NUL"))?;
        let dl = candidate_onnxruntime_paths(model_path)
            .into_iter()
            .filter_map(|p| CString::new(p.as_os_str().as_bytes()).ok())
            .find_map(|c| {
                let h = unsafe { libc::dlopen(c.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL) };
                (!h.is_null()).then_some(h)
            })
            .ok_or_else(|| rt_err("libonnxruntime shared library not found"))?;
        let sym = unsafe { libc::dlsym(dl, c"OrtGetApiBase".as_ptr()) };
        let tbl = (!sym.is_null())
            .then(|| unsafe {
                let base = (std::mem::transmute_copy::<Ptr, BaseFn>(&sym))();
                (!base.is_null()).then(|| ((*base).get_api)(1))
            })
            .flatten()
            .unwrap_or(std::ptr::null());
        if tbl.is_null() || SLOTS.iter().any(|&i| unsafe { (*tbl.add(i)).is_null() }) {
            unsafe { libc::dlclose(dl) };
            return Err(rt_err("OrtGetApiBase()->GetApi(1) incomplete"));
        }
        let mut st = Self {
            dl,
            tbl,
            env: std::ptr::null_mut(),
            sess: std::ptr::null_mut(),
            mem: std::ptr::null_mut(),
            in_name: CString::new("input_features").expect("static"),
            out_name: CString::new("logits").expect("static"),
        };
        let mut opts = std::ptr::null_mut();
        let (f_env, f_opts, f_thr, f_sess, f_mem): (EnvFn, OptsFn, ThrFn, SessFn, MemFn) =
            unsafe { (st.f(3), st.f(10), st.f(24), st.f(7), st.f(69)) };
        let s = unsafe { f_env(2, c"orbyn-smart-turn".as_ptr(), &mut st.env) };
        st.check(s, "CreateEnv")?;
        st.check(unsafe { f_opts(&mut opts) }, "CreateSessionOptions")?;
        let r = st
            .check(unsafe { f_thr(opts, 1) }, "SetIntraOpNumThreads")
            .and_then(|()| {
                let s = unsafe { f_sess(st.env, c_model.as_ptr(), opts, &mut st.sess) };
                st.check(s, "CreateSession")
            });
        unsafe { (st.f::<RelFn>(100))(opts) };
        r?;
        let s = unsafe { f_mem(1, 0, &mut st.mem) };
        st.check(s, "CreateCpuMemoryInfo")?;
        st.discover_output_name();
        Ok(st)
    }

    fn discover_output_name(&mut self) {
        let (mut alloc, mut out_p) = (std::ptr::null_mut(), std::ptr::null_mut());
        let st = unsafe { (self.f::<OptsFn>(78))(&mut alloc) };
        if !st.is_null() {
            return self.rel_status(st);
        }
        let nst = unsafe { (self.f::<NameFn>(37))(self.sess, 0, alloc, &mut out_p) };
        if !nst.is_null() {
            return self.rel_status(nst);
        }
        if !out_p.is_null() {
            if let Ok(s) = unsafe { CStr::from_ptr(out_p) }.to_str()
                && let Ok(c) = CString::new(s)
            {
                self.out_name = c;
            }
            self.rel_status(unsafe { (self.f::<FreeFn>(76))(alloc, out_p.cast()) });
        }
    }

    pub(crate) fn run_mel(&mut self, mel: &[f32]) -> VoiceResult<f32> {
        if mel.len() != WHISPER_MEL_LEN {
            return Err(rt_err(format!("expected {WHISPER_MEL_LEN} mel elements")));
        }
        let shape = [1i64, WHISPER_N_MELS as i64, WHISPER_N_FRAMES as i64];
        let mut buf = mel.to_vec();
        let (mut in_v, mut out_v) = (std::ptr::null_mut(), std::ptr::null_mut());
        let ts = unsafe {
            (self.f::<TensorFn>(49))(
                self.mem,
                buf.as_mut_ptr().cast(),
                std::mem::size_of_val(buf.as_slice()),
                shape.as_ptr(),
                3,
                1,
                &mut in_v,
            )
        };
        self.check(ts, "CreateTensorWithDataAsOrtValue")?;
        let (in_n, ins, out_n) = (
            [self.in_name.as_ptr()],
            [in_v as CPtr],
            [self.out_name.as_ptr()],
        );
        let rs = unsafe {
            (self.f::<RunFn>(9))(
                self.sess,
                std::ptr::null(),
                in_n.as_ptr(),
                ins.as_ptr(),
                1,
                out_n.as_ptr(),
                1,
                &mut out_v,
            )
        };
        unsafe { (self.f::<RelFn>(96))(in_v) };
        drop(buf);
        self.check(rs, "Run")?;
        let val = (|| -> VoiceResult<f32> {
            if out_v.is_null() {
                return Err(rt_err("ONNX Run returned null output"));
            }
            let (mut info, mut count, mut data) =
                (std::ptr::null_mut(), 0usize, std::ptr::null_mut());
            self.check(
                unsafe { (self.f::<ShapeFn>(65))(out_v, &mut info) },
                "GetTensorTypeAndShape",
            )?;
            let cst = unsafe { (self.f::<CountFn>(64))(info, &mut count) };
            unsafe { (self.f::<RelFn>(99))(info) };
            self.check(cst, "GetTensorShapeElementCount")?;
            self.check(
                unsafe { (self.f::<DataFn>(51))(out_v, &mut data) },
                "GetTensorMutableData",
            )?;
            if count == 0 || data.is_null() {
                return Err(rt_err("ONNX output tensor is empty"));
            }
            Ok(unsafe { std::slice::from_raw_parts(data.cast::<f32>(), count) }[0])
        })();
        if !out_v.is_null() {
            unsafe { (self.f::<RelFn>(96))(out_v) };
        }
        val.and_then(normalize_completion_score)
    }
}
