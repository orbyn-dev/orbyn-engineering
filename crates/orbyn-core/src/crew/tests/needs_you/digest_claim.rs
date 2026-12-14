//! The daily digest's device notification (KC10): how many things waited and how many are still open, and the claim that
//! hands the digest to the first window each local day.

use std::collections::BTreeMap;

use orbyn_contracts::NeedsYouKind;
use serde_json::json;

use crate::crew::tests::needs_you::needs_you::{needs_person_task, refer};
use crate::crew::tests::review::support::{arc, crew};
use crate::crew::tests::support::harness::{Turn, World, brief, key};

/// A send time that has always passed, in UTC, so a claim made now is due.
fn send_time_passed(w: &World) {
    let mut values = BTreeMap::new();
    values.insert(
        "crew_digest".to_owned(),
        json!({ "time": "00:00", "utc_offset_minutes": 0 }),
    );
    w.core.set_preferences(None, &values).unwrap();
}

#[tokio::test]
async fn nothing_is_claimed_before_an_offset_is_saved_or_on_a_quiet_day() {
    let w = crew(arc(|_, _| Turn::Hang)).await;
    // No stored offset: the local day cannot be resolved.
    let none = w.core.crew_digest_claim().unwrap();
    assert!(!none.claimed && none.digest.is_none());
    // A quiet day is not used up.
    send_time_passed(&w);
    let quiet = w.core.crew_digest_claim().unwrap();
    assert!(!quiet.claimed && quiet.digest.is_none());
    let waiting = needs_person_task(&w, "Which database?").await;
    w.core
        .crew_needs_you_notify(&[refer(NeedsYouKind::TaskNeedsPerson, &waiting)])
        .unwrap();
    assert!(
        w.core.crew_digest_claim().unwrap().claimed,
        "the day was still free"
    );
}

#[tokio::test]
async fn the_digest_counts_what_waited_and_what_still_does_and_is_claimed_once_a_day() {
    let w = crew(arc(|_, _| Turn::Hang)).await;
    send_time_passed(&w);
    let first = needs_person_task(&w, "Which database?").await;
    let (answer, error) = w
        .start(
            brief(json!({ "outcome": "Another one.", "files": [{ "path": "docs/**", "mode": "write" }], "engine": { "id": "ghost", "assigned_by": "lead" } })),
            key(),
        )
        .await;
    assert!(!error, "{answer}");
    let second = answer["task"].as_str().unwrap().to_owned();
    w.core
        .crew_needs_you_notify(&[
            refer(NeedsYouKind::TaskNeedsPerson, &first),
            refer(NeedsYouKind::CouldNotStart, &second),
        ])
        .unwrap();
    // One of the two is set aside, so it no longer waits.
    w.core
        .crew_needs_you_dismiss(NeedsYouKind::CouldNotStart, &second, "user")
        .unwrap();

    let claim = w.core.crew_digest_claim().unwrap();
    assert!(claim.claimed);
    let digest = claim.digest.expect("the digest comes with the claim");
    assert_eq!((digest.waited, digest.still_open), (2, 1));
    assert!(!digest.quiet);

    // The first window to claim the day has it; every later one, and a restart, does not.
    let again = w.core.crew_digest_claim().unwrap();
    assert!(!again.claimed && again.digest.is_none());

    // What was told before the claim is not counted again.
    let later = w
        .core
        .autopilot_digest(crate::util::unix_now(), None)
        .unwrap();
    assert_eq!((later.waited, later.still_open), (0, 0));
}
