use super::super::shape::{EventShaper, FLUSH_AFTER, FLUSH_DELTAS};
use super::super::tests::{Script, fixture, until_event, until_terminal};
use super::super::*;
use AgUiEvent::*;

fn txt(id: &str, d: &str) -> AgUiEvent {
    let (message_id, delta) = (id.into(), d.into());
    TextMessageContent { message_id, delta }
}
fn tc() -> AgUiEvent {
    ToolCallStart {
        tool_call_id: "t1".into(),
        tool_call_name: "read".into(),
    }
}
fn msg_text(f: &super::super::tests::Fixture, id: &str) -> String {
    let ms = f.core.store.thread_messages(&f.thread, 20).unwrap();
    ms.into_iter().find(|m| m.message_id == id).unwrap().text
}

#[tokio::test(start_paused = true)]
async fn shaper_coalesces_cap_boundaries_and_idle_timer() {
    assert!((50..=75).contains(&FLUSH_AFTER.as_millis()));
    let mut s = EventShaper::default();
    for i in 0..(FLUSH_DELTAS - 1) {
        assert!(s.push(txt("m1", &format!("{i},"))).is_empty());
    }
    assert!(s.due().is_some() && s.push(txt("m1", "last")).len() == 1 && s.due().is_none());
    assert!(s.push(txt("m1", "a")).is_empty() && s.push(txt("m1", "b")).is_empty());
    assert!(s.push(tc()) == vec![txt("m1", "ab"), tc()] && s.due().is_none());
    assert!(s.push(txt("m1", "x")).is_empty());
    assert_eq!(s.push(txt("m2", "y")), vec![txt("m1", "x")]);
    let end = TextMessageEnd {
        message_id: "m2".into(),
    };
    assert_eq!(s.push(end.clone()), vec![txt("m2", "y"), end]);
    assert!(s.push(txt("m1", "hello ")).is_empty() && s.push(txt("m1", "world")).is_empty());
    let due = s.due().expect("timer scheduled");
    tokio::time::advance(FLUSH_AFTER - Duration::from_millis(1)).await;
    let early =
        tokio::time::timeout(Duration::ZERO, super::super::sleep_until_due(Some(due))).await;
    assert!(early.is_err());
    tokio::time::advance(Duration::from_millis(2)).await;
    super::super::sleep_until_due(Some(due)).await;
    assert!(s.flush() == vec![txt("m1", "hello world")] && s.due().is_none());
}

#[tokio::test]
async fn pump_coalesces_deltas_and_flushes_on_boundaries_and_cancel() {
    let start = |id: &str| TextMessageStart {
        message_id: id.into(),
        role: "assistant".into(),
    };
    let script: Script = Arc::new(move |_, tx, _| {
        tokio::spawn(async move {
            let mut evs: Vec<EngineEvent> = vec![start("m1").into()];
            evs.extend((0..12).map(|i| txt("m1", &format!("w{i} ")).into()));
            evs.extend([tc().into(), start("m2").into()]);
            evs.extend((0..5).map(|i| txt("m2", &format!("z{i} ")).into()));
            evs.push(EngineEvent::Finished(EngineOutcome::Completed));
            for ev in evs {
                let _ = tx.send(ev).await;
            }
        })
    });
    let f = fixture(script).await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    let evs = f.core.store.events_after(&f.thread, 0, 200).unwrap();
    let ts = evs
        .iter()
        .find(|e| matches!(e.event, ToolCallStart { .. }))
        .unwrap()
        .seq;
    let seqs: Vec<_> = evs
        .iter()
        .filter(|e| matches!(&e.event, TextMessageContent { message_id, .. } if message_id == "m1"))
        .map(|e| e.seq)
        .collect();
    assert!((1..12).contains(&seqs.len()) && seqs.iter().all(|&q| q < ts));
    assert_eq!(msg_text(&f, "m1"), "w0 w1 w2 w3 w4 w5 w6 w7 w8 w9 w10 w11 ");
    assert_eq!(msg_text(&f, "m2"), "z0 z1 z2 z3 z4 ");

    let cs: Script = Arc::new(move |_, tx, cancel| {
        tokio::spawn(async move {
            let _ = tx.send(start("mc").into()).await;
            for i in 0..4 {
                let _ = tx.send(txt("mc", &format!("p{i}-")).into()).await;
            }
            let u = serde_json::from_str(r#"{"totalTokens":1,"raw":{}}"#).unwrap();
            let _ = tx.send(EngineEvent::Usage(u)).await;
            cancel.cancelled().await;
        })
    });
    let fc = fixture(cs).await;
    let rc = fc.core.runs.admit(&fc.thread, "go", "t").unwrap();
    let is_usage = |e: &AgUiEvent| matches!(e, Custom { name, .. } if name == "usage");
    until_event(&fc.core, &fc.thread, is_usage).await;
    fc.core.runs.cancel(&rc.id).unwrap();
    assert_eq!(until_terminal(&fc.core, &rc.id).await, RunState::Cancelled);
    assert_eq!(msg_text(&fc, "mc"), "p0-p1-p2-p3-");
}
