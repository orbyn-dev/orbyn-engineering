use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

use orbyn_contracts::{EngineLimits, LimitWindow};
use tokio::sync::Notify;

use super::limits::AntigravityLimitsCache;

fn sample_limits(used_percent: f64) -> EngineLimits {
    EngineLimits {
        engine: "antigravity".into(),
        checked_at: "2026-06-01T00:00:00Z".into(),
        limits: serde_json::Value::Null,
        plan: Some("pro".into()),
        windows: vec![LimitWindow {
            id: "pro".into(),
            label: "Pro".into(),
            used_percent,
            window_minutes: None,
            resets_at: None,
            kind: None,
            model_ids: None,
            provider_ids: None,
        }],
        billed_cents: None,
        credential_fingerprint: None,
        zero_spend_cap: None,
        retained_last_good: None,
    }
}

#[tokio::test]
async fn cancelling_inflight_probe_clears_slot_so_next_read_succeeds() {
    let cache = Arc::new(AntigravityLimitsCache::default());
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let calls = Arc::new(AtomicUsize::new(0));

    let first = {
        let cache = Arc::clone(&cache);
        let started = Arc::clone(&started);
        let release = Arc::clone(&release);
        let calls = Arc::clone(&calls);
        tokio::spawn(async move {
            cache
                .read_with(
                    "antigravity",
                    None,
                    1,
                    1,
                    false,
                    || 1,
                    || 1,
                    || async move {
                        calls.fetch_add(1, SeqCst);
                        started.notify_one();
                        release.notified().await;
                        Ok(sample_limits(10.0))
                    },
                )
                .await
        })
    };
    started.notified().await;
    first.abort();
    let _ = first.await;

    let second = cache
        .read_with(
            "antigravity",
            None,
            1,
            1,
            false,
            || 1,
            || 1,
            || async {
                calls.fetch_add(1, SeqCst);
                Ok(sample_limits(42.0))
            },
        )
        .await
        .expect("cache must not wedge after cancelling an inflight probe");
    assert_eq!(second.windows[0].used_percent, 42.0);
    assert_eq!(calls.load(SeqCst), 2);
}

#[tokio::test(flavor = "current_thread")]
async fn cancelled_pre_forget_probe_does_not_clobber_newer_inflight_probe() {
    let cache = Arc::new(AntigravityLimitsCache::default());
    let started1 = Arc::new(Notify::new());
    let release1 = Arc::new(Notify::new());
    let started2 = Arc::new(Notify::new());
    let release2 = Arc::new(Notify::new());

    let p1 = {
        let cache = Arc::clone(&cache);
        let started = Arc::clone(&started1);
        let release = Arc::clone(&release1);
        tokio::spawn(async move {
            cache
                .read_with(
                    "antigravity",
                    None,
                    1,
                    1,
                    false,
                    || 1,
                    || 1,
                    || async move {
                        started.notify_one();
                        release.notified().await;
                        Ok(sample_limits(1.0))
                    },
                )
                .await
        })
    };
    started1.notified().await;

    // Forget clears inflight; a second probe starts with the same (generation, epoch).
    cache.forget();
    let p2 = {
        let cache = Arc::clone(&cache);
        let started = Arc::clone(&started2);
        let release = Arc::clone(&release2);
        tokio::spawn(async move {
            cache
                .read_with(
                    "antigravity",
                    None,
                    1,
                    1,
                    false,
                    || 1,
                    || 1,
                    || async move {
                        started.notify_one();
                        release.notified().await;
                        Ok(sample_limits(75.0))
                    },
                )
                .await
        })
    };
    started2.notified().await;

    // Cancelling p1 must not remove p2's inflight entry.
    p1.abort();
    let _ = p1.await;

    // A forced waiter bypasses state.cached and must coalesce onto p2's inflight entry.
    let waiter_calls = Arc::new(AtomicUsize::new(0));
    let waiter_entered = Arc::new(Notify::new());
    let waiter = {
        let cache = Arc::clone(&cache);
        let waiter_calls = Arc::clone(&waiter_calls);
        let waiter_entered = Arc::clone(&waiter_entered);
        tokio::spawn(async move {
            waiter_entered.notify_one();
            cache
                .read_with(
                    "antigravity",
                    None,
                    1,
                    1,
                    true,
                    || 1,
                    || 1,
                    || async move {
                        waiter_calls.fetch_add(1, SeqCst);
                        Ok(sample_limits(99.0))
                    },
                )
                .await
        })
    };
    // On current_thread, waiter runs synchronously past waiter_entered into rx.wait_for before
    // yielding back, while p2 remains blocked on release2.
    waiter_entered.notified().await;
    tokio::task::yield_now().await;
    release2.notify_one();

    assert_eq!(p2.await.unwrap().unwrap().windows[0].used_percent, 75.0);
    assert_eq!(waiter.await.unwrap().unwrap().windows[0].used_percent, 75.0);
    assert_eq!(waiter_calls.load(SeqCst), 0);
}
