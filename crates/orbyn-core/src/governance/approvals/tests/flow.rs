use super::*;

#[tokio::test]
async fn a_withdrawn_request_expires_without_waiting_for_a_person() {
    let f = fixture();
    let gate = Arc::new(ApprovalGate::new(f.store.clone(), Duration::from_secs(30)));
    let cancel = tokio_util::sync::CancellationToken::new();
    let waiting = {
        let (gate, scope, cancel) = (gate.clone(), f.scope.clone(), cancel.clone());
        tokio::spawn(async move {
            gate.request_with_wait(&scope, ask(), Some(&cancel), |_| {})
                .await
        })
    };
    let approval = next_pending(&f.store, &f.scope.thread_id).await;
    cancel.cancel();
    assert!(!waiting.await.unwrap().is_allowed());
    assert_eq!(
        f.store.approval(&approval.id).unwrap().state,
        ApprovalState::Expired
    );
}

#[tokio::test]
async fn write_outside_the_checkout_is_denied_even_with_an_allow_rule() {
    let mut f = fixture();
    let dir = TempDir::new();
    std::fs::create_dir_all(dir.path().join("checkout")).unwrap();
    f.scope.write_scope = Some(WriteScope {
        checkout: dir.path().join("checkout"),
        engine_cwd: dir.path().to_path_buf(),
        excluded: Vec::new(),
        data_dir: None,
    });
    f.store
        .add_rule(
            &CreatePolicyRule {
                effect: PolicyEffect::Allow,
                kind: ActionKind::FileChange,
                pattern: "*".into(),
                engine: None,
                note: None,
            },
            "t",
        )
        .unwrap();
    let gate = ApprovalGate::new(f.store.clone(), Duration::from_secs(1));
    let write = |path: &str, paths: Vec<String>| ActionAsk {
        kind: ActionKind::FileChange,
        target: path.to_owned(),
        summary: "w".into(),
        detail: Value::Null,
        paths,
    };
    assert!(
        !gate
            .request(&f.scope, write("skills/x", Vec::new()))
            .await
            .is_allowed()
    );
    let mixed = vec!["checkout/ok".to_owned(), "skills/x".to_owned()];
    assert!(
        !gate
            .request(&f.scope, write("many", mixed))
            .await
            .is_allowed()
    );
    assert!(
        gate.request(&f.scope, write("checkout/ok", Vec::new()))
            .await
            .is_allowed()
    );
    let audit = f.store.list_audit(Some(&f.scope.thread_id), 5).unwrap();
    assert!(audit.iter().any(|row| row.source == "write_scope"));
}

#[tokio::test]
async fn deny_rule_needs_no_person_and_is_audited() {
    let f = fixture();
    rule(&f.store, PolicyEffect::Deny);
    let gate = ApprovalGate::new(f.store.clone(), Duration::from_secs(1));
    assert!(!gate.request(&f.scope, ask()).await.is_allowed());
    let audit = f.store.list_audit(Some(&f.scope.thread_id), 5).unwrap();
    assert_eq!(audit[0].action, "action.deny");
    assert_eq!(audit[0].decision, Some(PolicyEffect::Deny));
}

#[tokio::test]
async fn allow_rule_passes_without_a_person() {
    let f = fixture();
    rule(&f.store, PolicyEffect::Allow);
    let gate = ApprovalGate::new(f.store.clone(), Duration::from_secs(1));
    assert_eq!(gate.request(&f.scope, ask()).await, Verdict::Allow);
    assert!(
        f.store
            .pending_for_thread(&f.scope.thread_id)
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn person_decides_and_waiter_wakes() {
    let f = fixture();
    let gate = Arc::new(ApprovalGate::new(f.store.clone(), Duration::from_secs(5)));
    let waiting = {
        let (gate, scope) = (gate.clone(), f.scope.clone());
        tokio::spawn(async move { gate.request(&scope, ask()).await })
    };
    let approval = next_pending(&f.store, &f.scope.thread_id).await;
    gate.decide(&approval.id, true, false, "person").unwrap();
    assert_eq!(waiting.await.unwrap(), Verdict::Allow);
}

#[tokio::test]
async fn a_run_cannot_heap_up_approvals_past_the_cap() {
    let f = fixture();
    let gate = Arc::new(ApprovalGate::new(f.store.clone(), Duration::from_secs(30)));
    let mut waiting = Vec::new();
    for _ in 0..MAX_WAITING_APPROVALS {
        let (gate, scope) = (gate.clone(), f.scope.clone());
        waiting.push(tokio::spawn(
            async move { gate.request(&scope, ask()).await },
        ));
    }
    for _ in 0..500 {
        if f.store
            .pending_for_thread(&f.scope.thread_id)
            .unwrap()
            .len()
            == MAX_WAITING_APPROVALS
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    assert_eq!(
        f.store
            .pending_for_thread(&f.scope.thread_id)
            .unwrap()
            .len(),
        MAX_WAITING_APPROVALS,
        "the cap is reached"
    );
    let refused = gate.request(&f.scope, ask()).await;
    assert!(
        matches!(&refused, Verdict::Deny(why) if why.contains("Too many approvals")),
        "{refused:?}"
    );
    assert_eq!(
        f.store
            .pending_for_thread(&f.scope.thread_id)
            .unwrap()
            .len(),
        MAX_WAITING_APPROVALS,
        "the refused request writes no row"
    );
    for task in waiting {
        task.abort();
        let _ = task.await;
    }
}

#[tokio::test]
async fn timeout_denies_and_expires() {
    let f = fixture();
    let gate = ApprovalGate::new(f.store.clone(), Duration::from_millis(20));
    assert!(!gate.request(&f.scope, ask()).await.is_allowed());
    let expired = f
        .store
        .list_approvals(Some(ApprovalState::Expired))
        .unwrap();
    assert_eq!(expired.len(), 1);
}

#[tokio::test]
async fn dropped_request_expires_its_approval() {
    let f = fixture();
    let gate = Arc::new(ApprovalGate::new(f.store.clone(), Duration::from_secs(5)));
    let waiting = {
        let (gate, scope) = (gate.clone(), f.scope.clone());
        tokio::spawn(async move { gate.request(&scope, ask()).await })
    };
    let approval = next_pending(&f.store, &f.scope.thread_id).await;
    waiting.abort();
    let _ = waiting.await;
    assert_eq!(
        f.store.approval(&approval.id).unwrap().state,
        ApprovalState::Expired
    );
    assert_eq!(
        f.store.run(&f.scope.run_id).unwrap().state,
        RunState::Running
    );
}

#[tokio::test]
async fn finished_run_denies_immediately() {
    let f = fixture();
    f.store
        .finish_run(&f.scope.run_id, RunState::Completed, None)
        .unwrap();
    let gate = ApprovalGate::new(f.store.clone(), Duration::from_secs(5));
    assert!(!gate.request(&f.scope, ask()).await.is_allowed());
}

#[tokio::test]
async fn run_end_wakes_waiters_with_denial() {
    let f = fixture();
    let gate = Arc::new(ApprovalGate::new(f.store.clone(), Duration::from_secs(5)));
    let waiting = {
        let (gate, scope) = (gate.clone(), f.scope.clone());
        tokio::spawn(async move { gate.request(&scope, ask()).await })
    };
    next_pending(&f.store, &f.scope.thread_id).await;
    let (_, expired) = f
        .store
        .finish_run(&f.scope.run_id, RunState::Failed, Some("exit"))
        .unwrap();
    gate.settle(&expired);
    assert!(!waiting.await.unwrap().is_allowed());
}

#[test]
fn relative_paths_mean_what_the_engine_means_and_symlinks_cannot_escape() {
    let dir = crate::testing::TempDir::new();
    let library = dir.path().join("library");
    let checkout = dir.path().join("work/app");
    std::fs::create_dir_all(&library).unwrap();
    std::fs::create_dir_all(&checkout).unwrap();
    let claude = WriteScope {
        checkout: checkout.clone(),
        engine_cwd: library.clone(),
        excluded: Vec::new(),
        data_dir: None,
    };
    let codex = WriteScope {
        checkout: checkout.clone(),
        engine_cwd: checkout.clone(),
        excluded: Vec::new(),
        data_dir: None,
    };
    assert!(!claude.permits("a.txt"), "that is the library's a.txt");
    assert!(codex.permits("a.txt"));
    assert!(claude.permits(checkout.join("a.txt").to_str().unwrap()));
    assert!(!codex.permits("../other/a.txt"));
    assert!(!codex.permits(library.join("a.txt").to_str().unwrap()));
    assert_eq!(
        claude.absolute("a.txt"),
        library.join("a.txt").to_string_lossy()
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&library, checkout.join("escape")).unwrap();
        assert!(!codex.permits("escape/a.txt"));
        assert!(!claude.permits(checkout.join("escape/a.txt").to_str().unwrap()));
    }
}

/// What an approval asked by a script carries, and that it changes nothing about the decision.
async fn asked_and_allowed(f: &Fixture, via: Option<ApprovalVia>) -> Approval {
    let gate = Arc::new(ApprovalGate::new(f.store.clone(), Duration::from_secs(30)));
    let scope = f.scope.clone();
    let asking = gate.clone();
    let waiting = tokio::spawn(async move {
        match via {
            Some(via) => with_via(via, asking.request(&scope, ask())).await,
            None => asking.request(&scope, ask()).await,
        }
    });
    let id = loop {
        if let Some(found) = f
            .store
            .list_approvals(Some(ApprovalState::Pending))
            .unwrap()
            .pop()
        {
            break found.id;
        }
        tokio::task::yield_now().await;
    };
    let stored = f
        .store
        .list_approvals(Some(ApprovalState::Pending))
        .unwrap()
        .remove(0);
    gate.decide(&id, true, false, "test").unwrap();
    assert_eq!(waiting.await.unwrap(), Verdict::Allow);
    stored
}

#[tokio::test]
async fn an_approval_asked_by_a_script_names_the_run_and_call_and_others_do_not() {
    let f = fixture();
    let via = ApprovalVia {
        code_run: "run_1".into(),
        call: 3,
        script_sha256: "ab".repeat(32),
    };
    let from_script = asked_and_allowed(&f, Some(via.clone())).await;
    assert_eq!(from_script.via, Some(via.clone()));
    let direct = asked_and_allowed(&f, None).await;
    assert_eq!(direct.via, None);
    let stored = f.store.approval(&from_script.id).unwrap();
    assert_eq!(stored.via, Some(via), "it survives a reload");
}

#[tokio::test]
async fn a_rule_and_a_decision_never_read_via() {
    let f = fixture();
    rule(&f.store, PolicyEffect::Deny);
    let gate = ApprovalGate::new(f.store.clone(), Duration::from_secs(30));
    let via = ApprovalVia {
        code_run: "run_1".into(),
        call: 1,
        script_sha256: "00".repeat(32),
    };
    let verdict = with_via(via, gate.request(&f.scope, ask())).await;
    assert!(
        matches!(verdict, Verdict::Deny(_)),
        "a deny rule still denies"
    );
    assert!(
        f.store
            .list_approvals(Some(ApprovalState::Pending))
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn request_with_wait_only_notifies_when_a_human_approval_is_held() {
    let mut f = fixture();
    let gate = Arc::new(ApprovalGate::new(f.store.clone(), Duration::from_secs(5)));
    let transitions = Arc::new(Mutex::new(Vec::<bool>::new()));

    // FullAccess auto-approve must never pulse waiting.
    f.scope.mode = PermissionMode::FullAccess;
    let seen = transitions.clone();
    let verdict = gate
        .request_with_wait(&f.scope, ask(), None, move |w| seen.lock().unwrap().push(w))
        .await;
    assert_eq!(verdict, Verdict::Allow);
    assert!(transitions.lock().unwrap().is_empty());

    // Policy deny must never pulse waiting.
    f.scope.mode = PermissionMode::Supervised;
    rule(&f.store, PolicyEffect::Deny);
    let seen = transitions.clone();
    let verdict = gate
        .request_with_wait(&f.scope, ask(), None, move |w| seen.lock().unwrap().push(w))
        .await;
    assert!(matches!(verdict, Verdict::Deny(_)));
    assert!(transitions.lock().unwrap().is_empty());

    // A genuinely held human approval pulses true on queue and false immediately on decide.
    let f2 = fixture();
    let gate2 = Arc::new(ApprovalGate::new(f2.store.clone(), Duration::from_secs(5)));
    let transitions2 = Arc::new(Mutex::new(Vec::<bool>::new()));
    let seen2 = transitions2.clone();
    let gate_task = gate2.clone();
    let scope_task = f2.scope.clone();
    let waiting = tokio::spawn(async move {
        gate_task
            .request_with_wait(&scope_task, ask(), None, move |w| {
                seen2.lock().unwrap().push(w)
            })
            .await
    });
    let approval = next_pending(&f2.store, &f2.scope.thread_id).await;
    assert_eq!(*transitions2.lock().unwrap(), vec![true]);
    gate2.decide(&approval.id, true, false, "person").unwrap();
    assert_eq!(waiting.await.unwrap(), Verdict::Allow);
    assert_eq!(*transitions2.lock().unwrap(), vec![true, false]);
}
