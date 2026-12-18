use super::*;

#[test]
fn plain_text_aliases_are_restorable_and_rich_or_private_formats_are_refused() {
    let aliases = vec![
        "public.utf8-plain-text".to_string(),
        "NSStringPboardType".to_string(),
    ];
    assert!(restore_formats_are_safe(&aliases, 1, true));
    assert!(restore_formats_are_safe(
        &["public.utf8-plain-text".to_string()],
        1,
        true
    ));
    assert!(!restore_formats_are_safe(&aliases, 2, true));
    assert!(!restore_formats_are_safe(
        &[
            "public.utf8-plain-text".to_string(),
            "public.html".to_string(),
        ],
        1,
        true
    ));
    assert!(!restore_formats_are_safe(
        &[
            "public.utf8-plain-text".to_string(),
            "org.chromium.source-url".to_string(),
        ],
        1,
        true
    ));
    assert!(!restore_formats_are_safe(&[], 0, true));
    assert!(restore_formats_are_safe(&[], 0, false));
    assert!(!restore_formats_are_safe(
        &["public.html".to_string()],
        1,
        false
    ));
}

#[test]
fn unique_plain_text_pasteboard_reports_restorable_formats() {
    autoreleasepool(|_| {
        let pasteboard = NSPasteboard::pasteboardWithUniqueName();
        pasteboard.clearContents();
        // SAFETY: `NSPasteboardTypeString` is a static Cocoa constant string.
        let string_type = unsafe { NSPasteboardTypeString };
        assert!(pasteboard.setString_forType(&NSString::from_str("hello"), string_type));
        let previous = pasteboard.stringForType(string_type).map(|s| s.to_string());
        let formats = pasteboard_type_names(&pasteboard);
        let items = pasteboard_item_count(&pasteboard);
        assert_eq!(previous.as_deref(), Some("hello"));
        assert!(
            restore_formats_are_safe(&formats, items, previous.is_some()),
            "plain text clipboard must be restorable; formats={formats:?}, items={items}"
        );
        pasteboard.clearContents();
    });
}

#[test]
fn restore_refusal_tells_callers_how_to_overwrite() {
    assert!(PASTE_RESTORE_REFUSED_MESSAGE.contains("restore_clipboard=false"));
}
