//! Measurements for #1864. Keep the evidence for one finding separate from
//! the blocking rule for repeated reports in the same lane and file.
use orbyn_contracts::{GateDecision, ResultUsage};
use serde_json::{Value, json};

pub(super) fn finding_checks(
    decision: Option<GateDecision>,
    confirmed_place: bool,
    waiting: impl FnOnce() -> bool,
) -> (&'static str, &'static str) {
    let own = match decision {
        Some(GateDecision::Confirmed) => "confirmed",
        Some(_) => "unconfirmed",
        None if waiting() => "pending",
        None => "unchecked",
    };
    let effective = if decision.is_none() && confirmed_place {
        "confirmed"
    } else {
        own
    };
    (own, effective)
}

#[derive(Default)]
struct Reading {
    total: Option<u64>,
    reported_runs: u64,
}

impl Reading {
    fn record(&mut self, value: Option<u64>) {
        if let Some(value) = value {
            self.total = Some(self.total.unwrap_or(0).saturating_add(value));
            self.reported_runs += 1;
        }
    }
}

/// Count each stored field independently. Input from one result and output
/// from another do not constitute a complete token measurement.
#[derive(Default)]
pub(super) struct LaneCost {
    runs: u64,
    turns: Reading,
    minutes: Reading,
    tokens_in: Reading,
    tokens_out: Reading,
}

impl LaneCost {
    pub(super) fn record(&mut self, usage: Option<&ResultUsage>) {
        self.runs += 1;
        if let Some(usage) = usage {
            self.turns.record(usage.turns);
            self.minutes.record(usage.minutes);
            self.tokens_in.record(usage.tokens_in);
            self.tokens_out.record(usage.tokens_out);
        }
    }

    pub(super) fn row(usage: Option<&ResultUsage>) -> Value {
        let mut run = Self::default();
        run.record(usage);
        run.fields()
    }

    fn fields(&self) -> Value {
        json!({
            "runs": self.runs,
            "turns": self.turns.total,
            "minutes": self.minutes.total,
            "tokens_in": self.tokens_in.total,
            "tokens_out": self.tokens_out.total,
            "tokens_reported": self.tokens_in.total.is_some() || self.tokens_out.total.is_some(),
        })
    }

    pub(super) fn value(&self) -> Value {
        let mut total = self.fields();
        total["reported_runs"] = json!({
            "turns": self.turns.reported_runs,
            "minutes": self.minutes.reported_runs,
            "tokens_in": self.tokens_in.reported_runs,
            "tokens_out": self.tokens_out.reported_runs,
        });
        total
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inherited_confirmation_is_not_an_independent_check() {
        assert_eq!(
            finding_checks(None, true, || false),
            ("unchecked", "confirmed")
        );
        assert_eq!(
            finding_checks(None, true, || true),
            ("pending", "confirmed")
        );
        assert_eq!(finding_checks(None, false, || true), ("pending", "pending"));
        assert_eq!(
            finding_checks(Some(GateDecision::Confirmed), false, || false),
            ("confirmed", "confirmed")
        );
        assert_eq!(
            finding_checks(Some(GateDecision::Unconfirmed), true, || false),
            ("unconfirmed", "unconfirmed")
        );
    }

    #[test]
    fn zero_partial_and_missing_usage_stay_distinct() {
        let mut cost = LaneCost::default();
        assert_eq!(cost.value()["runs"], 0);
        cost.record(None);
        assert_eq!(cost.value()["tokens_reported"], false);
        assert!(cost.value()["minutes"].is_null());
        let mut usage = ResultUsage {
            turns: Some(1),
            minutes: Some(0),
            tokens_in: Some(0),
            tokens_out: None,
            cost_micros: None,
        };
        let row = LaneCost::row(Some(&usage));
        assert_eq!(row["tokens_in"], 0);
        assert!(row["tokens_out"].is_null());
        assert_eq!(row["tokens_reported"], true);
        cost.record(Some(&usage));
        usage.tokens_in = None;
        usage.tokens_out = Some(17);
        cost.record(Some(&usage));
        assert_eq!(
            cost.value(),
            json!({
                "runs": 3, "turns": 2, "minutes": 0, "tokens_in": 0, "tokens_out": 17,
                "tokens_reported": true,
                "reported_runs": {"turns": 2, "minutes": 2, "tokens_in": 1, "tokens_out": 1}
            })
        );
    }
}
