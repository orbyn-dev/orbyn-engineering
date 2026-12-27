#[cfg(unix)]
use serde_json::Value;
use serde_json::json;

use super::fixture;

const TOKEN: &str = "token";
const KEY: &str = "the-key";
const BASE: &str = "/api/engines/codex/codex-auth";
#[cfg(unix)]
const SECRET_SK: &str = "sk-live-0123456789abcdef";

fn serve(name: &str, remote: bool, codex_program: String) -> fixture::Served {
    fixture::serve_configured(
        &format!("orbynd-codex-auth-{name}"),
        remote,
        fixture::person_access(KEY),
        TOKEN,
        |dir, config| {
            *config = orbyn_core::CoreConfig::new(dir.join("data"), "http://127.0.0.1:1".into());
            config.engines.lookup_latest = false;
            config.engines.codex_program = codex_program;
        },
    )
}

#[cfg(unix)]
fn write_fake_codex(dir: &std::path::Path, name: &str, body: &str) -> String {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.to_string_lossy().into_owned()
}

#[tokio::test]
async fn get_status_returns_codex_auth_status_for_codex_engine() {
    let app = serve("status", false, "/nonexistent-codex-test-bin".into());
    let (status, body) = app.get(BASE).await;
    assert_eq!(status, 200);
    assert_eq!(body["engine"], "codex");
    assert_eq!(body["phase"], "idle");
    assert_eq!(body["shadow_home"], false);
    assert!(body["managed"].is_object());
}

#[tokio::test]
async fn remote_posts_are_blocked_by_local_only_and_person_key_is_enforced() {
    let remote = serve("remote", true, "/nonexistent-codex-test-bin".into());
    let (get_status, _) = remote.get(BASE).await;
    assert_eq!(get_status, 200);

    for (path, body) in [
        (format!("{BASE}/start"), json!({ "method": "chatgpt" })),
        (format!("{BASE}/cancel"), json!({})),
        (format!("{BASE}/logout"), json!({})),
        (format!("{BASE}/mcp-oauth"), json!({ "server": "notion" })),
        (format!("{BASE}/install-managed"), json!({})),
    ] {
        let (status, reply) = remote.post_json_person(&path, body, Some(KEY)).await;
        assert_eq!(
            (status, reply["code"].as_str()),
            (403, Some("local_only")),
            "remote POST {path}"
        );
    }

    let local = serve("person", false, "/nonexistent-codex-test-bin".into());
    let (status, reply) = local
        .post_json_person(
            &format!("{BASE}/start"),
            json!({ "method": "chatgpt" }),
            None,
        )
        .await;
    assert_eq!(
        (status, reply["code"].as_str()),
        (403, Some("person_required"))
    );
}

#[tokio::test]
async fn non_codex_engine_is_refused() {
    let app = serve("claude", false, "/nonexistent-codex-test-bin".into());
    let (get_status, get_body) = app.get("/api/engines/claude/codex-auth").await;
    assert_eq!(get_status, 400);
    assert!(
        get_body["message"]
            .as_str()
            .unwrap_or_default()
            .contains("not a Codex engine"),
        "{get_body}"
    );

    let (post_status, post_body) = app
        .post_json_person(
            "/api/engines/claude/codex-auth/start",
            json!({ "method": "chatgpt" }),
            Some(KEY),
        )
        .await;
    assert_eq!(post_status, 400);
    assert!(
        post_body["message"]
            .as_str()
            .unwrap_or_default()
            .contains("not a Codex engine"),
        "{post_body}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn redact_errors_strips_sk_tokens_from_error_responses() {
    let helper = fixture::TempDir::new("orbynd-codex-auth-script");
    let prog = write_fake_codex(
        helper.path(),
        "fake-codex",
        &format!(
            r#"while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{{"id":%s,"result":{{"userAgent":"codex-test"}}}}\n' "$id"
      ;;
    *'"method":"account/login/start"'*)
      printf '{{"id":%s,"error":{{"code":-32000,"message":"upstream rejected {SECRET_SK}"}}}}\n' "$id"
      ;;
    *)
      [ -n "$id" ] && printf '{{"id":%s,"result":{{}}}}\n' "$id"
      ;;
  esac
done"#,
        ),
    );
    let app = serve("redact", false, prog);

    let (status, reply, raw): (u16, Value, String) = app
        .call_raw(
            "POST",
            &format!("{BASE}/start"),
            Some(json!({ "method": "chatgpt" })),
            Some(TOKEN),
            Some(KEY),
            None,
        )
        .await;
    assert!(
        status >= 400,
        "expected error status, got {status}: {reply}"
    );
    assert!(!raw.contains(SECRET_SK), "secret leaked in {raw}");
    assert!(!raw.contains("0123456789abcdef"), "secret leaked in {raw}");
    assert!(!raw.contains("sk-live"), "secret prefix leaked in {raw}");

    let (api_status, api_reply, api_raw) = app
        .call_raw(
            "POST",
            &format!("{BASE}/start"),
            Some(json!({ "method": "api_key", "api_key": SECRET_SK })),
            Some(TOKEN),
            Some(KEY),
            None,
        )
        .await;
    assert!(api_status >= 400, "{api_reply}");
    assert!(!api_raw.contains("sk-"), "key leaked in {api_raw}");
    assert_eq!(api_reply["message"], "Codex did not accept the API key.");
}
