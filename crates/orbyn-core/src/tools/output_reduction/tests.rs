use super::*;

fn failed_build() -> String {
    let mut text = String::from("Compiling orbyn-core v0.1.0\n");
    for i in 0..500 {
        text.push_str(&format!(
            "   Compiling module-{i:04} v0.1.0 (filler line {i})\n"
        ));
        if i == 250 {
            text.push_str("error[E0425]: cannot find value 	x	 in this scope\n");
            text.push_str("error: aborting due to 1 previous error\n");
        }
    }
    text.push_str("test result: FAILED. 3 passed; 1 failed; 0 ignored\n");
    text.push_str("exit status 1\n");
    text
}

#[test]
fn a_short_output_is_unchanged_and_not_marked() {
    let reduced = reduce("a short result\n", 1024, None);
    assert_eq!(reduced.text, "a short result\n");
    assert!(!reduced.truncated);
    assert_eq!(reduced.original_bytes, 15);
    assert_eq!(reduced.delivered_bytes, 15);
    assert_eq!(reduced.error_markers_kept, 0);
    assert!(reduced.original_retained);
}

#[test]
fn a_long_failed_build_keeps_beginning_end_error_markers_and_exit_status() {
    let text = failed_build();
    let max = 4000;
    assert!(text.len() > max);
    let reduced = reduce(&text, max, None);
    assert!(reduced.truncated);
    assert_eq!(reduced.original_bytes, text.len());
    assert_eq!(reduced.delivered_bytes, reduced.text.len());
    assert!(reduced.text.len() <= max, "{} > {max}", reduced.text.len());
    assert!(
        reduced.text.starts_with(REDUCED_PREFIX),
        "{}",
        &reduced.text[..80.min(reduced.text.len())]
    );
    assert!(
        reduced
            .text
            .contains(&format!("original {} bytes", text.len()))
    );
    assert!(reduced.text.contains(&reduced.original_digest));
    assert!(reduced.text.contains("original unavailable (not retained)"));
    assert!(!reduced.original_retained);
    // Beginning, end, error markers and exit status are all preserved.
    assert!(reduced.text.contains("Compiling orbyn-core v0.1.0"));
    assert!(reduced.text.contains("exit status 1"));
    assert!(reduced.text.contains("error[E0425]"), "{}", reduced.text);
    assert!(
        reduced
            .text
            .contains("error: aborting due to 1 previous error")
    );
    assert!(reduced.text.contains("test result: FAILED"));
    assert!(reduced.text.ends_with("same reduction]\n"));
    assert!(
        reduced.error_markers_kept >= 2,
        "{}",
        reduced.error_markers_kept
    );
    // A filler line from the omitted middle is not kept.
    assert!(!reduced.text.contains("filler line 100"));
    assert!(!reduced.text.contains("filler line 400"));
    // Replay is identical.
    assert_eq!(reduce(&text, max, None), reduced);
}

#[test]
fn an_authorized_original_link_is_kept_and_an_unsafe_link_is_not() {
    let text = failed_build();
    let linked = reduce(&text, 4000, Some("orbyn://runs/run-1/tool-output/3"));
    assert!(linked.original_retained);
    assert!(
        linked
            .text
            .contains("original retained at orbyn://runs/run-1/tool-output/3")
    );
    assert!(!linked.text.contains("original unavailable"));
    for unsafe_link in ["orbyn://x\nforged", "bad link", "orbyn://x\"quote", ""] {
        let reduced = reduce(&text, 4000, Some(unsafe_link));
        assert!(!reduced.original_retained, "{unsafe_link:?}");
        assert!(reduced.text.contains("original unavailable (not retained)"));
        assert!(!reduced.text.contains("forged"));
    }
}

#[test]
fn reduction_stays_on_character_boundaries_for_multibyte_output() {
    let mut text = String::from("開始\n");
    text.push_str(&"é".repeat(20_000));
    text.push_str("\nerror: 失敗しました\n終了\n");
    let max = 2000;
    let reduced = reduce(&text, max, None);
    assert!(reduced.text.len() <= max);
    assert!(!reduced.text.contains('\u{FFFD}'));
    assert!(reduced.text.contains("開始"));
    assert!(reduced.text.contains("error: 失敗しました"));
    assert!(reduced.text.contains("終了"));
    assert_eq!(reduce(&text, max, None), reduced);
}

#[test]
fn a_very_small_budget_still_returns_a_marked_bounded_cut() {
    let text = failed_build();
    let reduced = reduce(&text, 200, None);
    assert!(reduced.text.len() <= 200, "{}", reduced.text.len());
    assert!(reduced.text.starts_with(REDUCED_PREFIX));
    assert!(reduced.text.contains(&reduced.original_digest));
    assert!(reduced.truncated);
    assert_eq!(reduce(&text, 200, None), reduced);
}

#[test]
fn an_output_without_error_markers_still_keeps_both_ends() {
    let mut text = String::from("first line of output\n");
    for i in 0..1000 {
        text.push_str(&format!("progress {i:04}\n"));
    }
    text.push_str("last line of output\n");
    let reduced = reduce(&text, 2000, None);
    assert!(reduced.text.len() <= 2000);
    assert!(reduced.text.contains("first line of output"));
    assert!(reduced.text.contains("last line of output"));
    assert_eq!(reduced.error_markers_kept, 0);
    assert!(!reduced.text.contains("progress 0500"));
    assert_eq!(reduce(&text, 2000, None), reduced);
}
