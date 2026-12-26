use super::{WindowChoice, WindowIdentity, window_choice};

fn identity(number: Option<i64>, title: &str) -> WindowIdentity {
    WindowIdentity {
        number,
        title: title.to_owned(),
    }
}

#[test]
fn a_window_number_overrides_title_order_and_focus() {
    let captured = identity(Some(42), "Notes");
    let wrong = identity(Some(43), "Notes");
    let selected = identity(Some(42), "Renamed");
    let windows = [wrong.clone(), selected.clone()];
    assert_eq!(
        window_choice(&windows, &captured, &wrong),
        WindowChoice::Exact(1)
    );
    assert_eq!(
        window_choice(&windows[..1], &captured, &selected),
        WindowChoice::Focused
    );
    assert_eq!(
        window_choice(&windows[..1], &captured, &wrong),
        WindowChoice::Skip
    );
    assert_eq!(
        window_choice(&[], &identity(Some(42), ""), &selected),
        WindowChoice::Focused
    );
}

#[test]
fn ambiguous_titles_never_collect_another_windows_text() {
    let captured = identity(Some(42), "Notes");
    let unnumbered = identity(None, "Notes");
    let other = identity(Some(43), "Notes");
    for windows in [
        vec![unnumbered.clone(), unnumbered.clone()],
        vec![other.clone(), unnumbered.clone()],
        vec![unnumbered.clone(), other.clone()],
        vec![unnumbered.clone(), identity(None, "")],
        vec![other.clone()],
        vec![],
    ] {
        assert_eq!(
            window_choice(&windows, &captured, &unnumbered),
            WindowChoice::Skip
        );
    }
    assert_eq!(
        window_choice(&[unnumbered], &captured, &other),
        WindowChoice::Skip
    );
}

#[test]
fn only_a_unique_nonempty_exact_title_can_replace_an_unavailable_number() {
    let captured = identity(Some(42), "Mail");
    let windows = [identity(None, "Notes"), identity(None, "Mail")];
    let missing = WindowIdentity::default();
    assert_eq!(
        window_choice(&windows, &captured, &missing),
        WindowChoice::Exact(1)
    );
    for title in ["", "mail", "Mail ", "Mai"] {
        assert_eq!(
            window_choice(&windows, &identity(Some(42), title), &missing),
            WindowChoice::Skip
        );
    }
}
