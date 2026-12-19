use std::path::PathBuf;

use super::*;

fn read_events(
    path: &std::path::Path,
    outcome_first: bool,
    outcome: Option<&str>,
    content: &str,
) -> Vec<AgUiEvent> {
    let args = json!({ "file_path": path.to_string_lossy() }).to_string();
    let mut events = vec![
        AgUiEvent::ToolCallStart {
            tool_call_id: "read-skill".into(),
            tool_call_name: "Read".into(),
        },
        AgUiEvent::ToolCallArgs {
            tool_call_id: "read-skill".into(),
            delta: args,
        },
        AgUiEvent::ToolCallEnd {
            tool_call_id: "read-skill".into(),
        },
    ];
    let result = AgUiEvent::ToolCallResult {
        message_id: "skill-result".into(),
        tool_call_id: "read-skill".into(),
        content: content.to_owned(),
        role: Some("tool".into()),
    };
    let outcome = outcome.map(|outcome| AgUiEvent::Custom {
        name: "tool.outcome".into(),
        value: json!({ "toolCallId": "read-skill", "outcome": outcome }),
    });
    if outcome_first {
        events.extend(outcome);
        events.push(result);
    } else {
        events.push(result);
        events.extend(outcome);
    }
    events
}

async fn run_native_read(
    outcome_first: bool,
    outcome: Option<&'static str>,
    content: &str,
    body: &str,
) -> Vec<orbyn_contracts::CrewRunSkillLedgerEntry> {
    use orbyn_contracts::SkillDelivery;
    use std::sync::Mutex;

    let path_slot: Arc<Mutex<PathBuf>> = Arc::default();
    let slot = path_slot.clone();
    let content = content.to_owned();
    let script: Script = Arc::new(move |_, events, _| {
        let path = slot.lock().unwrap().clone();
        let content = content.clone();
        tokio::spawn(async move {
            for event in read_events(&path, outcome_first, outcome, &content) {
                let _ = events.send(event.into()).await;
            }
            let _ = events.send(text("done")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let mut caps = capabilities();
    caps.skill_delivery = vec![SkillDelivery::NativeSkillRoot];
    let f = fixture_bound(script, caps).await;
    let thread = f.core.store.thread(&f.thread).unwrap();
    let project = f.core.store.project(&thread.project_id).unwrap();
    let skill_dir = PathBuf::from(&project.path).join(".claude/skills/how");
    std::fs::create_dir_all(&skill_dir).unwrap();
    let skill_file = skill_dir.join("SKILL.md");
    std::fs::write(&skill_file, body).unwrap();
    *path_slot.lock().unwrap() = skill_file;
    let run = f.core.runs.admit(&f.thread, "read the skill", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    f.core.run_skill_reads(&run.id).unwrap()
}

#[tokio::test]
async fn native_read_tool_event_records_verified_fs_skill_read() {
    use orbyn_contracts::{SkillReadState, SkillSatisfiedState};

    let body = "---\nname: how\ndescription: \"Trace\"\n---\n# how\n";
    for outcome_first in [false, true] {
        let reads = run_native_read(outcome_first, Some("success"), "# how", body).await;
        assert_eq!(reads.len(), 1, "{outcome_first}");
        assert_eq!(reads[0].skill_name, "how");
        assert_eq!(reads[0].observed_read_state, SkillReadState::VerifiedFs);
        assert_eq!(reads[0].satisfied_state, SkillSatisfiedState::Unknown);
        assert_eq!(
            reads[0].skill_revision,
            crate::util::sha256_hex(body.as_bytes())
        );
    }
}

#[tokio::test]
async fn failed_or_denied_native_read_tool_events_never_record_verified_fs() {
    for (label, outcome_first, outcome, content) in [
        (
            "claude result then failure",
            false,
            Some("failure"),
            "<tool_use_error>Permission denied</tool_use_error>",
        ),
        (
            "host failure before result",
            true,
            Some("failure"),
            "Permission denied",
        ),
        (
            "denied without outcome",
            false,
            None,
            "<tool_use_error>Read denied by person</tool_use_error>",
        ),
    ] {
        let reads = run_native_read(
            outcome_first,
            outcome,
            content,
            "---\nname: how\n---\n# how\n",
        )
        .await;
        assert!(reads.is_empty(), "{label}");
    }
}
