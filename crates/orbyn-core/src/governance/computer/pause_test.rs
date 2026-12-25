use super::*;
use tokio::sync::Notify;

struct BlockingBackend {
    started: Notify,
    release: Notify,
    performed: AtomicUsize,
}

#[async_trait]
impl ComputerBackend for BlockingBackend {
    async fn resolve(&self, action: &ComputerAction) -> Result<ResolvedAction> {
        Ok(ResolvedAction {
            kind: match action.action.as_str() {
                "desktop.list-apps" => ActionKind::Computer,
                _ => ActionKind::Browser,
            },
            target: action.target.clone(),
            summary: "blocking".into(),
            command: ComputerCommand::BrowserText,
        })
    }

    async fn perform(&self, _: &ResolvedAction) -> Result<Value> {
        self.performed.fetch_add(1, Ordering::SeqCst);
        self.started.notify_one();
        self.release.notified().await;
        Ok(json!("done"))
    }

    fn status(&self) -> ComputerStatus {
        unreachable!("not used")
    }
}

fn list_apps() -> ComputerAction {
    ComputerAction {
        action: "desktop.list-apps".into(),
        target: String::new(),
        args: Value::Null,
    }
}

#[tokio::test]
async fn disabling_control_while_approval_is_pending_prevents_dispatch() {
    let f = fixture();
    f.store
        .save_computer_use_config(&ComputerUseConfig {
            enabled: true,
            mode: ComputerMode::Controlled,
            ..Default::default()
        })
        .unwrap();
    f.store
        .add_rule(
            &CreatePolicyRule {
                effect: PolicyEffect::Ask,
                kind: ActionKind::Computer,
                pattern: "*".into(),
                engine: None,
                note: None,
            },
            "person",
        )
        .unwrap();
    let (gw, scope) = (f.gateway, f.scope.clone());
    let acting = tokio::spawn(async move {
        gw.act(
            Caller::Run(&scope),
            ComputerAction {
                action: "desktop.list-apps".into(),
                target: String::new(),
                args: Value::Null,
            },
        )
        .await
    });
    let approval = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Some(found) = f
                .store
                .pending_for_thread(&f.scope.thread_id)
                .unwrap()
                .pop()
            {
                break found;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    f.store
        .save_computer_use_config(&ComputerUseConfig::default())
        .unwrap();
    f.gate.decide(&approval.id, true, false, "person").unwrap();
    assert!(matches!(
        acting.await.unwrap(),
        Err(CoreError::PolicyDenied(_))
    ));
    assert_eq!(f.backend.performed.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn pause_barrier_waits_for_in_flight_dispatch_and_blocks_new_actions() {
    let base = crate::governance::computer::test_support::fixture_parts("/r", "r", "t");
    let backend = Arc::new(BlockingBackend {
        started: Notify::new(),
        release: Notify::new(),
        performed: 0.into(),
    });
    let gateway = Arc::new(ComputerGateway::new(
        base.store.clone(),
        base.gate.clone(),
        backend.clone(),
    ));
    base.store
        .save_computer_use_config(&ComputerUseConfig {
            enabled: true,
            mode: ComputerMode::Controlled,
            ..Default::default()
        })
        .unwrap();

    let (gw, scope) = (gateway.clone(), base.scope.clone());
    let first = tokio::spawn(async move { gw.act(Caller::Run(&scope), list_apps()).await });
    // Wait until the action has passed its final gate and is dispatching via the backend.
    tokio::time::timeout(Duration::from_secs(3), backend.started.notified())
        .await
        .unwrap();

    // Pause writes disabled config first, then waits for actions already past the gate.
    base.store
        .save_computer_use_config(&ComputerUseConfig::default())
        .unwrap();
    let waiting = gateway.wait_for_idle();
    tokio::pin!(waiting);
    assert!(
        tokio::time::timeout(Duration::from_millis(50), &mut waiting)
            .await
            .is_err(),
        "pause barrier must not finish while an action is still dispatching"
    );

    // A new action after disable is refused at the gate and never reaches perform.
    let late = gateway.act(Caller::Run(&base.scope), list_apps()).await;
    assert!(
        matches!(late, Err(CoreError::PolicyDenied(_))),
        "late action must be denied: {late:?}"
    );
    assert_eq!(backend.performed.load(Ordering::SeqCst), 1);

    // The barrier completes only after the in-flight action finishes.
    backend.release.notify_one();
    let first_result = tokio::time::timeout(Duration::from_secs(3), first)
        .await
        .expect("first action timed out")
        .expect("first action task panicked");
    assert!(
        first_result.is_ok(),
        "first action failed: {first_result:?}"
    );
    tokio::time::timeout(Duration::from_secs(3), &mut waiting)
        .await
        .expect("pause barrier did not finish after dispatch");
    assert_eq!(backend.performed.load(Ordering::SeqCst), 1);
}
