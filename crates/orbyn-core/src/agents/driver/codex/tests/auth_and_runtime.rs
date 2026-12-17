use std::sync::Arc;

use flate2::{Compression, write::GzEncoder};
use orbyn_contracts::{
    CodexAuthMethod, CodexAuthPhase, CodexAuthStartRequest, CodexMcpOauthRequest,
};
use sha2::{Digest, Sha256};
use tar::{Builder, EntryType, Header};
use tokio::sync::Notify;

use super::super::auth::CodexAuthDesk;
use super::super::runtime::{
    codex_home_launch_args, current_release, install_managed_archive_bytes, managed_runtime_status,
    materialize_shadow_home, resolve_codex_executable, shadow_home_dir,
};
use crate::agents::driver::pipes::resolve_engine;
use crate::testing::TempDir;

#[cfg(unix)]
fn write_fake_codex(
    dir: &TempDir,
    log: &std::path::Path,
    state: &std::path::Path,
    mode: &std::path::Path,
) -> String {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.path().join("fake-codex");
    let body = format!(
        r#"#!/bin/sh
LOG='{log}'
STATE='{state}'
MODE='{mode}'
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$LOG"
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  m=$(cat "$MODE" 2>/dev/null || printf 'idle')
  st=$(cat "$STATE" 2>/dev/null || printf 'none')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{{"id":%s,"result":{{"userAgent":"codex-test"}}}}\n' "$id"
      ;;
    *'"method":"account/read"'*)
      if [ "$st" = "chatgpt" ]; then
        printf '{{"id":%s,"result":{{"account":{{"type":"chatgpt","email":"ada@example.com","planType":"pro"}}}}}}\n' "$id"
      elif [ "$st" = "apiKey" ]; then
        printf '{{"id":%s,"result":{{"account":{{"type":"apiKey"}}}}}}\n' "$id"
      else
        printf '{{"id":%s,"result":{{"account":null}}}}\n' "$id"
      fi
      ;;
    *'"method":"account/login/start"'*)
      if printf '%s' "$line" | grep -q '"type":"chatgptDeviceCode"'; then
        if [ "$m" = "device_403" ]; then
          printf '{{"id":%s,"error":{{"code":-32000,"message":"device code login is not enabled (403)"}}}}\n' "$id"
        else
          printf '{{"id":%s,"result":{{"loginId":"dev-1","verificationUrl":"https://auth.openai.com/device","userCode":"ABCD-1234"}}}}\n' "$id"
        fi
      elif printf '%s' "$line" | grep -q '"type":"chatgpt"'; then
        if [ "$m" = "chatgpt_complete" ]; then
          printf 'chatgpt' > "$STATE"
          printf '{{"id":%s,"result":{{"loginId":"login-1","authUrl":"https://auth.openai.com/authorize?flow=1"}}}}\n' "$id"
          printf '{{"method":"account/login/completed","params":{{"loginId":"login-1","success":true}}}}\n'
        else
          printf '{{"id":%s,"result":{{"loginId":"login-cancel","authUrl":"https://auth.openai.com/authorize?flow=cancel"}}}}\n' "$id"
        fi
      elif printf '%s' "$line" | grep -q '"type":"apiKey"'; then
        if printf '%s' "$line" | grep -q 'sk-valid-secret-123456'; then
          printf 'apiKey' > "$STATE"
          printf '{{"id":%s,"result":{{}}}}\n' "$id"
        else
          printf '{{"id":%s,"error":{{"code":-32000,"message":"Rejected sk-wrong-secret-987654321"}}}}\n' "$id"
        fi
      fi
      ;;
    *'"method":"account/login/cancel"'*)
      printf '{{"id":%s,"result":{{}}}}\n' "$id"
      ;;
    *'"method":"account/logout"'*)
      printf 'none' > "$STATE"
      printf '{{"id":%s,"result":{{}}}}\n' "$id"
      ;;
    *'"method":"mcpServerStatus/list"'*)
      if printf '%s' "$line" | grep -q '"serverName":"notion"'; then
        printf '{{"id":%s,"result":{{"data":[{{"name":"notion","authStatus":"connected"}}]}}}}\n' "$id"
      else
        printf '{{"id":%s,"result":{{"data":[{{"name":"linear","authStatus":"notLoggedIn"}}]}}}}\n' "$id"
      fi
      ;;
    *'"method":"thread/start"'*)
      printf '{{"id":%s,"result":{{"thread":{{"id":"ephemeral-1"}}}}}}\n' "$id"
      ;;
    *'"method":"mcpServer/oauth/login"'*)
      printf '{{"id":%s,"result":{{"authorizationUrl":"https://linear.app/oauth/authorize?c=1"}}}}\n' "$id"
      ;;
    *)
      [ -n "$id" ] && printf '{{"id":%s,"result":{{}}}}\n' "$id"
      ;;
  esac
done"#,
        log = log.display(),
        state = state.display(),
        mode = mode.display(),
    );
    std::fs::write(&path, body).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.to_string_lossy().into_owned()
}

#[cfg(unix)]
#[tokio::test]
async fn codex_auth_desk_flows_handle_chatgpt_device_api_key_cancel_logout_and_mcp_oauth() {
    let dir = TempDir::new();
    let log = dir.path().join("auth-rpc.jsonl");
    let state = dir.path().join("state.txt");
    let mode = dir.path().join("mode.txt");
    let prog = write_fake_codex(&dir, &log, &state, &mode);

    let desk = CodexAuthDesk::new();
    let changed = Arc::new(Notify::new());
    let changed_hook = Arc::clone(&changed);
    desk.set_on_changed(Arc::new(move || changed_hook.notify_one()));

    // 1. ChatGPT browser flow -> Waiting -> account/login/completed -> account/read -> Succeeded.
    std::fs::write(&mode, "chatgpt_complete").unwrap();
    let started = desk
        .start(
            "codex",
            &prog,
            None,
            None,
            &[],
            CodexAuthStartRequest {
                method: CodexAuthMethod::Chatgpt,
                api_key: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(started.phase, CodexAuthPhase::Waiting);
    assert_eq!(
        started.auth_url.as_deref(),
        Some("https://auth.openai.com/authorize?flow=1")
    );
    tokio::time::timeout(std::time::Duration::from_secs(5), changed.notified())
        .await
        .expect("on_changed fired after login completed");
    let after = desk.status("codex", &prog, None, None, &[]).await;
    assert_eq!(after.phase, CodexAuthPhase::Succeeded);
    assert_eq!(after.account.as_deref(), Some("ada@example.com"));
    assert_eq!(after.plan.as_deref(), Some("pro"));

    // 2. Device code flow + disabled 403 mapping.
    std::fs::write(&mode, "device_ok").unwrap();
    let dev = desk
        .start(
            "codex",
            &prog,
            None,
            None,
            &[],
            CodexAuthStartRequest {
                method: CodexAuthMethod::DeviceCode,
                api_key: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(dev.phase, CodexAuthPhase::Waiting);
    assert_eq!(
        dev.auth_url.as_deref(),
        Some("https://auth.openai.com/device")
    );
    assert_eq!(dev.user_code.as_deref(), Some("ABCD-1234"));
    let _ = desk.cancel("codex", &prog, None, None, &[]).await.unwrap();

    std::fs::write(&mode, "device_403").unwrap();
    let dev_err = desk
        .start(
            "codex",
            &prog,
            None,
            None,
            &[],
            CodexAuthStartRequest {
                method: CodexAuthMethod::DeviceCode,
                api_key: None,
            },
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(dev_err.contains("security settings"), "{dev_err}");

    // 3. API key wrong-key rejection never leaks key substring; valid key succeeds.
    let bad_err = desk
        .start(
            "codex",
            &prog,
            None,
            None,
            &[],
            CodexAuthStartRequest {
                method: CodexAuthMethod::ApiKey,
                api_key: Some("sk-wrong-secret-987654321".into()),
            },
        )
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(bad_err, "Codex did not accept the API key.");
    assert!(!bad_err.contains("sk-wrong") && !bad_err.contains("987654321"));

    let good_key = desk
        .start(
            "codex",
            &prog,
            None,
            None,
            &[],
            CodexAuthStartRequest {
                method: CodexAuthMethod::ApiKey,
                api_key: Some("sk-valid-secret-123456".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(good_key.phase, CodexAuthPhase::Succeeded);
    assert_eq!(good_key.account.as_deref(), Some("API key"));

    // 4. Cancel sends account/login/cancel.
    std::fs::write(&log, "").unwrap();
    std::fs::write(&mode, "chatgpt_wait").unwrap();
    let waiting = desk
        .start(
            "codex",
            &prog,
            None,
            None,
            &[],
            CodexAuthStartRequest {
                method: CodexAuthMethod::Chatgpt,
                api_key: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(waiting.phase, CodexAuthPhase::Waiting);
    let cancelled = desk.cancel("codex", &prog, None, None, &[]).await.unwrap();
    assert_eq!(cancelled.phase, CodexAuthPhase::Cancelled);
    assert!(cancelled.auth_url.is_none());
    let rpc_log = std::fs::read_to_string(&log).unwrap();
    assert!(rpc_log.contains("account/login/cancel"), "{rpc_log}");
    assert!(rpc_log.contains("login-cancel"), "{rpc_log}");

    // 5. Logout sends account/logout and clears account.
    std::fs::write(&log, "").unwrap();
    let logged_out = desk.logout("codex", &prog, None, None, &[]).await.unwrap();
    assert_eq!(logged_out.phase, CodexAuthPhase::Idle);
    assert!(logged_out.account.is_none());
    assert!(
        std::fs::read_to_string(&log)
            .unwrap()
            .contains("account/logout")
    );

    // 6. MCP OAuth: already connected vs authorizationUrl.
    let connected = desk
        .start_mcp_oauth(
            &prog,
            None,
            None,
            &[],
            CodexMcpOauthRequest {
                server: "notion".into(),
                cwd: None,
            },
        )
        .await
        .unwrap();
    assert!(connected.already_connected);
    assert!(connected.authorization_url.is_none());
    assert_eq!(connected.status, "connected");

    let oauth = desk
        .start_mcp_oauth(
            &prog,
            None,
            None,
            &[],
            CodexMcpOauthRequest {
                server: "linear".into(),
                cwd: Some(dir.path().to_string_lossy().into_owned()),
            },
        )
        .await
        .unwrap();
    assert!(!oauth.already_connected);
    assert_eq!(
        oauth.authorization_url.as_deref(),
        Some("https://linear.app/oauth/authorize?c=1")
    );
    assert_eq!(oauth.status, "waiting");
}

#[test]
fn shadow_home_isolates_private_files_links_shared_state_and_keeps_busy_locks() {
    let dir = TempDir::new();
    let shared = dir.path().join("shared");
    let shadow = shadow_home_dir(dir.path(), "instance-1");
    assert!(materialize_shadow_home(&shared, &shared).is_err());

    std::fs::create_dir_all(shared.join(".tmp/bundled-marketplaces/openai-bundled")).unwrap();
    std::fs::write(shared.join("config.toml"), "model = \"gpt-6.3-astra\"\n").unwrap();
    for name in [
        "auth.json",
        "auth.lock",
        "models_cache.json",
        "models_cache.v2.json",
    ] {
        std::fs::write(shared.join(name), "{}").unwrap();
    }

    let busy_locks = shadow.join("thread-writer-locks");
    std::fs::create_dir_all(&busy_locks).unwrap();
    std::fs::write(busy_locks.join("active-thread.lock"), "busy").unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(shared.join("auth.json"), shadow.join("auth.json")).unwrap();
        std::os::unix::fs::symlink(shared.join("auth.lock"), shadow.join("auth.lock")).unwrap();
        std::os::unix::fs::symlink(
            shared.join("models_cache.v2.json"),
            shadow.join("models_cache.v2.json"),
        )
        .unwrap();
    }

    materialize_shadow_home(&shared, &shadow).unwrap();

    for name in [
        "auth.json",
        "auth.lock",
        "models_cache.json",
        "models_cache.v2.json",
    ] {
        assert!(!shadow.join(name).exists(), "{name} must stay unlinked");
    }
    assert!(
        std::fs::symlink_metadata(shadow.join("sessions"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(
        std::fs::symlink_metadata(shadow.join("config.toml"))
            .unwrap()
            .file_type()
            .is_file(),
        "the instance keeps its own config.toml copy"
    );
    assert_eq!(
        std::fs::read_to_string(shadow.join("config.toml")).unwrap(),
        "model = \"gpt-6.3-astra\"\n"
    );
    assert!(
        !std::fs::symlink_metadata(&busy_locks)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(busy_locks.join("active-thread.lock").is_file());

    let args = codex_home_launch_args(&shadow);
    assert_eq!(args.len(), 2);
    assert_eq!(args[0], "-c");
    assert!(
        args[1]
            .to_string_lossy()
            .contains("marketplaces.openai-bundled.source=")
    );
}

#[test]
fn managed_codex_install_resolves_fallback_and_reports_status() {
    let dir = TempDir::new();
    let exe_rel = if cfg!(windows) {
        "bin/codex.exe"
    } else {
        "bin/codex"
    };
    let target = current_release()
        .map(|r| r.target)
        .unwrap_or("aarch64-apple-darwin");
    let manifest = serde_json::json!({
        "layoutVersion": 1,
        "version": "0.166.0",
        "target": target,
        "entrypoint": exe_rel,
    })
    .to_string();

    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    {
        let mut tar = Builder::new(&mut gz);
        for (path, data, mode) in [
            ("codex-package.json", manifest.as_bytes(), 0o644),
            (exe_rel, b"#!/bin/sh\nexit 0\n".as_slice(), 0o755),
        ] {
            let mut h = Header::new_gnu();
            h.set_entry_type(EntryType::Regular);
            h.set_size(data.len() as u64);
            h.set_mode(mode);
            h.set_cksum();
            tar.append_data(&mut h, path, data).unwrap();
        }
        tar.finish().unwrap();
    }
    let tgz_bytes = gz.finish().unwrap();
    let sha = crate::util::hex(&Sha256::digest(&tgz_bytes));

    let installed =
        install_managed_archive_bytes(dir.path(), target, "0.166.0", &sha, &tgz_bytes).unwrap();
    assert_eq!(installed.source, "managed");
    assert_eq!(installed.installed_version.as_deref(), Some("0.166.0"));
    assert_eq!(installed.phase, "succeeded");
    assert!(
        installed
            .executable_path
            .as_deref()
            .unwrap()
            .ends_with(if cfg!(windows) { "codex.exe" } else { "codex" })
    );

    let status = managed_runtime_status("codex", Some(dir.path()));
    let resolved = resolve_codex_executable("codex", Some(dir.path())).unwrap();
    match resolve_engine("codex") {
        Ok(local) => {
            assert_eq!(resolved.path, local.path);
            assert_eq!(status.source, "local");
            assert_eq!(status.phase, "succeeded");
        }
        Err(_) => {
            assert!(resolved.path.starts_with(dir.path().join("tools/codex")));
            assert_eq!(status.source, "managed");
            assert_eq!(status.installed_version.as_deref(), Some("0.166.0"));
            assert_eq!(status.phase, "succeeded");
        }
    }

    assert!(resolve_codex_executable("missing-codex-bin", Some(dir.path())).is_err());
    let missing = managed_runtime_status("missing-codex-bin", Some(dir.path()));
    assert_eq!(missing.source, "none");
    assert_eq!(missing.phase, "idle");
}

#[cfg(unix)]
#[tokio::test]
async fn instance_probe_passes_shadow_home_and_handles_materialize_failure() {
    use super::super::{CodexDriver, EngineDriver};
    use orbyn_contracts::AuthState;
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new();
    let data_dir = dir.path().join("data");
    let log = dir.path().join("probe.log");
    let script = dir.path().join("probe-codex");
    let expected_shadow = shadow_home_dir(&data_dir, "work-1");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then printf 'codex 0.166.0\\n'; exit 0; fi\nprintf '%s\\n' \"$CODEX_HOME\" > '{log}'\nif [ \"$CODEX_HOME\" = '{want}' ]; then printf 'Logged in using ChatGPT\\n'; exit 0; fi\nprintf 'Not logged in\\n' >&2; exit 1\n",
            log = log.display(),
            want = expected_shadow.display(),
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

    let base = CodexDriver::new(
        script.to_string_lossy().into_owned(),
        "workspace-write".into(),
    )
    .with_data_dir(Some(data_dir));
    let raw = serde_json::json!({ "id": "work-1", "driver": "codex" });
    let inst = base
        .instance(&serde_json::from_value(raw).unwrap())
        .unwrap();

    let probe = inst.probe().await;
    assert_eq!(probe.auth, Some(AuthState::LoggedIn));
    assert_eq!(
        std::fs::read_to_string(&log).unwrap().trim(),
        expected_shadow.to_string_lossy()
    );

    // Non-symlink file at a shared slot causes materialize_shadow_home to fail -> AuthState::Unknown.
    std::fs::remove_file(expected_shadow.join("sessions")).unwrap();
    std::fs::write(expected_shadow.join("sessions"), "conflict").unwrap();
    let failed_probe = inst.probe().await;
    assert_eq!(failed_probe.auth, Some(AuthState::Unknown));
}

#[cfg(unix)]
#[tokio::test]
async fn fork_fallback_errors_when_kept_turn_is_absent_from_turns_list() {
    use super::super::{CodexDriver, EngineDriver};
    use crate::error::CoreError;
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new();
    let mode = dir.path().join("mode.txt");
    let script = dir.path().join("fake-fork-missing");
    std::fs::write(
        &script,
        format!(
            r#"#!/bin/sh
MODE='{mode}'
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  m=$(cat "$MODE")
  case "$line" in
    *'"method":"initialize"'*) printf '{{"id":%s,"result":{{}}}}\n' "$id" ;;
    *'"method":"thread/fork"'*)
      if printf '%s' "$line" | grep -q '"lastTurnId"'; then
        printf '{{"id":%s,"error":{{"code":-32602,"message":"unknown field lastTurnId"}}}}\n' "$id"
      else
        printf '{{"id":%s,"result":{{"thread":{{"id":"forked-1"}}}}}}\n' "$id"
      fi ;;
    *'"method":"thread/turns/list"'*)
      if [ "$m" = "empty" ]; then
        printf '{{"id":%s,"result":{{"data":[],"nextCursor":null}}}}\n' "$id"
      else
        printf '{{"id":%s,"result":{{"data":[{{"id":"turn-2"}},{{"id":"turn-1"}}],"nextCursor":"loop"}}}}\n' "$id"
      fi ;;
    *) [ -n "$id" ] && printf '{{"id":%s,"result":{{}}}}\n' "$id" ;;
  esac
done"#,
            mode = mode.display(),
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

    let driver = CodexDriver::new(
        script.to_string_lossy().into_owned(),
        "workspace-write".into(),
    );
    for m in ["empty", "loop"] {
        std::fs::write(&mode, m).unwrap();
        let err = driver
            .fork_session(dir.path(), "sess-1", Some("turn-missing"))
            .await
            .unwrap_err();
        assert!(matches!(err, CoreError::EngineUnavailable(_)), "{m}: {err}");
    }
}
#[cfg(unix)]
#[tokio::test]
async fn status_resets_to_idle_on_external_logout_and_clears_stale_plan_on_api_key() {
    let dir = TempDir::new();
    let log = dir.path().join("auth-ext.jsonl");
    let state = dir.path().join("state.txt");
    let mode = dir.path().join("mode.txt");
    let prog = write_fake_codex(&dir, &log, &state, &mode);
    let desk = CodexAuthDesk::new();
    let changed = Arc::new(Notify::new());
    let changed_hook = Arc::clone(&changed);
    desk.set_on_changed(Arc::new(move || changed_hook.notify_one()));
    std::fs::write(&mode, "chatgpt_complete").unwrap();
    desk.start(
        "codex",
        &prog,
        None,
        None,
        &[],
        CodexAuthStartRequest {
            method: CodexAuthMethod::Chatgpt,
            api_key: None,
        },
    )
    .await
    .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), changed.notified())
        .await
        .unwrap();
    let signed_in = desk.status("codex", &prog, None, None, &[]).await;
    assert_eq!(signed_in.phase, CodexAuthPhase::Succeeded);
    assert_eq!(signed_in.account.as_deref(), Some("ada@example.com"));
    assert_eq!(signed_in.plan.as_deref(), Some("pro"));
    // External switch to API key clears stale ChatGPT plan.
    std::fs::write(&state, "apiKey").unwrap();
    let api_status = desk.status("codex", &prog, None, None, &[]).await;
    assert_eq!(api_status.phase, CodexAuthPhase::Succeeded);
    assert_eq!(api_status.account.as_deref(), Some("API key"));
    assert_eq!(api_status.plan, None);
    // External CLI logout resets Succeeded -> Idle with cleared account & plan.
    std::fs::write(&state, "none").unwrap();
    let logged_out = desk.status("codex", &prog, None, None, &[]).await;
    assert_eq!(logged_out.phase, CodexAuthPhase::Idle);
    assert_eq!(logged_out.account, None);
    assert_eq!(logged_out.plan, None);
    assert_eq!(logged_out.auth_url, None);
    assert_eq!(logged_out.user_code, None);
}
