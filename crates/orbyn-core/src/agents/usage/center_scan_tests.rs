use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::scan::{EngineProgress, ScanCache, scan_root_with_costs};
use super::*;

#[test]
fn the_host_id_is_stable() {
    let dir = crate::testing::TempDir::new();
    let first = UsageCenter::new(dir.path()).unwrap().host_id;
    assert_eq!(UsageCenter::new(dir.path()).unwrap().host_id, first);
}

#[tokio::test]
async fn a_warm_up_stopped_by_quit_returns_and_leaves_the_cache_free() {
    let dir = crate::testing::TempDir::new();
    let center = UsageCenter::new(dir.path()).unwrap();
    let stop = tokio_util::sync::CancellationToken::new();
    stop.cancel();
    tokio::time::timeout(Duration::from_secs(10), center.warm(stop))
        .await
        .expect("a cancelled warm-up ends at once");
    // A request that arrives afterwards is not left waiting on the lock.
    assert!(center.cache.try_lock().is_ok());
}

fn seeded_history(files: usize) -> crate::testing::TempDir {
    let dir = crate::testing::TempDir::new();
    for index in 0..files {
        let folder = dir.path().join(format!("p{index}"));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join("s.jsonl"),
            r#"{"timestamp":"2026-10-30T01:00:00Z","message":{"id":"m","model":"opus","usage":{"input_tokens":1,"output_tokens":1}}}"#,
        )
        .unwrap();
    }
    dir
}

#[test]
fn scan_progress_rises_file_by_file_and_settles_at_the_total() {
    let dir = seeded_history(3);
    let progress = EngineProgress::default();
    assert_eq!(progress.snapshot(), (0, 0), "nothing counted before a scan");
    let mut seen = Vec::new();
    scan_root_with_costs(
        Engine::Claude,
        dir.path(),
        &mut ScanCache::default(),
        None,
        &progress,
        &mut || seen.push(progress.snapshot()),
    );
    // The total is known once the files are listed, then each file is counted as it ends.
    assert_eq!(seen, [(1, 3), (2, 3), (3, 3)]);
    assert_eq!(progress.snapshot(), (3, 3));
}

#[test]
fn a_progress_read_never_mixes_two_scans() {
    // A finished scan of 20 files, then a new scan clearing it: a read may see the old pair or
    // the cleared one, never `done` from the old scan beside the new `total`.
    let progress = Arc::new(EngineProgress::default());
    let writer = {
        let progress = progress.clone();
        std::thread::spawn(move || {
            for _ in 0..200_000 {
                progress.set_total(20);
                for _ in 0..20 {
                    progress.file_done();
                }
                progress.reset();
            }
        })
    };
    while !writer.is_finished() {
        let (done, total) = progress.snapshot();
        assert!(done <= total, "mixed pair {done}/{total}");
    }
    writer.join().unwrap();
}

#[test]
fn a_folder_named_like_a_log_is_not_counted() {
    let dir = seeded_history(1);
    let progress = EngineProgress::default();
    let mut cache = ScanCache::default();
    std::fs::remove_dir_all(dir.path().join("p0")).unwrap();
    std::fs::create_dir_all(dir.path().join("p0/s.jsonl")).unwrap();
    // A folder named like a log is not listed, so the total is zero and nothing is left over.
    scan_root_with_costs(
        Engine::Claude,
        dir.path(),
        &mut cache,
        None,
        &progress,
        &mut || {},
    );
    assert_eq!(progress.snapshot(), (0, 0));
}

#[tokio::test]
async fn the_progress_read_never_waits_on_a_scan_and_a_second_read_joins_it() {
    let dir = crate::testing::TempDir::new();
    let (held_tx, held_rx) = std::sync::mpsc::channel::<()>();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let release_rx = Mutex::new(release_rx);
    let center = Arc::new(
        UsageCenter::new(dir.path())
            .unwrap()
            .with_scan_hold(Arc::new(move || {
                held_tx.send(()).unwrap();
                release_rx.lock().unwrap().recv().unwrap();
            })),
    );
    let settings = crate::store::default_settings();
    assert!(!center.scan_progress().running);
    let first = {
        let (center, settings) = (center.clone(), settings.clone());
        tokio::spawn(async move { center.report(None, &settings, None).await })
    };
    // The scan holds the cache lock and is parked; the progress read still answers.
    tokio::task::spawn_blocking(move || held_rx.recv().unwrap())
        .await
        .unwrap();
    let progress = center.scan_progress();
    assert!(progress.running);
    assert_eq!(progress.engines.len(), 6);
    // A refresh while it runs joins it.
    let second = {
        let (center, settings) = (center.clone(), settings.clone());
        tokio::spawn(async move {
            center.forget();
            center.report(None, &settings, None).await
        })
    };
    // Release the first scan only once the second read has joined it.
    center.joined.notified().await;
    release_tx.send(()).unwrap();
    first.await.unwrap().unwrap();
    second.await.unwrap().unwrap();
    assert_eq!(
        center.scans_started(),
        1,
        "the refresh joined, not rescanned"
    );
    let after = center.scan_progress();
    assert!(!after.running);
    assert!(
        after
            .engines
            .iter()
            .all(|engine| engine.files_done == engine.files_total)
    );
}

#[tokio::test]
async fn a_second_scan_starts_every_engine_from_zero() {
    let dir = crate::testing::TempDir::new();
    let (held_tx, held_rx) = std::sync::mpsc::channel::<()>();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let release_rx = Mutex::new(release_rx);
    let calls = std::sync::atomic::AtomicU32::new(0);
    let center = Arc::new(
        UsageCenter::new(dir.path())
            .unwrap()
            .with_scan_hold(Arc::new(move || {
                // The first scan runs through; the second parks here, before any engine is listed.
                if calls.fetch_add(1, Ordering::Relaxed) > 0 {
                    held_tx.send(()).unwrap();
                    release_rx.lock().unwrap().recv().unwrap();
                }
            })),
    );
    let settings = crate::store::default_settings();
    center.report(None, &settings, None).await.unwrap();
    // The first scan left a finished count on the last engine (as a scan of 20 files would).
    center.progress[4].set_total(20);
    for _ in 0..20 {
        center.progress[4].file_done();
    }
    center.forget();
    let second = {
        let (center, settings) = (center.clone(), settings.clone());
        tokio::spawn(async move { center.report(None, &settings, None).await })
    };
    tokio::task::spawn_blocking(move || held_rx.recv().unwrap())
        .await
        .unwrap();
    let during = center.scan_progress();
    assert!(during.running);
    assert!(
        during
            .engines
            .iter()
            .all(|engine| (engine.files_done, engine.files_total) == (0, 0)),
        "{:?}",
        during.engines
    );
    release_tx.send(()).unwrap();
    second.await.unwrap().unwrap();
}

#[tokio::test]
async fn the_progress_stream_announces_a_scan_start_and_end_once() {
    use futures_util::StreamExt;

    let dir = crate::testing::TempDir::new();
    let (held_tx, held_rx) = std::sync::mpsc::channel::<()>();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let release_rx = Mutex::new(release_rx);
    let center = Arc::new(
        UsageCenter::new(dir.path())
            .unwrap()
            .with_scan_hold(Arc::new(move || {
                held_tx.send(()).unwrap();
                release_rx.lock().unwrap().recv().unwrap();
            })),
    );
    let mut stream = Box::pin(center.scan_progress_stream());
    let first = tokio::time::timeout(Duration::from_secs(5), stream.next())
        .await
        .unwrap()
        .unwrap();
    assert!(!first.running);

    let settings = crate::store::default_settings();
    let report = {
        let center = center.clone();
        tokio::spawn(async move { center.report(None, &settings, None).await })
    };
    tokio::task::spawn_blocking(move || held_rx.recv().unwrap())
        .await
        .unwrap();
    let started = tokio::time::timeout(Duration::from_secs(5), stream.next())
        .await
        .unwrap()
        .unwrap();
    assert!(started.running);
    assert_eq!(started.engines.len(), 6);

    release_tx.send(()).unwrap();
    report.await.unwrap().unwrap();
    let finished = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let next = stream
                .next()
                .await
                .expect("progress stream ends only when dropped");
            if !next.running {
                return next;
            }
        }
    })
    .await
    .unwrap();
    assert!(!finished.running);
    // The settled answer is not repeated while nothing changes.
    assert!(
        tokio::time::timeout(Duration::from_millis(25), stream.next())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn the_progress_stream_sends_mid_scan_counts_and_skips_equal_snapshots() {
    use futures_util::StreamExt;

    let dir = crate::testing::TempDir::new();
    let (held_tx, held_rx) = std::sync::mpsc::channel::<()>();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let release_rx = Mutex::new(release_rx);
    let center = Arc::new(
        UsageCenter::new(dir.path())
            .unwrap()
            .with_scan_hold(Arc::new(move || {
                held_tx.send(()).unwrap();
                release_rx.lock().unwrap().recv().unwrap();
            })),
    );
    let mut stream = Box::pin(center.scan_progress_stream());
    let initial = tokio::time::timeout(Duration::from_secs(5), stream.next())
        .await
        .unwrap()
        .unwrap();
    assert!(!initial.running);

    let settings = crate::store::default_settings();
    let report = {
        let center = center.clone();
        tokio::spawn(async move { center.report(None, &settings, None).await })
    };
    tokio::task::spawn_blocking(move || held_rx.recv().unwrap())
        .await
        .unwrap();
    let started = tokio::time::timeout(Duration::from_secs(5), stream.next())
        .await
        .unwrap()
        .unwrap();
    assert!(started.running);

    // Counts move while the scan is parked; each changed result is sent once.
    center.progress[0].set_total(3);
    let listed = tokio::time::timeout(Duration::from_secs(5), stream.next())
        .await
        .unwrap()
        .unwrap();
    assert!(listed.running);
    assert_eq!(
        (listed.engines[0].files_done, listed.engines[0].files_total),
        (0, 3)
    );
    center.progress[0].file_done();
    let counted = tokio::time::timeout(Duration::from_secs(5), stream.next())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (
            counted.engines[0].files_done,
            counted.engines[0].files_total
        ),
        (1, 3)
    );
    // A wake with an unchanged answer sends nothing.
    center
        .progress_changes
        .send_modify(|version| *version = version.wrapping_add(1));
    assert!(
        tokio::time::timeout(Duration::from_millis(25), stream.next())
            .await
            .is_err()
    );

    release_tx.send(()).unwrap();
    report.await.unwrap().unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let next = stream
                .next()
                .await
                .expect("progress stream ends only when dropped");
            if !next.running {
                return;
            }
        }
    })
    .await
    .unwrap();
}
