use tokio::io::BufReader;

use super::*;
use crate::types::{PointerButton, Rect};

#[test]
fn constant_time_eq_compares_values_and_lengths() {
    assert!(constant_time_eq(b"", b""));
    assert!(constant_time_eq(b"secret-token-123", b"secret-token-123"));
    assert!(!constant_time_eq(b"secret-token-123", b"secret-token-124"));
    assert!(!constant_time_eq(b"secret-token", b"secret-token-123"));
    assert!(!constant_time_eq(b"secret-token-123", b"secret-token"));
    assert!(!constant_time_eq(b"", b"a"));
}

#[test]
fn request_and_response_envelopes_round_trip() {
    let req = HelperRequestEnvelope::new(
        7,
        HelperRequest::Pointer {
            window_id: 42,
            action: PointerAction::Click {
                x: 500.0,
                y: 250.0,
                button: PointerButton::Left,
                click_count: 1,
            },
        },
    );
    let encoded = encode_ndjson_line(&req, MAX_HELPER_FRAME_BYTES).expect("encode request");
    assert!(encoded.ends_with(b"\n"));
    let decoded: HelperRequestEnvelope =
        serde_json::from_slice(&encoded[..encoded.len() - 1]).expect("decode request");
    assert_eq!(decoded, req);

    let event = HelperResponseEnvelope::Event {
        event: HelperEvent::PausedByHuman {
            reason: "Paused — you took control".to_owned(),
            delta_px: Some(24.5),
        },
    };
    let ev_json = serde_json::to_string(&event).expect("serialize event");
    let ev_decoded: HelperResponseEnvelope =
        serde_json::from_str(&ev_json).expect("deserialize event");
    assert_eq!(ev_decoded, event);

    let resp = HelperResponseEnvelope::Response {
        id: 7,
        result: HelperResult::ok(HelperPayload::Window(NativeWindow {
            id: 42,
            app_id: "com.apple.TextEdit".to_owned(),
            pid: 99,
            title: "Notes".to_owned(),
            bounds: Rect::new(0.0, 0.0, 800.0, 600.0),
            is_focused: true,
            is_minimized: false,
        })),
    };
    let resp_json = serde_json::to_string(&resp).expect("serialize response");
    let resp_decoded: HelperResponseEnvelope =
        serde_json::from_str(&resp_json).expect("deserialize response");
    assert_eq!(resp_decoded, resp);
}

#[test]
fn computer_error_round_trips_all_variants() {
    let samples = vec![
        ComputerError::UnsupportedPlatform("linux".to_owned()),
        ComputerError::PermissionDenied {
            permission: "accessibility".to_owned(),
            detail: "grant access".to_owned(),
        },
        ComputerError::AppNotFound("com.example.Missing".to_owned()),
        ComputerError::WindowNotFound(999),
        ComputerError::ElementNotFound {
            snapshot_id: "snap-1".to_owned(),
            element_id: "snap-1:2".to_owned(),
        },
        ComputerError::StaleSnapshot {
            window_id: 42,
            expected: "snap-2".to_owned(),
            actual: "snap-1".to_owned(),
        },
        ComputerError::InvalidCoordinates("out of bounds".to_owned()),
        ComputerError::InvalidInput("empty".to_owned()),
        ComputerError::ImageError("png failed".to_owned()),
        ComputerError::ClipboardError("restore refused".to_owned()),
        ComputerError::PlatformError("cg error".to_owned()),
    ];

    for err in samples {
        let expected_display = err.to_string();
        let wire = HelperResult::from_computer_error(err);
        let json = serde_json::to_string(&wire).expect("serialize error");
        let parsed: HelperResult = serde_json::from_str(&json).expect("deserialize error");
        match parsed {
            HelperResult::Err {
                kind,
                message,
                detail,
            } => {
                let recovered = HelperResult::into_computer_error(kind, message, detail);
                assert_eq!(recovered.to_string(), expected_display);
            }
            HelperResult::Ok { .. } => panic!("expected error variant"),
        }
    }
}

#[tokio::test]
async fn read_bounded_line_enforces_limit_without_buffering_oversized_payload() {
    let data = b"hello\nworld\r\n";
    let mut reader = BufReader::new(&data[..]);
    assert_eq!(
        read_bounded_line(&mut reader, 16).await.expect("line 1"),
        Some("hello".to_owned())
    );
    assert_eq!(
        read_bounded_line(&mut reader, 16).await.expect("line 2"),
        Some("world".to_owned())
    );
    assert_eq!(read_bounded_line(&mut reader, 16).await.expect("eof"), None);

    let oversized = vec![b'x'; 256];
    let mut reader = BufReader::new(&oversized[..]);
    let err = read_bounded_line(&mut reader, 64)
        .await
        .expect_err("must reject oversized frame");
    assert!(matches!(
        err,
        FrameReadError::FrameTooLarge { max_bytes: 64 }
    ));
}
