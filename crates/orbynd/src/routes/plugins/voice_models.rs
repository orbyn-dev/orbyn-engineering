//! Voice model pack listing and on-demand SHA-256 verified download endpoints.

use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::response::IntoResponse;
use orbyn_core::CoreError;
use orbyn_core::plugins::voice::VoiceModelDownloadRequest;

use crate::http::{ApiResult, AppState};

pub(super) async fn voice_models(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    let core = std::sync::Arc::clone(&state.core);
    let listed = tokio::task::spawn_blocking(move || core.list_voice_model_packs())
        .await
        .map_err(|e| CoreError::Internal(format!("Voice model listing task failed: {e}")))??;
    Ok(Json(listed))
}

pub(super) async fn voice_models_download(
    State(state): State<AppState>,
    body: Bytes,
) -> ApiResult<impl IntoResponse> {
    let req: VoiceModelDownloadRequest = serde_json::from_slice(&body)
        .map_err(|e| CoreError::Invalid(format!("Invalid download request: {e}")))?;
    let res = state.core.download_voice_model_pack(&req.pack_id).await?;
    Ok(Json(res))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::body::Bytes;
    use axum::extract::State;
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use orbyn_core::Core;
    use orbyn_voice::models::SMART_TURN_V3_PACK_ID;
    use serde_json::Value;

    use crate::http::AppState;

    use super::*;

    #[tokio::test]
    async fn voice_models_lists_smart_turn_pack_and_rejects_invalid_download_requests() {
        let dir = crate::routes::fixture::TempDir::new("voice-models-routes");
        let cfg = orbyn_core::CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        let state = AppState::new(
            Arc::new(Core::open(cfg).unwrap()),
            Arc::new(crate::Access::new("token", vec![], None)),
            false,
            None,
        );
        let res = voice_models(State(state.clone())).await.into_response();
        assert_eq!(res.status(), StatusCode::OK);
        let body = axum::body::to_bytes(res.into_body(), 16384).await.unwrap();
        let json: Value = serde_json::from_slice(&body).unwrap();
        let st = json["packs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == SMART_TURN_V3_PACK_ID)
            .unwrap();
        assert_eq!(
            (&st["approx_size_mb"], &st["required"]),
            (&Value::from(9), &Value::from(false))
        );
        assert!(matches!(
            json["active_turn_detector"].as_str(),
            Some("heuristic" | "smart_turn_v3_onnx")
        ));
        for bad in [
            &br#"{"pack_id":"unknown-pack"}"#[..],
            br#"{"pack_id":"   "}"#,
            b"{bad",
        ] {
            let r = voice_models_download(State(state.clone()), Bytes::copy_from_slice(bad)).await;
            assert_eq!(r.into_response().status(), StatusCode::BAD_REQUEST);
        }
    }
}
