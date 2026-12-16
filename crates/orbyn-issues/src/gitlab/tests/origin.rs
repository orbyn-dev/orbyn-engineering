//! The debug-only loopback origin of the GitLab reader (no network).

use super::*;

const TOKEN: &str = "glpat-SECRET-token-123";

#[test]
fn a_loopback_origin_replaces_the_host_and_the_connection_still_needs_an_https_host_without_one() {
    let token = || Zeroizing::new(TOKEN.to_owned());
    // The debug-only override (already reduced to a loopback http origin by `tracker_origin_override`) wins over the stored
    // host, and its client may speak plain http.
    let reader = GitLab::with_origin(
        "https://gitlab.example.com",
        token(),
        Some("http://127.0.0.1:4010".to_owned()),
    )
    .unwrap();
    assert_eq!(reader.host, "http://127.0.0.1:4010");
    // With no override (every release build, and a debug build whose variable was not a loopback origin) the stored host is
    // the one used and an `http` host is refused before any request.
    let plain = GitLab::with_origin("https://gitlab.example.com", token(), None).unwrap();
    assert_eq!(plain.host, "https://gitlab.example.com");
    assert!(matches!(
        GitLab::with_origin("http://127.0.0.1:4010", token(), None),
        Err(CoreError::Invalid(ref msg)) if msg.contains("https://")
    ));
    assert!(matches!(
        GitLab::with_origin("http://gitlab.example.com", token(), None),
        Err(CoreError::Invalid(ref msg)) if msg.contains("https://")
    ));
}
