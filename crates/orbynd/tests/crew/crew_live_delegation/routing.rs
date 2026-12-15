use std::cell::{Cell, RefCell};
use std::time::Duration;

use serde_json::json;

use super::support::{self, FAKE, Service, TempDir};
use super::{
    bot_json, codex_thread_instructions, codex_turn_prompts, crew_options, init_git_project,
    put_json, ready_profile_json, wait_for_bot,
};

#[tokio::test]
async fn team_mode_injects_chief_of_staff_context_and_solo_mode_omits_it() {
    let dir = TempDir::new();
    let launches = dir.path().join("launches.jsonl");
    let checkout = init_git_project(&dir, "project");
    let service = Service::start(&dir.path().join("data"), crew_options(&launches));
    let project = service.project(&checkout, true).await;
    let lead = service.thread(&project, "codex").await;

    // 1. Unconfigured profile omits Chief of Staff coordinator context.
    service.admit(&lead, "unconfigured prompt").await;
    assert_eq!(service.finished(&lead).await, "completed");
    let contexts = codex_thread_instructions(&service);
    let last_context = contexts.last().expect("unconfigured context recorded");
    assert!(
        !last_context.contains("<chief_of_staff_coordinator>"),
        "{last_context}"
    );

    // 2. Ready profile in Team mode injects <chief_of_staff_coordinator> naming bots and crew_delegate.
    let (status, saved) = put_json(
        &service,
        &format!("/api/crew/projects/{project}/profile"),
        ready_profile_json(
            &project,
            "team",
            4,
            json!([bot_json("builder", "Builder", "builder", "codex", false)]),
        ),
    )
    .await;
    assert_eq!(status, 200, "{saved}");

    let before_team = codex_thread_instructions(&service).len();
    service.admit(&lead, "team mode prompt").await;
    assert_eq!(service.finished(&lead).await, "completed");
    let contexts = codex_thread_instructions(&service);
    assert!(contexts.len() > before_team, "{contexts:?}");
    let team_context = contexts.last().unwrap();
    assert!(
        team_context.contains("<chief_of_staff_coordinator>"),
        "{team_context}"
    );
    assert!(
        team_context.contains("</chief_of_staff_coordinator>"),
        "{team_context}"
    );
    assert!(team_context.contains("Builder"), "{team_context}");
    assert!(team_context.contains("crew_delegate"), "{team_context}");

    // 3. Solo mode omits <chief_of_staff_coordinator>.
    let (status, saved) = put_json(
        &service,
        &format!("/api/crew/projects/{project}/profile"),
        ready_profile_json(
            &project,
            "solo",
            4,
            json!([bot_json("builder", "Builder", "builder", "codex", false)]),
        ),
    )
    .await;
    assert_eq!(status, 200, "{saved}");

    let before_solo = codex_thread_instructions(&service).len();
    service.admit(&lead, "solo mode prompt").await;
    assert_eq!(service.finished(&lead).await, "completed");
    let contexts = codex_thread_instructions(&service);
    assert!(contexts.len() > before_solo, "{contexts:?}");
    let solo_context = contexts.last().unwrap();
    assert!(
        !solo_context.contains("<chief_of_staff_coordinator>"),
        "{solo_context}"
    );

    // 4. Unconfigured project with run_solo_once omits <chief_of_staff_coordinator>.
    let unconfigured_repo = init_git_project(&dir, "unconfigured-project");
    let unconfigured_project = service.project(&unconfigured_repo, true).await;
    let solo_once_thread = service.thread(&unconfigured_project, "codex").await;
    let (status, post_body) = service
        .send(
            &format!("/api/crew/threads/{solo_once_thread}/channel/post"),
            json!({
                "project_id": unconfigured_project,
                "text": "Explain this module",
                "run_solo_once": true
            }),
        )
        .await;
    assert_eq!(status, 200, "{post_body}");
    assert_eq!(post_body["state"], "cos_direct", "{post_body}");

    let before_solo_once = codex_thread_instructions(&service).len();
    service
        .admit(&solo_once_thread, "run solo once prompt")
        .await;
    assert_eq!(service.finished(&solo_once_thread).await, "completed");
    let contexts = codex_thread_instructions(&service);
    assert!(contexts.len() > before_solo_once, "{contexts:?}");
    let solo_once_context = contexts.last().unwrap();
    assert!(
        !solo_once_context.contains("<chief_of_staff_coordinator>"),
        "{solo_once_context}"
    );

    // 5. Switch back to Team mode and verify child worker threads omit <chief_of_staff_coordinator>.
    let (status, saved) = put_json(
        &service,
        &format!("/api/crew/projects/{project}/profile"),
        ready_profile_json(
            &project,
            "team",
            4,
            json!([bot_json("builder", "Builder", "builder", "codex", false)]),
        ),
    )
    .await;
    assert_eq!(status, 200, "{saved}");

    let before_worker_contexts = codex_thread_instructions(&service).len();
    let before_worker = codex_turn_prompts(&service).len();
    let (status, dispatch) = service
        .send(
            &format!("/api/crew/threads/{lead}/channel/post"),
            json!({
                "project_id": project,
                "text": "@Builder check child context omission"
            }),
        )
        .await;
    assert_eq!(status, 200, "{dispatch}");
    assert_eq!(dispatch["state"], "dispatched", "{dispatch}");

    wait_for_bot(&service, &lead, "builder", |bot| {
        bot["state"] == "dormant" && bot["status_label"] == "Done"
    })
    .await;
    let prompts = codex_turn_prompts(&service);
    assert!(
        prompts[before_worker..]
            .iter()
            .any(|p| p.contains("check child context omission")),
        "missing worker prompt in {prompts:?}"
    );
    let contexts = codex_thread_instructions(&service);
    assert!(contexts.len() > before_worker_contexts, "{contexts:?}");
    for worker_context in &contexts[before_worker_contexts..] {
        assert!(
            !worker_context.contains("<chief_of_staff_coordinator>"),
            "child worker thread must omit chief_of_staff_coordinator: {worker_context}"
        );
    }
    service.stop().await;
}

#[tokio::test]
async fn posting_at_builder_drains_queue_executes_real_worker_and_streams_updates() {
    let dir = TempDir::new();
    let launches = dir.path().join("launches.jsonl");
    let checkout = init_git_project(&dir, "project");
    let service = Service::start(&dir.path().join("data"), crew_options(&launches));
    let project = service.project(&checkout, true).await;
    let thread = service.thread(&project, "codex").await;

    let (status, saved) = put_json(
        &service,
        &format!("/api/crew/projects/{project}/profile"),
        ready_profile_json(
            &project,
            "team",
            4,
            json!([bot_json("builder", "Builder", "builder", "codex", true)]),
        ),
    )
    .await;
    assert_eq!(status, 200, "{saved}");

    let mut sse = service
        .sse(&format!("/api/crew/threads/{thread}/channel/stream"))
        .await;
    let initial = sse.next().await.expect("initial snapshot frame");
    assert_eq!(initial["thread_id"], thread.as_str(), "{initial}");
    assert_eq!(initial["state"], "idle", "{initial}");

    let (status, decision) = service
        .send(
            &format!("/api/crew/threads/{thread}/channel/post"),
            json!({
                "project_id": project,
                "text": "@Builder inspect project files"
            }),
        )
        .await;
    assert_eq!(status, 200, "{decision}");
    assert_eq!(decision["state"], "dispatched", "{decision}");

    let mut updates = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    let final_frame = loop {
        let remaining = deadline
            .checked_duration_since(tokio::time::Instant::now())
            .expect("timed out waiting for channel SSE completion update");
        let frame = tokio::time::timeout(remaining, sse.next())
            .await
            .expect("SSE stream timed out")
            .expect("SSE stream closed unexpectedly");
        updates.push(frame.clone());
        if frame["bots"].as_array().is_some_and(|list| {
            list.iter().any(|bot| {
                bot["bot_id"] == "builder"
                    && bot["state"] == "dormant"
                    && bot["status_label"] == "Done"
                    && bot["queue_depth"] == 0
            })
        }) {
            break frame;
        }
    };
    assert!(
        !updates.is_empty(),
        "expected live SSE updates for bot execution"
    );
    let sse_bot = final_frame["bots"]
        .as_array()
        .unwrap()
        .iter()
        .find(|bot| bot["bot_id"] == "builder")
        .unwrap();
    assert!(
        sse_bot["worker_thread_id"]
            .as_str()
            .is_some_and(|id| !id.is_empty()),
        "{sse_bot}"
    );
    assert!(
        sse_bot["last_summary"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty()),
        "{sse_bot}"
    );

    let polled = wait_for_bot(&service, &thread, "builder", |bot| {
        bot["state"] == "dormant" && bot["status_label"] == "Done"
    })
    .await;
    assert_eq!(polled["queue_depth"], 0, "{polled}");
    assert_eq!(
        polled["worker_thread_id"], sse_bot["worker_thread_id"],
        "{polled}"
    );
    assert!(
        polled["last_summary"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty()),
        "{polled}"
    );

    let worker_thread_id = sse_bot["worker_thread_id"]
        .as_str()
        .expect("worker_thread_id present")
        .to_owned();
    let worker_events = service.all_events(&worker_thread_id).await;
    assert!(
        worker_events.iter().any(|event| {
            event["event"]["type"] == "TEXT_MESSAGE_CONTENT"
                && event["event"]["delta"]
                    .as_str()
                    .is_some_and(|delta| delta.contains("inspect project files"))
        }),
        "expected worker prompt in worker transcript: {worker_events:?}"
    );
    assert!(
        !support::text_of(&worker_events).trim().is_empty(),
        "expected worker assistant output in transcript: {worker_events:?}"
    );

    let saw_bot_result = Cell::new(false);
    let assistant_text = RefCell::new(String::new());
    let events = service
        .events_until(&thread, None, |event| {
            if event["event"]["type"] == "CUSTOM" && event["event"]["name"] == "crew.bot_result" {
                saw_bot_result.set(true);
            }
            if event["event"]["type"] == "TEXT_MESSAGE_CONTENT"
                && !event["event"]["messageId"]
                    .as_str()
                    .unwrap_or_default()
                    .ends_with(":prompt")
                && let Some(delta) = event["event"]["delta"].as_str()
            {
                assistant_text.borrow_mut().push_str(delta);
            }
            saw_bot_result.get() && assistant_text.borrow().contains("**Builder**")
        })
        .await;
    let bot_result = events
        .iter()
        .find(|event| {
            event["event"]["type"] == "CUSTOM" && event["event"]["name"] == "crew.bot_result"
        })
        .unwrap_or_else(|| panic!("missing crew.bot_result event: {events:?}"));
    assert_eq!(
        bot_result["event"]["value"]["workerThreadId"], sse_bot["worker_thread_id"],
        "{bot_result}"
    );
    assert!(
        assistant_text.borrow().contains("**Builder**"),
        "{}",
        assistant_text.borrow()
    );
    service.stop().await;
}

#[tokio::test]
async fn unavailable_bot_provider_fails_cleanly_without_silent_swap_or_queue_hang() {
    let dir = TempDir::new();
    let launches = dir.path().join("launches.jsonl");
    // The engine is found through the resolver (`host/process.rs`), which on Windows completes a
    // name with no extension with every `PATHEXT` entry, so a copy named `temp-claude` would never
    // be found and the probe would report the provider unavailable. Name it as the host names a
    // program, the way the product's own launchers are named.
    let temp_claude = dir.path().join(if cfg!(windows) {
        "temp-claude.exe"
    } else {
        "temp-claude"
    });
    #[cfg(unix)]
    std::os::unix::fs::symlink(FAKE, &temp_claude).unwrap();
    #[cfg(not(unix))]
    std::fs::copy(FAKE, &temp_claude).unwrap();

    let mut options = crew_options(&launches);
    options.env.push((
        "ORBYN_CLAUDE_BIN".to_owned(),
        temp_claude.to_string_lossy().into_owned(),
    ));
    let checkout = init_git_project(&dir, "project");
    let service = Service::start(&dir.path().join("data"), options);
    let project = service.project(&checkout, true).await;
    let thread = service.thread(&project, "codex").await;

    // Confirm Ready while temp_claude is present (populates EngineManager status cache).
    let (status, saved) = put_json(
        &service,
        &format!("/api/crew/projects/{project}/profile"),
        ready_profile_json(
            &project,
            "team",
            4,
            json!([bot_json("builder", "Builder", "builder", "claude", false)]),
        ),
    )
    .await;
    assert_eq!(status, 200, "{saved}");

    // Make Builder's provider unavailable before drain without modifying the profile.
    std::fs::remove_file(&temp_claude).unwrap();
    let launches_before = service.launches().len();

    let (status, decision) = service
        .send(
            &format!("/api/crew/threads/{thread}/channel/post"),
            json!({
                "project_id": project,
                "text": "@Builder attempt work on unavailable provider"
            }),
        )
        .await;
    assert_eq!(status, 200, "{decision}");
    assert_eq!(decision["state"], "dispatched", "{decision}");

    let failed_bot = wait_for_bot(&service, &thread, "builder", |bot| {
        bot["state"] == "dormant" && bot["status_label"] == "Failed"
    })
    .await;
    assert_eq!(failed_bot["queue_depth"], 0, "{failed_bot}");
    assert!(
        failed_bot["last_error"]
            .as_str()
            .is_some_and(|err| !err.trim().is_empty()),
        "{failed_bot}"
    );

    let saw_bot_result = Cell::new(false);
    let assistant_text = RefCell::new(String::new());
    service
        .events_until(&thread, None, |event| {
            if event["event"]["type"] == "CUSTOM" && event["event"]["name"] == "crew.bot_result" {
                saw_bot_result.set(true);
            }
            if event["event"]["type"] == "TEXT_MESSAGE_CONTENT"
                && !event["event"]["messageId"]
                    .as_str()
                    .unwrap_or_default()
                    .ends_with(":prompt")
                && let Some(delta) = event["event"]["delta"].as_str()
            {
                assistant_text.borrow_mut().push_str(delta);
            }
            saw_bot_result.get() && assistant_text.borrow().contains("Builder")
        })
        .await;
    assert!(
        assistant_text.borrow().contains("Builder"),
        "{}",
        assistant_text.borrow()
    );

    // NoSilentModelSwap: no fallback provider (such as codex) was ever launched.
    let new_launches = &service.launches()[launches_before..];
    assert!(
        !new_launches
            .iter()
            .any(|launch| launch["mode"] == "codex" || launch["mode"] == "codex-turn"),
        "fallback provider launched unexpectedly: {new_launches:?}"
    );
    service.stop().await;
}

#[tokio::test]
async fn fifo_queue_and_max_parallel_bots_drain_sequentially_without_stranding() {
    let dir = TempDir::new();
    let launches = dir.path().join("launches.jsonl");
    let checkout = init_git_project(&dir, "project");
    let service = Service::start(&dir.path().join("data"), crew_options(&launches));
    let project = service.project(&checkout, true).await;
    let thread = service.thread(&project, "codex").await;

    let (status, saved) = put_json(
        &service,
        &format!("/api/crew/projects/{project}/profile"),
        ready_profile_json(
            &project,
            "team",
            1,
            json!([
                bot_json("builder", "Builder", "builder", "codex", false),
                bot_json("reviewer", "Reviewer", "reviewer", "claude", false),
            ]),
        ),
    )
    .await;
    assert_eq!(status, 200, "{saved}");

    // 1. Two @Builder requests in a row drain FIFO without stranding.
    let (status, first) = service
        .send(
            &format!("/api/crew/threads/{thread}/channel/post"),
            json!({
                "project_id": project,
                "text": "@Builder first sequential task"
            }),
        )
        .await;
    assert_eq!(status, 200, "{first}");
    let (status, second) = service
        .send(
            &format!("/api/crew/threads/{thread}/channel/post"),
            json!({
                "project_id": project,
                "text": "@Builder second sequential task"
            }),
        )
        .await;
    assert_eq!(status, 200, "{second}");

    let builder_done = wait_for_bot(&service, &thread, "builder", |bot| {
        bot["state"] == "dormant" && bot["status_label"] == "Done" && bot["queue_depth"] == 0
    })
    .await;
    assert_eq!(builder_done["queue_depth"], 0, "{builder_done}");

    let result_count = Cell::new(0usize);
    let summary_count = Cell::new(0usize);
    service
        .events_until(&thread, None, |event| {
            if event["event"]["type"] == "CUSTOM" && event["event"]["name"] == "crew.bot_result" {
                result_count.set(result_count.get() + 1);
            }
            if event["event"]["type"] == "TEXT_MESSAGE_CONTENT"
                && event["event"]["delta"]
                    .as_str()
                    .is_some_and(|d| d.contains("**Builder**"))
            {
                summary_count.set(summary_count.get() + 1);
            }
            result_count.get() >= 2 && summary_count.get() >= 2
        })
        .await;

    // 2. @everyone with max_parallel_bots = 1 drains both enabled bots sequentially.
    let (status, everyone) = service
        .send(
            &format!("/api/crew/threads/{thread}/channel/post"),
            json!({
                "project_id": project,
                "text": "@everyone verify sequential parallel cap"
            }),
        )
        .await;
    assert_eq!(status, 200, "{everyone}");

    wait_for_bot(&service, &thread, "builder", |bot| {
        bot["state"] == "dormant" && bot["status_label"] == "Done" && bot["queue_depth"] == 0
    })
    .await;
    // The fake reviewer returns prose. Its turn drains, but the batch remains unverified.
    let reviewer = wait_for_bot(&service, &thread, "reviewer", |bot| {
        bot["state"] == "dormant" && bot["status_label"] == "Failed" && bot["queue_depth"] == 0
    })
    .await;
    assert!(reviewer["active_task_id"].is_null(), "{reviewer}");
    assert!(reviewer["last_error"].is_null(), "{reviewer}");
    assert!(
        reviewer["last_summary"]
            .as_str()
            .is_some_and(|s| s.contains("unverified") && s.contains("structured review")),
        "{reviewer}"
    );

    let total_results = Cell::new(0usize);
    let saw_review_warning = Cell::new(false);
    let all_text = RefCell::new(String::new());
    service
        .events_until(&thread, None, |event| {
            if event["event"]["type"] == "CUSTOM" && event["event"]["name"] == "crew.bot_result" {
                total_results.set(total_results.get() + 1);
                let result = &event["event"]["value"];
                if result["botId"] == "reviewer" {
                    assert_eq!(result["status"], "Failed", "{result}");
                    assert_eq!(result["reviewRequired"], true, "{result}");
                    assert_eq!(result["reviewWarning"], reviewer["last_summary"]);
                    assert!(result["reviewDecision"].is_null(), "{result}");
                    saw_review_warning.set(true);
                }
            }
            if event["event"]["type"] == "TEXT_MESSAGE_CONTENT"
                && !event["event"]["messageId"]
                    .as_str()
                    .unwrap_or_default()
                    .ends_with(":prompt")
                && let Some(delta) = event["event"]["delta"].as_str()
            {
                all_text.borrow_mut().push_str(delta);
            }
            total_results.get() >= 4
                && saw_review_warning.get()
                && all_text.borrow().contains("**Builder**")
                && all_text.borrow().contains("**Reviewer**")
        })
        .await;
    service.stop().await;
}
