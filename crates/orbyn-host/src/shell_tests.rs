use super::*;

#[test]
fn crew_task_locators_are_single_read_only_flow_ids() {
    let id = format!("sha256:{}", "a".repeat(64));
    assert_eq!(
        link_route(&format!("orbyn://crew/task/{}", id.replace(':', "%3A"))),
        Some(format!("#/crew/flow/task/{}", id.replace(':', "%3A")))
    );
    assert_eq!(
        link_route("orbyn://crew/task/task_1-a.b").as_deref(),
        Some("#/crew/flow/task/task_1-a.b")
    );
    for segment in [
        "",
        ".",
        "..",
        "%2Ehidden",
        "a/b",
        "a/",
        "a//b",
        "a%2Fb",
        "a%5Cb",
        "a%252Fb",
        "a%3Fb",
        "a%23b",
        "a%00b",
        "a%20b",
        "a%",
        "a?once=1",
        "a#publish",
        "a/publish",
    ] {
        assert_eq!(
            link_route(&format!("orbyn://crew/task/{segment}")),
            None,
            "{segment}"
        );
    }
    assert!(link_route(&format!("orbyn://crew/task/{}", "a".repeat(97))).is_none());
    assert!(link_route("orbyn://crew/publish/task-1").is_none());
}

#[test]
fn links_reach_only_known_routes() {
    let route = |url: &str| link_route(url);
    assert_eq!(route("orbyn://").as_deref(), Some("#/"));
    assert_eq!(
        route("orbyn://thread/abc-1").as_deref(),
        Some("#/threads/abc-1")
    );
    assert_eq!(
        route("orbyn://threads/abc/").as_deref(),
        Some("#/threads/abc")
    );
    assert_eq!(route("orbyn://new/p1?x=1").as_deref(), Some("#/new/p1"));
    assert_eq!(
        route("orbyn://settings/about").as_deref(),
        Some("#/settings/about")
    );
    assert_eq!(route("orbyn://thread/..%2F..").as_deref(), None);
    assert_eq!(route("orbyn://thread/a/b").as_deref(), None);
    assert_eq!(route("orbyn://run/start").as_deref(), None);
    assert_eq!(route("https://example.com/thread/a").as_deref(), None);
}

fn ack_link(nonce: &str) -> String {
    format!("orbyn://new/p1?ack={nonce}")
}

fn open(shell: &ShellBridge, link: &str) {
    assert!(shell.on_line(&json!({ "type": "open_link", "url": link }).to_string()));
}

#[test]
fn a_valid_link_is_acknowledged_exactly_once() {
    let shell = ShellBridge::default();
    let nonce = "0123456789abcdef0123456789abcdef";
    open(&shell, &ack_link(nonce));
    assert!(shell.take_ack(nonce));
    assert!(!shell.take_ack(nonce));
}

#[test]
fn an_expired_acknowledgement_is_not_taken() {
    let shell = ShellBridge::default();
    let nonce = "0123456789abcdef0123456789abcdef";
    open(&shell, &ack_link(nonce));
    let late = Instant::now() + ACK_TTL + Duration::from_millis(1);
    assert!(!shell.take_ack_at(nonce, late));
    assert!(!shell.take_ack(nonce));
}

#[test]
fn an_invalid_route_nonce_or_web_link_is_not_acknowledged() {
    let shell = ShellBridge::default();
    let nonce = "0123456789abcdef0123456789abcdef";
    open(&shell, &format!("orbyn://run/start?ack={nonce}"));
    open(&shell, &format!("https://example.com/?ack={nonce}"));
    assert!(!shell.take_ack(nonce));
    for bad in [
        "a".repeat(31),
        "a".repeat(33),
        "A".repeat(32),
        format!("{}g", "a".repeat(31)),
    ] {
        open(&shell, &ack_link(&bad));
        assert!(!shell.take_ack(&bad), "{bad}");
    }
}

#[test]
fn only_the_newest_acknowledgements_are_kept() {
    let shell = ShellBridge::default();
    let nonces: Vec<String> = (0..ACK_LIMIT + 8)
        .map(|index| format!("{index:032x}"))
        .collect();
    for nonce in &nonces {
        open(&shell, &ack_link(nonce));
    }
    assert_eq!(lock(&shell.acks).len(), ACK_LIMIT);
    for nonce in &nonces[..8] {
        assert!(!shell.take_ack(nonce), "{nonce}");
    }
    for nonce in &nonces[8..] {
        assert!(shell.take_ack(nonce), "{nonce}");
    }
}

#[test]
fn an_acknowledgement_does_not_change_the_route() {
    let nonce = "0123456789abcdef0123456789abcdef";
    assert_eq!(link_route(&ack_link(nonce)).as_deref(), Some("#/new/p1"));
    assert_eq!(
        link_route(&format!("orbyn://?ack={nonce}")).as_deref(),
        Some("#/")
    );
}

#[test]
fn only_short_web_links_go_on_to_core() {
    assert_eq!(
        web_link("HTTPS://Example.com/a?b=1").as_deref(),
        Some("https://example.com/a?b=1")
    );
    assert_eq!(
        web_link("http://127.0.0.1:5000").as_deref(),
        Some("http://127.0.0.1:5000/")
    );
    assert_eq!(web_link("file:///etc/passwd"), None);
    assert_eq!(web_link("javascript:alert(1)"), None);
    assert_eq!(web_link("vscode://file/x"), None);
    assert_eq!(web_link("https://"), None);
    assert_eq!(web_link("https://example.com/\nx"), None);
    assert_eq!(web_link("https://example.com/a\u{7}"), None);
    let long = format!("https://example.com/{}", "a".repeat(WEB_LINK_LIMIT));
    assert_eq!(web_link(&long), None);
}

#[tokio::test]
async fn a_web_link_waits_for_core_and_a_flood_is_dropped() {
    let shell = ShellBridge::default();
    assert!(shell.on_line(r#"{"type":"open_link","url":"https://example.com/"}"#));
    for _ in 0..WAITING_WEB_LINKS + 4 {
        shell.on_line(r#"{"type":"open_link","url":"https://example.com/more"}"#);
    }
    // Nothing reaches a window on its own: Core decides and then publishes.
    assert!(shell.watch().held.is_empty());
    let mut waiting = lock(&shell.waiting_web_links).take().unwrap();
    assert_eq!(
        waiting.recv().await.as_deref(),
        Some("https://example.com/")
    );
    let mut rest = 0;
    while waiting.try_recv().is_ok() {
        rest += 1;
    }
    assert_eq!(rest, WAITING_WEB_LINKS - 1);
}

#[test]
fn preview_subscriber_does_not_consume_a_held_show_preview() {
    let shell = ShellBridge::default();
    let intent = ShellEvent::ShowPreview {
        thread_id: "thread".into(),
        tab_id: "tab".into(),
    };
    shell.publish(intent.clone());
    let _preview = shell.watch_auxiliary();
    let main = shell.watch();
    assert_eq!(main.held, vec![intent]);
    drop(main);
    assert!(shell.watch().held.is_empty());
}

#[test]
fn preview_intent_waits_when_only_auxiliary_windows_are_listening() {
    let shell = ShellBridge::default();
    let _preview = shell.watch_auxiliary();
    let intent = ShellEvent::ShowPreview {
        thread_id: "thread".into(),
        tab_id: "tab".into(),
    };
    shell.publish(intent.clone());
    let main = shell.watch();
    assert_eq!(main.held, vec![intent]);
}

#[test]
fn an_internal_observer_does_not_count_as_a_main_window() {
    let shell = ShellBridge::default();
    let mut observer = shell.watch_observer();
    assert_eq!(shell.status().windows, 0);
    let intent = ShellEvent::ShowPreview {
        thread_id: "thread".into(),
        tab_id: "tab".into(),
    };
    let navigate = ShellEvent::Navigate {
        href: "#/usage".into(),
    };
    let command = ShellEvent::Command {
        command: "chat.new".into(),
    };
    shell.publish(intent.clone());
    shell.publish(navigate.clone());
    shell.publish(command.clone());
    assert_eq!(observer.events.try_recv().unwrap(), intent);
    assert_eq!(observer.events.try_recv().unwrap(), navigate);
    assert_eq!(observer.events.try_recv().unwrap(), command);
    let main = shell.watch();
    assert_eq!(main.held, vec![intent, navigate, command]);
}

#[test]
fn main_receives_live_preview_once_without_a_held_copy() {
    let shell = ShellBridge::default();
    let _auxiliary = shell.watch_auxiliary();
    let mut main = shell.watch();
    let intent = ShellEvent::ShowPreview {
        thread_id: "thread".into(),
        tab_id: "tab".into(),
    };
    shell.publish(intent.clone());
    assert_eq!(main.events.try_recv().unwrap(), intent);
    drop(main);
    assert!(shell.watch().held.is_empty());
}

#[test]
fn events_wait_for_the_first_window_and_are_counted_out() {
    let shell = ShellBridge::default();
    assert!(shell.on_line(r#"{"type":"open_link","url":"orbyn://usage"}"#));
    assert!(!shell.on_line(r#"{"type":"app_update_none"}"#));
    assert!(!shell.on_line("not json"));
    let mut first = shell.watch();
    assert_eq!(shell.status().windows, 1);
    assert_eq!(
        first.held,
        [ShellEvent::Navigate {
            href: "#/usage".into()
        }]
    );
    assert!(shell.on_line(r#"{"type":"menu_command","command":"chat.new"}"#));
    assert_eq!(
        first.events.try_recv().unwrap(),
        ShellEvent::Command {
            command: "chat.new".into()
        }
    );
    drop(first);
    assert_eq!(shell.status().windows, 0);
    assert!(shell.watch().held.is_empty());
}

#[tokio::test]
async fn an_image_dialog_returns_only_its_own_absolute_answer() {
    let bridge = Arc::new(ShellBridge::default());
    assert!(matches!(
        bridge.choose_image().await,
        Err(CoreError::Unsupported(_))
    ));
    let (lines, mut sent) = mpsc::unbounded_channel();
    bridge.attach(lines);
    let waiting = tokio::spawn({
        let bridge = bridge.clone();
        async move { bridge.choose_image().await }
    });
    let asked = sent.recv().await.unwrap();
    assert_eq!(asked["type"], "choose_project_image");
    let id = asked["request_id"].as_str().unwrap().to_owned();
    // A second dialog is refused while the first is open.
    assert!(matches!(
        bridge.choose_image().await,
        Err(CoreError::Invalid(_))
    ));
    // Another request's answer changes nothing.
    assert!(
        bridge.on_line(
            &json!({ "type": "project_image_chosen", "request_id": "other", "path": "/x.png" })
                .to_string()
        )
    );
    let chosen = if cfg!(windows) {
        "C:\\images\\logo.png"
    } else {
        "/images/logo.png"
    };
    bridge.on_line(
        &json!({ "type": "project_image_chosen", "request_id": id, "path": chosen }).to_string(),
    );
    assert_eq!(
        waiting.await.unwrap().unwrap(),
        Some(std::path::PathBuf::from(chosen))
    );

    let waiting = tokio::spawn({
        let bridge = bridge.clone();
        async move { bridge.choose_image().await }
    });
    let id = sent.recv().await.unwrap()["request_id"]
        .as_str()
        .unwrap()
        .to_owned();
    bridge.on_line(
        &json!({ "type": "project_image_chosen", "request_id": id, "path": "relative.png" })
            .to_string(),
    );
    assert_eq!(
        waiting.await.unwrap().unwrap(),
        None,
        "a relative path reads as cancelled"
    );
}

#[test]
fn a_request_reaches_the_shell_and_fails_without_one() {
    let shell = ShellBridge::default();
    assert!(shell.request(ShellAction::ZoomIn).is_err());
    let (lines, mut out) = mpsc::unbounded_channel();
    shell.attach(lines);
    shell.request(ShellAction::ZoomReset).unwrap();
    assert_eq!(
        out.try_recv().unwrap(),
        json!({ "type": "shell_action", "action": "zoom_reset" })
    );
}

#[test]
fn preview_window_uses_only_validated_identifiers_and_requires_a_shell() {
    let shell = ShellBridge::default();
    assert!(shell.preview_window("thread-1", "tab_1").is_err());
    let (lines, mut out) = mpsc::unbounded_channel();
    shell.attach(lines);
    assert!(shell.preview_window("../other", "tab_1").is_err());
    assert!(out.try_recv().is_err());
    shell.preview_window("thread-1", "tab_1").unwrap();
    assert_eq!(
        out.try_recv().unwrap(),
        json!({
            "type": "preview_window", "thread_id": "thread-1", "tab_id": "tab_1"
        })
    );
}

#[test]
fn facts_replace_what_was_known_and_tell_the_windows() {
    let shell = ShellBridge::default();
    let mut watch = shell.watch();
    let line = r#"{"type":"shell_facts","cli":{"path":"/x/orbyn","installed":true},
            "permissions":[{"id":"accessibility","granted":false}]}"#;
    assert!(shell.on_line(&line.replace('\n', "")));
    assert_eq!(watch.events.try_recv().unwrap(), ShellEvent::Changed);
    let facts = shell.status().facts;
    assert!(facts.cli.unwrap().installed);
    assert_eq!(facts.permissions.len(), 1);
    assert!(shell.on_line(r#"{"type":"shell_facts"}"#));
    assert_eq!(shell.status().facts, ShellFacts::default());
}

#[test]
fn the_command_folder_and_path_hint_parse_and_an_older_line_without_them_still_does() {
    let shell = ShellBridge::default();
    let line = r#"{"type":"shell_facts","cli":{"path":"/x/orbyn","installed":true,
            "folder":"/x","on_path":false},"permissions":[]}"#;
    assert!(shell.on_line(&line.replace('\n', "")));
    let cli = shell.status().facts.cli.unwrap();
    assert_eq!(cli.folder.as_deref(), Some("/x"));
    assert_eq!(cli.on_path, Some(false));
    let old =
        r#"{"type":"shell_facts","cli":{"path":"/x/orbyn","installed":true},"permissions":[]}"#;
    assert!(shell.on_line(old));
    let cli = shell.status().facts.cli.unwrap();
    assert!(cli.folder.is_none());
    assert!(cli.on_path.is_none());
}

#[test]
fn a_power_line_updates_the_whole_state() {
    let shell = ShellBridge::default();
    assert_eq!(shell.power(), PowerState::default());
    assert!(shell.on_line(r#"{"type":"power","locked":true,"on_battery":true,"low_power":true}"#));
    assert_eq!(
        shell.power(),
        PowerState {
            locked: true,
            on_battery: true,
            low_power: true
        }
    );
}

#[test]
fn a_partial_power_line_reads_missing_fields_as_false() {
    let shell = ShellBridge::default();
    assert!(shell.on_line(r#"{"type":"power","locked":true}"#));
    assert_eq!(
        shell.power(),
        PowerState {
            locked: true,
            on_battery: false,
            low_power: false
        }
    );
}

#[test]
fn a_later_power_line_replaces_the_earlier_one() {
    let shell = ShellBridge::default();
    assert!(shell.on_line(r#"{"type":"power","locked":true,"on_battery":true,"low_power":true}"#));
    assert!(
        shell.on_line(r#"{"type":"power","locked":false,"on_battery":false,"low_power":true}"#)
    );
    assert_eq!(
        shell.power(),
        PowerState {
            locked: false,
            on_battery: false,
            low_power: true
        }
    );
    // A line with no fields at all clears what was known.
    assert!(shell.on_line(r#"{"type":"power"}"#));
    assert_eq!(shell.power(), PowerState::default());
}

#[test]
fn garbage_power_fields_read_as_false_and_do_not_panic() {
    let shell = ShellBridge::default();
    for line in [
        r#"{"type":"power","locked":"yes","on_battery":1,"low_power":null}"#,
        r#"{"type":"power","locked":{},"on_battery":[],"low_power":"true"}"#,
        r#"{"type":"power","locked":-1,"on_battery":1.5,"low_power":0}"#,
    ] {
        assert!(shell.on_line(line));
        assert_eq!(shell.power(), PowerState::default(), "{line}");
    }
}

#[test]
fn a_long_wait_keeps_the_newest_events() {
    let shell = ShellBridge::default();
    for _ in 0..HELD_EVENTS + 3 {
        shell.on_line(r#"{"type":"menu_command","command":"a"}"#);
    }
    shell.on_line(r#"{"type":"menu_command","command":"last"}"#);
    let held = shell.watch().held.clone();
    assert_eq!(held.len(), HELD_EVENTS);
    assert_eq!(
        held.last(),
        Some(&ShellEvent::Command {
            command: "last".into()
        })
    );
}

#[tokio::test]
async fn a_page_job_takes_only_its_own_answer_and_a_late_one_is_dropped() {
    let bridge = Arc::new(ShellBridge::default());
    // No shell: the job is refused rather than left waiting.
    let refused = bridge.ask_page(json!({ "type": "page_check" }), "a");
    assert!(matches!(refused, Err(CoreError::Unsupported(_))));
    assert!(lock(&bridge.pages).is_empty());

    let (lines, mut sent) = mpsc::unbounded_channel();
    bridge.attach(lines);
    let asked = bridge
        .ask_page(
            json!({ "type": "page_check", "url": "http://127.0.0.1:1/" }),
            "a",
        )
        .expect("the shell is attached");
    assert_eq!(sent.recv().await.unwrap()["type"], "page_check");
    // Another job's answer changes nothing.
    assert!(bridge.on_line(r#"{"type":"page_check_answer","request_id":"b","status":200}"#));
    assert!(lock(&bridge.pages).contains_key("a"));
    assert!(bridge.on_line(r#"{"type":"page_check_answer","request_id":"a","status":204}"#));
    assert_eq!(asked.await.unwrap()["status"], 204);
    assert!(lock(&bridge.pages).is_empty());
    // An answer for a job that gave up is accepted and dropped.
    assert!(bridge.on_line(r#"{"type":"page_check_answer","request_id":"a","status":200}"#));
}

#[tokio::test]
async fn an_overlay_job_takes_only_its_own_answer_and_cleans_up() {
    let bridge = Arc::new(ShellBridge::default());
    assert!(matches!(
        bridge.ask_page(json!({ "type": "computer_overlay_dispatch" }), "a"),
        Err(CoreError::Unsupported(_))
    ));

    let (lines, mut sent) = mpsc::unbounded_channel();
    bridge.attach(lines);
    let asked = bridge
        .ask_page(
            json!({ "type": "computer_overlay_dispatch", "command": { "kind": "clear" } }),
            "a",
        )
        .expect("the shell is attached");
    assert_eq!(
        sent.recv().await.unwrap()["type"],
        "computer_overlay_dispatch"
    );
    assert!(bridge.on_line(r#"{"type":"computer_overlay_answer","request_id":"b","ok":true}"#));
    assert!(bridge.on_line(r#"{"type":"computer_overlay_answer","request_id":"a","ok":true}"#));
    assert_eq!(asked.await.unwrap()["ok"], true);
}

#[test]
fn overlay_mode_messages_follow_the_service_mode() {
    let bridge = ShellBridge::default();
    let (lines, mut sent) = mpsc::unbounded_channel();
    bridge.attach(lines);
    assert!(bridge.set_overlay_mode(ComputerMode::Controlled));
    assert_eq!(sent.try_recv().unwrap()["mode"], "controlled");
    assert!(bridge.set_overlay_mode(ComputerMode::Off));
    assert_eq!(sent.try_recv().unwrap()["mode"], "guide_only");
    let clear = sent.try_recv().expect("clear on off");
    assert_eq!(clear["command"]["kind"], "clear");
}
