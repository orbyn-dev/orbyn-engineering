use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{
    ComparisonCandidate, ComparisonClassification, ComparisonDecisionOutcome, ComparisonStart,
    ComparisonState, ComparisonVariant, ComparisonVersionStatus, CounterexampleComparisonView,
    CounterexampleFixture, CounterexampleSample, CounterexampleScenario, RunnerCapabilities,
    RunnerFixture, RunnerIdentity, RunnerRequest, RunnerResponse, RunnerTree, ScenarioCache,
    ScenarioDraft, ScenarioItem, ScenarioRule, ScenarioSpec, ScenarioStep, ScheduleOutcome,
    ViolationKind,
};
use tokio::sync::watch;

use super::super::{RunnerFailure, ScenarioRunner, fixture_digest};
use crate::{Core, CoreConfig, crew::fixtures, error::CoreError, testing::TempDir};

mod binding;
mod decisions;
mod safety;
mod variants;

pub(super) fn open(data: &Path) -> Arc<Core> {
    let mut config = CoreConfig::new(data.to_owned(), "http://127.0.0.1:1".into());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    Arc::new(Core::open(config).unwrap())
}

pub(super) fn spec() -> ScenarioSpec {
    ScenarioSpec {
        fixture: CounterexampleFixture::ReviewsSwitchIdentity,
        items: vec![
            ScenarioItem {
                key: "old".into(),
                label: "#41".into(),
                title: "First layer".into(),
            },
            ScenarioItem {
                key: "new".into(),
                label: "#42".into(),
                title: "Second layer".into(),
            },
        ],
        rule: ScenarioRule::Identity,
        steps: vec![
            ScenarioStep::Open,
            ScenarioStep::Select { item: "old".into() },
            ScenarioStep::Select { item: "new".into() },
        ],
        cache: ScenarioCache::Cold,
    }
}

pub(super) fn draft(title: &str) -> ScenarioDraft {
    ScenarioDraft {
        title: title.into(),
        spec: spec(),
        thread_id: None,
        message_id: None,
        decision_id: None,
    }
}

pub(super) fn setup() -> (TempDir, Arc<Core>, String) {
    let dir = TempDir::new();
    let core = open(dir.path());
    let project = fixtures::project(
        &core,
        &dir.path().to_string_lossy(),
        "Counterexamples",
        false,
    );
    core.store.trust_project(&project.id, "test").unwrap();
    (dir, core, project.id)
}

pub(super) fn create(core: &Arc<Core>, project: &str) -> CounterexampleScenario {
    core.crew_counterexample_create(project, draft("Switching reviews keeps the detail"), true)
        .unwrap()
}

pub(super) fn thread(core: &Arc<Core>, dir: &TempDir, project: &str) -> orbyn_contracts::Thread {
    fixtures::thread(
        core,
        fixtures::ThreadSeed::new(
            project,
            "Chief reviews",
            "codex",
            &dir.path().to_string_lossy(),
        ),
    )
}

pub(super) fn candidate(id: &str, label: &str, path: &str) -> ComparisonCandidate {
    ComparisonCandidate {
        id: id.into(),
        label: label.into(),
        paths: vec![path.into()],
        behaviors: vec!["reviews.identity".into()],
        // The variant double reports fixed commits per slot; candidates default to them so
        // ordinary comparisons bind their observed trees. Tests can override a revision.
        revision: Some(
            match id {
                "bot-a" | "bot-0" => "a-commit",
                "bot-b" | "bot-1" => "b-commit",
                other => {
                    return ComparisonCandidate {
                        id: id.into(),
                        label: label.into(),
                        paths: vec![path.into()],
                        behaviors: vec!["reviews.identity".into()],
                        revision: Some(format!("{other}-unused")),
                    };
                }
            }
            .into(),
        ),
    }
}

pub(super) fn candidates() -> Vec<ComparisonCandidate> {
    vec![
        candidate(
            "bot-a",
            "Blank while loading",
            "web/src/features/reviews/List.tsx",
        ),
        candidate(
            "bot-b",
            "Keep #41, labelled",
            "web/src/features/reviews/Detail.tsx",
        ),
    ]
}

pub(super) fn start_body(scenario: &CounterexampleScenario) -> ComparisonStart {
    ComparisonStart {
        scenario_id: scenario.id.clone(),
        digest: scenario.digest.clone(),
        candidates: candidates(),
        schedule_id: None,
        question: None,
        finding_id: None,
        thread_id: None,
    }
}

pub(super) async fn wait_comparison(
    core: &Arc<Core>,
    project: &str,
    id: &str,
) -> CounterexampleComparisonView {
    for _ in 0..4000 {
        let view = core
            .crew_counterexample_comparison(project, id)
            .await
            .unwrap();
        if view.comparison.state != ComparisonState::Running {
            return view;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("the Counterexamples comparison did not finish");
}

pub(super) async fn wait_run(
    core: &Arc<Core>,
    project: &str,
    id: &str,
) -> orbyn_contracts::CounterexampleRun {
    for _ in 0..4000 {
        let run = core.crew_counterexample_run(project, id).unwrap();
        if !matches!(
            run.status,
            orbyn_contracts::RunStatus::Running | orbyn_contracts::RunStatus::Proposed
        ) {
            return run;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("the Counterexamples run did not finish");
}

pub(super) fn initial(first: &str) -> CounterexampleSample {
    CounterexampleSample {
        seq: 0,
        t_ms: 0,
        phase: "idle".into(),
        selected: Some(first.into()),
        detail: Some(first.into()),
        body: Some(first.into()),
        actions: vec![first.into()],
        loading: false,
        completed: false,
    }
}

pub(super) fn blank(target: &str, seq: u32) -> CounterexampleSample {
    CounterexampleSample {
        seq,
        t_ms: u64::from(seq) * 16,
        phase: "switching".into(),
        selected: Some(target.into()),
        detail: None,
        body: None,
        actions: Vec::new(),
        loading: true,
        completed: false,
    }
}

pub(super) fn labelled(target: &str, shown: &str, seq: u32) -> CounterexampleSample {
    CounterexampleSample {
        seq,
        t_ms: u64::from(seq) * 16,
        phase: "switching".into(),
        selected: Some(target.into()),
        detail: Some(shown.into()),
        body: Some(shown.into()),
        actions: Vec::new(),
        loading: true,
        completed: false,
    }
}

pub(super) fn mismatch(target: &str, previous: &str, seq: u32) -> CounterexampleSample {
    CounterexampleSample {
        seq,
        t_ms: u64::from(seq) * 16,
        phase: "switching".into(),
        selected: Some(target.into()),
        detail: Some(target.into()),
        body: Some(previous.into()),
        actions: vec![previous.into()],
        loading: false,
        completed: false,
    }
}

pub(super) fn settled(target: &str, seq: u32) -> CounterexampleSample {
    CounterexampleSample {
        seq,
        t_ms: u64::from(seq) * 16,
        phase: "settled".into(),
        selected: Some(target.into()),
        detail: Some(target.into()),
        body: Some(target.into()),
        actions: vec![target.into()],
        loading: false,
        completed: true,
    }
}

#[derive(Clone, Copy)]
enum Frames {
    Pass,
    Blank,
    Labelled,
    Mismatch,
}

fn build(kind: Frames, first: &str, target: &str) -> Vec<CounterexampleSample> {
    match kind {
        Frames::Pass => vec![initial(first), settled(target, 2)],
        Frames::Blank => vec![initial(first), blank(target, 1), settled(target, 2)],
        Frames::Labelled => vec![
            initial(first),
            labelled(target, first, 1),
            settled(target, 2),
        ],
        Frames::Mismatch => vec![
            initial(first),
            mismatch(target, first, 1),
            settled(target, 2),
        ],
    }
}

#[derive(Clone, Copy)]
pub(super) enum Mode {
    TwoValidFixes,
    Interaction,
    PreExisting,
    Policy,
    ErrorCombined,
    UnstableCombined,
    /// A passes its first replay and then fails every fresh repeat; B stays a valid labelled loading fix.
    UnstableA,
    /// A reports raw repository prose where only scenario item keys are allowed.
    RawTextA,
    /// Every slot passes, after a short delay so a live comparison can be observed.
    Slow,
    /// The runner offers only one generated schedule (baseline), so the reversed default is
    /// unavailable.
    SingleSchedule,
    /// The runner omits the observed tree for variant requests.
    MissingTree,
    /// The runner reports a dirty candidate tree.
    DirtyTree,
    /// A reports a commit other than its frozen candidate revision.
    MismatchedTree,
    /// A reports a different tree on its second call than on its first.
    ShiftingTree,
    /// A and B differ observably while the combined version fails repeatably.
    InteractionQuestion,
    /// A and B differ observably while the combined version is unstable/inconclusive.
    UnstableCombinedQuestion,
    /// The combined slot reports the same commit/tree as A.
    DuplicateTree,
    /// The combined slot fails with raw page prose and a secret in its diagnostic.
    LeakyCombined,
    MismatchPlain,
}

/// A deterministic variant runner: different slots observe different recorded frames, and the
/// request's variant slot decides which build was observed.
pub(super) struct VariantRunner {
    mode: Mode,
    variants: bool,
    calls: Mutex<HashMap<String, u32>>,
    fixture_digest: String,
}

impl VariantRunner {
    pub(super) fn new(mode: Mode) -> Arc<Self> {
        Self::with_variants(mode, true)
    }

    pub(super) fn with_variants(mode: Mode, variants: bool) -> Arc<Self> {
        Arc::new(Self {
            mode,
            variants,
            calls: Mutex::new(HashMap::new()),
            fixture_digest: fixture_digest(CounterexampleFixture::ReviewsSwitchIdentity).into(),
        })
    }

    pub(super) fn calls(&self, slot: &str) -> u32 {
        self.calls.lock().unwrap().get(slot).copied().unwrap_or(0)
    }

    fn identity(&self) -> RunnerIdentity {
        RunnerIdentity {
            name: "fake-variant-runner".into(),
            version: "1".into(),
            digest: "r".repeat(64),
        }
    }

    fn caps(&self) -> RunnerCapabilities {
        RunnerCapabilities {
            name: "fake-variant-runner".into(),
            version: "1".into(),
            digest: "r".repeat(64),
            fixtures: vec![RunnerFixture {
                fixture: CounterexampleFixture::ReviewsSwitchIdentity,
                version: "1".into(),
                digest: self.fixture_digest.clone(),
            }],
            max_schedules: if matches!(self.mode, Mode::SingleSchedule) {
                1
            } else {
                8
            },
            budget_ms: 120_000,
            supports_variants: self.variants,
        }
    }

    fn observed_tree(&self, slot: &str, call: u32) -> Option<RunnerTree> {
        let base_commit = match slot {
            "base" => "base-commit",
            "a" => "a-commit",
            "b" => "b-commit",
            _ => "combined-commit",
        };
        let (commit, clean) = match self.mode {
            Mode::MissingTree => return None,
            Mode::DirtyTree => (base_commit, false),
            Mode::MismatchedTree if slot == "a" => ("unexpected-commit", true),
            Mode::ShiftingTree if slot == "a" && call > 1 => ("a-commit-2", true),
            Mode::DuplicateTree if slot == "combined" => ("a-commit", true),
            _ => (base_commit, true),
        };
        Some(RunnerTree {
            commit: commit.into(),
            tree_digest: fake_tree_digest(commit),
            clean,
            binary_digest: "b".repeat(64),
            ui_digest: "u".repeat(64),
        })
    }

    fn frames(
        &self,
        slot: &str,
        first: &str,
        target: &str,
        call: u32,
    ) -> Vec<CounterexampleSample> {
        let kind = match self.mode {
            Mode::TwoValidFixes => match slot {
                "a" => Frames::Blank,
                "b" => Frames::Labelled,
                _ => Frames::Pass,
            },
            Mode::Interaction => match slot {
                "a" | "b" => Frames::Blank,
                "combined" => Frames::Mismatch,
                _ => Frames::Pass,
            },
            Mode::PreExisting => match slot {
                "base" => Frames::Mismatch,
                "a" => Frames::Blank,
                "b" => Frames::Labelled,
                _ => Frames::Pass,
            },
            Mode::Policy => match slot {
                "b" | "combined" => Frames::Mismatch,
                "a" => Frames::Blank,
                _ => Frames::Pass,
            },
            Mode::UnstableCombined => match slot {
                "combined" if call == 1 => Frames::Mismatch,
                _ => Frames::Pass,
            },
            Mode::UnstableA => match slot {
                "a" if call > 1 => Frames::Mismatch,
                "b" => Frames::Labelled,
                _ => Frames::Pass,
            },
            Mode::RawTextA => Frames::Pass,
            Mode::Slow => Frames::Pass,
            Mode::SingleSchedule => match slot {
                "a" => Frames::Blank,
                "b" => Frames::Labelled,
                _ => Frames::Pass,
            },
            Mode::InteractionQuestion => match slot {
                "a" => Frames::Blank,
                "b" => Frames::Labelled,
                "combined" => Frames::Mismatch,
                _ => Frames::Pass,
            },
            Mode::UnstableCombinedQuestion => match slot {
                "a" => Frames::Blank,
                "b" => Frames::Labelled,
                "combined" if call == 1 => Frames::Mismatch,
                _ => Frames::Pass,
            },
            Mode::DuplicateTree => match slot {
                "a" => Frames::Blank,
                "b" => Frames::Labelled,
                _ => Frames::Pass,
            },
            Mode::MissingTree | Mode::DirtyTree | Mode::MismatchedTree | Mode::ShiftingTree => {
                Frames::Pass
            }
            Mode::LeakyCombined => Frames::Pass,
            Mode::ErrorCombined => Frames::Pass,
            Mode::MismatchPlain => match slot {
                "plain" => Frames::Mismatch,
                _ => Frames::Pass,
            },
        };
        build(kind, first, target)
    }
}

#[async_trait]
impl ScenarioRunner for VariantRunner {
    async fn capabilities(&self) -> std::result::Result<RunnerCapabilities, RunnerFailure> {
        Ok(self.caps())
    }

    async fn run(
        &self,
        request: &RunnerRequest,
        _timeout: Duration,
        _cancel: watch::Receiver<bool>,
    ) -> std::result::Result<RunnerResponse, RunnerFailure> {
        let slot = match &request.variant {
            Some(variant) => match variant.slot {
                ComparisonVariant::Base => "base",
                ComparisonVariant::A => "a",
                ComparisonVariant::B => "b",
                ComparisonVariant::Combined => "combined",
            },
            None => "plain",
        };
        let call = {
            let mut calls = self.calls.lock().unwrap();
            let entry = calls.entry(slot.to_owned()).or_insert(0);
            *entry += 1;
            *entry
        };
        if matches!(self.mode, Mode::Slow) && call == 1 {
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        if matches!(self.mode, Mode::ErrorCombined) && slot == "combined" {
            return Err(RunnerFailure {
                reason: "The combined build did not start.".into(),
                timed_out: false,
            });
        }
        if matches!(self.mode, Mode::LeakyCombined) && slot == "combined" {
            return Err(RunnerFailure {
                reason: "runner stderr: raw page prose sk-abcdefghijklmnopqrstuvwxyz1234567890\nsecond raw line".into(),
                timed_out: false,
            });
        }
        let selected: Vec<&str> = request
            .schedule
            .steps
            .iter()
            .filter_map(|step| match step {
                ScenarioStep::Select { item } => Some(item.as_str()),
                _ => None,
            })
            .collect();
        let first = selected.first().copied().unwrap_or("old");
        let target = selected.last().copied().unwrap_or("new");
        Ok(RunnerResponse {
            ok: true,
            runner: self.identity(),
            fixture: request.fixture,
            fixture_digest: self.fixture_digest.clone(),
            error: None,
            completed: true,
            samples: if matches!(self.mode, Mode::RawTextA) && slot == "a" {
                hostile_samples()
            } else {
                self.frames(slot, first, target, call)
            },
            duration_ms: 12,
            observed_tree: self.observed_tree(slot, call),
        })
    }
}

/// A deterministic 64-hex digest per observed commit, so distinct slots have distinct trees.
fn fake_tree_digest(commit: &str) -> String {
    let mut out = String::new();
    for byte in commit.bytes() {
        out.push_str(&format!("{byte:02x}"));
    }
    while out.len() < 64 {
        out.push('0');
    }
    out.truncate(64);
    out
}

/// What a malformed or modified variant runner might send: repository prose where only a
/// scenario item key is allowed. The comparison path must reject it before judging or persisting.
fn hostile_samples() -> Vec<CounterexampleSample> {
    vec![CounterexampleSample {
        seq: 0,
        t_ms: 0,
        phase: "settled".into(),
        selected: Some("old".into()),
        detail: Some("old".into()),
        body: Some("raw repository prose in a comparison".into()),
        actions: vec!["raw repository prose".into()],
        loading: false,
        completed: true,
    }]
}
