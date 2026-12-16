use super::super::args::session_cwd_in;
use super::super::events::StreamMapper;
use super::super::mcp::init_tools;
use super::super::settings::{launch_settings, run_settings};
use super::catalog_and_plan::library_with_claude_files;
use super::*;
use crate::agents::driver::CLAUDE_APPROVE_TOOL;
use orbyn_contracts::AgUiEvent;

#[test]
fn the_librarys_settings_and_agents_ride_along_explicitly() {
    let dir = crate::testing::TempDir::new();
    let library = dir.path().join("lib");
    library_with_claude_files(&library);
    let mut run = spec();
    run.library = library;
    let settings = run_settings(&run, Some(300_000)).unwrap();
    assert_eq!(settings["fastMode"], false);
    assert_eq!(settings["env"]["CLAUDE_CODE_MAX_CONCURRENT_SUBAGENTS"], "3");
    assert_eq!(settings["autoCompactWindow"], 300_000);
    assert_eq!(settings["disableAllHooks"], true);
    let args: Vec<String> = run_args(&run, Path::new("/tmp/mcp.json"))
        .into_iter()
        .map(|arg| arg.into_string().unwrap())
        .collect();
    assert!(args.iter().any(|arg| arg == "--settings"));
    let at = args.iter().position(|arg| arg == "--agents").unwrap();
    let agents: Value = serde_json::from_str(&args[at + 1]).unwrap();
    assert_eq!(agents["orbyn-worker"]["model"], "sonnet");
    assert_eq!(
        agents["orbyn-worker"]["description"],
        "Assigned implementation"
    );
    assert_eq!(
        agents["orbyn-worker"]["disallowedTools"],
        json!(["Agent", "Task"])
    );
    assert_eq!(agents["orbyn-worker"]["prompt"], "Follow AGENTS.md.");
    assert_eq!(agents["orbyn-worker"]["effort"], "medium");
}

#[test]
fn a_library_without_claude_files_adds_neither() {
    let args: Vec<String> = run_args(&spec(), Path::new("/tmp/mcp.json"))
        .into_iter()
        .map(|arg| arg.into_string().unwrap())
        .collect();
    assert!(!args.iter().any(|arg| arg == "--agents"));
    // The run's own settings are always passed: they carry the protection.
    assert!(args.iter().any(|arg| arg == "--settings"));
}

#[test]
fn the_library_is_added_when_the_run_starts_in_the_checkout() {
    let args = run_args(&spec(), Path::new("/tmp/mcp.json"));
    let adds: Vec<_> = args
        .windows(2)
        .filter(|pair| pair[0] == "--add-dir")
        .map(|pair| pair[1].to_string_lossy().into_owned())
        .collect();
    assert_eq!(adds, ["/workspace"]);
}

#[test]
fn a_session_begun_in_the_library_adds_the_checkout_instead() {
    let mut legacy = spec();
    legacy.cwd = "/workspace".into();
    let args = run_args(&legacy, Path::new("/tmp/mcp.json"));
    let adds: Vec<_> = args
        .windows(2)
        .filter(|pair| pair[0] == "--add-dir")
        .map(|pair| pair[1].to_string_lossy().into_owned())
        .collect();
    assert_eq!(adds, ["/workspace/repo/app"]);
}

#[test]
fn a_library_thread_adds_nothing() {
    let mut library = spec();
    library.cwd = "/workspace".into();
    library.checkout = "/workspace".into();
    let args = run_args(&library, Path::new("/tmp/mcp.json"));
    assert!(!args.iter().any(|arg| arg == "--add-dir"));
}

#[test]
fn connector_tools_are_asked_for_even_if_the_person_allowed_them() {
    let settings = launch_settings(&spec(), None).unwrap();
    let ask = settings["permissions"]["ask"].as_array().unwrap();
    assert!(ask.contains(&json!("mcp__*")), "{ask:?}");
    // A server the init frame named is added per server, never our own.
    init_tools(&json!({
        "mcp_servers": [
            { "name": "claude.ai Vercel", "status": "connected", "source": "claudeai" },
            { "name": MCP_SERVER_NAME, "status": "connected" }
        ],
    }));
    let ask = launch_settings(&spec(), None).unwrap()["permissions"]["ask"].clone();
    assert!(
        ask.as_array()
            .unwrap()
            .contains(&json!("mcp__claude_ai_Vercel"))
    );
    assert!(
        !ask.as_array()
            .unwrap()
            .contains(&json!(format!("mcp__{MCP_SERVER_NAME}")))
    );
    // The guard rides on the settings flag.
    let args = run_args(&spec(), Path::new("/m"));
    assert!(args.iter().any(|arg| arg == "--settings"));
}

#[test]
fn a_session_resumes_where_its_file_is() {
    let dir = crate::testing::TempDir::new();
    let history = dir.path().join("projects");
    let (root, app) = (
        Path::new("/lib/workspace"),
        Path::new("/lib/workspace/repo/app"),
    );
    let name =
        |path: &Path| crate::agents::claude_history::project_folder_name(&path.to_string_lossy());
    let place = |folder: &Path, session: &str| {
        let at = history.join(name(folder));
        std::fs::create_dir_all(&at).unwrap();
        std::fs::write(at.join(format!("{session}.jsonl")), "").unwrap();
    };
    place(root, "old");
    place(app, "new");
    place(root, "both");
    place(app, "both");
    let pick = |session: Option<&str>| session_cwd_in(Some(&history), root, app, session);
    // Begun in the library before runs started in the checkout: stays there.
    assert_eq!(pick(Some("old")), root);
    assert_eq!(pick(Some("new")), app);
    // A session found in both lives where the checkout is.
    assert_eq!(pick(Some("both")), app);
    // No session, an unknown one, or no history folder start in the checkout.
    assert_eq!(pick(None), app);
    assert_eq!(pick(Some("missing")), app);
    assert_eq!(session_cwd_in(None, root, app, Some("old")), app);
}

#[test]
fn permission_tool_follows_the_server_name() {
    assert_eq!(
        CLAUDE_APPROVE_TOOL,
        format!("mcp__{MCP_SERVER_NAME}__approve")
    );
}

#[test]
fn real_logged_out_status_is_read_from_json() {
    let text = "{\n  \"loggedIn\": false,\n  \"authMethod\": \"none\",\n  \"apiProvider\": \"firstParty\"\n}\n";
    assert_eq!(
        parse_auth_status(1, text),
        orbyn_contracts::AuthState::LoggedOut
    );
}

#[test]
fn the_account_is_the_email_the_status_reports_and_only_that() {
    let signed_in = "{\"loggedIn\":true,\"email\":\" a@example.com \",\"orgId\":\"o\"}";
    assert_eq!(
        parse_auth_account(signed_in).as_deref(),
        Some("a@example.com")
    );
    assert_eq!(parse_auth_account("{\"loggedIn\":false}"), None);
    assert_eq!(parse_auth_account("{\"email\":\"bad\\u0007\"}"), None);
    assert_eq!(parse_auth_account("not json"), None);
}

#[test]
fn partials_are_not_duplicated_by_the_assistant_frame() {
    let mut mapper = StreamMapper::default();
    let frames = [
        json!({"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text"}}}),
        json!({"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"hi"}}}),
        json!({"type":"stream_event","event":{"type":"content_block_stop","index":0}}),
        json!({"type":"assistant","message":{"content":[{"type":"text","text":"hi"}]}}),
    ];
    let events: Vec<_> = frames.iter().flat_map(|f| mapper.on_frame(f)).collect();
    assert_eq!(events.len(), 3);
}

#[test]
fn subagent_messages_are_reported_without_joining_the_turn() {
    let mut mapper = StreamMapper::default();
    let events = mapper.on_frame(&json!({
        "type":"assistant","parent_tool_use_id":"toolu_1",
        "message":{
            "model":"claude-haiku-4-5-20251001",
            "content":[
                {"type":"text","text":"Checking redirect handler"},
                {"type":"tool_use","id":"sub_1","name":"Read","input":{"file_path":"a.ts"}},
                {"type":"tool_use","id":"sub_2","name":"Grep","input":{"pattern":"next"}}
            ]
        }
    }));
    assert_eq!(events.len(), 1);
    match &events[0] {
        EngineEvent::Agui(AgUiEvent::Custom { name, value }) => {
            assert_eq!(name, "subagent.activity");
            assert_eq!(value["id"], "toolu_1");
            assert_eq!(value["parentToolCallId"], "toolu_1");
            assert_eq!(value["model"], "claude-haiku-4-5-20251001");
            assert_eq!(value["toolCount"], 2);
            assert_eq!(value["tool"], "Grep");
            assert_eq!(value["tools"], json!(["Read", "Grep"]));
            assert_eq!(value["text"], "Checking redirect handler");
            assert_eq!(value["status"], "running");
        }
        other => panic!("expected subagent.activity, got {other:?}"),
    }
}

#[test]
fn result_usage_adds_every_token_kind() {
    let mut mapper = StreamMapper::default();
    let events = mapper.on_frame(&json!({
        "type":"result","subtype":"success","is_error":false,
        "usage":{"input_tokens":1,"output_tokens":2,"cache_read_input_tokens":3}
    }));
    assert!(events.iter().any(|event| matches!(
        event, EngineEvent::Usage(usage) if usage.total_tokens == Some(6)
    )));
}

#[test]
fn subagent_frames_stay_out_of_the_top_level_turn() {
    let mut mapper = StreamMapper::default();
    let frame = json!({
        "type":"stream_event",
        "parent_tool_use_id":"toolu_1",
        "event":{"type":"content_block_start","index":0,"content_block":{"type":"text"}}
    });
    assert!(mapper.on_frame(&frame).is_empty());
}

#[cfg(unix)]
#[test]
fn a_confined_first_turn_names_its_session_and_a_later_turn_resumes_it() {
    let dir = crate::testing::TempDir::new();
    let data = dir.path().join("data");
    let config = dir.path().join("claude");
    std::fs::create_dir_all(data.join("runs/w")).unwrap();
    std::fs::create_dir_all(&config).unwrap();
    let rules =
        crate::host::confine::Confinement::new(&data, &data.join("runs/w"), &[], &[]).unwrap();
    let mut first = spec();
    first.resume = None;
    first.confine = Some(
        rules
            .clone()
            .with_claude_transcripts(&config.join("projects"), None, dir.path())
            .unwrap(),
    );
    let id = first
        .confine
        .as_ref()
        .unwrap()
        .fresh_session()
        .unwrap()
        .to_owned();
    let args: Vec<String> = run_args(&first, Path::new("/m"))
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let at = args
        .iter()
        .position(|a| a == "--session-id")
        .expect("named");
    assert_eq!(args[at + 1], id);
    assert!(!args.iter().any(|a| a == "--resume"));
    let mut later = spec();
    later.resume = Some("sess".into());
    later.confine = Some(
        rules
            .with_claude_transcripts(&config.join("projects"), Some("sess"), dir.path())
            .unwrap(),
    );
    let args: Vec<String> = run_args(&later, Path::new("/m"))
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert!(args.windows(2).any(|w| w == ["--resume", "sess"]));
    assert!(!args.iter().any(|a| a == "--session-id"));
    // An unconfined first turn is unchanged: Claude picks the id.
    let mut free = spec();
    free.resume = None;
    let args = run_args(&free, Path::new("/m"));
    assert!(!args.iter().any(|a| a == "--session-id"));
}

#[test]
fn the_permission_prompt_waits_as_long_as_the_approval_timeout() {
    use super::super::mcp_config;
    let config = mcp_config(Some("http://127.0.0.1:1/mcp/t"), Duration::from_secs(1800));
    let server = &config["mcpServers"][MCP_SERVER_NAME];
    // Approval timeout plus a 60 s margin, in milliseconds.
    assert_eq!(server["timeout"], json!(1_860_000));
    assert_eq!(server["url"], json!("http://127.0.0.1:1/mcp/t"));
    let short = mcp_config(None, Duration::from_secs(5));
    assert_eq!(
        short["mcpServers"][MCP_SERVER_NAME]["timeout"],
        json!(65_000)
    );
    // A huge timeout neither overflows nor passes what a JavaScript timer can hold.
    let huge = mcp_config(None, Duration::MAX);
    assert_eq!(
        huge["mcpServers"][MCP_SERVER_NAME]["timeout"],
        json!(24u64 * 24 * 60 * 60 * 1000)
    );
}

/// The login probe (I56), through the driver's own `probe()`: the engine's status command is the driver's fixed
/// `auth status`, run from a neutral folder with no settings-source argument, and a login line printed on stderr maps to
/// the signed-in state and account. The captured text is handed to the parsers and nothing else: the probe's answer is
/// the state, never the output.
#[cfg(unix)]
#[tokio::test]
async fn the_login_probe_runs_the_drivers_status_command_from_a_neutral_folder() {
    use crate::agents::driver::EngineDriver;
    use std::os::unix::fs::PermissionsExt;
    let dir = crate::testing::TempDir::new();
    let record = dir.path().join("record.txt");
    let script = dir.path().join("claude-status");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\nprintf '%s | %s\\n' \"$*\" \"$(pwd)\" >> '{record}'\ncase \"$*\" in\n  --version) printf '%s\\n' '2.1.318 (Claude Code)' ;;\n  \"auth status\") printf '%s\\n' '{{\"loggedIn\":true,\"email\":\"probe@example.test\"}}' >&2 ;;\nesac\n",
            record = record.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let probe = ClaudeDriver::new(
        script.to_string_lossy().into_owned(),
        Duration::from_secs(1800),
    )
    .probe()
    .await;
    assert_eq!(probe.version.as_deref(), Some("2.1.318"));
    assert_eq!(probe.auth, Some(orbyn_contracts::AuthState::LoggedIn));
    assert_eq!(probe.account.as_deref(), Some("probe@example.test"));
    let recorded = std::fs::read_to_string(&record).unwrap();
    // The arguments are the driver's: its own status command, and no settings-source argument for the login probe.
    let auth_line = recorded
        .lines()
        .find(|line| line.starts_with("auth status | "))
        .expect("the probe ran the driver's status command");
    let (args, cwd) = auth_line.split_once(" | ").unwrap();
    assert_eq!(args, "auth status");
    assert!(!recorded.contains("--setting-sources") && !recorded.contains("--bare"));
    // It runs from a neutral folder, not a checkout.
    assert_eq!(
        std::fs::canonicalize(cwd).unwrap(),
        std::fs::canonicalize(std::env::temp_dir()).unwrap()
    );
}

/// The probe is bounded: a status command that never answers is given up on, and the person reads "unknown" rather than a
/// wait. Its output is never stored; only the parsers see it (the test above reads the state, not the text).
#[cfg(unix)]
#[tokio::test]
async fn the_login_probe_gives_up_on_a_hanging_status_command() {
    use std::os::unix::fs::PermissionsExt;
    let dir = crate::testing::TempDir::new();
    let script = dir.path().join("claude-hangs");
    std::fs::write(&script, "#!/bin/sh\nsleep 60\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let program = script.to_string_lossy().into_owned();
    let started = std::time::Instant::now();
    let answer = crate::agents::engines::probe::read_login(
        &program,
        &["auth", "status"],
        parse_auth_status,
        parse_auth_account,
    )
    .await;
    assert_eq!(answer, (orbyn_contracts::AuthState::Unknown, None));
    assert!(
        started.elapsed() < std::time::Duration::from_secs(20),
        "the probe's own timeout ends a hanging status command"
    );
}

/// The cap's login side (I56): a status command past the 256 KiB capture is read to the cap
/// and ended, and the state and account still map from the kept text. The `REFUSED-TAIL` past
/// the cap would make the JSON invalid if it were read, so the mapped answer proves it was
/// refused.
#[cfg(unix)]
#[tokio::test]
async fn the_login_probe_keeps_answering_past_the_capture_cap() {
    use std::os::unix::fs::PermissionsExt;
    let dir = crate::testing::TempDir::new();
    let script = dir.path().join("claude-past-cap");
    std::fs::write(
        &script,
        "#!/bin/sh\nexec 1>/dev/null\nprintf '%s' '{\"loggedIn\":true,\"email\":\"probe@example.test\"}' >&2\nperl -e 'print \" \" x 300000; print \"REFUSED-TAIL\"' >&2\n",
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let program = script.to_string_lossy().into_owned();
    let started = std::time::Instant::now();
    let answer = crate::agents::engines::probe::read_login(
        &program,
        &["auth", "status"],
        parse_auth_status,
        parse_auth_account,
    )
    .await;
    assert_eq!(
        answer,
        (
            orbyn_contracts::AuthState::LoggedIn,
            Some("probe@example.test".into())
        ),
        "the kept text still maps, and the refused tail cannot make it invalid"
    );
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "the cap ends the status command rather than waiting for the rest"
    );
}

/// The wipe (I56): the status text is read only where the parsers map it, so the probe's
/// answer holds the mapped state, account, version and sign-in command and none of the text,
/// its token included. The signed-in, signed-out, unexpected-output and failing commands all
/// go through the same wipe.
#[cfg(unix)]
#[tokio::test]
async fn the_login_probe_wipes_the_status_text_and_keeps_the_mapped_answer() {
    use crate::agents::driver::EngineDriver;
    use std::os::unix::fs::PermissionsExt;
    let dir = crate::testing::TempDir::new();
    let canary = format!("orbyn-probe-canary-{}", crate::util::new_id());
    let script = |name: &str, answer: &str| -> String {
        let path = dir.path().join(name);
        std::fs::write(
            &path,
            format!(
                "#!/bin/sh\ncase \"$*\" in\n  --version) printf '%s\\n' '2.1.318 (Claude Code)' ;;\n  \"auth status\") {answer} ;;\nesac\n"
            ),
        )
        .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path.to_string_lossy().into_owned()
    };
    let cases = [
        (
            "signed-in",
            format!(
                "printf '%s\\n' '{{\"loggedIn\":true,\"email\":\"probe@example.test\",\"token\":\"sk-ant-{canary}\"}}' >&2"
            ),
            orbyn_contracts::AuthState::LoggedIn,
            Some("probe@example.test"),
        ),
        (
            "signed-out",
            format!(
                "printf '%s\\n' '{{\"loggedIn\":false,\"authMethod\":\"none\",\"token\":\"sk-ant-{canary}\"}}' >&2; exit 1"
            ),
            orbyn_contracts::AuthState::LoggedOut,
            None,
        ),
        (
            "unexpected",
            format!("printf '%s\\n' 'not json, {canary}' >&2"),
            orbyn_contracts::AuthState::Unknown,
            None,
        ),
        (
            "failing",
            format!("printf '%s\\n' '{canary}' >&2; exit 7"),
            orbyn_contracts::AuthState::LoggedOut,
            None,
        ),
    ];
    for (name, answer, auth, account) in cases {
        let program = script(name, &answer);
        let probe = ClaudeDriver::new(program, Duration::from_secs(1800))
            .probe()
            .await;
        // What is kept: the mapped answer, and the fields that describe the engine.
        assert_eq!(
            probe.version.as_deref(),
            Some("2.1.318"),
            "{name}: the version is kept"
        );
        assert_eq!(probe.auth, Some(auth), "{name}: the state is mapped");
        assert_eq!(
            probe.account.as_deref(),
            account,
            "{name}: the account is mapped"
        );
        assert!(probe.path.is_some(), "{name}: the program path is kept");
        assert_eq!(
            probe.sign_in_command.as_deref(),
            Some("claude auth login"),
            "{name}: the sign-in command is kept"
        );
        // What is removed: the text the answer came from.
        let answer = format!("{probe:?}");
        assert!(
            !answer.contains(&canary),
            "{name}: the status text reached the answer: {answer}"
        );
    }
}
