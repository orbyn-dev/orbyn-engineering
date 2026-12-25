use orbyn_voice::models::{
    SMART_TURN_V3_PACK_ID, VoiceModelFile, VoiceModelManifest, VoiceModelPack,
};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::error::CoreError;
use crate::plugins::voice::VoiceService;
use crate::testing::TempDir;

use super::{download_pack_into_dir, encode_hex_lower};

async fn serve_bytes(payload: Vec<u8>) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let handle = tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let body = payload.clone();
            tokio::spawn(async move {
                let _ = s.read(&mut [0u8; 1024]).await;
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = s.write_all(hdr.as_bytes()).await;
                let _ = s.write_all(&body).await;
                let _ = s.shutdown().await;
            });
        }
    });
    (format!("http://{addr}/model.onnx"), handle)
}

fn manifest_for(rel: &str, url: &str, size_bytes: u64, sha256: &str) -> VoiceModelManifest {
    VoiceModelManifest {
        schema_version: 1,
        packs: vec![VoiceModelPack {
            id: SMART_TURN_V3_PACK_ID.into(),
            name: "Smart Turn v3".into(),
            description: "Test".into(),
            required: false,
            default: false,
            approx_size_mb: 9,
            release_url: "https://example.invalid".into(),
            files: vec![VoiceModelFile {
                relative_path: rel.into(),
                role: "turn_detector".into(),
                url: url.into(),
                size_bytes,
                sha256: sha256.into(),
            }],
        }],
    }
}

#[tokio::test]
async fn list_and_download_voice_model_packs_verify_sha256_and_reject_tampered_inputs() {
    let tmp = TempDir::new();
    let listed = VoiceService::new(tmp.path())
        .list_voice_model_packs()
        .unwrap();
    let st = listed
        .packs
        .iter()
        .find(|p| p.id == SMART_TURN_V3_PACK_ID)
        .unwrap();
    assert!(!st.required && st.approx_size_mb == 9 && st.size_bytes == 8_679_182);
    assert!(matches!(
        listed.active_turn_detector.as_str(),
        "heuristic" | "smart_turn_v3_onnx"
    ));

    let payload = b"synthetic-smart-turn-v3-weights-payload".to_vec();
    let good_sha = encode_hex_lower(&Sha256::digest(&payload));
    let bad_sha = encode_hex_lower(&Sha256::digest(b"other"));
    let (url, server) = serve_bytes(payload.clone()).await;
    let rel = "smart-turn-v3/smart-turn-v3.2-cpu.onnx";
    let has_parts = |dir: &std::path::Path| {
        std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().ends_with(".part"))
    };

    // Valid download verifies SHA-256, renames atomically, leaves no .part temp files, is idempotent.
    let ok_dir = TempDir::new();
    let good = manifest_for(rel, &url, payload.len() as u64, &good_sha);
    assert_eq!(
        download_pack_into_dir(&good, SMART_TURN_V3_PACK_ID, ok_dir.path(), true)
            .await
            .unwrap(),
        payload.len() as u64
    );
    assert_eq!(std::fs::read(ok_dir.path().join(rel)).unwrap(), payload);
    assert_eq!(
        download_pack_into_dir(&good, SMART_TURN_V3_PACK_ID, ok_dir.path(), true)
            .await
            .unwrap(),
        0
    );
    assert!(!has_parts(&ok_dir.path().join("smart-turn-v3")));

    // SHA-256 mismatch, size mismatch, HTTP in prod mode, unknown pack, and traversal all reject & clean temp files.
    let bad_dir = TempDir::new();
    let m_sha = manifest_for(rel, &url, payload.len() as u64, &bad_sha);
    assert!(matches!(
        download_pack_into_dir(&m_sha, SMART_TURN_V3_PACK_ID, bad_dir.path(), true).await,
        Err(CoreError::PackTampered(_))
    ));
    assert!(
        !bad_dir.path().join(rel).exists() && !has_parts(&bad_dir.path().join("smart-turn-v3"))
    );

    let m_sz = manifest_for(rel, &url, payload.len() as u64 - 4, &good_sha);
    assert!(matches!(
        download_pack_into_dir(&m_sz, SMART_TURN_V3_PACK_ID, bad_dir.path(), true).await,
        Err(CoreError::PackTampered(_))
    ));
    assert!(matches!(
        download_pack_into_dir(&good, SMART_TURN_V3_PACK_ID, bad_dir.path(), false).await,
        Err(CoreError::Invalid(_))
    ));
    assert!(matches!(
        download_pack_into_dir(&good, "unknown", bad_dir.path(), true).await,
        Err(CoreError::Invalid(_))
    ));
    let m_trav = manifest_for("../escape.onnx", &url, payload.len() as u64, &good_sha);
    assert!(matches!(
        download_pack_into_dir(&m_trav, SMART_TURN_V3_PACK_ID, bad_dir.path(), true).await,
        Err(CoreError::Invalid(_))
    ));
    server.abort();
}
