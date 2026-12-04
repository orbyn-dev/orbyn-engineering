//! What a tab says about loading: idle, loading or failed, and for a failure the sentence a person can act on.
//!
//! Only a load the network refuses is a failure. A page that answers with an HTTP 4xx or 5xx is a page.

use orbyn_contracts::{PreviewLoadError, PreviewTab};

pub(super) const IDLE: &str = "idle";
pub(super) const LOADING: &str = "loading";
pub(super) const FAILED: &str = "failed";

/// The browser's error page, which a refused load leaves in the tab.
pub(super) const ERROR_PAGE: &str = "chrome-error:";

/// Drops a Stop that nothing was waiting for, so it does not end the next navigation.
pub(super) fn drain_stop(stop: &tokio::sync::Notify) {
    use futures_util::FutureExt;
    let _ = stop.notified().now_or_never();
}

/// A load the person or agent cut short is not an error.
pub(super) fn is_stopped(code: &str) -> bool {
    code == "net::ERR_ABORTED"
}

fn is_local(url: &str) -> bool {
    let host = url_host(url);
    host == "localhost"
        || host.ends_with(".localhost")
        || host == "[::1]"
        || host.starts_with("127.")
}

fn url_host(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let authority = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    if let Some(inner) = authority.strip_prefix('[') {
        return format!("[{}]", inner.split(']').next().unwrap_or_default());
    }
    authority.split(':').next().unwrap_or_default().to_owned()
}

/// A sentence for the browser's code. Anything not named says only that the page did not load.
pub(super) fn reason(url: &str, code: &str) -> &'static str {
    match code {
        "net::ERR_CONNECTION_REFUSED" if is_local(url) => {
            "Nothing is listening on this port. The dev server may have stopped."
        }
        "net::ERR_CONNECTION_REFUSED" => "The server refused the connection.",
        "net::ERR_NAME_NOT_RESOLVED" => "The address couldn’t be found. Check the spelling.",
        "net::ERR_CONNECTION_TIMED_OUT" | "net::ERR_TIMED_OUT" => {
            "The server took too long to answer."
        }
        "net::ERR_CONNECTION_RESET" | "net::ERR_CONNECTION_CLOSED" | "net::ERR_EMPTY_RESPONSE" => {
            "The server closed the connection."
        }
        "net::ERR_INTERNET_DISCONNECTED" | "net::ERR_NETWORK_CHANGED" => "No internet connection.",
        code if code.starts_with("net::ERR_CERT_") || code.starts_with("net::ERR_SSL_") => {
            "The site’s certificate isn’t trusted."
        }
        _ => "The page couldn’t be loaded.",
    }
}

pub(super) fn error(url: &str, code: &str) -> PreviewLoadError {
    PreviewLoadError {
        url: url.to_owned(),
        code: code.to_owned(),
        reason: reason(url, code).to_owned(),
    }
}

/// Marks a tab loading, failed or idle. A failure with a stopped code is idle.
pub(super) fn set(info: &mut PreviewTab, state: &str, failure: Option<PreviewLoadError>) {
    let failure = failure.filter(|failure| !is_stopped(&failure.code));
    let state = if state == FAILED && failure.is_none() {
        IDLE
    } else {
        state
    };
    state.clone_into(&mut info.load);
    info.load_error = if state == FAILED { failure } else { None };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_stop_is_kept_for_a_navigation_about_to_wait_and_dropped_for_a_later_one() {
        use std::time::Duration;
        let stop = tokio::sync::Notify::new();
        // Sent before the navigation listens: it is still there when the navigation does.
        stop.notify_one();
        assert!(
            tokio::time::timeout(Duration::from_millis(50), stop.notified())
                .await
                .is_ok()
        );
        // Sent with no navigation in flight: the next navigation clears it first.
        stop.notify_one();
        drain_stop(&stop);
        assert!(
            tokio::time::timeout(Duration::from_millis(50), stop.notified())
                .await
                .is_err()
        );
    }

    #[test]
    fn a_refused_local_port_says_the_dev_server_may_have_stopped() {
        for url in [
            "http://localhost:3000/",
            "http://127.0.0.1:5173/x",
            "http://[::1]:8080/",
            "http://app.localhost/",
            "http://user@localhost:1/",
        ] {
            assert_eq!(
                reason(url, "net::ERR_CONNECTION_REFUSED"),
                "Nothing is listening on this port. The dev server may have stopped.",
                "{url}"
            );
        }
        assert_eq!(
            reason("https://example.com/", "net::ERR_CONNECTION_REFUSED"),
            "The server refused the connection."
        );
    }

    #[test]
    fn the_other_codes_each_get_their_own_sentence_and_an_unknown_one_a_plain_one() {
        let url = "https://example.com/";
        assert!(
            reason(url, "net::ERR_NAME_NOT_RESOLVED").starts_with("The address couldn’t be found")
        );
        assert_eq!(
            reason(url, "net::ERR_TIMED_OUT"),
            "The server took too long to answer."
        );
        assert_eq!(
            reason(url, "net::ERR_EMPTY_RESPONSE"),
            "The server closed the connection."
        );
        assert_eq!(
            reason(url, "net::ERR_INTERNET_DISCONNECTED"),
            "No internet connection."
        );
        assert_eq!(
            reason(url, "net::ERR_CERT_DATE_INVALID"),
            "The site’s certificate isn’t trusted."
        );
        assert_eq!(
            reason(url, "net::ERR_SOMETHING_NEW"),
            "The page couldn’t be loaded."
        );
    }

    #[test]
    fn a_stopped_load_leaves_the_tab_idle_with_no_error() {
        let mut tab: PreviewTab = serde_json::from_value(serde_json::json!({
            "id": "t", "thread_id": "th", "url": "http://x/", "control": "none", "recording": false,
            "viewers": 0, "width": 1, "height": 1, "can_go_back": false, "can_go_forward": false,
            "title": "", "zoom": 1.0, "appearance": "system", "mobile": false, "private": false,
            "profile": null, "opened_by": "person", "crashed": false, "load": "idle"
        }))
        .unwrap();
        set(
            &mut tab,
            FAILED,
            Some(error("http://x/", "net::ERR_ABORTED")),
        );
        assert_eq!((tab.load.as_str(), tab.load_error.as_ref()), ("idle", None));
        set(
            &mut tab,
            FAILED,
            Some(error("http://x/", "net::ERR_CONNECTION_REFUSED")),
        );
        assert_eq!(tab.load, "failed");
        assert_eq!(
            tab.load_error.as_ref().unwrap().code,
            "net::ERR_CONNECTION_REFUSED"
        );
        set(&mut tab, LOADING, None);
        assert_eq!(
            (tab.load.as_str(), tab.load_error.as_ref()),
            ("loading", None)
        );
    }
}
