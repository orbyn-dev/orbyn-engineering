//! Side chats inherit only visible conversation history.

use super::{RunState, append_custom, fixture};

#[test]
fn side_snapshot_filters_history_before_clipping_long_internal_prompts() {
    let f = fixture();
    let turn = |prompt: &str, state| {
        let run = f
            .store
            .admit_run(crate::Admission {
                thread_id: &f.thread,
                prompt,
                actor: "tester",
            })
            .unwrap();
        f.store.mark_starting(&run.id).unwrap();
        f.store.mark_running(&run.id).unwrap();
        f.store.finish_run(&run.id, state, None).unwrap();
    };
    turn("before clear", RunState::Completed);
    append_custom(&f.store, &f.thread, "thread.cleared", serde_json::json!({}));
    turn("visible", RunState::Completed);
    turn("cancelled turn", RunState::Cancelled);
    turn(
        &format!(
            "\u{2003}<crew-chief-nudge>{}</crew-chief-nudge>",
            "private".repeat(3000)
        ),
        RunState::Completed,
    );
    let parent = f.store.thread(&f.thread).unwrap();
    let side = f.store.create_side_chat(&parent, "Side chat").unwrap();
    assert_eq!(
        f.store.pending_handoff(&side.id).unwrap().as_deref(),
        Some("user: visible")
    );
}
