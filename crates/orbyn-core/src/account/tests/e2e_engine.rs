//! The cross-repository end-to-end test (docs/account.md, "Testing"): two data folders, which
//! are two devices of one throwaway account, against the Engine's own local compose stack.
//!
//! Sign up on A, join B through the approval, change a setting on A and see it on B, then change
//! it on both while neither syncs, let both reconnect and check the merge and the conflict A is
//! told about. Both devices run the real device client over HTTP with the keys in memory, never in
//! the keychain, under the `LocalOnly` gate.
//!
//! The Engine is whatever answers `ORBYN_E2E_ENGINE_URL` (default `http://127.0.0.1:8080`, what
//! the Engine repository's `scripts/local.sh up` starts). When nothing answers, the test prints
//! why and passes; with `ORBYN_E2E_REQUIRE_ENGINE=1` that is a failure instead, so a broken job
//! cannot hide behind a skip. The invite and the emailed code come from the same script
//! (`ORBYN_E2E_ENGINE_REPO` names the Engine checkout; otherwise a sibling `orbyn-engine` of this
//! checkout or of one of its parents). Passwords, invites and codes are never printed.

use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use orbyn_contracts::{
    AccountApprovalState, AccountSignInOutcome, EngineUsage, ProviderInstance, ThreadUsage,
};

use super::*;
use crate::account::usage_record::sanitize_device_id;
use crate::account::{AccountBackendKind, ApprovalDigits, ConfirmFor, Password};
use crate::agents::usage::FIRST_CLASS_PROVIDERS;
use crate::store::{NewProject, NewThread, default_settings};

const DEFAULT_URL: &str = "http://127.0.0.1:8080";
const KEY: &str = "preview_appearance";
/// How long any one step waits for the stack before the test fails.
const PATIENCE: Duration = Duration::from_secs(60);

fn engine_url() -> String {
    std::env::var("ORBYN_E2E_ENGINE_URL").unwrap_or_else(|_| DEFAULT_URL.to_owned())
}

/// Whether something answers the Engine's health route with a success status, so an unrelated
/// service on the port (a 404 or a refusal) does not make a plain `cargo test` fail.
async fn answers(url: &str) -> bool {
    let Ok(client) = reqwest::Client::builder()
        .timeout(Duration::from_secs(3))
        .redirect(reqwest::redirect::Policy::none())
        .build()
    else {
        return false;
    };
    client
        .get(format!("{}/health", url.trim_end_matches('/')))
        .send()
        .await
        .is_ok_and(|answer| answer.status().is_success())
}

/// The Engine checkout with `scripts/local.sh`.
fn engine_repo() -> PathBuf {
    if let Ok(path) = std::env::var("ORBYN_E2E_ENGINE_REPO") {
        return PathBuf::from(path);
    }
    let here = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    here.ancestors()
        .map(|dir| dir.join("orbyn-engine"))
        .find(|dir| dir.join("scripts/local.sh").is_file())
        .expect(
            "the Engine checkout: set ORBYN_E2E_ENGINE_REPO to the folder holding scripts/local.sh",
        )
}

/// Runs `scripts/local.sh` and returns what it printed. The output holds invites and codes, so a
/// failure reports the exit status only.
fn local_sh(args: &[&str]) -> String {
    let output = Command::new("bash")
        .arg("scripts/local.sh")
        .args(args)
        .current_dir(engine_repo())
        .output()
        .expect("scripts/local.sh could not start");
    assert!(
        output.status.success(),
        "scripts/local.sh {} failed with {}",
        args.first().copied().unwrap_or_default(),
        output.status
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// The first `XXXX-XXXX-XXXX-XXXX` in `text`.
fn invite_in(text: &str) -> Option<String> {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .find(|word| {
            let groups: Vec<_> = word.split('-').collect();
            groups.len() == 4
                && groups.iter().all(|g| {
                    g.len() == 4
                        && g.chars()
                            .all(|c| c.is_ascii_digit() || c.is_ascii_uppercase())
                })
        })
        .map(str::to_owned)
}

/// The newest `code XXXX-XXXX` the worker logged for `email`.
fn email_code_in(log: &str, email: &str) -> Option<String> {
    let email = email.to_ascii_lowercase();
    log.lines()
        .filter(|line| line.to_ascii_lowercase().contains(&email))
        .filter_map(|line| {
            let after = &line[line.find("code ")? + "code ".len()..];
            let word = after.get(..9)?;
            let (left, right) = word.split_once('-')?;
            let fine = |part: &str| {
                part.len() == 4
                    && part
                        .chars()
                        .all(|c| c.is_ascii_digit() || c.is_ascii_uppercase())
            };
            (fine(left) && fine(right)).then(|| word.to_owned())
        })
        .next_back()
}

/// A random lowercase hex word, for throwaway names and passwords.
fn hex() -> String {
    crate::util::random_bytes::<6>()
        .expect("randomness")
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn device(dir: &TempDir, name: &str, url: &str) -> Core {
    let mut config = CoreConfig::new(dir.path().join(name), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.account_gate = AccountGate::LocalOnly;
    config.account_backend = AccountBackendKind::Engine {
        address: url.to_owned(),
    };
    Core::open(config).unwrap()
}

/// Waits until `ready` holds, waking both workers as it goes: the Engine pushes no notice to a
/// device, so a device learns of the other's change when its worker next runs.
async fn settle(what: &str, cores: &[&Core], ready: impl Fn() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    loop {
        if ready() {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "{what}: not there after {PATIENCE:?}; status {:?}",
            cores
                .iter()
                .map(|core| core.account.status().state)
                .collect::<Vec<_>>()
        );
        for core in cores {
            core.account.sync_now().await.unwrap();
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

async fn engine_url_if_ready() -> Option<String> {
    let url = engine_url();
    if answers(&url).await {
        return Some(url);
    }
    let reason = format!(
        "nothing answers {url}/health; start the Engine's local stack (scripts/local.sh up) or set ORBYN_E2E_ENGINE_URL"
    );
    assert!(
        std::env::var("ORBYN_E2E_REQUIRE_ENGINE").as_deref() != Ok("1"),
        "ORBYN_E2E_REQUIRE_ENGINE=1 and {reason}"
    );
    eprintln!("e2e_engine skipped: {reason}");
    None
}

async fn sign_up_first_device(core: &Core, email: &str, pw: &impl Fn() -> Password) {
    let invite = invite_in(&local_sh(&[
        "invite", "create", "--count", "1", "--label", "e2e",
    ]))
    .expect("the invite script printed no invite");
    core.account.check_invite(&invite).await.unwrap();
    core.account
        .start_sign_up(&invite, email, pw())
        .await
        .unwrap();
    let deadline = Instant::now() + PATIENCE;
    let code = loop {
        if let Some(code) = email_code_in(&local_sh(&["codes", "10m"]), email) {
            break code;
        }
        assert!(Instant::now() < deadline, "the worker logged no email code");
        tokio::time::sleep(Duration::from_millis(500)).await;
    };
    core.account.verify_email_code(&code).await.unwrap();
    assert_eq!(core.account.devices().await.unwrap().len(), 1);
}

async fn approve_device(approver: &Core, joiner: &Core, email: &str, pw: &impl Fn() -> Password) {
    assert_eq!(
        joiner.account.sign_in(email, pw()).await.unwrap(),
        AccountSignInOutcome::AwaitingApproval
    );
    let deadline = Instant::now() + PATIENCE;
    let request = loop {
        if let Some(request) = approver.account.approval_requests().await.unwrap().pop() {
            break request;
        }
        assert!(
            Instant::now() < deadline,
            "approver never saw joiner's request"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    };
    let action = ConfirmFor::ApproveDevice(request.id.clone());
    let nonce = approver
        .account
        .confirm(action.clone(), pw())
        .await
        .unwrap();
    let confirmed = approver
        .account
        .require_confirmed(action, Some(&nonce))
        .await
        .unwrap();
    // Approver waits for joiner to join the request while joiner keeps asking, as its screen does.
    // When approval fails, joiner stops asking at once and the test fails with approver's error.
    let approver_failed = std::sync::atomic::AtomicBool::new(false);
    let (approved, shown) = tokio::join!(
        async {
            let result = approver.account.approve(confirmed, &request.id).await;
            approver_failed.store(result.is_err(), std::sync::atomic::Ordering::SeqCst);
            result
        },
        async {
            let deadline = Instant::now() + PATIENCE;
            loop {
                let view = joiner.account.poll_approval().await.unwrap().unwrap();
                if view.state == AccountApprovalState::EnterDigits {
                    return Some(view);
                }
                if approver_failed.load(std::sync::atomic::Ordering::SeqCst) {
                    return None;
                }
                assert!(Instant::now() < deadline, "joiner was never allowed");
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        }
    );
    let approved = approved.unwrap_or_else(|error| panic!("approver could not approve: {error:?}"));
    let shown = shown.expect("joiner stopped asking although approver approved");
    assert_eq!(shown.state, AccountApprovalState::EnterDigits);
    let digits = ApprovalDigits::new(approved.digits);
    let signed = joiner.account.submit_digits(digits).await.unwrap().unwrap();
    assert_eq!(signed.state, AccountApprovalState::Approved);
}

#[tokio::test(flavor = "multi_thread")]
async fn two_devices_of_one_account_follow_each_other_and_merge_after_being_apart() {
    let Some(url) = engine_url_if_ready().await else {
        return;
    };

    // One throwaway account: a made-up address and a password nobody sees.
    let email = format!("e2e-{}@example.com", hex());
    let secret = format!("{}-{}-{}", hex(), hex(), hex());
    let pw = || Password::new(secret.clone());

    let dir = TempDir::new();
    let (a, b) = (device(&dir, "a", &url), device(&dir, "b", &url));
    assert!(
        a.account.available() && b.account.available(),
        "the account is unavailable: the Engine address must be a loopback IP literal such as http://127.0.0.1:8080 (the name localhost is refused), and the engine-client feature must be on"
    );

    // Sign up on A with a fresh invite, then the code the worker logged for the address.
    sign_up_first_device(&a, &email, &pw).await;

    // B signs in as the same person: a new device, so a trusted one has to let it in.
    approve_device(&a, &b, &email, &pw).await;
    assert_eq!(a.account.devices().await.unwrap().len(), 2);

    // A change on A reaches B.
    let online =
        |core: &Core| core.account.status().state == SyncState::Online && waiting(core) == 0;
    settle("both online", &[&a, &b], || online(&a) && online(&b)).await;
    set(&a, KEY, json!("dark"));
    settle("A's change on B", &[&a, &b], || {
        stored(&b, KEY) == json!("dark") && online(&b)
    })
    .await;
    assert_eq!(stored(&a, KEY), json!("dark"));

    // Both change it while neither syncs. B's edit is the newer one.
    a.account.pause_sync().await.unwrap();
    b.account.pause_sync().await.unwrap();
    set(&a, KEY, json!("light"));
    tokio::time::sleep(Duration::from_millis(20)).await;
    set(&b, KEY, json!("system"));
    assert_eq!((waiting(&a), waiting(&b)), (1, 1));
    // Back online: B's edit reaches the account first; A then meets it with its own still queued.
    b.account.resume_sync().await.unwrap();
    settle("B's edit uploaded", &[&b], || online(&b)).await;
    a.account.resume_sync().await.unwrap();
    settle("the merge on A", &[&a, &b], || {
        stored(&a, KEY) == json!("system") && online(&a) && online(&b)
    })
    .await;
    assert_eq!(stored(&b, KEY), json!("system"));

    // The newer edit won everywhere, and A was told which of its edits lost.
    let lost = a.account.conflicts().unwrap();
    assert_eq!(lost.len(), 1, "{lost:?}");
    assert_eq!(
        (lost[0].kept.clone(), lost[0].lost.clone()),
        (json!("system"), json!("light"))
    );
    assert!(b.account.conflicts().unwrap().is_empty());
    a.account.clear_conflicts().unwrap();

    // Each device forgets its keys and queue; the account itself stays in the stack's own
    // database, which `scripts/local.sh reset` drops.
    a.account.sign_out(true).await.unwrap();
    b.account.sign_out(true).await.unwrap();
}

fn seed_e2e_run(
    core: &Core,
    project_id: &str,
    engine: &str,
    ended_at: &str,
    model: &str,
    input: u64,
    output: u64,
) {
    let thread = core
        .store
        .create_thread(NewThread {
            project_id: project_id.to_owned(),
            title: "TOP-SECRET-PROMPT-TEXT".to_owned(),
            engine: engine.to_owned(),
            model: Some(model.to_owned()),
            cwd: "/repo".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let usage = ThreadUsage {
        total_tokens: Some(input + output),
        context_window: None,
        raw: json!({
            "model": model,
            "input_tokens": input,
            "output_tokens": output,
            "prompt": "TOP-SECRET-PROMPT-TEXT",
        }),
    };
    core.store
        .insert_completed_run_usage(&thread.id, engine, None, ended_at, &usage);
}

fn trust_repo_project(core: &Core) -> String {
    let project = core
        .store
        .add_project(NewProject {
            path: "/repo",
            name: "repo",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "tester").unwrap();
    project.id
}

fn engine_total_tokens(usage: &EngineUsage) -> u64 {
    usage.days.iter().map(|day| day.tokens).sum()
}

#[tokio::test(flavor = "multi_thread")]
async fn three_pcs_sync_encrypted_usage_snapshots_across_all_providers() {
    let Some(url) = engine_url_if_ready().await else {
        return;
    };

    let email = format!("e2e-usage-{}@example.com", hex());
    let secret = format!("{}-{}-{}", hex(), hex(), hex());
    let pw = || Password::new(secret.clone());

    let dir = TempDir::new();
    let (a, b, c) = (
        device(&dir, "PC-MacBook", &url),
        device(&dir, "PC-Workstation", &url),
        device(&dir, "PC-Linux", &url),
    );
    assert!(
        a.account.available() && b.account.available() && c.account.available(),
        "the account is unavailable: the Engine address must be a loopback IP literal such as http://127.0.0.1:8080, and the engine-client feature must be on"
    );

    sign_up_first_device(&a, &email, &pw).await;
    approve_device(&a, &b, &email, &pw).await;
    approve_device(&a, &c, &email, &pw).await;
    assert_eq!(a.account.devices().await.unwrap().len(), 3);

    a.usage.set_skip_local_files(true);
    b.usage.set_skip_local_files(true);
    c.usage.set_skip_local_files(true);

    let today_ts = format!("{}T10:00:00Z", time::OffsetDateTime::now_utc().date());
    let pa = trust_repo_project(&a);
    let pb = trust_repo_project(&b);
    let pc = trust_repo_project(&c);

    // PC A: claude, codex, cursor, pi, kiro (total = 8_050).
    seed_e2e_run(&a, &pa, "claude", &today_ts, "claude-sonnet", 1_000, 200);
    seed_e2e_run(&a, &pa, "codex", &today_ts, "gpt-5", 2_000, 300);
    seed_e2e_run(&a, &pa, "cursor", &today_ts, "cursor-1", 3_000, 400);
    seed_e2e_run(&a, &pa, "pi", &today_ts, "pi-1", 400, 100);
    seed_e2e_run(&a, &pa, "kiro", &today_ts, "kiro-1", 500, 150);

    // PC B: codex, opencode, fx, acp (via _local_acp), acme-acp (total = 5_300).
    let instances = vec![ProviderInstance {
        id: "local-acp-inst".into(),
        driver: "_local_acp".into(),
        name: Some("Local ACP".into()),
        accent: None,
        enabled: true,
        program: Some("my-acp".into()),
        args: vec![],
        auto_compact_window: None,
    }];
    b.store
        .set_setting(
            "pref:provider_instances",
            &serde_json::to_string(&instances).unwrap(),
        )
        .unwrap();
    seed_e2e_run(&b, &pb, "codex", &today_ts, "gpt-5", 1_500, 250);
    seed_e2e_run(&b, &pb, "opencode", &today_ts, "opencode-1", 600, 100);
    seed_e2e_run(&b, &pb, "fx", &today_ts, "fx-1", 700, 150);
    seed_e2e_run(&b, &pb, "local-acp-inst", &today_ts, "acp-1", 800, 200);
    seed_e2e_run(&b, &pb, "acme-acp", &today_ts, "acme-1", 900, 100);

    // PC C: claude, muse, antigravity, grok (total = 7_500).
    seed_e2e_run(&c, &pc, "claude", &today_ts, "claude-sonnet", 2_500, 500);
    seed_e2e_run(&c, &pc, "muse", &today_ts, "muse-1", 1_100, 200);
    seed_e2e_run(
        &c,
        &pc,
        "antigravity",
        &today_ts,
        "antigravity-1",
        1_200,
        300,
    );
    seed_e2e_run(&c, &pc, "grok", &today_ts, "grok-3", 1_300, 400);

    let online =
        |core: &Core| core.account.status().state == SyncState::Online && waiting(core) == 0;
    settle("all three online", &[&a, &b, &c], || {
        online(&a) && online(&b) && online(&c)
    })
    .await;

    let deadline = Instant::now() + PATIENCE;
    loop {
        a.sync_usage_now().await.unwrap();
        b.sync_usage_now().await.unwrap();
        c.sync_usage_now().await.unwrap();
        if a.store.list_peer_usage_snapshots().unwrap().len() == 2
            && b.store.list_peer_usage_snapshots().unwrap().len() == 2
            && c.store.list_peer_usage_snapshots().unwrap().len() == 2
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "peer usage snapshots did not settle across all 3 PCs (a={}, b={}, c={})",
            a.store.list_peer_usage_snapshots().unwrap().len(),
            b.store.list_peer_usage_snapshots().unwrap().len(),
            c.store.list_peer_usage_snapshots().unwrap().len(),
        );
        a.account.sync_now().await.unwrap();
        b.account.sync_now().await.unwrap();
        c.account.sync_now().await.unwrap();
        tokio::time::sleep(Duration::from_millis(250)).await;
    }

    let settings = default_settings();
    let combined = a
        .usage
        .report_for_device(Some(&a.store), &settings, Some(30), None)
        .await
        .unwrap();
    assert_eq!(combined.devices.len(), 3);
    assert_eq!(combined.selected_device.as_deref(), Some("all"));

    let names: Vec<&str> = combined.engines.iter().map(|e| e.engine.as_str()).collect();
    let mut expected_order: Vec<&str> = FIRST_CLASS_PROVIDERS
        .iter()
        .copied()
        .filter(|id| *id != "gemini")
        .collect();
    expected_order.push("acme-acp");
    assert_eq!(names, expected_order);

    let expected_totals: &[(&str, u64)] = &[
        ("claude", 4_200),
        ("codex", 4_050),
        ("muse", 1_300),
        ("pi", 500),
        ("opencode", 700),
        ("cursor", 3_400),
        ("kiro", 650),
        ("fx", 850),
        ("acp", 1_000),
        ("antigravity", 1_500),
        ("grok", 1_700),
        ("acme-acp", 1_000),
    ];
    for &(name, want) in expected_totals {
        let engine = combined
            .engines
            .iter()
            .find(|e| e.engine == name)
            .unwrap_or_else(|| panic!("missing engine {name}"));
        assert_eq!(engine_total_tokens(engine), want, "{name} tokens");
    }

    let b_id = sanitize_device_id(b.usage.host_id());
    let c_id = sanitize_device_id(c.usage.host_id());

    let local_only = a
        .usage
        .report_for_device(Some(&a.store), &settings, Some(30), Some("local"))
        .await
        .unwrap();
    assert_eq!(
        local_only
            .engines
            .iter()
            .map(engine_total_tokens)
            .sum::<u64>(),
        8_050
    );

    let b_only = a
        .usage
        .report_for_device(Some(&a.store), &settings, Some(30), Some(&b_id))
        .await
        .unwrap();
    assert_eq!(
        b_only.engines.iter().map(engine_total_tokens).sum::<u64>(),
        5_300
    );

    let c_only = a
        .usage
        .report_for_device(Some(&a.store), &settings, Some(30), Some(&c_id))
        .await
        .unwrap();
    assert_eq!(
        c_only.engines.iter().map(engine_total_tokens).sum::<u64>(),
        7_500
    );

    for peer in a.store.list_peer_usage_snapshots().unwrap() {
        assert!(
            !peer.payload.contains("TOP-SECRET-PROMPT-TEXT"),
            "peer snapshot {} leaked secret prompt",
            peer.device_id
        );
        assert!(
            !peer.payload.contains("history_path"),
            "peer snapshot {} leaked history_path",
            peer.device_id
        );
    }

    a.account.sign_out(true).await.unwrap();
    b.account.sign_out(true).await.unwrap();
    c.account.sign_out(true).await.unwrap();
    assert!(a.store.list_peer_usage_snapshots().unwrap().is_empty());
}
