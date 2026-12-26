//! Decode timing uses only comparable cumulative readings within one run.

use std::collections::BTreeMap;

use crate::error::Result;
use crate::store::Store;

#[derive(Default)]
struct Window {
    row_id: i64,
    first: Option<(i128, u64)>,
    last: Option<(i128, u64)>,
    last_time: Option<i128>,
    last_output: Option<u64>,
    discontinuous: bool,
}

impl Window {
    fn observe(&mut self, id: i64, at: &str, output: Option<u64>) {
        // A partial final reading can still be the ledger winner for this stream.
        self.row_id = id;
        let nanos = time::OffsetDateTime::parse(at, &time::format_description::well_known::Rfc3339)
            .ok()
            .map(|time| time.unix_timestamp_nanos());
        // Either field alone can disprove continuity. Only a pair can time a window.
        if let Some(time) = nanos {
            self.discontinuous |= self.last_time.replace(time).is_some_and(|last| time < last);
        }
        if let Some(count) = output {
            self.discontinuous |= self
                .last_output
                .replace(count)
                .is_some_and(|last| count < last);
        }
        if let Some(sample) = nanos.zip(output) {
            self.first.get_or_insert(sample);
            self.last = Some(sample);
        }
    }

    fn measurement(self) -> Option<(i64, (u64, f64))> {
        let (start, first) = self.first?;
        let (end, last) = self.last?;
        if self.discontinuous || end <= start {
            return None;
        }
        Some((
            self.row_id,
            (last - first, (end - start) as f64 / 1_000_000_000.0),
        ))
    }
}

/// Match the ledger's billable account, harness, session and attempt identity.
/// A session may span runs, but the time between runs is not decode time.
/// Key the result by the final row so only effective ledger winners contribute.
pub(super) fn windows(store: &Store, since: Option<&str>) -> Result<BTreeMap<i64, (u64, f64)>> {
    let mut streams = BTreeMap::new();
    for row in store.usage_requests_iter(since) {
        let row = row?;
        if row.operation != "billable" || row.semantics != "cumulative" {
            continue;
        }
        let Some(run) = row.run.filter(|id| !id.trim().is_empty()) else {
            continue;
        };
        let session = row.session.filter(|id| !id.trim().is_empty());
        let key = (run, row.account, row.harness, session, row.attempt);
        streams.entry(key).or_insert_with(Window::default).observe(
            row.id,
            &row.at,
            row.output_tokens,
        );
    }
    Ok(streams
        .into_values()
        .filter_map(Window::measurement)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::Window;

    #[test]
    fn partial_snapshots_still_expose_a_counter_reset_or_clock_reversal() {
        for (at, output) in [
            ("invalid", Some(5)),
            ("2026-06-01T00:00:00Z", None),
            ("invalid", Some(150)),
            ("2026-06-01T00:00:04Z", None),
        ] {
            let mut window = Window::default();
            window.observe(1, "2026-06-01T00:00:01Z", Some(100));
            window.observe(2, at, output);
            window.observe(3, "2026-06-01T00:00:03Z", Some(120));
            assert_eq!(window.measurement(), None, "{at} {output:?}");
        }
    }

    #[test]
    fn partial_winner_keeps_the_last_paired_endpoint_and_owns_the_measurement() {
        let mut window = Window::default();
        window.observe(1, "2026-06-01T00:00:01Z", Some(100));
        window.observe(2, "2026-06-01T00:00:03Z", Some(120));
        window.observe(3, "2026-06-01T00:00:04Z", None);
        window.observe(4, "invalid", Some(130));
        assert_eq!(window.measurement(), Some((4, (20, 2.0))));
    }
}
