//! The open Dependabot alerts feed: GitHub pages them by cursor and rejects `page`, so `gh` is scripted to answer as
//! the real endpoint does (HTTP 400 on `page`, a `Link: rel="next"` header carrying an `after` cursor).

use super::*;
use crate::source_control::forge::{Forge, with_crew_input_fixture};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::{Arc, Mutex};

type GhAnswer = Arc<dyn Fn(Forge, &Path, &[&str], Option<&str>) -> Result<String> + Send + Sync>;

fn github() -> GitHub {
    GitHub {
        cwd: std::env::temp_dir(),
    }
}

fn alerts(first: u64, count: u64) -> Value {
    Value::Array(
        (first..first + count)
            .map(|number| json!({ "number": number, "dependency": { "package": { "ecosystem": "npm" } } }))
            .collect(),
    )
}

/// What `gh api -i` prints: the status line and headers, a blank line, then the body.
fn response(next: Option<&str>, body: &Value) -> String {
    let link = next.map_or(String::new(), |cursor| {
        format!(
            "Link: <https://api.github.com/repositories/1/dependabot/alerts?per_page=100&state=open&after={cursor}>; rel=\"next\"\r\n"
        )
    });
    format!("HTTP/2.0 200 OK\r\nContent-Type: application/json\r\n{link}\r\n{body}")
}

/// GitHub's answer to `page`: HTTP 400, which `gh` reports as a failed call.
fn refuse_page(args: &[&str]) -> Option<Result<String>> {
    args.iter().any(|arg| arg.starts_with("page=")).then(|| {
        Err(CoreError::Git(
            "HTTP 400: Pagination using the `page` parameter is not supported.".into(),
        ))
    })
}

fn cursor_of(args: &[&str]) -> Option<String> {
    args.iter()
        .find_map(|arg| arg.strip_prefix("after=").map(str::to_owned))
}

#[tokio::test]
async fn a_feed_over_two_cursor_pages_is_read_without_the_page_parameter() {
    let calls = Arc::new(Mutex::new(Vec::<Vec<String>>::new()));
    let seen = calls.clone();
    let fixture: GhAnswer = Arc::new(
        move |_forge: Forge, _cwd: &Path, args: &[&str], _input: Option<&str>| -> Result<String> {
            seen.lock()
                .unwrap()
                .push(args.iter().map(|a| a.to_string()).collect());
            if let Some(refused) = refuse_page(args) {
                return refused;
            }
            Ok(match cursor_of(args).as_deref() {
                None => response(Some("CUR%3D1"), &alerts(1, 100)),
                Some("CUR=1") => response(None, &alerts(101, 2)),
                Some(other) => panic!("an unexpected cursor {other}"),
            })
        },
    );
    let feed = with_crew_input_fixture(fixture, async {
        github().dependency_updates("acme/app").await
    })
    .await
    .unwrap();
    let DependencyFeed::Updates(updates) = feed else {
        panic!("a feed GitHub answers to the end is not \"cannot\"");
    };
    assert_eq!(updates.len(), 102, "both pages' alerts are read");
    assert_eq!(updates[0].key, "1");
    assert_eq!(updates[101].key, "102");
    assert_eq!(calls.lock().unwrap().len(), 2, "one call per cursor page");
}

#[tokio::test]
async fn a_full_single_page_with_no_next_link_is_a_whole_feed() {
    let fixture: GhAnswer = Arc::new(
        move |_forge: Forge, _cwd: &Path, args: &[&str], _input: Option<&str>| -> Result<String> {
            if let Some(refused) = refuse_page(args) {
                return refused;
            }
            Ok(response(None, &alerts(1, 100)))
        },
    );
    let feed = with_crew_input_fixture(fixture, async {
        github().dependency_updates("acme/app").await
    })
    .await
    .unwrap();
    assert!(matches!(feed, DependencyFeed::Updates(ref u) if u.len() == 100));
}

#[tokio::test]
async fn a_feed_with_a_next_page_after_ten_pages_is_cannot() {
    let calls = Arc::new(Mutex::new(Vec::<Option<String>>::new()));
    let seen = calls.clone();
    let fixture: GhAnswer = Arc::new(
        move |_forge: Forge, _cwd: &Path, args: &[&str], _input: Option<&str>| -> Result<String> {
            if let Some(refused) = refuse_page(args) {
                return refused;
            }
            let mut seen = seen.lock().unwrap();
            seen.push(cursor_of(args));
            // A distinct cursor per page, so a reader that stops early or loops on one cursor shows in the calls.
            let next = format!("PAGE{}", seen.len() + 1);
            Ok(response(Some(&next), &alerts(1, 100)))
        },
    );
    let feed = with_crew_input_fixture(fixture, async {
        github().dependency_updates("acme/app").await
    })
    .await
    .unwrap();
    assert!(
        matches!(feed, DependencyFeed::Cannot),
        "an incomplete feed cannot be a baseline"
    );
    let calls = calls.lock().unwrap();
    assert_eq!(
        calls.len(),
        DEPENDENCY_PAGES as usize,
        "exactly the page cap is read"
    );
    let expected: Vec<Option<String>> = std::iter::once(None)
        .chain((2..=DEPENDENCY_PAGES).map(|page| Some(format!("PAGE{page}"))))
        .collect();
    assert_eq!(
        *calls, expected,
        "each page asks for the cursor the last one gave"
    );
    let eleventh = format!("PAGE{}", DEPENDENCY_PAGES + 1);
    assert!(
        !calls.contains(&Some(eleventh)),
        "the page after the cap is never read"
    );
}

#[tokio::test]
async fn a_next_link_with_no_readable_url_is_cannot_not_a_partial_feed() {
    let fixture: GhAnswer = Arc::new(
        move |_forge: Forge, _cwd: &Path, args: &[&str], _input: Option<&str>| -> Result<String> {
            if let Some(refused) = refuse_page(args) {
                return refused;
            }
            // The opening `<` is missing, so the next relation exists but its URL cannot be extracted.
            Ok(format!(
                "HTTP/2.0 200 OK\r\nLink: https://api.github.com/repositories/1/dependabot/alerts?after=X>; rel=\"next\"\r\n\r\n{}",
                alerts(1, 100)
            ))
        },
    );
    let feed = with_crew_input_fixture(fixture, async {
        github().dependency_updates("acme/app").await
    })
    .await
    .unwrap();
    assert!(
        matches!(feed, DependencyFeed::Cannot),
        "a partial feed cannot be a baseline"
    );
}

#[tokio::test]
async fn a_failed_call_is_cannot() {
    let fixture: GhAnswer = Arc::new(
        move |_forge: Forge, _cwd: &Path, _args: &[&str], _input: Option<&str>| -> Result<String> {
            Err(CoreError::Git("HTTP 403".into()))
        },
    );
    let feed = with_crew_input_fixture(fixture, async {
        github().dependency_updates("acme/app").await
    })
    .await
    .unwrap();
    assert!(matches!(feed, DependencyFeed::Cannot));
}
