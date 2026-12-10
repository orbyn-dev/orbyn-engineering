//! Show elements: the Android screen read, its caps and redaction, and the iOS refusal. Every
//! command is the shared fake Node program, so no real adb runs.

use serde_json::Value;

use super::test_support::Fake;
use super::*;

const ANDROID: &str = "android:Pixel_8";
const IOS: &str = "ios:UDID-1";

fn dump(nodes: &str) -> String {
    format!(
        "<?xml version='1.0' encoding='UTF-8' standalone='yes' ?><hierarchy rotation=\"0\">{nodes}</hierarchy>\nUI hierchary dumped to: /dev/tty"
    )
}

fn node(text: &str, desc: &str, class: &str, bounds: &str, password: bool) -> String {
    format!(
        "<node index=\"0\" text=\"{text}\" resource-id=\"\" class=\"{class}\" package=\"p\" content-desc=\"{desc}\" clickable=\"true\" password=\"{password}\" bounds=\"{bounds}\" />"
    )
}

fn call_args(call: &Value) -> Vec<String> {
    call["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|arg| arg.as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn android_elements_are_the_labelled_nodes_with_role_and_bounds() {
    let fake = Fake::new();
    let answer = fake.devices().elements(ANDROID).await.unwrap();
    // The unlabelled FrameLayout is a container, not an element.
    assert_eq!(answer.elements.len(), 2, "{:#?}", answer.elements);
    assert!(!answer.truncated);
    assert_eq!(answer.elements[0].label, "Sign in");
    assert_eq!(answer.elements[0].role, "Button");
    assert_eq!(
        (
            answer.elements[0].bounds.left,
            answer.elements[0].bounds.top,
            answer.elements[0].bounds.right,
            answer.elements[0].bounds.bottom
        ),
        (100, 200, 500, 320)
    );
    // The accessibility description wins over text.
    assert_eq!(answer.elements[1].label, "Open menu");
    assert_eq!(answer.elements[1].role, "ImageButton");
    let argv: Vec<Vec<String>> = fake
        .calls()
        .iter()
        .map(call_args)
        .filter(|args| args.iter().any(|arg| arg == "uiautomator"))
        .collect();
    assert_eq!(
        argv,
        vec![vec![
            "-s".to_owned(),
            "emulator-5554".to_owned(),
            "exec-out".to_owned(),
            "uiautomator".to_owned(),
            "dump".to_owned(),
            "/dev/tty".to_owned(),
        ]]
    );
}

#[tokio::test]
async fn entities_are_decoded_and_a_node_with_bad_bounds_is_skipped() {
    let fake = Fake::new();
    fake.set(
        "uiautomator_dump",
        dump(&format!(
            "{}{}{}",
            node(
                "Tom &amp; Jerry &lt;3 &quot;q&quot; &#10;next",
                "",
                "android.widget.TextView",
                "[0,0][10,10]",
                false
            ),
            node("Broken", "", "android.widget.TextView", "[0,0][10", false),
            node(
                "Off screen",
                "",
                "android.widget.TextView",
                "[-5,-6][10,12]",
                false
            ),
        )),
    );
    let answer = fake.devices().elements(ANDROID).await.unwrap();
    assert_eq!(answer.elements.len(), 2, "{:#?}", answer.elements);
    assert_eq!(answer.elements[0].label, "Tom & Jerry <3 \"q\" next");
    assert_eq!(answer.elements[0].role, "TextView");
    assert_eq!(answer.elements[1].bounds.left, -5);
}

#[tokio::test]
async fn a_password_field_and_a_secret_are_hidden_and_a_long_label_is_cut() {
    let fake = Fake::new();
    let secret = format!("github_pat_{}", "A".repeat(40));
    let long = "word ".repeat(100);
    fake.set(
        "uiautomator_dump",
        dump(&format!(
            "{}{}{}",
            node("hunter2", "", "android.widget.EditText", "[0,0][5,5]", true),
            node(
                &format!("token {secret}"),
                "",
                "android.widget.TextView",
                "[0,0][5,5]",
                false
            ),
            node(&long, "", "android.widget.TextView", "[0,0][5,5]", false),
        )),
    );
    let answer = fake.devices().elements(ANDROID).await.unwrap();
    assert_eq!(answer.elements[0].label, "[hidden: password field]");
    assert!(!answer.elements[0].label.contains("hunter2"));
    assert!(
        answer.elements[1].label.contains("[hidden:"),
        "{}",
        answer.elements[1].label
    );
    assert!(!answer.elements[1].label.contains(&secret));
    assert!(answer.elements[2].label.chars().count() <= 200);
    assert!(answer.elements[2].label.starts_with("word word"));
}

#[tokio::test]
async fn at_most_five_hundred_elements_and_truncated_says_so() {
    let fake = Fake::new();
    let many = |count: usize| {
        let nodes: String = (0..count)
            .map(|index| {
                node(
                    &format!("item {index}"),
                    "",
                    "android.widget.TextView",
                    "[0,0][5,5]",
                    false,
                )
            })
            .collect();
        dump(&nodes)
    };
    fake.set("uiautomator_dump", many(500));
    let answer = fake.devices().elements(ANDROID).await.unwrap();
    assert_eq!(answer.elements.len(), 500);
    assert!(!answer.truncated);
    fake.set("uiautomator_dump", many(501));
    let answer = fake.devices().elements(ANDROID).await.unwrap();
    assert_eq!(answer.elements.len(), 500);
    assert!(answer.truncated);
    assert_eq!(answer.elements[499].label, "item 499");
}

#[tokio::test]
async fn an_unreadable_dump_or_a_failed_tool_is_tool_failed_with_no_tool_text() {
    let fake = Fake::new();
    fake.set(
        "uiautomator_dump",
        "ERROR: null root node returned by UiTestAutomationBridge.",
    );
    let error = fake.devices().elements(ANDROID).await.unwrap_err();
    assert_eq!(error.code(), "tool_failed");
    assert_eq!(error.status(), 502);
    assert_eq!(error.public_message(), TOOL_FAILED_MESSAGE);
    assert!(!error.public_message().contains("UiTestAutomationBridge"));
    fake.set(
        "uiautomator_dump",
        "<hierarchy rotation=\"0\"><node text=\"x\"",
    );
    assert_eq!(
        fake.devices().elements(ANDROID).await.unwrap_err().code(),
        "tool_failed"
    );
    fake.set("uiautomator_exit", 2);
    let error = fake.devices().elements(ANDROID).await.unwrap_err();
    assert_eq!(error.code(), "tool_failed");
    assert!(!format!("{error:?}").contains("uiautomator failed"));
}

#[tokio::test]
async fn a_hung_dump_is_tool_timeout() {
    let fake = Fake::new();
    fake.set("uiautomator_timeout", 1);
    let devices = fake.devices_with(fake.all_tools(), Fake::hung_action_timeouts());
    let error = devices.elements(ANDROID).await.unwrap_err();
    assert_eq!(error.code(), "tool_timeout");
    assert_eq!(error.status(), 504);
    assert_eq!(error.public_message(), TOOL_TIMEOUT_MESSAGE);
}

#[tokio::test]
async fn ios_has_no_element_read_and_runs_no_tool() {
    let fake = Fake::new();
    let error = fake.devices().elements(IOS).await.unwrap_err();
    assert_eq!(error.code(), "action_unsupported");
    assert_eq!(error.status(), 422);
    assert_eq!(error.public_message(), ACTION_UNSUPPORTED_MESSAGE);
    assert!(fake.calls().is_empty(), "{:#?}", fake.calls());
}

#[tokio::test]
async fn a_shutdown_unlisted_or_missing_tool_device_is_refused_before_any_dump() {
    let fake = Fake::new();
    fake.set("booted", 0);
    let devices = fake.devices();
    let error = devices.elements(ANDROID).await.unwrap_err();
    assert_eq!(error.code(), "device_not_booted");
    for id in ["android:not-listed", "bogus"] {
        let error = devices.elements(id).await.unwrap_err();
        assert_eq!(error.code(), "device_not_found", "{id}");
    }
    assert!(!fake.called("adb", "uiautomator"));
    let missing = fake.devices_with(fake.tools(false, true, true), Timeouts::default());
    let error = missing.elements(ANDROID).await.unwrap_err();
    assert_eq!(error.code(), "tool_missing");
}
