use std::sync::Arc;

use orbyn_contracts::{IssueLabel, IssueSummary};
use tokio_util::sync::CancellationToken;

use super::window;
use crate::app::Core;
use crate::issues::{DependencyFeed, IssueQuery, LabelFeed, MAX_LIMIT, ProjectReader};
use crate::store::{BackgroundRow, tracker_name};

/// The most issue-label crews, and separately the most dependency-update crews, one tick reads. The tracker is
/// slower than the forge, so a store full of crews must not turn one pass into unbounded tracker traffic; each tick
/// starts from the pass's rotation, so every crew is reached over a few passes.
const ISSUE_CREWS_MAX: usize = 64;

/// The most pages of one crew's matching issues a pass reads (100 issues each), so a tracker with a very long list cannot turn
/// one pass into unbounded traffic.
const LABEL_PAGES_MAX: usize = 10;

impl Core {
    /// The issue-label listener: an enabled `issue_label` crew fires on an open issue in its project's tracker scope
    /// that carries the crew's stored `label` and that it has not seen before. GitHub answers a label event feed, so
    /// each new event (a label removed and added again included) is its own claim; every other tracker answers
    /// [`LabelFeed::Cannot`] and keeps the label-set proxy. On the proxy's first pass for a stored label
    /// (no `issue_label:<crew>:baseline:<hash of label>` claim yet) it claims every matching issue on every page it reads
    /// (up to ten pages of 100) and starts nothing, so the labels already there are never replayed; it then keeps the
    /// baseline claim, but only when every page was read, so a listing cut short baselines again next pass. Re-enabling a
    /// crew does not baseline again, so labels added while it was off fire once per pass unless the issue's label set
    /// was already claimed. A later pass fires only on an issue whose claim it does not have. The proxy claim keeps
    /// a hash of the issue's whole label set, because those readers give no per-label event time: an edit that leaves the
    /// labels alone is inert, adding the label or changing the set while it is present is a new event, and a label
    /// removed and added again that returns the issue to a set already claimed does not fire. The event feed has its
    /// own baseline marker: its first pass claims every event and starts nothing, and a later unclaimed event fires once.
    /// Only a project with a reader is read at all (see [`Core::project_issue_reader`]); a tracker that cannot answer
    /// spends no event. The newest unseen issue wins, so one pass attempts at most one start per crew and the rest wait
    /// for a later pass. The issue's key only selects: the claim keeps it, the shorter start key keeps hashes, and the
    /// issue's title, body and comments are never read (decision 6).
    pub(super) async fn crew_background_issue_label_tick(
        self: &Arc<Self>,
        rotation: usize,
        stop: &CancellationToken,
    ) {
        let crews = self
            .store
            .background_crews_of_kind("issue_label")
            .unwrap_or_else(|error| {
                tracing::warn!(%error, "the issue label crews could not be read");
                Vec::new()
            });
        let crews: Vec<BackgroundRow> = crews.into_iter().filter(|crew| crew.enabled).collect();
        if crews.len() > ISSUE_CREWS_MAX {
            tracing::warn!(
                crews = crews.len(),
                read = ISSUE_CREWS_MAX,
                "more issue label crews than one pass reads; this pass reads {ISSUE_CREWS_MAX} and the rest come around on the next passes"
            );
        }
        for listed in window(crews, rotation, ISSUE_CREWS_MAX) {
            if stop.is_cancelled() {
                return;
            }
            // The list was read before earlier crews of this pass were read from the tracker: read the crew again, so a crew the
            // person turned off, deleted or gave another label meanwhile is not claimed on the old row.
            let crew = match self.background_row(&listed.id) {
                Ok(crew) if crew.enabled && crew.trigger_kind == "issue_label" => crew,
                Ok(_) => continue,
                Err(error) => {
                    tracing::debug!(%error, crew = %listed.id, "an issue label crew could not be read again; nothing fired");
                    continue;
                }
            };
            let Some(reader) = self.background_project_reader(&crew, stop).await else {
                continue;
            };
            let Some(label) = crew.trigger_settings["label"].as_str() else {
                tracing::warn!(crew = %crew.id, "an issue label crew has no usable label; nothing fired");
                continue;
            };
            // GitHub reports each label event with a stable id, so a label removed and added again is another event
            // even when the issue's label set looks the same. A tracker with no event feed answers "cannot" (or
            // fails), and the label-set proxy below keeps working unchanged.
            let feed = tokio::select! {
                biased;
                _ = stop.cancelled() => return,
                feed = self.tracker_label_events(reader.tracker, &reader.scope, label) => feed,
            };
            let feed = match feed {
                Ok(feed) => feed,
                Err(error) => {
                    tracing::debug!(%error, crew = %crew.id, "the project's label event feed could not be read; the label-set path answers");
                    LabelFeed::Cannot
                }
            };
            if let LabelFeed::Events(mut events) = feed {
                // The event feed's own baseline: the events already in the repository are claimed and not replayed.
                let marker = issue_label_events_baseline(
                    &crew.id,
                    tracker_name(reader.tracker),
                    &reader.scope,
                    label,
                );
                let baseline = match self.store.background_event_claimed(&marker) {
                    Ok(kept) => !kept,
                    Err(error) => {
                        tracing::warn!(%error, crew = %crew.id, "an issue label crew's event baseline could not be read");
                        continue;
                    }
                };
                // Oldest event first, so the first unclaimed event is the oldest one nobody has seen.
                events.sort_by_key(|event| event.id.parse::<u64>().unwrap_or(u64::MAX));
                let mut baseline_failed = false;
                for event in events {
                    if stop.is_cancelled() {
                        return;
                    }
                    let identity = issue_label_event_claim(
                        &crew.id,
                        tracker_name(reader.tracker),
                        &reader.scope,
                        &event.id,
                    );
                    match self.store.claim_background_event(&identity) {
                        Ok(true) => {}
                        Ok(false) => continue,
                        Err(error) => {
                            tracing::warn!(%error, crew = %crew.id, "an issue label event firing could not be claimed");
                            baseline_failed = true;
                            continue;
                        }
                    }
                    if baseline {
                        // First sight of the feed: the event is claimed so it can never fire, and nothing starts.
                        continue;
                    }
                    self.fire_background_event(
                        &crew.id,
                        "issue_label",
                        &issue_label_event(&reader.scope, &event.issue, label),
                    )
                    .await;
                    // One start attempt per crew per pass.
                    break;
                }
                if baseline && !baseline_failed {
                    // The marker comes last: a pass that could not claim every event is a baseline again next time.
                    if let Err(error) = self.store.claim_background_event(&marker) {
                        tracing::warn!(%error, crew = %crew.id, "an issue label crew's event baseline could not be kept");
                    }
                }
                continue;
            }
            // The proxy's first sight of a (crew, label) is a baseline too: the labels already on its issues are not
            // events. Its marker is per stored label, so changing a crew's label baselines the issues that already carry
            // the new one, and it is kept after every matching issue is claimed, so a pass cut short baselines again.
            let marker = format!("issue_label:{}:baseline:{}", crew.id, event_tag(label));
            let baseline = match self.store.background_event_claimed(&marker) {
                Ok(kept) => !kept,
                Err(error) => {
                    tracing::warn!(%error, crew = %crew.id, "an issue label crew's baseline could not be read");
                    continue;
                }
            };
            // Every page of the matching issues, up to a cap: a baseline that read only the first page would let an issue on a
            // later page fire as new when an edit moves it forward. A listing that stops short (an error, or more pages than
            // the cap) is not a complete baseline, so its marker is not kept and the next pass baselines again.
            let mut issues: Vec<IssueSummary> = Vec::new();
            let mut cursors = std::collections::BTreeMap::new();
            let mut complete = true;
            for round in 0..LABEL_PAGES_MAX {
                let query = IssueQuery {
                    tracker: Some(reader.tracker),
                    labels: vec![label.to_owned()],
                    limit: MAX_LIMIT,
                    cursors: cursors.clone(),
                    ..IssueQuery::default()
                };
                let page = tokio::select! {
                    biased;
                    _ = stop.cancelled() => return,
                    page = self.scope_issues(reader.tracker, &reader.scope, &query) => page,
                };
                match page {
                    Ok(page) => {
                        issues.extend(page.issues);
                        match page.next {
                            None => break,
                            Some(next) if round + 1 < LABEL_PAGES_MAX => {
                                cursors = std::collections::BTreeMap::from([(
                                    format!("{} {}", tracker_name(reader.tracker), reader.scope),
                                    next,
                                )]);
                            }
                            Some(_) => {
                                tracing::warn!(crew = %crew.id, "more labelled issues than one pass reads; the baseline stays open");
                                complete = false;
                            }
                        }
                    }
                    Err(error) => {
                        tracing::debug!(%error, crew = %crew.id, "the project's issues could not be read; nothing fired");
                        complete = false;
                        break;
                    }
                }
            }
            if issues.is_empty() && !complete {
                continue;
            }
            // Newest update first, and a stable order for a tie, so which issue wins is not the tracker's page order.
            issues.sort_by(|a, b| {
                b.updated_at
                    .cmp(&a.updated_at)
                    .then_with(|| a.key.cmp(&b.key))
            });
            let mut baseline_failed = !complete;
            for issue in issues {
                if stop.is_cancelled() {
                    return;
                }
                // The listing asks for the label; a tracker that ignores its own filter must not fire on an unlabelled
                // issue, so the stored label is checked once more against what the reader reported.
                if !issue
                    .labels
                    .iter()
                    .any(|name| name.name.eq_ignore_ascii_case(label))
                {
                    continue;
                }
                let identity = issue_label_claim(
                    &crew.id,
                    tracker_name(reader.tracker),
                    &reader.scope,
                    &issue.key,
                    label,
                    &label_set_tag(&issue.labels),
                );
                match self.store.claim_background_event(&identity) {
                    Ok(true) => {}
                    Ok(false) => continue,
                    Err(error) => {
                        tracing::warn!(%error, crew = %crew.id, "an issue label firing could not be claimed");
                        baseline_failed = true;
                        continue;
                    }
                }
                if baseline {
                    // First sight of this crew: the issue is claimed so it can never fire, and nothing starts.
                    continue;
                }
                self.fire_background_event(
                    &crew.id,
                    "issue_label",
                    &issue_label_event(&reader.scope, &issue.key, label),
                )
                .await;
                // One start attempt per crew per pass.
                break;
            }
            if baseline {
                // The marker comes last: a pass that could not claim every issue is a baseline again next time, rather
                // than letting labels that were already there fire.
                if !baseline_failed && let Err(error) = self.store.claim_background_event(&marker) {
                    tracing::warn!(%error, crew = %crew.id, "an issue label crew's baseline could not be kept");
                }
            }
        }
    }

    /// The dependency-update listener: an enabled `dependency_update` crew fires on a dependency or advisory update
    /// its project's tracker reader reports, narrowed by the crew's optional `ecosystem` setting. GitHub answers from
    /// its open Dependabot alerts and every other tracker answers [`DependencyFeed::Cannot`], which spends no event and
    /// writes no refusal. On its first pass that gets a feed (no marker claim yet) a crew
    /// claims every update it selects and starts nothing, then keeps the marker only when every claim succeeded, so the
    /// alerts already open are never replayed. A later pass fires only an unclaimed update. The crew row is read again
    /// at the start of its turn, like the issue-label tick, so a crew turned off or deleted meanwhile is not claimed on
    /// the old row. It writes one trace line per pass, only when at least one enabled dependency crew exists and none
    /// of the crews it read answered with a feed; never one line per update.
    pub(super) async fn crew_background_dependency_update_tick(
        self: &Arc<Self>,
        rotation: usize,
        stop: &CancellationToken,
    ) {
        let crews = self
            .store
            .background_crews_of_kind("dependency_update")
            .unwrap_or_else(|error| {
                tracing::warn!(%error, "the dependency update crews could not be read");
                Vec::new()
            });
        let crews: Vec<BackgroundRow> = crews.into_iter().filter(|crew| crew.enabled).collect();
        let observed = !crews.is_empty();
        let mut answered = false;
        if crews.len() > ISSUE_CREWS_MAX {
            tracing::warn!(
                crews = crews.len(),
                read = ISSUE_CREWS_MAX,
                "more dependency update crews than one pass reads; this pass reads {ISSUE_CREWS_MAX} and the rest come around on the next passes"
            );
        }
        for listed in window(crews, rotation, ISSUE_CREWS_MAX) {
            if stop.is_cancelled() {
                return;
            }
            // The list was read before earlier crews of this pass were read from the tracker: read the crew again, so a
            // crew the person turned off, deleted or changed meanwhile is not claimed on the old row.
            let crew = match self.background_row(&listed.id) {
                Ok(crew) if crew.enabled && crew.trigger_kind == "dependency_update" => crew,
                Ok(_) => continue,
                Err(error) => {
                    tracing::debug!(%error, crew = %listed.id, "a dependency update crew could not be read again; nothing fired");
                    continue;
                }
            };
            let Some(reader) = self.background_project_reader(&crew, stop).await else {
                continue;
            };
            let feed = tokio::select! {
                biased;
                _ = stop.cancelled() => return,
                feed = self.tracker_dependency_updates(reader.tracker, &reader.scope) => match feed {
                    Ok(feed) => feed,
                    Err(error) => {
                        tracing::debug!(%error, crew = %crew.id, "the project's dependency feed could not be read; nothing fired");
                        continue;
                    }
                },
            };
            let DependencyFeed::Updates(mut updates) = feed else {
                continue;
            };
            answered = true;
            let wanted = crew.trigger_settings["ecosystem"].as_str();
            updates.sort_by(|a, b| a.key.cmp(&b.key));
            // The first sight of a (crew, feed) is a baseline: the updates already open are not events. The marker is
            // kept only after every selected update is claimed, so a pass that could not claim them all baselines again.
            // The marker is per stored ecosystem, so a crew pointed at another ecosystem baselines the alerts already open there
            // instead of firing them one per pass.
            let marker = dependency_baseline(
                &crew.id,
                tracker_name(reader.tracker),
                &reader.scope,
                wanted,
            );
            let baseline = match self.store.background_event_claimed(&marker) {
                Ok(kept) => !kept,
                Err(error) => {
                    tracing::warn!(%error, crew = %crew.id, "a dependency update crew's baseline could not be read");
                    continue;
                }
            };
            let mut baseline_failed = false;
            for update in updates {
                if stop.is_cancelled() {
                    return;
                }
                // The crew names an ecosystem: an update the feed does not place in it is not this crew's event.
                if wanted.is_some_and(|wanted| {
                    !update
                        .ecosystem
                        .as_deref()
                        .is_some_and(|ecosystem| ecosystem.eq_ignore_ascii_case(wanted))
                }) {
                    continue;
                }
                let tag = event_tag(&update.key);
                let identity =
                    dependency_claim(&crew.id, tracker_name(reader.tracker), &reader.scope, &tag);
                match self.store.claim_background_event(&identity) {
                    Ok(true) => {}
                    Ok(false) => continue,
                    Err(error) => {
                        tracing::warn!(%error, crew = %crew.id, "a dependency update firing could not be claimed");
                        baseline_failed = true;
                        continue;
                    }
                }
                if baseline {
                    // First sight of this crew: the update is claimed so it can never fire, and nothing starts.
                    continue;
                }
                if let Err(error) = self.record_dependency_change(
                    &crew.project_id,
                    &update.key,
                    update.ecosystem.as_deref(),
                    &event_tag(&update.key),
                ) {
                    tracing::warn!(%error, crew = %crew.id, "dependency drift could not be recorded for feature health");
                }
                self.fire_background_event(
                    &crew.id,
                    "dependency_update",
                    &format!("dependency_update:{}:{tag}", event_tag(&reader.scope)),
                )
                .await;
                // One start attempt per crew per pass.
                break;
            }
            if baseline {
                // The marker comes last: a pass that could not claim every update is a baseline again next time.
                if !baseline_failed && let Err(error) = self.store.claim_background_event(&marker) {
                    tracing::warn!(%error, crew = %crew.id, "a dependency update crew's baseline could not be kept");
                }
            }
        }
        if observed && !answered {
            tracing::trace!(
                "no tracker reader answered with dependency or advisory updates this pass; the dependency update listeners fired nothing"
            );
        }
    }

    /// The project behind a crew and the issue reader that can answer for it, or none. A crew whose project is gone
    /// or untrusted, or whose checkout no connected tracker can answer for, is never read: no event is spent and no
    /// refusal is written, because a tracker that cannot answer is not a refusal.
    async fn background_project_reader(
        &self,
        crew: &BackgroundRow,
        stop: &CancellationToken,
    ) -> Option<ProjectReader> {
        let project = match self.store.project(&crew.project_id) {
            Ok(project) => project,
            Err(error) => {
                tracing::debug!(%error, crew = %crew.id, "a background crew's project could not be read; nothing fired");
                return None;
            }
        };
        if !project.trusted {
            tracing::debug!(crew = %crew.id, "a background crew's project is not trusted; nothing fired");
            return None;
        }
        tokio::select! {
            biased;
            _ = stop.cancelled() => None,
            reader = self.project_issue_reader(&project) => match reader {
                Ok(reader) => reader,
                Err(error) => {
                    tracing::debug!(%error, crew = %crew.id, "a background crew's tracker could not be read; nothing fired");
                    None
                }
            },
        }
    }
}

fn dependency_baseline(crew: &str, tracker: &str, scope: &str, ecosystem: Option<&str>) -> String {
    let tag = event_tag(&ecosystem.unwrap_or_default().to_ascii_lowercase());
    format!("dependency_update:{crew}:{tracker}:{scope}:baseline:{tag}")
}

/// The claim of one dependency update: the crew, the tracker and scope, and a short hash of the update's key, so the
/// same alert number in another repository is another event.
fn dependency_claim(crew: &str, tracker: &str, scope: &str, tag: &str) -> String {
    format!("dependency_update:{crew}:{tracker}:{scope}:{tag}")
}

/// A short hash of a check's name: 16 hex characters of its SHA-256. The name is outside text and can be any length, so
/// the claim and the held row's key carry this instead, which keeps the key inside the held row's 128 characters.
pub(in crate::crew) fn event_tag(name: &str) -> String {
    crate::util::sha256_hex(name.as_bytes())[..16].to_owned()
}

/// The baseline marker of an issue-label crew on a tracker's label event feed: the crew, the tracker and scope, and a
/// hash of the stored label. The scope comes from the project's current remote, so a crew pointed at another
/// repository baselines that repository's events instead of replaying them.
fn issue_label_events_baseline(crew: &str, tracker: &str, scope: &str, label: &str) -> String {
    format!(
        "issue_label:{crew}:{tracker}:{scope}:baseline-events:{}",
        event_tag(label)
    )
}

/// The claim of one label event from a tracker's feed: the crew, the tracker and scope, and a short hash of the
/// event's stable id, so the same issue relabeled again is another event and another repository another claim.
fn issue_label_event_claim(crew: &str, tracker: &str, scope: &str, id: &str) -> String {
    format!(
        "issue_label:{crew}:{tracker}:{scope}:event:{}",
        event_tag(id)
    )
}

/// The label-set proxy's claim of one issue label event: the crew, the tracker and scope, the issue's key, a short
/// hash of the label and a short hash of the issue's whole label set. Those readers give no per-label event time, so
/// the label set is the event: an edit that leaves the labels alone is inert, adding the label (or any label-set
/// change while it is present) is a new claim, and a removal and re-add returns to a set already claimed and is not a
/// new event. A claim row has no length limit, so the scope and key are kept whole here; the shorter start key below
/// hashes them. The key and label set are untrusted outside text and are only an identity: neither reaches a prompt.
fn issue_label_claim(
    crew: &str,
    tracker: &str,
    scope: &str,
    key: &str,
    label: &str,
    label_set: &str,
) -> String {
    format!(
        "issue_label:{crew}:{tracker}:{scope}:{key}:{}:{label_set}",
        event_tag(label)
    )
}

/// A short hash of an issue's whole label set, for the claim identity. Names are sorted and de-duplicated and each is
/// framed by its character count, so two different sets cannot hash alike by running two names together.
pub(in crate::crew) fn label_set_tag(labels: &[IssueLabel]) -> String {
    let mut names: Vec<&str> = labels.iter().map(|label| label.name.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    let mut framed = String::new();
    for name in names {
        framed.push_str(&name.chars().count().to_string());
        framed.push(':');
        framed.push_str(name);
    }
    crate::util::sha256_hex(framed.as_bytes())[..16].to_owned()
}

/// The start key's event part for one issue label: hashes of the scope, the issue's key and the stored label, never
/// their text. It keeps the held row's `<crew>:<event>` key inside its 128 characters whatever the tracker's scope
/// and key look like, and the label is the person's own stored setting, not event text.
fn issue_label_event(scope: &str, key: &str, label: &str) -> String {
    format!(
        "issue_label:{}:{}:{}",
        event_tag(scope),
        event_tag(key),
        event_tag(label)
    )
}
