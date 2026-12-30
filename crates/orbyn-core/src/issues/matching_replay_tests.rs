use std::time::Instant;

use orbyn_contracts::IssueDetail;

use super::matching_scoring::baseline_lexical_score;
use super::matching_tests::{key_of, make_detail, make_summary, setup_core};

#[tokio::test]
async fn blind_replay_matches_vs_ordinary_search() {
    // 14-issue controlled replay fixture: duplicate labels, resolutions, and later comments are withheld.
    struct ReplayCase {
        key: &'static str,
        title: &'static str,
        body: &'static str,
        labels: &'static [&'static str],
        is_duplicate: bool,
        is_lookalike: bool,
    }

    let cases = [
        ReplayCase {
            key: "200",
            title: "Workspace save rejected after daemon restart",
            body: "On macOS v2.4.1, calling `/api/projects/{id}/trust` returns `409 repo_untrusted`.\n\
                   Logs show `SQLITE_BUSY` inside `crates/orbyn-core/src/issues/read.rs` when `ORBYN_ISSUES=1`.",
            labels: &["area:scm"],
            is_duplicate: false,
            is_lookalike: false,
        },
        ReplayCase {
            key: "184",
            title: "Cannot persist project changes after reboot",
            body: "Tested on macOS 2.4.1. Request to /api/projects/{id}/trust fails with 409 repo_untrusted.\n\
                   Stack points to crates/orbyn-core/src/issues/read.rs.",
            labels: &["area:scm"],
            is_duplicate: true,
            is_lookalike: false,
        },
        ReplayCase {
            key: "172",
            title: "Locked database blocks trust confirmation",
            body: "Seen on Darwin 2.4.1 with ORBYN_ISSUES=1: SQLITE_BUSY thrown in read.rs during /api/projects/{id}/trust.",
            labels: &["area:scm"],
            is_duplicate: true,
            is_lookalike: false,
        },
        ReplayCase {
            key: "160",
            title: "Untrusted repository error loop on desktop launch",
            body: "Getting `409 repo_untrusted` and `SQLITE_BUSY` when opening existing folder.",
            labels: &[],
            is_duplicate: true,
            is_lookalike: false,
        },
        ReplayCase {
            key: "199",
            title: "Workspace save rejected after daemon restart on Windows",
            body: "On Windows, saving fails with `ECONNREFUSED` in `crates/orbyn-voice/src/tts.rs`.",
            labels: &["area:voice"],
            is_duplicate: false,
            is_lookalike: true,
        },
        ReplayCase {
            key: "198",
            title: "Workspace save rejected after daemon restart in browser tab",
            body: "On Linux, returns `403 desktop_required` in `crates/orbynd/src/routes/classes/mod.rs`.",
            labels: &["area:security"],
            is_duplicate: false,
            is_lookalike: true,
        },
        ReplayCase {
            key: "197",
            title: "Workspace save rejected after daemon restart with bad token",
            body: "On Linux, `ERR_AUTH_EXPIRED` in `crates/orbyn-harness/src/context/mod.rs`.",
            labels: &["area:auth"],
            is_duplicate: false,
            is_lookalike: true,
        },
        ReplayCase {
            key: "196",
            title: "Workspace save rejected when disk full after restart",
            body: "On Windows, `ENOSPC` / `E0599` in `crates/orbyn-host/src/pty.rs`.",
            labels: &["area:host"],
            is_duplicate: false,
            is_lookalike: true,
        },
        ReplayCase {
            key: "150",
            title: "Dark mode sidebar contrast",
            body: "Adjust CSS token for muted pills.",
            labels: &["area:ui"],
            is_duplicate: false,
            is_lookalike: false,
        },
        ReplayCase {
            key: "149",
            title: "Add Forgejo pagination cursor",
            body: "Support X-Total-Count header.",
            labels: &["area:issues"],
            is_duplicate: false,
            is_lookalike: false,
        },
        ReplayCase {
            key: "148",
            title: "Terminal scrollback wrap on resize",
            body: "xterm viewport width mismatch.",
            labels: &["area:terminal"],
            is_duplicate: false,
            is_lookalike: false,
        },
        ReplayCase {
            key: "147",
            title: "Voice dictation microphone selector",
            body: "Remember chosen audio input device.",
            labels: &["area:voice"],
            is_duplicate: false,
            is_lookalike: false,
        },
        ReplayCase {
            key: "146",
            title: "Export thread markdown formatting",
            body: "Preserve fenced code blocks.",
            labels: &["area:threads"],
            is_duplicate: false,
            is_lookalike: false,
        },
        ReplayCase {
            key: "145",
            title: "Keyboard nav in settings sidebar",
            body: "Arrow keys skip disabled items.",
            labels: &["area:a11y"],
            is_duplicate: false,
            is_lookalike: false,
        },
    ];

    let (_dir, core, source, _) = setup_core(&["acme/app"], true).await;
    let details: Vec<IssueDetail> = cases
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let ts = format!("2026-12-{:02}T00:00:00Z", 20 - i);
            make_detail(
                make_summary("acme/app", c.key, c.title, c.labels, &ts),
                c.body,
            )
        })
        .collect();
    source.seed("acme/app", details.clone());

    let started = Instant::now();
    let result = core.match_issues(&key_of("acme/app", "200")).await.unwrap();
    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;

    let src_detail = &details[0];
    let mut baseline_ranked: Vec<(&str, u32)> = details[1..]
        .iter()
        .map(|cand| {
            (
                cand.summary.key.as_str(),
                baseline_lexical_score(src_detail, cand),
            )
        })
        .filter(|(_, score)| *score > 0)
        .collect();
    baseline_ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    baseline_ranked.truncate(3);

    let dup_keys: Vec<&str> = cases
        .iter()
        .filter(|c| c.is_duplicate)
        .map(|c| c.key)
        .collect();
    let lookalike_keys: Vec<&str> = cases
        .iter()
        .filter(|c| c.is_lookalike)
        .map(|c| c.key)
        .collect();
    let bad_keys: Vec<&str> = cases
        .iter()
        .filter(|c| c.key != "200" && !c.is_duplicate)
        .map(|c| c.key)
        .collect();

    let matcher_top3: Vec<&str> = result
        .candidates
        .iter()
        .map(|c| c.issue.key.as_str())
        .collect();
    let matcher_hits = matcher_top3.iter().filter(|k| dup_keys.contains(k)).count();
    let matcher_false = matcher_top3.iter().filter(|k| bad_keys.contains(k)).count();
    assert!(matcher_top3.iter().all(|k| !lookalike_keys.contains(k)));

    let baseline_top3: Vec<&str> = baseline_ranked.iter().map(|(k, _)| *k).collect();
    let baseline_hits = baseline_top3
        .iter()
        .filter(|k| dup_keys.contains(k))
        .count();
    let baseline_false = baseline_top3
        .iter()
        .filter(|k| bad_keys.contains(k))
        .count();

    eprintln!(
        "[blind-replay] sample_size={} candidates={} elapsed_ms={:.2} matcher_top3={:?} matcher_hits={}/{} matcher_false={} baseline_top3={:?} baseline_hits={}/{} baseline_false={}",
        cases.len(),
        cases.len() - 1,
        elapsed_ms,
        matcher_top3,
        matcher_hits,
        dup_keys.len(),
        matcher_false,
        baseline_top3,
        baseline_hits,
        dup_keys.len(),
        baseline_false,
    );

    assert_eq!(cases.len(), 14);
    assert!(
        matcher_hits > baseline_hits,
        "expected matcher ({matcher_hits}) to beat ordinary lexical baseline ({baseline_hits}) on top-3 recall"
    );
    assert!(
        matcher_false < baseline_false,
        "expected matcher ({matcher_false}) to have fewer false suggestions than baseline ({baseline_false})"
    );
    assert_eq!(matcher_hits, 3);
    assert_eq!(matcher_false, 0);
}
