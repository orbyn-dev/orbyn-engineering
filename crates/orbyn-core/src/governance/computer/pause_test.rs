use super::*;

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
