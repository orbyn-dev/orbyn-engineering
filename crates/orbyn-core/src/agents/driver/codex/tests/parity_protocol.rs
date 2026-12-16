use std::collections::BTreeMap;
use std::fs::File;
use std::io::Write;
use std::path::Path;

use orbyn_contracts::{AgUiEvent, ModelInfo, ModelOption, PermissionMode};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::super::audio::{
    CODEX_AUDIO_MAX_BYTES, build_turn_input, is_audio_mp4, is_audio_webm, is_mp3, is_ogg, is_wav,
};
use super::super::catalog::{
    apply_cyber_access_config, apply_preferred_default, min_cli_version, parse_model,
    read_daybreak_config_toml,
};
use super::super::events::TurnMapper;
use super::super::protocol::{
    approval_response, format_async_question_steer, is_tool_approval, parse_async_questions,
};
use super::super::sandbox::{
    approvals_reviewer, elicitation_detail, form_content, parse_elicitation_form,
};
use super::super::turn::{thread_params, turn_params};
use super::super::{CodexDriver, EngineDriver, EngineEvent, EngineOutcome, RunSpec};
use super::protocol_and_sandbox::turn_spec;
use crate::agents::driver::SteerMessage;
use crate::agents::selection::{CYBER_ACCESS, SERVICE_TIER};
use crate::conversation::questions::Answers;
use crate::governance::approvals::{ApprovalPersistence, Verdict};
use crate::testing::TempDir;

fn wav_bytes() -> Vec<u8> {
    let mut b = vec![0u8; 64];
    b[0..12].copy_from_slice(b"RIFF\x38\x00\x00\x00WAVE");
    b
}

fn mp4_box(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    [&(8 + payload.len() as u32).to_be_bytes()[..], kind, payload].concat()
}

fn ebml(id: &[u8], body: &[u8]) -> Vec<u8> {
    let n = body.len();
    let sz = if n < 0x7f {
        vec![0x80 | n as u8]
    } else {
        vec![0x40 | (n >> 8) as u8, n as u8]
    };
    [id, &sz[..], body].concat()
}

fn opt<'a>(m: &'a ModelInfo, id: &str) -> &'a ModelOption {
    m.options.iter().find(|o| o.id == id).unwrap()
}

fn has_default(m: &ModelInfo, opt_id: &str, val_id: &str) -> bool {
    opt(m, opt_id)
        .values
        .iter()
        .any(|v| v.id == val_id && v.default)
}

fn j(s: &str) -> Value {
    serde_json::from_str(s).unwrap()
}

fn has_end(events: &[EngineEvent], id: &str) -> bool {
    events.iter().any(|e| matches!(e, EngineEvent::Agui(AgUiEvent::ToolCallEnd { tool_call_id }) if tool_call_id == id))
}

fn has_outcome(events: &[EngineEvent], want: &str) -> bool {
    events.iter().any(|e| matches!(e, EngineEvent::Agui(AgUiEvent::Custom { name, value }) if name == "tool.outcome" && value["outcome"] == want))
}

#[cfg(unix)]
fn write_script(dir: &TempDir, name: &str, body: &str) -> String {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.path().join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.to_string_lossy().into_owned()
}

#[test]
fn models_catalog_covers_parity_families_tiers_cyber_access_and_defaults() {
    for (slug, ver) in [
        ("gpt-6.3-astra", Some("0.177.3")),
        ("openai.gpt-6.3-astra", Some("0.177.3")),
        ("gpt-6.1-sol", Some("0.153.0")),
        ("gpt-6-astra", Some("0.153.0")),
        ("gpt-6-luna", Some("0.155.0")),
        ("gpt-daybreak-blue-latest", None),
    ] {
        assert_eq!(min_cli_version(slug), ver, "{slug}");
    }
    let astra = parse_model(&j(r#"{"model":"gpt-6-astra","defaultReasoningEffort":"low","supportedReasoningEfforts":[{"reasoningEffort":"low"},{"reasoningEffort":"medium"},{"reasoningEffort":"persistent"}],"serviceTiers":[{"id":"ultrafast"}],"availableAccessPrograms":{"cyber":["standard","daybreakBlue","daybreakRed"]}}"#)).unwrap();
    assert_eq!(astra.label, "GPT-6 Astra");
    assert!(
        has_default(&astra, "effort", "low"),
        "the upstream model schema's defaultReasoningEffort is used, not a hard-coded gpt-6-astra override"
    );
    assert!(!has_default(&astra, "effort", "medium"));
    assert!(
        opt(&astra, "effort")
            .values
            .iter()
            .any(|v| v.id == "persistent" && v.label == "Persistent")
    );
    let uf = opt(&astra, SERVICE_TIER)
        .values
        .iter()
        .find(|v| v.id == "ultrafast")
        .unwrap();
    assert_eq!(
        (uf.label.as_str(), uf.description.as_deref()),
        ("Ultrafast", Some("Even faster, more expensive"))
    );
    let cyber: Vec<_> = opt(&astra, CYBER_ACCESS)
        .values
        .iter()
        .map(|v| (v.id.as_str(), v.label.as_str(), v.default))
        .collect();
    assert_eq!(
        cyber,
        [
            ("standard", "Standard", true),
            ("daybreakBlue", "Daybreak Blue", false),
            ("daybreakRed", "Daybreak Red", false)
        ]
    );
    assert_eq!(
        parse_model(&json!({ "model": "gpt-daybreak-blue-latest" }))
            .unwrap()
            .label,
        "GPT-Daybreak Blue"
    );
    assert_eq!(
        parse_model(&json!({ "model": "gpt-daybreak-red-latest" }))
            .unwrap()
            .label,
        "GPT-Daybreak Red"
    );

    let mut models = vec![
        parse_model(&j(r#"{"model":"gpt-5.4","isDefault":true}"#)).unwrap(),
        parse_model(&j(r#"{"model":"gpt-6-luna","availableAccessPrograms":{"cyber":["standard","daybreakRed"]}}"#)).unwrap(),
        parse_model(&j(r#"{"model":"gpt-6.1-sol","availableAccessPrograms":{"cyber":["standard","daybreakBlue","daybreakRed"]}}"#)).unwrap(),
        parse_model(&j(r#"{"model":"gpt-6.3-astra","availableAccessPrograms":{"cyber":["standard","daybreakBlue","daybreakRed"]}}"#)).unwrap(),
    ];
    apply_preferred_default(&mut models);
    assert!(!models[0].is_default && models[3].is_default);

    apply_cyber_access_config(&mut models, Some(true), false);
    assert!(
        has_default(&models[1], CYBER_ACCESS, "daybreakRed")
            && has_default(&models[3], CYBER_ACCESS, "daybreakBlue")
    );
    apply_cyber_access_config(&mut models, Some(true), true);
    assert!(
        models
            .iter()
            .all(|m| m.options.iter().all(|o| o.id != CYBER_ACCESS))
    );

    let dir = TempDir::new();
    std::fs::write(
        dir.path().join("config.toml"),
        "# daybreak = false\ndaybreak = true # active\n[features]\ndaybreak = false\n",
    )
    .unwrap();
    assert_eq!(read_daybreak_config_toml(Some(dir.path())), Some(true));
    std::fs::write(dir.path().join("config.toml"), "daybreak = false\n").unwrap();
    assert_eq!(read_daybreak_config_toml(Some(dir.path())), Some(false));
}

#[test]
fn wire_thread_and_turn_params_include_reviewer_cyber_access_and_media() {
    let dir = TempDir::new();
    let (img, wav) = (dir.path().join("shot.png"), dir.path().join("voice.wav"));
    std::fs::write(&img, b"png").unwrap();
    std::fs::write(&wav, wav_bytes()).unwrap();

    let mut spec = turn_spec();
    spec.mode = PermissionMode::Auto;
    spec.model = Some("gpt-6.3-astra".into());
    spec.options = BTreeMap::from([(CYBER_ACCESS.into(), "daybreakBlue".into())]);
    spec.attachments = vec![img.clone(), wav.clone()];

    assert_eq!(
        thread_params(&spec, "workspace-write")["approvalsReviewer"],
        "auto_review"
    );
    assert_eq!(
        (
            approvals_reviewer(PermissionMode::Auto),
            approvals_reviewer(PermissionMode::Supervised)
        ),
        ("auto_review", "user")
    );

    let turn = turn_params(
        &spec,
        "workspace-write",
        "thread-1",
        &json!({ "model": "gpt-6.3-astra" }),
    )
    .unwrap();
    assert_eq!(turn["approvalsReviewer"], "auto_review");
    assert_eq!(turn["cyberAccessProgram"], "daybreakBlue");
    let input = turn["input"].as_array().unwrap();
    assert_eq!(input[0]["type"], "text");
    assert_eq!(
        input[1],
        json!({ "type": "localImage", "path": img.to_string_lossy() })
    );
    assert_eq!(
        input[2],
        json!({ "type": "localAudio", "path": wav.to_string_lossy() })
    );
}

#[cfg(unix)]
#[tokio::test]
async fn fork_session_handles_whole_thread_last_turn_unarchive_and_revert_fallback() {
    let dir = TempDir::new();
    let (log, mode, archived) = (
        dir.path().join("fork.jsonl"),
        dir.path().join("mode.txt"),
        dir.path().join("arch"),
    );
    let script = write_script(
        &dir,
        "fake-codex-fork",
        &format!(
            r#"LOG='{l}'; MODE='{m}'; ARCH='{a}'
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$LOG"
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  mode=$(cat "$MODE")
  case "$line" in
    *'"method":"initialize"'*) printf '{{"id":%s,"result":{{}}}}\n' "$id" ;;
    *'"method":"thread/fork"'*)
      if [ "$mode" = "archived" ] && [ ! -f "$ARCH" ]; then
        : > "$ARCH"; printf '{{"id":%s,"error":{{"code":-32000,"message":"thread is archived; run codex unarchive"}}}}\n' "$id"
      elif [ "$mode" = "fallback" ] && printf '%s' "$line" | grep -q '"lastTurnId"'; then
        printf '{{"id":%s,"error":{{"code":-32602,"message":"unknown field lastTurnId"}}}}\n' "$id"
      else printf '{{"id":%s,"result":{{"thread":{{"id":"forked-9"}}}}}}\n' "$id"; fi ;;
    *'"method":"thread/unarchive"'*|*'"method":"thread/revert"'*) printf '{{"id":%s,"result":{{}}}}\n' "$id" ;;
    *'"method":"thread/turns/list"'*) printf '{{"id":%s,"result":{{"data":[{{"id":"turn-4"}},{{"id":"turn-3"}},{{"id":"turn-2"}},{{"id":"turn-1"}}],"nextCursor":null}}}}\n' "$id" ;;
    *) [ -n "$id" ] && printf '{{"id":%s,"result":{{}}}}\n' "$id" ;;
  esac
done"#,
            l = log.display(),
            m = mode.display(),
            a = archived.display(),
        ),
    );
    let driver = CodexDriver::new(script, "workspace-write".into());
    for (m, at_turn) in [
        ("whole", None),
        ("last_turn", Some("turn-2")),
        ("archived", Some("turn-2")),
        ("fallback", Some("turn-2")),
    ] {
        std::fs::write(&log, "").unwrap();
        std::fs::write(&mode, m).unwrap();
        assert_eq!(
            driver
                .fork_session(dir.path(), "sess-1", at_turn)
                .await
                .unwrap(),
            Some("forked-9".into()),
            "{m}"
        );
        let calls: Vec<Value> = std::fs::read_to_string(&log)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        let fork = calls.iter().find(|v| v["method"] == "thread/fork").unwrap();
        match m {
            "whole" => assert!(
                fork["params"]["excludeTurns"] == true
                    && fork["params"].get("lastTurnId").is_none()
            ),
            "last_turn" => assert_eq!(fork["params"]["lastTurnId"], "turn-2"),
            "archived" => {
                let ms: Vec<_> = calls.iter().filter_map(|v| v["method"].as_str()).collect();
                assert!(
                    ms.windows(3)
                        .any(|w| w == ["thread/fork", "thread/unarchive", "thread/fork"])
                );
            }
            _ => {
                let find = |name: &str| calls.iter().find(|v| v["method"] == name).unwrap();
                assert_eq!(find("thread/turns/list")["params"]["threadId"], "forked-9");
                assert_eq!(
                    find("thread/revert")["params"],
                    json!({ "threadId": "forked-9", "beforeTurnId": "turn-3" })
                );
            }
        }
    }
}

#[test]
fn image_generation_started_completed_and_failed_emit_expected_events() {
    let mut mapper = TurnMapper::new("thread".into());
    let started = mapper.on_notification("item/started", &json!({ "threadId": "thread", "item": { "type": "imageGeneration", "id": "ig-1", "revisedPrompt": "sunset lake", "transparentBackground": true } }));
    assert!(started.events.iter().any(|e| matches!(e, EngineEvent::Agui(AgUiEvent::ToolCallStart { tool_call_id, tool_call_name }) if tool_call_id == "ig-1" && tool_call_name == "image_generation")));
    let ok = mapper.on_notification("item/completed", &json!({ "threadId": "thread", "item": { "type": "imageGeneration", "id": "ig-1", "status": "completed", "savedPath": "/tmp/sunset.png", "result": "ok" } }));
    assert!(
        ok.events
            .iter()
            .any(|e| matches!(e, EngineEvent::Files(p) if p == &["/tmp/sunset.png"]))
            && has_outcome(&ok.events, "success")
    );
    let bad = mapper.on_notification("item/completed", &json!({ "threadId": "thread", "item": { "type": "imageGeneration", "id": "ig-2", "status": "failed", "failure": "blocked", "savedPath": "/tmp/no.png" } }));
    assert!(
        !bad.events
            .iter()
            .any(|e| matches!(e, EngineEvent::Files(_)))
            && has_outcome(&bad.events, "failure")
    );
}

#[test]
fn codex_audio_validates_containers_and_enforces_50mib_budget() {
    let wav = wav_bytes();
    assert!(is_wav(&wav, 64) && !is_wav(&wav, 40));
    let mut mp3 = vec![0u8; 417];
    mp3[0..3].copy_from_slice(&[0xff, 0xfb, 0x90]);
    let mut id3 = b"ID3\x04\x00\x10\x00\x00\x00\x02\x00\x00\0\0\0\0\0\0\0\0\0\0".to_vec();
    id3.extend_from_slice(&mp3);
    assert!(is_mp3(&mp3) && is_mp3(&id3));

    let ftyp = mp4_box(b"ftyp", b"M4A \x00\x00\x00\x00");
    let mp4 = |h: &[u8; 4]| {
        let hdlr = mp4_box(b"hdlr", &[&[0u8; 8][..], h, &[0u8; 4][..]].concat());
        [
            &ftyp[..],
            &mp4_box(b"moov", &mp4_box(b"trak", &mp4_box(b"mdia", &hdlr))),
        ]
        .concat()
    };
    assert!(is_audio_mp4(&mp4(b"soun")) && !is_audio_mp4(&mp4(b"vide")));

    let mut ogg = vec![0u8; 80];
    ogg[0..6].copy_from_slice(b"OggS\x00\x02");
    ogg[26..40].copy_from_slice(&[&[1, 8][..], b"OpusHead", b"OggS"].concat());
    assert!(is_ogg(&ogg));
    ogg[41] = 0x02;
    assert!(!is_ogg(&ogg));

    let hdr = ebml(&[0x1a, 0x45, 0xdf, 0xa3], &ebml(&[0x42, 0x82], b"webm"));
    let webm = |k: u8| {
        let track = ebml(
            &[0x16, 0x54, 0xae, 0x6b],
            &ebml(&[0xae], &ebml(&[0x83], &[k])),
        );
        [hdr.clone(), ebml(&[0x18, 0x53, 0x80, 0x67], &track)].concat()
    };
    assert!(is_audio_webm(&webm(2)) && !is_audio_webm(&webm(1)));

    let dir = TempDir::new();
    let (img, small, huge) = (
        dir.path().join("a.png"),
        dir.path().join("s.wav"),
        dir.path().join("h.wav"),
    );
    std::fs::write(&img, b"png").unwrap();
    std::fs::write(&small, &wav).unwrap();
    File::create(&huge)
        .unwrap()
        .set_len(CODEX_AUDIO_MAX_BYTES + 1)
        .unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&huge)
        .unwrap()
        .write_all(b"RIFF\xff\xff\xff\xffWAVE")
        .unwrap();
    let items = build_turn_input("hi", &[img, small, huge]);
    assert!(items.len() == 2 && items.iter().all(|item| item["type"] != "localAudio"));
    let invalid_wav = dir.path().join("invalid.wav");
    std::fs::write(&invalid_wav, b"not-a-wav").unwrap();
    assert_eq!(
        build_turn_input("", &[invalid_wav]),
        vec![json!({ "type": "text", "text": "", "text_elements": [] })]
    );
}

#[cfg(unix)]
async fn run_async_case(
    driver: &CodexDriver,
    spec: RunSpec,
    log: &Path,
    answers: Option<Answers>,
) -> String {
    std::fs::write(log, "").unwrap();
    let (tx, mut rx) = mpsc::channel(16);
    let handle = driver.start_run(spec, tx).await.unwrap();
    let input = handle.input.clone().unwrap();
    while let Some(ev) = rx.recv().await {
        match ev {
            EngineEvent::Question(ask) => {
                let dismissed = answers.is_none();
                ask.reply.send(answers.clone()).unwrap();
                if dismissed {
                    tokio::task::yield_now().await;
                    let _ = input.send(SteerMessage {
                        message_id: "m-end".into(),
                        prompt: "DONE".into(),
                    });
                }
            }
            EngineEvent::Finished(outcome) => {
                assert_eq!(outcome, EngineOutcome::Completed);
                break;
            }
            _ => {}
        }
    }
    let _ = handle.task.await;
    std::fs::read_to_string(log).unwrap()
}

#[cfg(unix)]
#[tokio::test]
async fn async_questions_steer_on_answer_and_ignore_dismissal() {
    let dir = TempDir::new();
    let log = dir.path().join("steer.jsonl");
    let script = write_script(
        &dir,
        "fake-codex-async",
        &format!(
            r#"LOG='{l}'
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*) printf '{{"id":%s,"result":{{}}}}\n' "$id" ;;
    *'"method":"thread/start"'*) printf '{{"id":%s,"result":{{"thread":{{"id":"th-1"}}}}}}\n' "$id" ;;
    *'"method":"mcpServerStatus/list"'*) printf '{{"id":%s,"result":{{"data":[]}}}}\n' "$id" ;;
    *'"method":"turn/start"'*)
      printf '{{"id":%s,"result":{{"turn":{{"id":"tu-1"}}}}}}\n{{"method":"turn/started","params":{{"threadId":"th-1","turn":{{"id":"tu-1"}}}}}}\n{{"method":"item/completed","params":{{"threadId":"th-1","item":{{"type":"agentMessage","id":"am-1","delivery":"async","questions":[{{"id":"q1","title":"Branch?","options":["main","dev"]}}]}}}}}}\n' "$id" ;;
    *'"method":"turn/steer"'*)
      printf '%s\n' "$line" >> "$LOG"; printf '{{"id":%s,"result":{{}}}}\n{{"method":"turn/completed","params":{{"threadId":"th-1","turn":{{"id":"tu-1","status":"completed"}}}}}}\n' "$id" ;;
  esac
done"#,
            l = log.display(),
        ),
    );
    let driver = CodexDriver::new(script, "workspace-write".into());
    let mut spec = turn_spec();
    spec.model = Some("gpt-6.3-astra".into());
    spec.cwd = dir.path().to_path_buf();
    spec.checkout = dir.path().to_path_buf();

    let answered = run_async_case(
        &driver,
        spec.clone(),
        &log,
        Some(Answers::from([("q1".into(), vec!["main".into()])])),
    )
    .await;
    assert!(answered.contains("Branch?: main"), "{answered}");
    let dismissed = run_async_case(&driver, spec, &log, None).await;
    assert!(
        !dismissed.contains("Branch?") && dismissed.contains("DONE"),
        "{dismissed}"
    );
}

#[test]
fn persistent_dynamic_tool_and_upgraded_elicitation_work() {
    let mut mapper = TurnMapper::new("thread".into());
    for (id, keep) in [("dyn-temp", false), ("dyn-keep", true)] {
        mapper.on_notification("item/started", &json!({ "threadId": "thread", "item": { "type": "dynamicToolCall", "id": id, "tool": "watch", "arguments": { "persistent": keep } } }));
    }
    assert!(
        mapper.has_persistent_tools()
            && has_end(&mapper.terminalize_turn_tools(false), "dyn-temp")
            && mapper.has_persistent_tools()
    );
    let done = mapper.on_notification("item/completed", &json!({ "threadId": "thread", "item": { "type": "dynamicToolCall", "id": "dyn-keep", "tool": "watch", "status": "completed", "result": "ok" } }));
    assert!(!mapper.has_persistent_tools() && has_end(&done.events, "dyn-keep"));
    mapper.on_notification("item/started", &json!({ "threadId": "thread", "item": { "type": "dynamicToolCall", "id": "dyn-open", "tool": "watch", "arguments": { "persistent": true } } }));
    assert!(has_end(&mapper.close_open(), "dyn-open") && !mapper.has_persistent_tools());

    let approval = j(
        r#"{"serverName":"codex_apps","mode":"form","message":"Allow ChatGPT to use Slack?","_meta":{"codex_approval_kind":"mcp_tool_call","persist":["session","always"]},"requestedSchema":{"type":"object","required":["choice","persist"],"properties":{"choice":{"type":"string","oneOf":[{"const":"once","title":"Once"},{"const":"session","title":"This session"},{"const":"always","title":"Always"}]},"persist":{"type":"boolean","title":"Always allow"}}}}"#,
    );
    let detail = elicitation_detail(&approval);
    assert!(
        detail["appName"] == "Slack" && detail["persistenceOptions"].as_array().unwrap().len() == 3
    );
    for (p, want) in [
        (
            ApprovalPersistence::Once,
            j(r#"{"action":"accept","content":{"choice":"once","persist":false}}"#),
        ),
        (
            ApprovalPersistence::Session,
            j(
                r#"{"action":"accept","content":{"choice":"session","persist":false},"_meta":{"persist":"session"}}"#,
            ),
        ),
        (
            ApprovalPersistence::Permanent,
            j(
                r#"{"action":"accept","content":{"choice":"always","persist":true},"_meta":{"persist":"always"}}"#,
            ),
        ),
    ] {
        assert_eq!(
            approval_response(
                "mcpServer/elicitation/request",
                &approval,
                &Verdict::AllowWith(p)
            ),
            want
        );
    }

    let form = j(
        r#"{"mode":"form","requestedSchema":{"type":"object","required":["env","flag"],"properties":{"env":{"type":"string","enum":["prod","staging"],"enumNames":["Production","Staging"]},"flag":{"type":"boolean"},"region":{"type":"string","oneOf":[{"const":"us","title":"US"}],"default":"us"}}}}"#,
    );
    assert!(!is_tool_approval(&form));
    let (qs, fields) = parse_elicitation_form(&form).unwrap();
    assert_eq!(qs.len(), 3);
    let answers = Answers::from([
        ("env".into(), vec!["Production".into()]),
        ("flag".into(), vec!["Yes".into()]),
    ]);
    assert_eq!(
        form_content(&fields, &answers),
        Some(json!({ "env": "prod", "flag": true, "region": "us" }))
    );
    let aqs = parse_async_questions(&j(
        r#"{"delivery":"async","questions":[{"title":"Target?","options":["a"]}]}"#,
    ))
    .unwrap();
    assert_eq!(
        format_async_question_steer(&aqs, &Answers::from([("0".into(), vec!["a".into()])])),
        "Target?: a"
    );
}
