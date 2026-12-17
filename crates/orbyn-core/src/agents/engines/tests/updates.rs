use super::*;

pub(super) async fn next(
    events: &mut tokio::sync::broadcast::Receiver<EngineUpdateProgress>,
) -> EngineUpdateProgress {
    tokio::time::timeout(Duration::from_secs(20), events.recv())
        .await
        .expect("an update step in time")
        .unwrap()
}

#[tokio::test]
async fn an_update_reports_each_installer_line_while_it_runs() {
    let dir = TempDir::new();
    let engines = Arc::new(manager(&dir));
    let version = dir.path().join("version");
    let go = dir.path().join("go");
    std::fs::write(&version, "1.0.0").unwrap();
    engines.register(Arc::new(PlannedDriver {
        version: version.clone(),
        go: go.clone(),
        script: None,
    }));
    let mut events = engines.update_events();
    let update = tokio::spawn({
        let engines = engines.clone();
        async move { engines.update("planned", "test").await }
    });

    let EngineUpdateProgress::Started { engine, command } = next(&mut events).await else {
        panic!("the update did not start first");
    };
    assert_eq!(engine, "planned");
    assert!(command.starts_with("node -e"));
    let mut lines = Vec::new();
    while lines.len() < 3 {
        match next(&mut events).await {
            EngineUpdateProgress::Output { engine, line } => {
                assert_eq!(engine, "planned");
                lines.push(line);
            }
            other => panic!("expected a line, got {other:?}"),
        }
    }
    // Stdout and stderr arrive in either order; each keeps its own.
    lines.sort();
    assert_eq!(lines, ["fetching", "half", "linked"]);
    // The installer is still waiting, so the lines came while it ran.
    assert!(!update.is_finished());

    std::fs::write(&go, "").unwrap();
    assert_eq!(
        next(&mut events).await,
        EngineUpdateProgress::Output {
            engine: "planned".into(),
            line: "added 1 package".into(),
        }
    );
    assert_eq!(
        next(&mut events).await,
        EngineUpdateProgress::Finished {
            engine: "planned".into(),
            version: Some("2.0.0".into()),
            error: None,
        }
    );
    assert_eq!(
        update.await.unwrap().unwrap().version.as_deref(),
        Some("2.0.0")
    );
}

#[tokio::test]
async fn an_update_that_changes_nothing_finishes_with_its_error() {
    let dir = TempDir::new();
    let engines = manager(&dir);
    let version = dir.path().join("version");
    std::fs::write(&version, "2.0.0").unwrap();
    engines.register(Arc::new(PlannedDriver {
        version,
        go: dir.path().join("go"),
        script: None,
    }));
    std::fs::write(dir.path().join("go"), "").unwrap();
    let mut events = engines.update_events();
    let error = engines.update("planned", "test").await.unwrap_err();
    let mut last = None;
    while let Ok(event) = events.try_recv() {
        last = Some(event);
    }
    assert_eq!(
        last,
        Some(EngineUpdateProgress::Finished {
            engine: "planned".into(),
            version: None,
            error: Some(error.to_string()),
        })
    );
}

#[tokio::test]
async fn a_dropped_update_still_finishes_for_its_listeners() {
    let dir = TempDir::new();
    let engines = Arc::new(manager(&dir));
    let version = dir.path().join("version");
    std::fs::write(&version, "1.0.0").unwrap();
    engines.register(Arc::new(PlannedDriver {
        version,
        go: dir.path().join("go"),
        script: None,
    }));
    let mut events = engines.update_events();
    let update = tokio::spawn({
        let engines = engines.clone();
        async move { engines.update("planned", "test").await }
    });
    assert!(matches!(
        next(&mut events).await,
        EngineUpdateProgress::Started { .. }
    ));
    update.abort();
    loop {
        if let EngineUpdateProgress::Finished { version, error, .. } = next(&mut events).await {
            assert_eq!(version, None);
            assert!(error.unwrap().contains("stopped"));
            break;
        }
    }
}

/// An installer that prints a secret and a failure, then stops with status 243.
pub(super) const FAILING_INSTALLER: &str = r#"
process.stderr.write('npm error EACCES: permission denied\n');
process.stderr.write('using ghp_abcdefghijklmnopqrstuvwxyz0123456789 to log in\n');
process.stderr.write('npm error last line\n');
process.exit(243);
"#;

#[tokio::test]
async fn a_finished_update_is_kept_with_its_command_versions_and_lines() {
    let dir = TempDir::new();
    let engines = manager(&dir);
    let version = dir.path().join("version");
    std::fs::write(&version, "1.0.0").unwrap();
    std::fs::write(dir.path().join("go"), "").unwrap();
    engines.register(Arc::new(PlannedDriver {
        version,
        go: dir.path().join("go"),
        script: None,
    }));
    engines.update("planned", "test").await.unwrap();
    let kept = engines.installs("planned").await.unwrap().outcomes;
    assert_eq!(kept.len(), 1);
    let outcome = &kept[0];
    assert!(outcome.ok && outcome.reason.is_none());
    assert_eq!(outcome.kind, orbyn_contracts::InstallKind::Update);
    assert_eq!(outcome.from_version.as_deref(), Some("1.0.0"));
    assert_eq!(outcome.to_version.as_deref(), Some("2.0.0"));
    assert_eq!(outcome.exit_status, Some(0));
    assert!(outcome.command.as_deref().unwrap().starts_with("node -e"));
    assert!(
        outcome.output.contains(&"fetching".to_owned()),
        "{outcome:?}"
    );
    assert!(outcome.finished_at >= outcome.started_at);
}

#[tokio::test]
async fn a_failed_update_keeps_a_plain_reason_its_status_and_no_secret() {
    let dir = TempDir::new();
    let engines = manager(&dir);
    let version = dir.path().join("version");
    std::fs::write(&version, "1.0.0").unwrap();
    engines.register(Arc::new(PlannedDriver {
        version,
        go: dir.path().join("go"),
        script: Some(FAILING_INSTALLER),
    }));
    let error = engines.update("planned", "test").await.unwrap_err();
    let kept = engines.installs("planned").await.unwrap().outcomes;
    assert_eq!(kept.len(), 1);
    let outcome = &kept[0];
    assert!(!outcome.ok);
    assert_eq!(
        outcome.reason.as_deref(),
        Some("The installer stopped with an error (exit status 243).")
    );
    assert_eq!(outcome.exit_status, Some(243));
    assert_eq!(outcome.to_version, None);
    assert_eq!(
        outcome.output.last().map(String::as_str),
        Some("npm error last line")
    );
    let everything = format!("{outcome:?}");
    assert!(
        !everything.contains("ghp_abcdefghijklmnopqrstuvwxyz"),
        "{everything}"
    );
    // What the live channel and the audit log carry is hidden the same way.
    // The error itself reaches the error body, so it is hidden at the source.
    assert!(
        !error.to_string().contains("ghp_abcdefghijklmnop"),
        "{error}"
    );
    let audit = engines.store.list_audit(None, 50).unwrap();
    assert!(
        !format!("{audit:?}").contains("ghp_abcdefghijklmnop"),
        "{audit:?}"
    );
}

#[tokio::test]
async fn a_refused_update_is_not_an_attempt_and_is_not_kept() {
    let dir = TempDir::new();
    let engines = manager(&dir);
    assert!(engines.update("nobody", "test").await.is_err());
    assert!(
        engines
            .installs("nobody")
            .await
            .unwrap()
            .outcomes
            .is_empty()
    );
}

#[test]
fn a_progress_line_drops_colour_codes_and_control_characters() {
    assert_eq!(
        strip_escapes("\u{1b}[1;31merror\u{1b}[0m\u{7} done"),
        "error done"
    );
    assert_eq!(
        strip_escapes("\u{1b}]0;npm install\u{7}\u{1b}(Badded\u{1b}]8;;x\u{1b}\\ 1"),
        "added 1"
    );
}

/// An engine whose model list is slow to read, counts its reads and can change or fail.
pub(super) struct SlowDriver {
    pub(super) reads: Arc<std::sync::atomic::AtomicUsize>,
    pub(super) generation: Arc<std::sync::atomic::AtomicUsize>,
    pub(super) failing: Arc<std::sync::atomic::AtomicBool>,
    pub(super) gate: tokio::sync::watch::Sender<bool>,
}

#[async_trait::async_trait]
impl EngineDriver for SlowDriver {
    fn descriptor(&self) -> crate::agents::driver::EngineDescriptor {
        let mut descriptor = KeyedDriver {
            key: None,
            failing: false,
            empty: false,
        }
        .descriptor();
        descriptor.id = "slow".into();
        descriptor
    }

    async fn probe(&self) -> crate::agents::driver::EngineProbe {
        crate::agents::driver::EngineProbe::default()
    }

    async fn start_run(
        &self,
        _spec: crate::agents::driver::RunSpec,
        _events: tokio::sync::mpsc::Sender<crate::agents::driver::EngineEvent>,
    ) -> Result<crate::agents::driver::RunHandle> {
        Err(CoreError::Unsupported("no run".into()))
    }

    async fn models(&self) -> Result<Option<ModelCatalog>> {
        use std::sync::atomic::Ordering::SeqCst;
        self.reads.fetch_add(1, SeqCst);
        let _ = self.gate.subscribe().wait_for(|open| *open).await;
        if self.failing.load(SeqCst) {
            return Err(CoreError::EngineUnavailable("the engine is gone".into()));
        }
        let generation = self.generation.load(SeqCst);
        Ok(Some(ModelCatalog::engine(vec![
            orbyn_contracts::ModelInfo {
                id: "slow-model".into(),
                label: format!("Slow Model {generation}"),
                description: None,
                is_default: true,
                custom: false,
                options: Vec::new(),
                input_modalities: Vec::new(),
                context_window: None,
                supports_tools: None,
                upgrade: None,
            },
        ])))
    }

    async fn catalog_key(&self) -> Option<String> {
        Some(format!(
            "g{}",
            self.generation.load(std::sync::atomic::Ordering::SeqCst)
        ))
    }
}

pub(super) struct Slow {
    pub(super) engines: Arc<EngineManager>,
    pub(super) driver: Arc<SlowDriver>,
    pub(super) heard: Arc<Mutex<Vec<String>>>,
    _dir: TempDir,
}

impl Slow {
    pub(super) fn on(engines: Arc<EngineManager>, dir: TempDir) -> Self {
        let (gate, _) = tokio::sync::watch::channel(true);
        let driver = Arc::new(SlowDriver {
            reads: Arc::default(),
            generation: Arc::default(),
            failing: Arc::default(),
            gate,
        });
        engines.register(driver.clone());
        Self {
            engines,
            driver,
            heard: Arc::default(),
            _dir: dir,
        }
    }

    pub(super) fn reads(&self) -> usize {
        self.driver.reads.load(std::sync::atomic::Ordering::SeqCst)
    }
}

fn slow_manager() -> Slow {
    let dir = TempDir::new();
    let config = EngineConfig {
        cache_dir: Some(dir.path().join("model-cache")),
        ..EngineConfig::default()
    };
    let engines = Arc::new(EngineManager::new(
        Arc::new(Store::open(&dir.path().join("store.sqlite3"), "test").unwrap()),
        Arc::new(TerminalManager::default()),
        reqwest::Client::new(),
        config,
    ));
    let slow = Slow::on(engines, dir);
    let heard = slow.heard.clone();
    let notify: crate::util::swr::Notify = Arc::new(move |what: &str| {
        heard.lock().unwrap().push(what.to_owned());
    });
    slow.engines.set_notify(&notify);
    slow
}

#[tokio::test]
async fn models_answer_from_memory_and_concurrent_first_calls_share_one_read() {
    let slow = slow_manager();
    slow.driver.gate.send_replace(false);
    let (answers, _) = tokio::join!(
        futures_util::future::join_all((0..8).map(|_| slow.engines.models("slow", false))),
        async {
            crate::testing::poll_until(Duration::from_secs(5), || {
                (slow.reads() == 1).then_some(())
            })
            .await;
            slow.driver.gate.send_replace(true);
        }
    );
    for answer in answers {
        assert_eq!(answer.unwrap().models[0].label, "Slow Model 0");
    }
    assert_eq!(slow.reads(), 1);
    let started = std::time::Instant::now();
    for _ in 0..200 {
        slow.engines.models("slow", false).await.unwrap();
    }
    assert!(started.elapsed() < Duration::from_millis(300));
    assert_eq!(slow.reads(), 1);
}

#[tokio::test]
async fn a_stale_list_answers_at_once_and_the_change_is_announced() {
    use std::sync::atomic::Ordering::SeqCst;
    let slow = slow_manager();
    slow.engines.models("slow", false).await.unwrap();
    slow.driver.generation.store(1, SeqCst);
    slow.engines
        .model_reads
        .age_all(MODELS_FRESH + Duration::from_secs(1));
    // The engine's catalog key is compared once a minute; let that minute pass too.
    for cached in slow.engines.models.lock().await.values_mut() {
        cached.checked -= MODELS_KEY_CHECK + Duration::from_secs(1);
    }
    slow.driver.gate.send_replace(false);
    let started = std::time::Instant::now();
    let stale = slow.engines.models("slow", false).await.unwrap();
    assert_eq!(stale.models[0].label, "Slow Model 0");
    assert!(started.elapsed() < Duration::from_millis(50));
    slow.driver.gate.send_replace(true);
    crate::testing::poll_until(Duration::from_secs(2), || {
        (!slow.heard.lock().unwrap().is_empty()).then_some(())
    })
    .await
    .expect("model change should be announced");
    assert_eq!(*slow.heard.lock().unwrap(), ["models:slow"]);
    let fresh = slow.engines.models("slow", false).await.unwrap();
    assert_eq!(fresh.models[0].label, "Slow Model 1");
}

#[tokio::test]
async fn refresh_reads_again_and_a_failure_keeps_the_last_good_list() {
    use std::sync::atomic::Ordering::SeqCst;
    let slow = slow_manager();
    slow.engines.models("slow", false).await.unwrap();
    slow.engines.models("slow", true).await.unwrap();
    assert_eq!(slow.reads(), 2);
    slow.driver.failing.store(true, SeqCst);
    // A forced read reports the failure as before, with the last list kept under it.
    let failed = slow.engines.models("slow", true).await.unwrap();
    assert!(failed.error.is_some());
    // The failed answer was not kept: the list that answers is the last good one.
    let kept = slow.engines.models("slow", false).await.unwrap();
    assert!(kept.error.is_none(), "{kept:?}");
    assert_eq!(kept.models[0].label, "Slow Model 0");
}

#[tokio::test]
async fn a_changed_engine_set_drops_the_kept_lists() {
    let slow = slow_manager();
    slow.engines.models("slow", false).await.unwrap();
    slow.engines.instances_changed().await;
    slow.engines.models("slow", false).await.unwrap();
    assert_eq!(slow.reads(), 2);
}

#[tokio::test]
async fn an_unknown_engine_is_not_answered_from_a_kept_list() {
    let slow = slow_manager();
    slow.engines.models("slow", false).await.unwrap();
    assert!(matches!(
        slow.engines.models("gone", false).await,
        Err(CoreError::NotFound(_))
    ));
    // An engine set change (an add, a removal, an update) drops every kept list.
    slow.engines.invalidate().await;
    // The route's own kept list is gone: the answer now comes through the engine's
    // catalog check (its key is unchanged, so no process is started).
    assert_eq!(
        slow.engines
            .models("slow", false)
            .await
            .unwrap()
            .models
            .len(),
        1
    );
    assert_eq!(*slow.heard.lock().unwrap(), ["models"]);
}
