//! Visible frames and observable differences for a paired decision replay.

use serde::{Deserialize, Serialize};

use super::judge::{Observation, Sample};

/// A choice carries bounded recorded traces; beyond this the comparison is inconclusive instead of
/// persisting an unbounded question or letting the card grow with every observed frame.
pub const MAX_DECISION_FRAMES: usize = 128;

/// What a user can actually see in one sampled frame. Timing, sample sequence,
/// phase names and the runner's completion flag are not visible, so two fixes
/// that differ only in timing are not observably different.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VisibleFrame {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(default)]
    pub actions: Vec<String>,
    pub loading: bool,
}

/// A fix label and its visible state sequence, consecutive duplicates folded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Trace {
    pub label: String,
    pub frames: Vec<VisibleFrame>,
}

/// The first observable state where two valid fixes differ. `None` means one
/// trace ended before the other.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ObservableDifference {
    pub index: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first: Option<VisibleFrame>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub second: Option<VisibleFrame>,
}

/// Normalizes an observation into visible states: ordered by sample sequence,
/// consecutive duplicates folded, timing and runner metadata dropped and enabled
/// action targets reduced to a sorted set.
pub fn visible_trace(observation: &Observation) -> Vec<VisibleFrame> {
    let mut frames: Vec<VisibleFrame> = Vec::new();
    for sample in observation.ordered() {
        let frame = visible_frame(sample);
        if frames.last() != Some(&frame) {
            frames.push(frame);
        }
    }
    frames
}

fn visible_frame(sample: &Sample) -> VisibleFrame {
    let mut actions: Vec<String> = sample
        .actions
        .iter()
        .map(|action| action.trim().to_owned())
        .filter(|action| !action.is_empty())
        .collect();
    actions.sort();
    actions.dedup();
    VisibleFrame {
        selected: sample.selected.clone(),
        detail: sample.detail.clone(),
        body: sample.body.clone(),
        actions,
        loading: sample.loading,
    }
}

pub(super) fn first_difference(
    first: &[VisibleFrame],
    second: &[VisibleFrame],
) -> Option<ObservableDifference> {
    let length = first.len().max(second.len());
    for index in 0..length {
        let left = first.get(index);
        let right = second.get(index);
        if left != right {
            return Some(ObservableDifference {
                index,
                first: left.cloned(),
                second: right.cloned(),
            });
        }
    }
    None
}
