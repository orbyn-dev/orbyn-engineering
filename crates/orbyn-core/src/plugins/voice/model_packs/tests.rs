use orbyn_voice::models::{SMART_TURN_V3_PACK_ID as ST_ID, VoiceModelManifest};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::error::CoreError;
use crate::plugins::voice::VoiceService;
use crate::testing::TempDir;

use super::{download_pack_into_dir as dl, encode_hex_lower as hex, validate_download_url};

async fn serve_bytes(payload: Vec<u8>) -> (String, tokio::task::JoinHandle<()>) {
    let ln = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = ln.local_addr().expect("addr");
    let h = tokio::spawn(async move {
        while let Ok((mut s, _)) = ln.accept().await {
            let b = payload.clone();
            tokio::spawn(async move {
                let _ = s.read(&mut [0u8; 512]).await;
                let resp = [
                    format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", b.len()).into_bytes(),
                    b,
                ]
                .concat();
                let _ = s.write_all(&resp).await;
                let _ = s.shutdown().await;
            });
        }
    });
    (format!("http://{addr}/model.onnx"), h)
}

fn manifest_for(rel: &str, url: &str, size_bytes: u64, sha256: &str) -> VoiceModelManifest {
    serde_json::from_value(serde_json::json!({
        "schema_version": 1,
        "packs": [{
            "id": ST_ID, "name": "Smart Turn v3", "description": "Test",
            "required": false, "default": false, "approx_size_mb": 9,
            "release_url": "https://example.invalid",
            "files": [{"relative_path": rel, "role": "turn_detector", "url": url, "size_bytes": size_bytes, "sha256": sha256}]
        }]
    }))
    .unwrap()
}

#[tokio::test]
async fn list_and_download_voice_model_packs_verify_sha256_and_reject_tampered_inputs() {
    let tmp = TempDir::new();
    let listed = VoiceService::new(tmp.path())
        .list_voice_model_packs()
        .unwrap();
    let st = listed.packs.iter().find(|p| p.id == ST_ID).unwrap();
    assert!(!st.required && st.approx_size_mb == 9 && st.size_bytes == 8_679_182);
    assert!(matches!(
        listed.active_turn_detector.as_str(),
        "heuristic" | "smart_turn_v3_onnx"
    ));

    let payload = b"synthetic-smart-turn-v3-weights-payload".to_vec();
    let n = payload.len() as u64;
    let (good_sha, bad_sha) = (
        hex(&Sha256::digest(&payload)),
        hex(&Sha256::digest(b"other")),
    );
    let (url, server) = serve_bytes(payload.clone()).await;
    let rel = "smart-turn-v3/smart-turn-v3.2-cpu.onnx";
    let has_parts = |d: &std::path::Path| {
        std::fs::read_dir(d)
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().ends_with(".part"))
    };

    let (ok_dir, bad_dir) = (TempDir::new(), TempDir::new());
    let good = manifest_for(rel, &url, n, &good_sha);
    assert_eq!(dl(&good, ST_ID, ok_dir.path(), true).await.unwrap(), n);
    assert_eq!(std::fs::read(ok_dir.path().join(rel)).unwrap(), payload);
    assert_eq!(dl(&good, ST_ID, ok_dir.path(), true).await.unwrap(), 0);
    assert!(!has_parts(&ok_dir.path().join("smart-turn-v3")));

    for m in [
        manifest_for(rel, &url, n, &bad_sha),
        manifest_for(rel, &url, n - 4, &good_sha),
    ] {
        assert!(matches!(
            dl(&m, ST_ID, bad_dir.path(), true).await,
            Err(CoreError::PackTampered(_))
        ));
    }
    assert!(
        !bad_dir.path().join(rel).exists() && !has_parts(&bad_dir.path().join("smart-turn-v3"))
    );
    let trav = manifest_for("../escape.onnx", &url, n, &good_sha);
    for (m, id, http) in [
        (&good, ST_ID, false),
        (&good, "unknown", true),
        (&trav, ST_ID, true),
    ] {
        assert!(matches!(
            dl(m, id, bad_dir.path(), http).await,
            Err(CoreError::Invalid(_))
        ));
    }

    for host in "localhost|host.local|127.0.0.1|10.0.0.1|172.16.0.1|192.168.1.1|169.254.169.254|0.0.0.0|[::1]|[fc00::1]|[fe80::1]|[::ffff:127.0.0.1]".split('|') {
        let u = reqwest::Url::parse(&format!("https://{host}/m.onnx")).unwrap();
        assert!(validate_download_url(&u, false).is_err(), "{host}");
    }
    assert!(
        validate_download_url(
            &reqwest::Url::parse("https://huggingface.co/a/b.onnx").unwrap(),
            false
        )
        .is_ok()
    );

    #[cfg(unix)]
    {
        let (sym_dir, outside) = (TempDir::new(), TempDir::new());
        std::os::unix::fs::symlink(outside.path(), sym_dir.path().join("smart-turn-v3")).unwrap();
        assert!(matches!(
            dl(&good, ST_ID, sym_dir.path(), true).await,
            Err(CoreError::Invalid(_))
        ));
    }
    server.abort();
}
