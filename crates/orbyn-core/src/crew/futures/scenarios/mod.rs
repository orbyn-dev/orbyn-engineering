//! Replay only the built-in settings models. Reports describe those models, never
//! changes to the user's repository or results from a live provider.
use std::time::{Duration, Instant};

use orbyn_contracts::{FuturesBehavior, FuturesFixture, FuturesOperation};
use serde_json::{Value, json};

use super::paradox::{self, Behavior, Fixture, Outcome, Rule, Snapshot, Storage, Value as Setting};

mod combine;
mod rehearse;
mod stress;
#[cfg(test)]
mod tests;

const LIMIT: Duration = Duration::from_secs(60);

pub fn run(operation: &FuturesOperation) -> Result<Value, String> {
    let start = Instant::now();
    let mut report = match operation {
        FuturesOperation::Rehearse { fixture } => rehearse::compare(model(*fixture)),
        FuturesOperation::Combine { fixture, behaviors } => {
            combine::synthesize(model(*fixture), behaviors)?
        }
        FuturesOperation::Stress { fixture } => stress::probe(model(*fixture)),
        FuturesOperation::Paradox { .. } => {
            return Err("Use the Paradox replay for this operation.".into());
        }
    };
    let elapsed = start.elapsed();
    if elapsed >= LIMIT {
        report = json!({"outcome":"inconclusive", "reason":"The local replay exceeded its time budget."});
    }
    report["fixture"] = json!(match operation {
        FuturesOperation::Rehearse { fixture }
        | FuturesOperation::Combine { fixture, .. }
        | FuturesOperation::Stress { fixture }
        | FuturesOperation::Paradox { fixture } => fixture,
    });
    report["scope"] = json!("Synthetic settings model only");
    report["elapsedMicros"] = json!(elapsed.as_micros());
    report["limitMs"] = json!(LIMIT.as_millis());
    report["providerCalls"] = json!(0);
    Ok(report)
}

pub(crate) fn model(fixture: FuturesFixture) -> Fixture {
    match fixture {
        FuturesFixture::Theme => Fixture::theme(),
        FuturesFixture::Notifications => Fixture::notifications(),
        FuturesFixture::Permissions => Fixture::permissions(),
    }
}
