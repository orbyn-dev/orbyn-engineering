//! A person's one-time answer to a held command, through a real `Core`, the real gate and a played desktop shell (the
//! presence messages of `autopilot::presence`). The lead says no, so a command is denied and held; the person then approves it
//! once, denies it or dismisses it. Values that stand for a secret are built at run time and named by label.

use std::sync::Arc;

use orbyn_contracts::{ActionKind, AutopilotHeldState as State, StopReason};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::crew::tests::autopilot::support::{
    Scripted, approvers, ask, events, kinds, request, running, scope, second_task,
};
use crate::crew::tests::support::harness::{KEY_MARKER, Turn, World, world};
use crate::crew::{APPROVAL_LIFETIME_SECS, HELD_LIFETIME_SECS, Mode, ModeScope};
use crate::error::CoreError;
use crate::governance::approvals::Verdict;
use crate::host::presence::PRESENCE_LIFETIME_SECS;
use crate::testing::run_git;
use crate::util::unix_now;

/// The body of the one event of `kind` a task recorded: the read filters by kind, so a test names the
/// event it means instead of reading a place in the list; none or several fails here with the rows.
fn one_event_body(w: &World, task: &str, kind: &str) -> Value {
    let rows = events(w, task, kind);
    match rows.as_slice() {
        [row] => row.body.clone(),
        [] => panic!("the task recorded no {kind} event: {rows:?}"),
        rows => panic!(
            "{} {kind} events where the test expects one: {rows:?}",
            rows.len()
        ),
    }
}

/// Plays the desktop shell: sends one line the way the shell does and returns the service's answer.
pub(in crate::crew::tests) fn shell_says(w: &World, line: &Value, now: i64) -> Value {
    let (lines, mut answers) = mpsc::unbounded_channel();
    w.core.shell.attach(lines);
    assert!(w.core.presence_line_at(&line.to_string(), now));
    answers.try_recv().expect("the service answered")
}

pub(in crate::crew::tests) fn describe(w: &World, hold: &str, now: i64) -> Value {
    shell_says(
        w,
        &json!({ "type": "presence_describe", "request_id": "r-1", "hold_id": hold }),
        now,
    )
}

/// A nonce as the shell mints one: 16 random bytes, hex. Tests draw theirs at run time, never from a literal.
pub(in crate::crew::tests) fn fresh_nonce() -> String {
    crate::util::random_token().unwrap()[..32].to_owned()
}

/// Another nonce of the same shape, different from `other` by construction.
pub(in crate::crew::tests) fn different_from(other: &str) -> String {
    let mut nonce = fresh_nonce();
    while nonce == other {
        nonce = fresh_nonce();
    }
    nonce
}

/// The whole of what the shell does after a click on Approve: describe, then grant what was described. Returns the nonce.
pub(in crate::crew::tests) fn grant_at(w: &World, hold: &str, nonce: &str, now: i64) -> String {
    let shown = describe(w, hold, now);
    assert_eq!(shown["type"], "presence_hold", "{shown}");
    let ready = shell_says(
        w,
        &json!({
            "type": "presence_grant", "request_id": "r-2", "nonce": nonce, "hold_id": hold,
            "thread_id": shown["thread_id"], "task_id": shown["task_id"],
            "command_sha256": shown["command_sha256"],
        }),
        now,
    );
    assert_eq!(
        ready,
        json!({ "type": "presence_ready", "request_id": "r-2" })
    );
    nonce.to_owned()
}

pub(in crate::crew::tests) fn grant_for(w: &World, hold: &str) -> String {
    grant_at(w, hold, &fresh_nonce(), unix_now())
}

/// The world `held_world` sets up: the lead says no to everything, and a desktop shell is attached.
fn held_shell(w: World) -> World {
    let lead = Scripted::no("alpha", "alpha");
    w.core.set_crew_approvers(approvers(&lead, &[]));
    // The channel stays open for the whole test, so the service has a shell to answer to.
    let (lines, answers) = mpsc::unbounded_channel();
    w.core.shell.attach(lines);
    std::mem::forget(answers);
    w
}

/// A world with the deny-all lead and an attached shell, before any task.
pub(in crate::crew::tests) async fn held_ready() -> World {
    held_shell(world(true, Arc::new(|_, _| Turn::Hang)).await)
}

/// A running task whose lead says no to everything, with a desktop shell attached.
pub(in crate::crew::tests) async fn held_world() -> (World, String) {
    let (w, id) = running().await;
    (held_shell(w), id)
}

pub(in crate::crew::tests) async fn hold_of(w: &World, id: &str, command: &str) -> String {
    let verdict = request(w, id, ActionKind::Command, command).await;
    assert!(matches!(verdict, Verdict::Deny(_)), "the lead said no");
    let list = w.core.autopilot_held().unwrap();
    list.items
        .iter()
        .find(|item| item.task_id == id && item.command == command && item.state == State::Held)
        .map(|item| item.id.clone())
        .expect("the denied command is held")
}

/// The second this hold was made, read back from its own age so a slow machine cannot move it: a test that
/// sets times from the real clock after the hold exists drifts past the hold's lifetime when the run is loaded.
fn created_at(w: &World, hold: &str) -> i64 {
    let now = unix_now();
    let age = w
        .core
        .autopilot_held_at(now)
        .unwrap()
        .items
        .iter()
        .find(|item| item.id == hold)
        .expect("the hold is listed")
        .age_secs;
    now - i64::from(age)
}

pub(in crate::crew::tests) fn state_of(w: &World, hold: &str) -> State {
    w.core
        .autopilot_held()
        .unwrap()
        .items
        .iter()
        .find(|item| item.id == hold)
        .unwrap()
        .state
}

#[tokio::test]
async fn a_denied_command_is_held_once_and_a_retry_does_not_add_another() {
    let (w, id) = held_world().await;
    let hold = hold_of(&w, &id, "make deploy").await;
    let again = request(&w, &id, ActionKind::Command, "make deploy").await;
    assert!(matches!(again, Verdict::Deny(_)));
    assert_eq!(w.core.autopilot_held().unwrap().items.len(), 1);
    let held = one_event_body(&w, &id, "held");
    assert_eq!(held["hold"], hold);
    assert_eq!(held["decided_by"], "autopilot");
    assert!(
        held["bound"].as_str().unwrap().starts_with("hmac-sha256:"),
        "the row names the keyed binding, never a plain digest a reader can test"
    );
}

#[tokio::test]
async fn approving_once_lets_exactly_one_retry_of_the_same_command_through() {
    let (w, id) = held_world().await;
    let hold = hold_of(&w, &id, "make deploy").await;
    let nonce = grant_for(&w, &hold);

    let approved = w
        .core
        .autopilot_approve_once(&hold, Some(&nonce))
        .await
        .unwrap();
    assert_eq!(approved.state, State::Approved);

    let verdict = request(&w, &id, ActionKind::Command, "make deploy").await;
    assert_eq!(verdict, Verdict::Allow, "the one retry");
    let replay = request(&w, &id, ActionKind::Command, "make deploy").await;
    assert!(matches!(replay, Verdict::Deny(_)), "single use");
    assert_eq!(state_of(&w, &hold), State::Used);

    let rows = kinds(&w, &id);
    for kind in ["held", "approved_once", "hold_used"] {
        assert!(rows.iter().any(|k| k == kind), "{kind}: {rows:?}");
    }
    let approved_row = one_event_body(&w, &id, "approved_once");
    assert_eq!(approved_row["decided_by"], "person");
    assert_eq!(approved_row["via"], "desktop_presence");
    let allowed = one_event_body(&w, &id, "allowed");
    assert_eq!(allowed["decided_by"], "person");
    assert_eq!(allowed["hold"], hold);
}

/// The approval is bound to the command, its arguments and the thread. Each case has its own task: three denials in a row stop one.
#[tokio::test]
async fn an_approval_covers_only_the_exact_command_arguments_and_thread() {
    let w = held_ready().await;
    for (n, case) in ["command", "spacing", "arguments", "paths", "thread"]
        .into_iter()
        .enumerate()
    {
        // Each task writes paths no earlier task holds, since a running task keeps its lease.
        let writes = format!("src/case-{n}/**");
        let id = second_task(&w, case, &writes).await;
        let hold = hold_of(&w, &id, "make deploy").await;
        let nonce = grant_for(&w, &hold);
        w.core
            .autopilot_approve_once(&hold, Some(&nonce))
            .await
            .unwrap();
        let mut other = ask(ActionKind::Command, "make deploy", &[]);
        let mut from = scope(&w, &id);
        match case {
            "command" => other.target = "make deploy now".into(),
            "spacing" => other.target = "make  deploy".into(),
            "arguments" => other.detail = serde_json::json!({ "args": ["--prod"] }),
            "paths" => other.paths = vec!["src/a.rs".into()],
            _ => from.thread_id = "another-thread".into(),
        }
        let verdict = w.core.gate.request(&from, other).await;
        assert!(matches!(verdict, Verdict::Deny(_)), "{case}");
        assert_eq!(state_of(&w, &hold), State::Approved, "{case}: still unused");
        let exact = request(&w, &id, ActionKind::Command, "make deploy").await;
        assert_eq!(
            exact,
            Verdict::Allow,
            "{case}: the exact request still goes"
        );
    }
}

#[tokio::test]
async fn an_approval_needs_this_holds_own_unused_grant() {
    let (w, id) = held_world().await;
    let hold = hold_of(&w, &id, "make deploy").await;
    let other = hold_of(&w, &id, "make ship").await;

    // No nonce at all: a caller with only the service token. A wrong one, and one that nothing granted.
    let none = w.core.autopilot_approve_once(&hold, None).await;
    assert!(matches!(none, Err(CoreError::PresenceRequired)));
    let wrong = w
        .core
        .autopilot_approve_once(&hold, Some(&fresh_nonce()))
        .await;
    assert!(matches!(wrong, Err(CoreError::PresenceRequired)));
    let unknown = w
        .core
        .autopilot_approve_once("hold-nope", Some(&fresh_nonce()))
        .await;
    assert!(matches!(unknown, Err(CoreError::PresenceRequired)));

    // A grant made for another hold does not cover this one.
    let for_other = grant_for(&w, &other);
    let swapped = w.core.autopilot_approve_once(&hold, Some(&for_other)).await;
    assert!(matches!(swapped, Err(CoreError::PresenceRequired)));
    assert_eq!(state_of(&w, &hold), State::Held, "nothing was approved");

    // A wrong nonce does not burn the grant: the right one still works afterwards.
    let nonce = grant_for(&w, &hold);
    let wrong = w
        .core
        .autopilot_approve_once(&hold, Some(&different_from(&nonce)))
        .await;
    assert!(matches!(wrong, Err(CoreError::PresenceRequired)));
    w.core
        .autopilot_approve_once(&hold, Some(&nonce))
        .await
        .unwrap();

    // Used up by its first use: a replay with the same nonce fails, and so does a fresh grant on a decided hold.
    let replay = w.core.autopilot_approve_once(&hold, Some(&nonce)).await;
    assert!(matches!(replay, Err(CoreError::PresenceRequired)));
    let refused = describe(&w, &hold, unix_now());
    assert_eq!(refused["type"], "presence_refused");
    assert_eq!(refused["code"], "gone");
    let twice = w
        .core
        .autopilot_approve_once(&hold, Some(&fresh_nonce()))
        .await;
    assert!(matches!(twice, Err(CoreError::PresenceRequired)));
}

#[tokio::test]
async fn the_shell_is_told_what_the_dialog_shows_and_nothing_from_the_window() {
    let (w, id) = held_world().await;
    let command = format!("make deploy -- echo {KEY_MARKER}");
    request(&w, &id, ActionKind::Command, &command).await;
    let hold = open_hold(&w, &id);
    let shown = describe(&w, &hold.id, unix_now());
    assert_eq!(shown["type"], "presence_hold");
    assert_eq!(shown["request_id"], "r-1");
    assert_eq!(shown["hold_id"], hold.id);
    assert_eq!(shown["task_id"], id);
    assert_eq!(shown["thread_id"], w.worker(&id));
    assert_eq!(shown["command_shown"], hold.command);
    assert!(
        !shown["command_shown"]
            .as_str()
            .unwrap()
            .contains(KEY_MARKER)
    );
    assert_eq!(shown["command_sha256"].as_str().unwrap().len(), 64);
    assert_eq!(shown["task_title"], "Add a parse_duration function.");
    let run = w.core.store.crew_run(&id).unwrap().unwrap();
    assert_eq!(shown["worker_name"], run.member);
    assert!(!shown.to_string().contains(KEY_MARKER));
    // A line that is not for this side is left for the next reader, and a request id the shell cannot have made is dropped.
    assert!(
        !w.core
            .presence_line_at(r#"{"type":"open_link"}"#, unix_now())
    );
    assert!(!w.core.presence_line_at("not json", unix_now()));
    assert!(
        w.core.presence_line_at(
            &json!({ "type": "presence_describe", "request_id": "bad id!", "hold_id": hold.id })
                .to_string(),
            unix_now()
        )
    );
}

#[tokio::test]
async fn a_grant_is_recorded_only_for_the_hold_as_it_stands_now() {
    let (w, id) = held_world().await;
    let hold = hold_of(&w, &id, "make deploy").await;
    let shown = describe(&w, &hold, unix_now());
    let nonce = fresh_nonce();
    let grant = |what: Value, now: i64| {
        let mut line = json!({
            "type": "presence_grant", "request_id": "r-2", "nonce": nonce, "hold_id": hold,
            "thread_id": shown["thread_id"], "task_id": shown["task_id"],
            "command_sha256": shown["command_sha256"],
        });
        line.as_object_mut()
            .unwrap()
            .extend(what.as_object().unwrap().clone());
        shell_says(&w, &line, now)
    };
    let code = |answer: Value| {
        assert_eq!(answer["type"], "presence_refused", "{answer}");
        answer["code"].as_str().unwrap().to_owned()
    };
    // Another command's hash, another thread, another task, another hold: nothing is recorded.
    assert_eq!(
        code(grant(
            json!({ "command_sha256": "0".repeat(64) }),
            unix_now()
        )),
        "mismatch"
    );
    assert_eq!(
        code(grant(json!({ "thread_id": "another-thread" }), unix_now())),
        "mismatch"
    );
    assert_eq!(
        code(grant(json!({ "task_id": "another-task" }), unix_now())),
        "mismatch"
    );
    assert_eq!(
        code(grant(json!({ "hold_id": "hold-nope" }), unix_now())),
        "not_found"
    );
    assert_eq!(
        code(grant(json!({ "hold_id": "../x" }), unix_now())),
        "invalid"
    );
    assert_eq!(
        code(grant(json!({ "nonce": nonce[..8] }), unix_now())),
        "invalid"
    );
    assert_eq!(
        code(grant(
            json!({ "nonce": format!("A{}", &nonce[1..]) }),
            unix_now()
        )),
        "invalid"
    );
    assert!(matches!(
        w.core.autopilot_approve_once(&hold, Some(&nonce)).await,
        Err(CoreError::PresenceRequired)
    ));
    assert_eq!(w.core.presence.len(), 0);

    // The hold ends before the person clicks: the grant is refused, and the end of the task is the same.
    w.core.autopilot_dismiss_held(&hold).unwrap();
    assert_eq!(code(grant(json!({}), unix_now())), "gone");
    assert_eq!(w.core.presence.len(), 0);
    let hold2 = hold_of(&w, &id, "make ship").await;
    let task = w.core.store.crew_task(&id).unwrap().unwrap();
    w.core.autopilot_stop(
        &task,
        StopReason::TooManyDenials,
        "too_many_denials",
        "ended",
    );
    assert_eq!(describe(&w, &hold2, unix_now())["code"], "gone");
}

#[tokio::test]
async fn a_second_grant_replaces_the_first_and_a_grant_runs_out() {
    let (w, id) = held_world().await;
    let hold = hold_of(&w, &id, "make deploy").await;
    let first = grant_for(&w, &hold);
    // One reading of the clock for every time below, so a slow step on a loaded machine cannot push the
    // second grant past its own lifetime before the test has used it.
    let t = unix_now();
    let second = grant_at(&w, &hold, &different_from(&first), t);
    assert_eq!(w.core.presence.len(), 1);
    let old = w.core.autopilot_approve_once(&hold, Some(&first)).await;
    assert!(
        matches!(old, Err(CoreError::PresenceRequired)),
        "the older grant is gone"
    );

    // Sixty seconds on, the grant has run out; the hold itself is still open.
    let late = t + PRESENCE_LIFETIME_SECS;
    let expired = w
        .core
        .autopilot_approve_once_at(&hold, Some(&second), late)
        .await;
    assert!(matches!(expired, Err(CoreError::PresenceRequired)));
    assert_eq!(state_of(&w, &hold), State::Held);
    let live = w
        .core
        .autopilot_approve_once_at(&hold, Some(&second), t + PRESENCE_LIFETIME_SECS - 2)
        .await
        .unwrap();
    assert_eq!(live.state, State::Approved);
}

#[tokio::test]
async fn without_a_desktop_shell_nothing_can_be_approved() {
    let (w, id) = running().await;
    let lead = Scripted::no("alpha", "alpha");
    w.core.set_crew_approvers(approvers(&lead, &[]));
    let hold = hold_of(&w, &id, "make deploy").await;
    let drawn = fresh_nonce();
    for nonce in [None, Some(drawn.as_str())] {
        let refused = w.core.autopilot_approve_once(&hold, nonce).await;
        assert!(
            matches!(refused, Err(CoreError::DesktopRequired)),
            "{nonce:?}"
        );
    }
    assert_eq!(state_of(&w, &hold), State::Held);
    assert_eq!(CoreError::DesktopRequired.code(), "desktop_required");
    assert_eq!(CoreError::PresenceRequired.code(), "presence_required");
    assert_eq!(CoreError::DesktopRequired.status(), 403);
    assert_eq!(CoreError::PresenceRequired.status(), 403);
}

#[tokio::test]
async fn a_hold_and_an_approval_expire() {
    let (w, id) = held_world().await;
    let hold = hold_of(&w, &id, "make deploy").await;
    let late = created_at(&w, &hold) + HELD_LIFETIME_SECS + 1;
    // The grant was made just before the hold ran out, so it is still live when the hold is over: the answer is `gone`.
    let nonce = grant_at(&w, &hold, &fresh_nonce(), late - 2);
    let gone = w
        .core
        .autopilot_approve_once_at(&hold, Some(&nonce), late)
        .await;
    assert!(matches!(gone, Err(CoreError::Gone(_))));
    assert_eq!(
        w.core
            .autopilot_held_at(late)
            .unwrap()
            .items
            .iter()
            .find(|i| i.id == hold)
            .unwrap()
            .state,
        State::Expired
    );
    assert_eq!(
        w.core.presence.len(),
        1,
        "a refusal does not use the grant up"
    );
    assert_eq!(events(&w, &id, "hold_ended").len(), 1);

    // An approval whose window has passed lets nothing through: it was made, by the clock, long ago.
    let hold = hold_of(&w, &id, "make ship").await;
    let past = unix_now() - APPROVAL_LIFETIME_SECS - 5;
    let nonce = grant_at(&w, &hold, &fresh_nonce(), past);
    w.core
        .autopilot_approve_once_at(&hold, Some(&nonce), past)
        .await
        .unwrap();
    let verdict = request(&w, &id, ActionKind::Command, "make ship").await;
    assert!(matches!(verdict, Verdict::Deny(_)), "the approval ran out");
}

#[tokio::test]
async fn a_held_command_of_an_ended_task_is_gone() {
    let (w, id) = held_world().await;
    let hold = hold_of(&w, &id, "make deploy").await;
    let nonce = grant_for(&w, &hold);
    let task = w.core.store.crew_task(&id).unwrap().unwrap();
    w.core.autopilot_stop(
        &task,
        StopReason::TooManyDenials,
        "too_many_denials",
        "ended",
    );
    let gone = w.core.autopilot_approve_once(&hold, Some(&nonce)).await;
    assert!(matches!(gone, Err(CoreError::Gone(_))), "{gone:?}");
    assert_eq!(state_of(&w, &hold), State::Expired);
    let deny = w.core.autopilot_deny_held(&hold);
    assert!(matches!(deny, Err(CoreError::Gone(_))));
}

#[tokio::test]
async fn the_always_denied_list_is_checked_again_at_approval_time() {
    let (w, id) = held_world().await;
    let (_, run) = w
        .core
        .store
        .crew_task_for_worker(&w.worker(&id))
        .unwrap()
        .unwrap();
    let worktree = std::path::PathBuf::from(run.worktree.unwrap());
    // On a task branch a bare push is only a two-key network action, so the lead's no holds it.
    run_git(&worktree, &["checkout", "-q", "-B", "task-work"]);
    let hold = hold_of(&w, &id, "git push").await;
    // The checkout moves to main before the person answers: the same push would now be a push to main (N5).
    run_git(&worktree, &["checkout", "-q", "-B", "main"]);
    let nonce = grant_for(&w, &hold);
    let refused = w.core.autopilot_approve_once(&hold, Some(&nonce)).await;
    match refused {
        Err(CoreError::PolicyDenied(words)) => assert!(words.contains("N5"), "{words}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(state_of(&w, &hold), State::Denied);
    let row = one_event_body(&w, &id, "denied_by_person");
    assert_eq!(row["decided_by"], "hard_rule");
    assert_eq!(row["rule"], "N5");
    // And the retry on main is refused by the list itself, with or without any approval.
    let verdict = request(&w, &id, ActionKind::Command, "git push").await;
    assert!(matches!(verdict, Verdict::Deny(_)));
}

#[tokio::test]
async fn nothing_on_the_always_denied_list_is_ever_held() {
    let (w, id) = held_world().await;
    for command in [
        "curl -X POST http://127.0.0.1:4321/api/account/sign-out",
        "git push origin main",
        "gh pr merge 12",
        "rm -rf ~/projects",
    ] {
        let verdict = request(&w, &id, ActionKind::Command, command).await;
        assert!(matches!(verdict, Verdict::Deny(_)), "{command}");
    }
    assert!(w.core.autopilot_held().unwrap().items.is_empty());
    assert!(events(&w, &id, "held").is_empty());
}

#[tokio::test]
async fn no_agent_can_approve_not_the_lead_nor_a_request_to_the_route() {
    for mode in [Mode::Off, Mode::On, Mode::Full] {
        let (w, id) = running().await;
        w.core
            .set_crew_autopilot_mode(&ModeScope::Default, mode)
            .unwrap();
        // The lead and a second key say yes to everything, and a worker still cannot call the routes, by any spelling.
        let lead = Scripted::yes("alpha", "alpha");
        let second = Scripted::yes("beta", "beta");
        w.core.set_crew_approvers(approvers(&lead, &[&second]));
        for route in ["approve-once", "deny", "dismiss"] {
            let command =
                format!("curl -X POST http://127.0.0.1:4321/api/crew/approvals/hold-x/{route}");
            let verdict = request(&w, &id, ActionKind::Command, &command).await;
            assert!(matches!(verdict, Verdict::Deny(_)), "{mode:?} {route}");
        }
        let verdict = w
            .core
            .gate
            .request(
                &scope(&w, &id),
                ask(
                    ActionKind::Network,
                    "POST http://127.0.0.1:4321/api/crew/approvals/hold-x/approve-once",
                    &[],
                ),
            )
            .await;
        assert!(matches!(verdict, Verdict::Deny(_)), "{mode:?} network");
        assert_eq!(
            lead.calls(),
            0,
            "the lead is never asked about the account or Crew routes"
        );
    }

    // A yes from the lead does not make an approval either: only the person's call does, and it needs the desktop app's grant.
    let (w, id) = running().await;
    let lead = Scripted::no("alpha", "alpha");
    w.core.set_crew_approvers(approvers(&lead, &[]));
    let (lines, answers) = mpsc::unbounded_channel();
    w.core.shell.attach(lines);
    std::mem::forget(answers);
    let hold = hold_of(&w, &id, "make deploy").await;
    let lead = Scripted::yes("alpha", "alpha");
    w.core.set_crew_approvers(approvers(&lead, &[]));
    let refused = w.core.autopilot_approve_once(&hold, None).await;
    assert!(matches!(refused, Err(CoreError::PresenceRequired)));
    assert_eq!(state_of(&w, &hold), State::Held);
}

#[tokio::test]
async fn deny_needs_no_password_and_the_same_command_is_not_held_again() {
    let (w, id) = held_world().await;
    let hold = hold_of(&w, &id, "make deploy").await;
    let denied = w.core.autopilot_deny_held(&hold).unwrap();
    assert_eq!(denied.state, State::Denied);
    let row = one_event_body(&w, &id, "denied_by_person");
    assert_eq!(row["decided_by"], "local_caller", "no proof of who called");
    assert_eq!(row["hold"], hold);
    // One decision each: a second answer is refused.
    assert!(matches!(
        w.core.autopilot_deny_held(&hold),
        Err(CoreError::InvalidTransition { .. })
    ));
    assert!(matches!(
        w.core.autopilot_dismiss_held(&hold),
        Err(CoreError::InvalidTransition { .. })
    ));
    // A retry stays denied and is not held again for this window.
    let verdict = request(&w, &id, ActionKind::Command, "make deploy").await;
    assert!(matches!(verdict, Verdict::Deny(_)));
    assert_eq!(w.core.autopilot_held().unwrap().items.len(), 1);
    // A person who clicked Approve before the deny lost the race: the hold is decided and the grant is not used.
    let (w, id) = held_world().await;
    let hold = hold_of(&w, &id, "make ship").await;
    let nonce = grant_for(&w, &hold);
    w.core.autopilot_deny_held(&hold).unwrap();
    assert!(matches!(
        w.core.autopilot_approve_once(&hold, Some(&nonce)).await,
        Err(CoreError::InvalidTransition { .. })
    ));
    assert_eq!(w.core.presence.len(), 1);
    assert_eq!(state_of(&w, &hold), State::Denied);
}

#[tokio::test]
async fn a_deny_after_an_approval_loses_and_is_one_row() {
    let (w, id) = held_world().await;
    let hold = hold_of(&w, &id, "make deploy").await;
    let nonce = grant_for(&w, &hold);
    w.core
        .autopilot_approve_once(&hold, Some(&nonce))
        .await
        .unwrap();
    assert!(matches!(
        w.core.autopilot_deny_held(&hold),
        Err(CoreError::InvalidTransition { .. })
    ));
    assert_eq!(state_of(&w, &hold), State::Approved);
    assert_eq!(events(&w, &id, "denied_by_person").len(), 0);
    assert_eq!(events(&w, &id, "approved_once").len(), 1);
}

#[tokio::test]
async fn dismissing_is_logged_and_a_retry_may_be_held_again() {
    let (w, id) = held_world().await;
    let hold = hold_of(&w, &id, "make deploy").await;
    let dismissed = w.core.autopilot_dismiss_held(&hold).unwrap();
    assert_eq!(dismissed.state, State::Dismissed);
    assert_eq!(events(&w, &id, "dismissed_by_person").len(), 1);
    let again = hold_of(&w, &id, "make deploy").await;
    assert_ne!(again, hold);
    assert!(matches!(
        w.core.autopilot_deny_held("hold-missing"),
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        w.core.autopilot_deny_held("../../x"),
        Err(CoreError::Invalid(_))
    ));
}

/// Both orders go in flight: the approve submitted first and the deny submitted first. Exactly one wins, the state is the
/// winner's, the loser answers that the hold is decided, and one ledger row records the decision.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_racing_approve_and_deny_have_exactly_one_winner_in_either_order() {
    // One world for every round; each round starts its own task, because the hold's denial is one more on
    // that task's run and three in a row stop it.
    let w = held_ready().await;
    let mut case = 0;
    for approve_first in [true, false] {
        for round in 0..4 {
            let id = second_task(&w, &format!("race {case}"), &format!("src/case-{case}/**")).await;
            case += 1;
            let hold = hold_of(&w, &id, &format!("make step-{round}")).await;
            let nonce = grant_for(&w, &hold);
            let approve = || {
                let (core, hold, nonce) = (w.core.clone(), hold.clone(), nonce.clone());
                async move { core.autopilot_approve_once(&hold, Some(&nonce)).await }
            };
            let deny = || {
                let (core, hold) = (w.core.clone(), hold.clone());
                async move { core.autopilot_deny_held(&hold) }
            };
            let (approve, deny) = if approve_first {
                let (a, d) = (tokio::spawn(approve()), tokio::spawn(deny()));
                (a.await.unwrap(), d.await.unwrap())
            } else {
                let (d, a) = (tokio::spawn(deny()), tokio::spawn(approve()));
                (a.await.unwrap(), d.await.unwrap())
            };
            assert_eq!(
                usize::from(approve.is_ok()) + usize::from(deny.is_ok()),
                1,
                "approve first: {approve_first}, round {round}"
            );
            if approve.is_err() {
                assert!(
                    matches!(approve, Err(CoreError::InvalidTransition { .. })),
                    "{approve:?}"
                );
            }
            if deny.is_err() {
                assert!(
                    matches!(deny, Err(CoreError::InvalidTransition { .. })),
                    "{deny:?}"
                );
            }
            assert_eq!(
                state_of(&w, &hold),
                if approve.is_ok() {
                    State::Approved
                } else {
                    State::Denied
                }
            );
            let decided =
                events(&w, &id, "approved_once").len() + events(&w, &id, "denied_by_person").len();
            assert_eq!(decided, 1, "one ledger row for one decision");
        }
    }
}

#[tokio::test]
async fn a_command_that_holds_a_secret_is_never_held_and_nothing_secret_is_stored() {
    let (w, id) = held_world().await;
    let token = ["abcdefgh", "12345678"].concat();
    let command = format!("make deploy token = {token}");
    let verdict = request(&w, &id, ActionKind::Command, &command).await;
    assert!(matches!(verdict, Verdict::Deny(_)));
    assert!(
        w.core.autopilot_held().unwrap().items.is_empty(),
        "a command with a secret in it is on the always-denied list, so it is not held"
    );
    for event in w.core.store.crew_autopilot_events(&id).unwrap() {
        assert!(
            !event.body.to_string().contains(&token),
            "a ledger row held the secret-shaped value ({})",
            event.kind
        );
    }
}

#[tokio::test]
async fn the_answer_keys_text_is_withheld_from_the_command_the_person_reads() {
    let (w, id) = held_world().await;
    let command = format!("make deploy -- echo {KEY_MARKER}");
    let verdict = request(&w, &id, ActionKind::Command, &command).await;
    assert!(matches!(verdict, Verdict::Deny(_)));
    let item = open_hold(&w, &id);
    assert!(
        !item.command.contains(KEY_MARKER),
        "the shown command held the key's text"
    );
    let nonce = grant_for(&w, &item.id);
    w.core
        .autopilot_approve_once(&item.id, Some(&nonce))
        .await
        .unwrap();
    for event in w.core.store.crew_autopilot_events(&id).unwrap() {
        assert!(
            !event.body.to_string().contains(KEY_MARKER),
            "a ledger row held the key's text ({})",
            event.kind
        );
    }
    // The exact command, key text included, is what the retry must repeat.
    assert_eq!(
        request(&w, &id, ActionKind::Command, &command).await,
        Verdict::Allow
    );
}

#[tokio::test]
async fn a_command_too_long_to_read_is_held_but_cannot_be_approved() {
    let (w, id) = held_world().await;
    let long = format!("make {}", "a".repeat(crate::crew::SHOWN_MAX + 10));
    let verdict = request(&w, &id, ActionKind::Command, &long).await;
    assert!(matches!(verdict, Verdict::Deny(_)));
    let item = open_hold(&w, &id);
    assert!(!item.readable);
    // The dialog is never offered it, and no grant can be made for it.
    let refused = describe(&w, &item.id, unix_now());
    assert_eq!(refused["code"], "unreadable");
    let refused = w
        .core
        .autopilot_approve_once(&item.id, Some(&fresh_nonce()))
        .await;
    assert!(matches!(refused, Err(CoreError::PresenceRequired)));
    assert_eq!(state_of(&w, &item.id), State::Held);
}

#[tokio::test]
async fn with_the_flag_off_none_of_it_exists() {
    let w = world(
        false,
        std::sync::Arc::new(|_, _| crate::crew::tests::support::harness::Turn::Hang),
    )
    .await;
    assert!(matches!(
        w.core.autopilot_held(),
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        w.core.autopilot_approve_once("hold-x", Some("n")).await,
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        w.core.autopilot_deny_held("hold-x"),
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        w.core.autopilot_dismiss_held("hold-x"),
        Err(CoreError::NotFound(_))
    ));
}

#[tokio::test]
async fn the_dialog_text_has_no_newline_control_or_bidi_character() {
    let (w, id) = held_world().await;
    let command = "make deploy\u{202E}\n\u{200B}check\u{2028}\u{3164}x";
    // The always-denied list may well read such a command itself; the hold is made directly, as the chain's denial would.
    let task = w.core.store.crew_task(&id).unwrap().unwrap();
    let hold = w
        .core
        .held_make(
            &task,
            &w.worker(&id),
            &ask(ActionKind::Command, command, &[]),
            "The lead said no.",
            &[],
            unix_now(),
        )
        .expect("held");
    let shown = describe(&w, &hold, unix_now());
    assert_eq!(shown["type"], "presence_hold", "{shown}");
    let text = shown["command_shown"].as_str().unwrap();
    assert!(
        text.contains('\u{23CE}') && text.contains('\u{FFFD}'),
        "{text:?}"
    );
    for field in ["command_shown", "worker_name", "task_title"] {
        let value = shown[field].as_str().unwrap();
        assert!(
            !value
                .chars()
                .any(|c| c.is_control() || ('\u{200B}'..='\u{202E}').contains(&c)),
            "{field}: {value:?}"
        );
    }
    assert_eq!(shown["truncated"], false);
    // The hash is of the real command, not of what is shown.
    assert_eq!(shown["command_sha256"].as_str().unwrap().len(), 64);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_approvals_with_the_same_nonce_racing_have_exactly_one_success() {
    for round in 0..10 {
        let (w, id) = held_world().await;
        let hold = hold_of(&w, &id, &format!("make step-{round}")).await;
        let nonce = grant_for(&w, &hold);
        let mut tasks = Vec::new();
        for _ in 0..4 {
            let (core, hold, nonce) = (w.core.clone(), hold.clone(), nonce.clone());
            tasks.push(tokio::spawn(async move {
                core.autopilot_approve_once(&hold, Some(&nonce)).await
            }));
        }
        let mut wins = 0;
        for task in tasks {
            match task.await.unwrap() {
                Ok(_) => wins += 1,
                Err(CoreError::PresenceRequired | CoreError::InvalidTransition { .. }) => {}
                Err(other) => panic!("{other:?}"),
            }
        }
        assert_eq!(wins, 1, "round {round}");
        assert_eq!(events(&w, &id, "approved_once").len(), 1);
        assert_eq!(w.core.presence.len(), 0);
    }
}

/// The newest open hold of a task, whatever it shows.
fn open_hold(w: &World, id: &str) -> orbyn_contracts::AutopilotHeld {
    w.core
        .autopilot_held()
        .unwrap()
        .items
        .into_iter()
        .find(|item| item.task_id == id && item.state == State::Held)
        .expect("an open hold")
}

/// What a real retry looks like: the engine's own item id, title and description change on every request, and the command, its
/// working directory and the flags that change what it does do not. The approval covers the second group only.
#[tokio::test]
async fn an_approval_matches_a_real_retry_whose_engine_ids_changed() {
    let (w, id) = held_world().await;
    let from = scope(&w, &id);
    let mcp = |input: Value| {
        let mut one = ask(ActionKind::Command, "make deploy", &[]);
        one.detail = json!({ "tool": "Bash", "input": input });
        one
    };
    let refused = w
        .core
        .gate
        .request(
            &from,
            mcp(json!({
                "command": "make deploy", "description": "deploy the app", "cwd": "/repo",
                "run_in_background": false, "timeout": 120000,
            })),
        )
        .await;
    assert!(matches!(refused, Verdict::Deny(_)), "the lead said no");
    let hold = open_hold(&w, &id);
    let nonce = grant_for(&w, &hold.id);
    w.core
        .autopilot_approve_once(&hold.id, Some(&nonce))
        .await
        .unwrap();
    // The retry repeats the command, its working directory and its flags; only the engine's own words changed.
    let retry = mcp(json!({
        "command": "make deploy", "description": "deploy the app, again", "cwd": "/repo",
        "run_in_background": false, "timeout": 60000,
    }));
    assert_eq!(
        w.core.gate.request(&from, retry).await,
        Verdict::Allow,
        "the one retry"
    );
    assert_eq!(state_of(&w, &hold.id), State::Used);
}

/// The control for the test above: dropping the engine's transient words from the binding must not drop the working directory.
#[tokio::test]
async fn an_approval_does_not_cover_a_retry_from_another_working_directory() {
    let (w, id) = held_world().await;
    let from = scope(&w, &id);
    let at = |cwd: &str| {
        let mut one = ask(ActionKind::Command, "make deploy", &[]);
        one.detail = json!({ "command": "make deploy", "cwd": cwd });
        one
    };
    let refused = w.core.gate.request(&from, at("/repo/app")).await;
    assert!(matches!(refused, Verdict::Deny(_)), "the lead said no");
    let hold = open_hold(&w, &id);
    let nonce = grant_for(&w, &hold.id);
    w.core
        .autopilot_approve_once(&hold.id, Some(&nonce))
        .await
        .unwrap();
    let elsewhere = w.core.gate.request(&from, at("/tmp/elsewhere")).await;
    assert!(matches!(elsewhere, Verdict::Deny(_)), "another directory");
    assert_eq!(state_of(&w, &hold.id), State::Approved, "still unused");
    assert_eq!(
        w.core.gate.request(&from, at("/repo/app")).await,
        Verdict::Allow,
        "the exact retry"
    );
}

/// The fallbacks a hold can name instead of a command: Codex's reason when it has no command, an ACP title, an MCP Bash call
/// with no command. A person cannot check what would run, so such a hold is never approved once.
#[tokio::test]
async fn a_fallback_target_is_held_and_never_approved_once() {
    for (target, detail) in [
        (
            "needs network access",
            json!({ "itemId": "cmd7", "threadId": "t-1", "turnId": "u-1", "reason": "needs network access" }),
        ),
        (
            "List files",
            json!({ "sessionId": "s-1", "toolCall": { "toolCallId": "c1", "title": "List files", "kind": "execute", "rawInput": {} } }),
        ),
        (
            "Bash",
            json!({ "tool": "Bash", "input": { "description": "no command given" } }),
        ),
    ] {
        let (w, id) = held_world().await;
        let mut one = ask(ActionKind::Command, target, &[]);
        one.detail = detail;
        let refused = w.core.gate.request(&scope(&w, &id), one).await;
        assert!(matches!(refused, Verdict::Deny(_)), "{target}");
        let held = open_hold(&w, &id);
        assert!(
            !held.readable,
            "{target}: a person cannot read what would run"
        );
        let described = describe(&w, &held.id, unix_now());
        assert_eq!(described["code"], "unreadable", "{target}");
        // A valid grant, so the refusal comes from the readability check and not from a missing grant.
        let nonce = fresh_nonce();
        w.core.held_grant_for_test(&held.id, &nonce, unix_now());
        let refused = w.core.autopilot_approve_once(&held.id, Some(&nonce)).await;
        assert!(
            matches!(refused, Err(CoreError::Invalid(_))),
            "{target}: {refused:?}"
        );
        assert_eq!(state_of(&w, &held.id), State::Held);
    }
}

/// An approval made while the worker is on its task branch does not let the retry through once the checkout is on main: the
/// always-denied list is read again before the approval, so the retry is refused and the approval stays unused.
#[tokio::test]
async fn an_approval_made_on_a_task_branch_does_not_let_the_retry_through_on_main() {
    let (w, id) = held_world().await;
    let (_, run) = w
        .core
        .store
        .crew_task_for_worker(&w.worker(&id))
        .unwrap()
        .unwrap();
    let worktree = std::path::PathBuf::from(run.worktree.unwrap());
    run_git(&worktree, &["checkout", "-q", "-B", "task-work"]);
    let hold = hold_of(&w, &id, "git push").await;
    let nonce = grant_for(&w, &hold);
    w.core
        .autopilot_approve_once(&hold, Some(&nonce))
        .await
        .unwrap();
    // The checkout moves to main before the worker retries: the same push is now a push to main (N5).
    run_git(&worktree, &["checkout", "-q", "-B", "main"]);
    let verdict = request(&w, &id, ActionKind::Command, "git push").await;
    assert!(
        matches!(verdict, Verdict::Deny(_)),
        "the list refuses it, the approval does not"
    );
    assert_eq!(
        state_of(&w, &hold),
        State::Approved,
        "the approval is unused"
    );
    assert!(events(&w, &id, "hold_used").is_empty());
}

/// The row a person reads lists the flags that change what runs as well as the command.
#[tokio::test]
async fn the_row_shows_the_flags_that_change_what_runs() {
    let (w, id) = held_world().await;
    let mut one = ask(ActionKind::Command, "make deploy", &[]);
    one.detail = json!({
        "tool": "Bash",
        "input": { "command": "make deploy", "cwd": "/repo", "run_in_background": true },
    });
    let refused = w.core.gate.request(&scope(&w, &id), one).await;
    assert!(matches!(refused, Verdict::Deny(_)), "the lead said no");
    let held = open_hold(&w, &id);
    let recorded = one_event_body(&w, &id, "held");
    for shown in [
        held.command.clone(),
        recorded["action"]["target"].as_str().unwrap().to_owned(),
    ] {
        assert!(shown.contains("cwd: /repo"), "{shown:?}");
        assert!(shown.contains("runs in the background"), "{shown:?}");
    }
    // The flags are bound: a retry that turns the background off is not the command the person approved.
    let nonce = grant_for(&w, &held.id);
    w.core
        .autopilot_approve_once(&held.id, Some(&nonce))
        .await
        .unwrap();
    let mut foreground = ask(ActionKind::Command, "make deploy", &[]);
    foreground.detail = json!({
        "tool": "Bash",
        "input": { "command": "make deploy", "cwd": "/repo", "run_in_background": false },
    });
    let verdict = w.core.gate.request(&scope(&w, &id), foreground).await;
    assert!(matches!(verdict, Verdict::Deny(_)), "a different effect");
    assert_eq!(state_of(&w, &held.id), State::Approved);
}

/// A command that would draw a fake line or reorder the row is shown as visible text, in the row and in the ledger.
#[tokio::test]
async fn a_row_escapes_a_newline_bidi_or_zero_width_character() {
    let (w, id) = held_world().await;
    let command = "make deploy\u{202E}\n\u{200B}check\u{2028}\u{3164}x";
    // The always-denied list may read such a command itself; the hold is made directly, as the chain's denial would.
    let task = w.core.store.crew_task(&id).unwrap().unwrap();
    w.core
        .held_make(
            &task,
            &w.worker(&id),
            &ask(ActionKind::Command, command, &[]),
            "The lead said no.\n\u{2066}",
            &[],
            unix_now(),
        )
        .expect("held");
    let held = open_hold(&w, &id);
    let recorded = one_event_body(&w, &id, "held");
    for shown in [
        held.command.clone(),
        held.reason.clone(),
        recorded["action"]["target"].as_str().unwrap().to_owned(),
    ] {
        assert!(
            !shown
                .chars()
                .any(|c| c.is_control() || ('\u{200B}'..='\u{202E}').contains(&c)),
            "{shown:?}"
        );
    }
    assert!(held.command.contains('\u{23CE}'), "{:?}", held.command);
    assert!(held.command.contains('\u{FFFD}'), "{:?}", held.command);
}

/// A request with the given detail and the target a person would read, held by the lead's no.
async fn held_detail(w: &World, id: &str, target: &str, detail: Value) -> String {
    let mut one = ask(ActionKind::Command, target, &[]);
    one.detail = detail;
    let refused = w.core.gate.request(&scope(w, id), one).await;
    assert!(matches!(refused, Verdict::Deny(_)), "the lead said no");
    open_hold(w, id).id
}

/// The worker's retry with `detail`, and what the gate said to it.
async fn retry_with(w: &World, id: &str, target: &str, detail: Value) -> Verdict {
    let mut one = ask(ActionKind::Command, target, &[]);
    one.detail = detail;
    w.core.gate.request(&scope(w, id), one).await
}

async fn approve(w: &World, hold: &str) {
    let nonce = grant_for(w, hold);
    w.core
        .autopilot_approve_once(hold, Some(&nonce))
        .await
        .unwrap();
}

/// Codex's legacy approval puts argv in `command`; joined with spaces, `["make","deploy now"]` and `["make","deploy","now"]` read alike. The
/// approval covers the array as sent.
#[tokio::test]
async fn an_argv_that_differs_only_by_splitting_is_not_the_approved_one() {
    let (w, id) = held_world().await;
    let hold = held_detail(
        &w,
        &id,
        "make deploy now",
        json!({ "command": ["make", "deploy", "now"], "cwd": "/repo" }),
    )
    .await;
    approve(&w, &hold).await;
    let merged = retry_with(
        &w,
        &id,
        "make deploy now",
        json!({ "command": ["make", "deploy now"], "cwd": "/repo" }),
    )
    .await;
    assert!(matches!(merged, Verdict::Deny(_)), "{merged:?}");
    assert_eq!(state_of(&w, &hold), State::Approved, "still unused");
    let same = retry_with(
        &w,
        &id,
        "make deploy now",
        json!({ "command": ["make", "deploy", "now"], "cwd": "/repo" }),
    )
    .await;
    assert_eq!(same, Verdict::Allow, "the array as approved");
}

/// An argv with a word that holds a space cannot be told from another argv by the text a person reads, so it cannot be approved.
#[tokio::test]
async fn an_argv_that_reads_two_ways_cannot_be_approved_once() {
    let (w, id) = held_world().await;
    held_detail(
        &w,
        &id,
        "make deploy now",
        json!({ "command": ["make", "deploy now"], "cwd": "/repo" }),
    )
    .await;
    assert!(!open_hold(&w, &id).readable);
}

/// Every field of the request is bound but the engine's bookkeeping: a field an engine adds, Codex's `kind` and `environmentId`.
#[tokio::test]
async fn an_unknown_field_or_a_changed_kind_or_environment_is_not_the_approved_request() {
    let base = json!({
        "command": "make deploy", "cwd": "/repo", "kind": "command", "environmentId": "env-1",
        "itemId": "i-1", "turnId": "u-1", "reason": "deploy", "callId": "c-1",
    });
    let mut dropped = base.clone();
    dropped.as_object_mut().unwrap().remove("environmentId");
    let mut kind = base.clone();
    kind["kind"] = json!("writeStdin");
    let mut environment = base.clone();
    environment["environmentId"] = json!("env-2");
    let mut added = base.clone();
    added["somethingNew"] = json!(true);
    // Each case gets its own task: a run of refusals in a row stops the task and ends its holds.
    let w = held_ready().await;
    for (n, (name, changed)) in [
        ("kind", kind),
        ("environmentId", environment),
        ("an added field", added),
        ("a dropped field", dropped),
    ]
    .into_iter()
    .enumerate()
    {
        let writes = format!("src/case-{n}/**");
        let id = second_task(&w, name, &writes).await;
        let hold = held_detail(&w, &id, "make deploy", base.clone()).await;
        approve(&w, &hold).await;
        let verdict = retry_with(&w, &id, "make deploy", changed).await;
        assert!(matches!(verdict, Verdict::Deny(_)), "{name}: {verdict:?}");
        assert_eq!(state_of(&w, &hold), State::Approved, "{name}: still unused");
    }
    // Only the bookkeeping changes on a real retry.
    let id = second_task(&w, "bookkeeping only", "src/case-bookkeeping/**").await;
    let hold = held_detail(&w, &id, "make deploy", base.clone()).await;
    approve(&w, &hold).await;
    let mut retry = base;
    retry["itemId"] = json!("i-2");
    retry["turnId"] = json!("u-2");
    retry["reason"] = json!("deploy again");
    retry["callId"] = json!("c-2");
    let verdict = retry_with(&w, &id, "make deploy", retry).await;
    assert_eq!(verdict, Verdict::Allow, "the one retry");
}

fn acp(kinds: &[&str]) -> Value {
    let options: Vec<Value> = kinds
        .iter()
        .map(|kind| json!({ "optionId": format!("o-{kind}"), "name": *kind, "kind": *kind }))
        .collect();
    json!({
        "sessionId": "s-1", "options": options,
        "toolCall": { "toolCallId": "c-1", "title": "Run", "kind": "execute", "rawInput": { "command": "make deploy" } },
    })
}

/// An allow on an ACP request picks `allow_once` and falls back to `allow_always`, a lasting grant. An approve-once is only
/// possible when the request offers `allow_once`, and the retry must offer the same kinds.
#[tokio::test]
async fn an_acp_request_with_only_allow_always_cannot_be_approved_once() {
    let (w, id) = held_world().await;
    held_detail(
        &w,
        &id,
        "make deploy",
        acp(&["allow_always", "reject_once"]),
    )
    .await;
    let held = open_hold(&w, &id);
    assert!(!held.readable, "no allow_once is offered");
    let nonce = fresh_nonce();
    w.core.held_grant_for_test(&held.id, &nonce, unix_now());
    let refused = w.core.autopilot_approve_once(&held.id, Some(&nonce)).await;
    assert!(matches!(refused, Err(CoreError::Invalid(_))), "{refused:?}");
    assert_eq!(state_of(&w, &held.id), State::Held);

    let (w, id) = held_world().await;
    let hold = held_detail(&w, &id, "make deploy", acp(&["allow_once", "reject_once"])).await;
    assert!(open_hold(&w, &id).readable);
    approve(&w, &hold).await;
    let lasting = retry_with(
        &w,
        &id,
        "make deploy",
        acp(&["allow_always", "reject_once"]),
    )
    .await;
    assert!(matches!(lasting, Verdict::Deny(_)), "other option kinds");
    let once = retry_with(&w, &id, "make deploy", acp(&["reject_once", "allow_once"])).await;
    assert_eq!(once, Verdict::Allow);
}

/// The dialog and the row show the arguments and the names of the environment overrides, never their values.
#[tokio::test]
async fn the_row_shows_the_arguments_and_the_environment_names() {
    let (w, id) = held_world().await;
    let hold = held_detail(
        &w,
        &id,
        "make",
        json!({
            "tool": "Bash",
            "input": { "command": "make", "args": ["deploy", "--prod"], "env": { "DEPLOY_TARGET": "eu-west-9" } },
        }),
    )
    .await;
    let shown = describe(&w, &hold, unix_now())["command_shown"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(shown.contains(r#"args: ["deploy","--prod"]"#), "{shown:?}");
    assert!(shown.contains("env: DEPLOY_TARGET"), "{shown:?}");
    assert!(!shown.contains("eu-west-9"), "{shown:?}");
    // The arguments and the environment are bound.
    approve(&w, &hold).await;
    let other = retry_with(&w, &id, "make",
        json!({ "tool": "Bash", "input": { "command": "make", "args": ["deploy", "--prod", "--force"], "env": { "DEPLOY_TARGET": "eu-west-9" } } }),
    )
    .await;
    assert!(matches!(other, Verdict::Deny(_)), "other arguments");
}
