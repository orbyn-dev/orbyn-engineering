//! Dynamic `dlopen`/`dlsym` ONNX Runtime C API v1 (`onnxruntime_c_api.h`) session wrapper.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::{Mutex, OnceLock};

use crate::error::VoiceResult;

use super::mel::{WHISPER_MEL_LEN, WHISPER_N_FRAMES, WHISPER_N_MELS};
use super::smart_turn_onnx::{candidate_onnxruntime_paths, normalize_completion_score, rt_err};

type Ptr = *mut c_void;
type CPtr = *const c_void;
type RelFn = unsafe extern "C" fn(Ptr);
type OutFn = unsafe extern "C" fn(*mut Ptr) -> Ptr;
type GetFn = unsafe extern "C" fn(CPtr, *mut Ptr) -> Ptr;

// Verified `struct OrtApi` slot indices in `onnxruntime_c_api.h` API v1 (append-only ABI).
const SLOTS: &[usize] = &[
    2, 3, 7, 9, 10, 24, 37, 49, 51, 60, 64, 65, 69, 76, 78, 92, 93, 94, 95, 96, 99, 100,
];
const ONNX_TENSOR_FLOAT: c_int = 1;

#[repr(C)]
struct OrtApiBase {
    get_api: unsafe extern "C" fn(u32) -> *const CPtr,
    _ver: unsafe extern "C" fn() -> *const c_char,
}

#[derive(Clone, Copy)]
struct OrtTbl(*const CPtr);
// SAFETY: Process-lifetime `dlopen` handle (never `dlclose`d) and read-only `OrtApi` vtable.
unsafe impl Send for OrtTbl {}
unsafe impl Sync for OrtTbl {}

static ORT_LIB: OnceLock<OrtTbl> = OnceLock::new();
static ORT_LOCK: Mutex<()> = Mutex::new(());

fn load_ort_lib(res_dir: Option<&Path>) -> VoiceResult<*const CPtr> {
    if let Some(&c) = ORT_LIB.get() {
        return Ok(c.0);
    }
    let _g = ORT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(&c) = ORT_LIB.get() {
        return Ok(c.0);
    }
    let dl = candidate_onnxruntime_paths(res_dir)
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
            let f: unsafe extern "C" fn() -> *const OrtApiBase = std::mem::transmute_copy(&sym);
            let b = f();
            (!b.is_null()).then(|| ((*b).get_api)(1))
        })
        .flatten()
        .unwrap_or(null());
    if tbl.is_null() || SLOTS.iter().any(|&i| unsafe { (*tbl.add(i)).is_null() }) {
        unsafe { libc::dlclose(dl) };
        return Err(rt_err("OrtGetApiBase()->GetApi(1) incomplete"));
    }
    let _ = ORT_LIB.set(OrtTbl(tbl));
    Ok(tbl)
}

pub(crate) fn is_onnxruntime_available(res_dir: Option<&Path>) -> bool {
    load_ort_lib(res_dir).is_ok()
}

pub(crate) struct OrtRuntimeSession {
    tbl: *const CPtr,
    env: Ptr,
    sess: Ptr,
    mem: Ptr,
    in_name: CString,
    out_name: CString,
}
// SAFETY: Serialized behind `Mutex`; ORT objects freed in `Drop` while `dl` stays cached.
unsafe impl Send for OrtRuntimeSession {}

impl Drop for OrtRuntimeSession {
    fn drop(&mut self) {
        for (p, s) in [(self.mem, 94), (self.sess, 95), (self.env, 92)] {
            if !p.is_null() {
                unsafe { (self.f::<RelFn>(s))(p) };
            }
        }
    }
}

impl OrtRuntimeSession {
    unsafe fn f<T: Copy>(&self, i: usize) -> T {
        unsafe { std::mem::transmute_copy(&*self.tbl.add(i)) }
    }
    fn rel(&self, st: Ptr) {
        if !st.is_null() {
            unsafe { (self.f::<RelFn>(93))(st) };
        }
    }
    fn chk(&self, st: Ptr, ctx: &str) -> VoiceResult<()> {
        if st.is_null() {
            return Ok(());
        }
        let msg = unsafe {
            let p = (self.f::<unsafe extern "C" fn(CPtr) -> *const c_char>(2))(st);
            let s = if p.is_null() {
                "unknown".into()
            } else {
                CStr::from_ptr(p).to_string_lossy().into_owned()
            };
            self.rel(st);
            s
        };
        Err(rt_err(format!("ONNX {ctx}: {msg}")))
    }

    pub(crate) fn load(model: &Path, res_dir: Option<&Path>) -> VoiceResult<Self> {
        type EnvF = unsafe extern "C" fn(c_int, *const c_char, *mut Ptr) -> Ptr;
        type ThrF = unsafe extern "C" fn(Ptr, c_int) -> Ptr;
        type SesF = unsafe extern "C" fn(CPtr, *const c_char, CPtr, *mut Ptr) -> Ptr;
        type MemF = unsafe extern "C" fn(c_int, c_int, *mut Ptr) -> Ptr;
        let cm = CString::new(model.as_os_str().as_bytes()).map_err(|_| rt_err("NUL in path"))?;
        let mut st = Self {
            tbl: load_ort_lib(res_dir)?,
            env: null_mut(),
            sess: null_mut(),
            mem: null_mut(),
            in_name: CString::new("input_features").expect("static"),
            out_name: CString::new("logits").expect("static"),
        };
        let mut opts = null_mut();
        let s = unsafe { (st.f::<EnvF>(3))(2, c"orbyn-smart-turn".as_ptr(), &mut st.env) };
        st.chk(s, "Env")?;
        st.chk(unsafe { (st.f::<OutFn>(10))(&mut opts) }, "Opts")?;
        let s_thr = unsafe { (st.f::<ThrF>(24))(opts, 1) };
        let r = st.chk(s_thr, "Thr").and_then(|()| {
            let s_ses = unsafe { (st.f::<SesF>(7))(st.env, cm.as_ptr(), opts, &mut st.sess) };
            st.chk(s_ses, "Sess")
        });
        unsafe { (st.f::<RelFn>(100))(opts) };
        r?;
        let s_mem = unsafe { (st.f::<MemF>(69))(1, 0, &mut st.mem) };
        st.chk(s_mem, "Mem")?;
        let (mut alloc, mut op) = (null_mut(), null_mut());
        let s1 = unsafe { (st.f::<OutFn>(78))(&mut alloc) };
        if !s1.is_null() {
            st.rel(s1);
            return Ok(st);
        }
        type NmF = unsafe extern "C" fn(CPtr, usize, Ptr, *mut *mut c_char) -> Ptr;
        type FrF = unsafe extern "C" fn(Ptr, Ptr) -> Ptr;
        let s2 = unsafe { (st.f::<NmF>(37))(st.sess, 0, alloc, &mut op) };
        if !s2.is_null() {
            st.rel(s2);
        } else if !op.is_null() {
            if let Ok(s) = unsafe { CStr::from_ptr(op) }.to_str()
                && let Ok(c) = CString::new(s)
            {
                st.out_name = c;
            }
            st.rel(unsafe { (st.f::<FrF>(76))(alloc, op.cast()) });
        }
        Ok(st)
    }

    pub(crate) fn run_mel(&mut self, mel: &[f32]) -> VoiceResult<f32> {
        if mel.len() != WHISPER_MEL_LEN {
            return Err(rt_err(format!("expected {WHISPER_MEL_LEN} mel elements")));
        }
        type Tfn =
            unsafe extern "C" fn(CPtr, Ptr, usize, *const i64, usize, c_int, *mut Ptr) -> Ptr;
        type Rfn = unsafe extern "C" fn(
            Ptr,
            CPtr,
            *const *const c_char,
            *const CPtr,
            usize,
            *const *const c_char,
            usize,
            *mut Ptr,
        ) -> Ptr;
        type Efn = unsafe extern "C" fn(CPtr, *mut c_int) -> Ptr;
        type Cfn = unsafe extern "C" fn(CPtr, *mut usize) -> Ptr;
        let shape = [1i64, WHISPER_N_MELS as i64, WHISPER_N_FRAMES as i64];
        let mut buf = mel.to_vec();
        let (mut iv, mut ov) = (null_mut(), null_mut());
        let (nb, p) = (
            std::mem::size_of_val(buf.as_slice()),
            buf.as_mut_ptr().cast(),
        );
        let (ft, fr): (Tfn, Rfn) = unsafe { (self.f(49), self.f(9)) };
        let sp = shape.as_ptr();
        let ts = unsafe { ft(self.mem, p, nb, sp, 3, ONNX_TENSOR_FLOAT, &mut iv) };
        self.chk(ts, "Tensor")?;
        let (i_n, ins, o_n) = (
            [self.in_name.as_ptr()],
            [iv as CPtr],
            [self.out_name.as_ptr()],
        );
        let rs = unsafe {
            fr(
                self.sess,
                null(),
                i_n.as_ptr(),
                ins.as_ptr(),
                1,
                o_n.as_ptr(),
                1,
                &mut ov,
            )
        };
        unsafe { (self.f::<RelFn>(96))(iv) };
        drop(buf);
        self.chk(rs, "Run")?;
        let res = (|| -> VoiceResult<f32> {
            if ov.is_null() {
                return Err(rt_err("ONNX Run returned null output"));
            }
            let (mut info, mut dt, mut cnt, mut data) = (null_mut(), 0, 0usize, null_mut());
            self.chk(unsafe { (self.f::<GetFn>(65))(ov, &mut info) }, "Shape")?;
            let st = unsafe { (self.f::<Efn>(60))(info, &mut dt) };
            let sc = if st.is_null() {
                unsafe { (self.f::<Cfn>(64))(info, &mut cnt) }
            } else {
                null_mut()
            };
            unsafe { (self.f::<RelFn>(99))(info) };
            self.chk(st, "ElemType")?;
            self.chk(sc, "ElemCount")?;
            if dt != ONNX_TENSOR_FLOAT {
                return Err(rt_err(format!("unexpected ONNX output dtype {dt}")));
            }
            self.chk(unsafe { (self.f::<GetFn>(51))(ov, &mut data) }, "Data")?;
            let aligned = (data as usize).is_multiple_of(std::mem::align_of::<f32>());
            if cnt == 0 || data.is_null() || !aligned {
                return Err(rt_err("ONNX output tensor empty or misaligned"));
            }
            Ok(unsafe { std::slice::from_raw_parts(data.cast::<f32>(), cnt) }[0])
        })();
        if !ov.is_null() {
            unsafe { (self.f::<RelFn>(96))(ov) };
        }
        res.and_then(normalize_completion_score)
    }
}
