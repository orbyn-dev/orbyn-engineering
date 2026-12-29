use super::*;

#[test]
fn f32_to_pcm16_samples_clamps_and_scales() {
    assert_eq!(
        f32_to_pcm16_samples(&[-2.0, -1.0, 0.0, 0.5, 1.0, 2.0]),
        vec![-32_767, -32_767, 0, 16_384, 32_767, 32_767]
    );
}

#[test]
fn speech_availability_ffi_rejects_invalid_and_nul_locales() {
    let nul_err = availability_error("en\0US")
        .expect("locale with interior NUL byte must return an availability error");
    assert!(
        nul_err.contains("interior NUL byte"),
        "expected interior NUL error, got: {nul_err}"
    );
    assert!(matches!(
        OsNativeStream::spawn("test-session", "en\0US"),
        Err(VoiceError::Asr(msg)) if msg.contains("invalid locale")
    ));

    let invalid_err = availability_error("xx-INVALID-LOCALE")
        .expect("invalid locale must return an availability error");
    assert!(
        invalid_err.contains("os_native"),
        "expected os_native runtime error, got: {invalid_err}"
    );

    if let Some(en_err) = availability_error("en-US") {
        assert!(
            en_err.contains("os_native") && !en_err.trim().is_empty(),
            "expected non-empty os_native runtime error, got: {en_err}"
        );
    }
}

#[test]
fn speech_trampoline_delivers_partial_final_and_error_events() {
    let (tx, rx) = mpsc::channel();
    let ctx = Box::into_raw(Box::new(CallbackContext { tx }));
    let partial = CString::new("hello").unwrap();
    let final_txt = CString::new("hello world").unwrap();
    let err_txt = CString::new("permission denied").unwrap();
    let retry_txt = CString::new("Retry").unwrap();

    unsafe {
        speech_event_trampoline(EVENT_PARTIAL, partial.as_ptr(), ctx as *mut c_void);
        speech_event_trampoline(EVENT_FINAL, final_txt.as_ptr(), ctx as *mut c_void);
        speech_event_trampoline(EVENT_NO_SPEECH, std::ptr::null(), ctx as *mut c_void);
        speech_event_trampoline(EVENT_RETRY, retry_txt.as_ptr(), ctx as *mut c_void);
        speech_event_trampoline(EVENT_ERROR, err_txt.as_ptr(), ctx as *mut c_void);
        speech_event_trampoline(EVENT_EOF, std::ptr::null(), ctx as *mut c_void);
        speech_event_trampoline(EVENT_PARTIAL, partial.as_ptr(), std::ptr::null_mut());
        drop(Box::from_raw(ctx));
    }

    assert_eq!(
        rx.try_recv().unwrap(),
        OsNativeBridgeEvent::Partial {
            text: "hello".to_string()
        }
    );
    assert_eq!(
        rx.try_recv().unwrap(),
        OsNativeBridgeEvent::Final {
            text: "hello world".to_string()
        }
    );
    assert_eq!(rx.try_recv().unwrap(), OsNativeBridgeEvent::NoSpeech);
    assert_eq!(
        rx.try_recv().unwrap(),
        OsNativeBridgeEvent::Retry {
            message: "Retry".to_string()
        }
    );
    assert_eq!(
        rx.try_recv().unwrap(),
        OsNativeBridgeEvent::Error {
            message: "permission denied".to_string()
        }
    );
    assert_eq!(rx.try_recv().unwrap(), OsNativeBridgeEvent::Eof);
}

#[test]
fn null_handle_ffi_operations_are_safe_noops() {
    unsafe {
        assert!(!orbyn_macos_speech_push_pcm16(
            std::ptr::null_mut(),
            std::ptr::null(),
            0
        ));
        orbyn_macos_speech_end_audio(std::ptr::null_mut());
        orbyn_macos_speech_cancel(std::ptr::null_mut());
        orbyn_macos_speech_destroy(std::ptr::null_mut());
    }
}
