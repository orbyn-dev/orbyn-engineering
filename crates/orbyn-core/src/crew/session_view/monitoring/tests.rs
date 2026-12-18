//! Bounds, escaping, redaction and identity rules for Chief monitoring notice delivery.

use super::*;

fn entry(index: usize, reason: &str) -> DeliveredEntry {
    DeliveredEntry {
        key: format!("k{index}"),
        code: "stuck_quiet".into(),
        title: format!("Quiet worker · Builder {index}"),
        reason: reason.into(),
        tone: "warning".into(),
        task_id: Some("T1".into()),
        attempt_id: None,
        bot_id: Some("builder".into()),
        worker_thread_id: None,
        task_label: None,
        bot_label: None,
        observed_at: "2026-12-17T04:40:00Z".into(),
    }
}

#[test]
fn block_is_bounded_escaped_and_carries_kind_label_reason_and_time() {
    let candidates: Vec<DeliveredEntry> = (0..12)
        .map(|index| entry(index, "No progress for 6 min; <tag> & \"quote\""))
        .collect();
    let refs: Vec<&DeliveredEntry> = candidates.iter().collect();
    let (block, delivered) = render_monitoring_block(&refs, "2026-12-17T04:40:00Z");
    let block = block.expect("a block");
    assert_eq!(delivered.len(), MAX_DELIVERED_NOTICES);
    assert!(
        block.chars().count() <= MAX_BLOCK_CHARS + 64,
        "{}",
        block.chars().count()
    );
    assert!(block.starts_with(
        "<crew_monitoring_notices trust=\"data\" count=\"8\" at=\"2026-12-17T04:40:00Z\">"
    ));
    assert!(block.contains("- [stuck_quiet] Quiet worker · Builder 0 | No progress for 6 min; &lt;tag&gt; &amp; &quot;quote&quot; | 04:40 UTC"));
    assert!(!block.contains("<tag>"));
    assert!(block.ends_with("</crew_monitoring_notices>"));
}

#[test]
fn secret_reason_is_redacted_or_withheld_and_long_values_are_clipped() {
    let secret = format!("token ghp_{} failed", "q".repeat(36));
    let item = entry(0, &secret);
    let (block, delivered) = render_monitoring_block(&[&item], "2026-12-17T04:40:00Z");
    let block = block.expect("a block");
    assert!(!block.contains("ghp_"));
    assert!(!delivered[0].reason.contains("ghp_"));
    let long = "word ".repeat(200);
    let (_, delivered) = render_monitoring_block(&[&entry(0, &long)], "2026-12-17T04:40:00Z");
    assert!(delivered[0].reason.chars().count() <= MAX_REASON_CHARS);
}

#[test]
fn quiet_minutes_and_repeat_escalation_do_not_change_identity_but_stall_does() {
    let mut quiet = SessionNotice {
        code: "stuck_quiet".into(),
        tone: "warning".into(),
        reason: "No meaningful result, changed artifact or check progress for 6 min.".into(),
        task_id: Some("T1".into()),
        attempt_id: Some("task-1".into()),
        bot_id: Some("builder".into()),
        worker_thread_id: Some("w1".into()),
        checkpoint: None,
    };
    let first = notice_key(&quiet);
    quiet.reason = "No meaningful result, changed artifact or check progress for 7 min.".into();
    assert_eq!(first, notice_key(&quiet));
    quiet.code = "possible_stall".into();
    assert_ne!(first, notice_key(&quiet));
    let mut repeat = quiet.clone();
    repeat.code = "repeat_calls".into();
    repeat.reason = "Repeated identical Read calls (3) are activity without progress.".into();
    let at_three = notice_key(&repeat);
    repeat.reason = "Repeated identical Read calls (5) are still making no progress; use the previous result or different arguments.".into();
    // E1: 3/5/8 escalation updates the same active notice in place, so it keeps one delivery key.
    assert_eq!(at_three, notice_key(&repeat));
    repeat.reason = "Loop warning: Read was called 8 times in a row with identical arguments and is not making progress; stop repeating it and use a different approach.".into();
    assert_eq!(at_three, notice_key(&repeat));
    // A different episode (another task/attempt) has its own key.
    repeat.attempt_id = Some("task-2".into());
    assert_ne!(at_three, notice_key(&repeat));
}
