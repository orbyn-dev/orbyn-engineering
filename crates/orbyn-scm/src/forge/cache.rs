//! Short-lived memory of what GitHub said about listed pull requests, so a refresh does
//! not ask again. Nothing here is stored or sent anywhere, and every entry expires.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use orbyn_contracts::PullDetails;

/// A known detail is trusted this long even when the pull request looks unchanged.
pub const DETAILS_TTL: Duration = Duration::from_secs(600);
/// After GitHub's GraphQL limit is hit, details are not asked for again for this long.
pub const DETAILS_PAUSE: Duration = Duration::from_secs(120);
const MAX_PER_PROJECT: usize = 1000;

struct Known {
    updated_at: Option<String>,
    details: PullDetails,
    at: Instant,
}

/// Details by repository folder and pull request number: a number belongs to one repository, so
/// the scope names the folder (see `scope`), not only the project. They are reused while the pull request's
/// `updated_at` is the same, which moves whenever a comment, review or request is added.
#[derive(Default)]
pub struct DetailCache {
    projects: HashMap<String, HashMap<u64, Known>>,
    paused_until: Option<Instant>,
}

impl DetailCache {
    pub fn paused(&self, now: Instant) -> bool {
        self.paused_until.is_some_and(|until| now < until)
    }

    /// How long the pause still has to run, while it does.
    pub fn resumes_in(&self, now: Instant) -> Option<Duration> {
        self.paused_until
            .and_then(|until| until.checked_duration_since(now))
            .filter(|left| !left.is_zero())
    }

    pub fn pause(&mut self, now: Instant) {
        self.pause_for(now, DETAILS_PAUSE);
    }

    /// Pauses until the forge says the limit resets, never for less than a few seconds or more than an hour.
    pub fn pause_for(&mut self, now: Instant, span: Duration) {
        let span = span.clamp(Duration::from_secs(5), Duration::from_secs(3600));
        self.paused_until = Some(now + span);
    }

    /// The cache scope of one repository of a project: its id and the folder read.
    pub fn scope(project_id: &str, folder: &str) -> String {
        format!("{project_id}\u{1f}{folder}")
    }

    pub fn lookup(
        &self,
        project: &str,
        number: u64,
        updated_at: Option<&str>,
        now: Instant,
    ) -> Option<PullDetails> {
        let known = self.projects.get(project)?.get(&number)?;
        (known.updated_at.as_deref() == updated_at
            && now.saturating_duration_since(known.at) < DETAILS_TTL)
            .then(|| known.details.clone())
    }

    pub fn store(
        &mut self,
        scope: &str,
        details: PullDetails,
        updated_at: Option<&str>,
        now: Instant,
    ) {
        let known = self.projects.entry(scope.to_owned()).or_default();
        if known.len() >= MAX_PER_PROJECT {
            known.clear();
        }
        known.insert(
            details.number,
            Known {
                updated_at: updated_at.map(str::to_owned),
                details,
                at: now,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn details(number: u64) -> PullDetails {
        PullDetails {
            project_id: "p".into(),
            repo_id: None,
            number,
            created_at: None,
            requested_reviewers: None,
            comment_count: Some(9),
            approval_count: Some(0),
            viewer_review_state: None,
            mergeable: None,
        }
    }

    #[test]
    fn a_pause_lasts_until_the_forges_reset_within_bounds() {
        let start = Instant::now();
        let mut cache = DetailCache::default();
        cache.pause_for(start, Duration::from_secs(900));
        assert!(cache.paused(start + Duration::from_secs(899)));
        assert!(!cache.paused(start + Duration::from_secs(900)));
        cache.pause_for(start, Duration::from_secs(0));
        assert!(cache.paused(start + Duration::from_secs(4)));
        cache.pause_for(start, Duration::from_secs(86_400));
        assert!(!cache.paused(start + Duration::from_secs(3600)));
    }

    #[test]
    fn details_hold_until_the_pull_request_changes_or_ages() {
        let mut cache = DetailCache::default();
        let start = Instant::now();
        cache.store("p", details(7), Some("t1"), start);
        assert_eq!(cache.lookup("p", 7, Some("t1"), start), Some(details(7)));
        assert_eq!(cache.lookup("p", 7, Some("t2"), start), None);
        assert_eq!(cache.lookup("q", 7, Some("t1"), start), None);
        let before = start + DETAILS_TTL - Duration::from_secs(1);
        assert!(cache.lookup("p", 7, Some("t1"), before).is_some());
        assert_eq!(cache.lookup("p", 7, Some("t1"), start + DETAILS_TTL), None);
    }

    #[test]
    fn counting_stays_paused_for_two_minutes_then_resumes() {
        let mut cache = DetailCache::default();
        let start = Instant::now();
        assert!(!cache.paused(start));
        cache.pause(start);
        assert_eq!(DETAILS_PAUSE, Duration::from_secs(120));
        assert!(cache.paused(start));
        assert!(cache.paused(start + DETAILS_PAUSE - Duration::from_secs(1)));
        assert!(!cache.paused(start + DETAILS_PAUSE));
    }
}
