//! Deterministic variant-runner test double shared by the comparison tests.
//! Not real execution: the real browser runner is exercised separately.

use super::*;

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
    /// A slow first base replay so a comparison can exceed a one-second Reality time budget.
    SlowOverrun,
    /// The runner offers only one generated schedule (baseline), so the reversed default is
    /// unavailable.
    SingleSchedule,
    /// The runner omits the observed tree for variant requests.
    MissingTree,
    /// The runner omits the original build stamp from an otherwise valid observed tree.
    MissingBuildStamp,
    /// A reports a build stamp whose digest does not match the observed tree.
    MismatchedBuildStamp,
    /// A reports a build stamp whose builder is malformed.
    MalformedBuilder,
    /// The runner reports a dirty candidate tree.
    DirtyTree,
    /// A reports a commit other than its frozen candidate revision.
    MismatchedTree,
    /// A reports a different tree on its second call than on its first.
    ShiftingTree,
    /// A fails its first replay and then errors before the fresh repeats finish.
    MismatchThenError,
    /// A and B differ observably while the combined version fails repeatably.
    InteractionQuestion,
    /// A and B differ observably while the combined version is unstable/inconclusive.
    UnstableCombinedQuestion,
    /// The combined slot reports the same commit/tree as A.
    DuplicateTree,
    /// A and B report the same physical workspace path.
    SameWorkspace,
    /// The combined slot fails with raw page prose and a secret in its diagnostic.
    LeakyCombined,
    MismatchPlain,
}

/// A deterministic variant runner: different slots observe different recorded frames, and the
/// request's variant slot decides which build was observed.
/// Real git identities and physical workspaces for integration tests. The test double still
/// supplies the observed frames; real execution is the browser runner's separate spec.
#[derive(Clone, Debug)]
pub(super) struct RealTree {
    pub commit: String,
    pub tree: String,
    pub workspace: String,
}

#[derive(Clone, Debug)]
pub(super) struct RealTrees {
    pub base: RealTree,
    pub a: RealTree,
    pub b: RealTree,
    pub combined: RealTree,
}

pub(super) struct VariantRunner {
    mode: Mode,
    variants: bool,
    calls: Mutex<HashMap<String, u32>>,
    fixture_digest: String,
    real_trees: Option<RealTrees>,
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
            real_trees: None,
        })
    }

    pub(super) fn with_real_trees(mut self: Arc<Self>, trees: RealTrees) -> Arc<Self> {
        // Only called before the runner is shared with a comparison; use a fresh Arc.
        let mut runner = VariantRunner {
            mode: self.mode,
            variants: self.variants,
            calls: Mutex::new(HashMap::new()),
            fixture_digest: self.fixture_digest.clone(),
            real_trees: Some(trees),
        };
        let _ = &mut self;
        let _ = &mut runner;
        Arc::new(runner)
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
        let (mut commit, mut tree, mut workspace, mut clean) = if let Some(real) = &self.real_trees
        {
            let real = match slot {
                "base" => &real.base,
                "a" => &real.a,
                "b" => &real.b,
                _ => &real.combined,
            };
            (
                real.commit.clone(),
                real.tree.clone(),
                real.workspace.clone(),
                true,
            )
        } else {
            let commit = match slot {
                "base" => BASE_COMMIT,
                "a" => A_COMMIT,
                "b" => B_COMMIT,
                _ => COMBINED_COMMIT,
            };
            (
                commit.to_owned(),
                fake_object_id(&format!("tree:{commit}")),
                format!("/tmp/cx-workspace/{slot}"),
                true,
            )
        };
        match self.mode {
            Mode::MissingTree => return None,
            Mode::DirtyTree => clean = false,
            Mode::MismatchedTree if slot == "a" => {
                commit = UNEXPECTED_COMMIT.to_owned();
                tree = fake_object_id(&format!("tree:{commit}"));
            }
            Mode::ShiftingTree if slot == "a" && call > 1 => {
                tree = fake_object_id("tree:shifted-a");
            }
            Mode::DuplicateTree if slot == "combined" => {
                commit = A_COMMIT.to_owned();
                tree = fake_object_id(&format!("tree:{commit}"));
                workspace = "/tmp/cx-workspace/combined".to_owned();
            }
            Mode::SameWorkspace if slot == "a" || slot == "b" => {
                workspace = "/tmp/cx-workspace/shared".to_owned();
            }
            _ => {}
        }
        let tree_digest = fake_tree_digest(&commit);
        let build_stamp = match self.mode {
            Mode::MissingBuildStamp => None,
            Mode::MismatchedBuildStamp => Some(RunnerBuildStamp {
                builder: "fake-builder".into(),
                tree_digest: "0".repeat(64),
                tree: tree.clone(),
                commit: commit.clone(),
            }),
            Mode::MalformedBuilder => Some(RunnerBuildStamp {
                builder: "bad\nbuilder".into(),
                tree_digest: tree_digest.clone(),
                tree: tree.clone(),
                commit: commit.clone(),
            }),
            _ => Some(RunnerBuildStamp {
                builder: "fake-builder".into(),
                tree_digest: tree_digest.clone(),
                tree: tree.clone(),
                commit: commit.clone(),
            }),
        };
        Some(RunnerTree {
            commit: commit.clone(),
            tree,
            tree_digest,
            clean,
            workspace,
            binary_digest: "b".repeat(64),
            ui_digest: "u".repeat(64),
            build_stamp,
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
            Mode::Slow | Mode::SlowOverrun => Frames::Pass,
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
            Mode::SameWorkspace => match slot {
                "a" => Frames::Blank,
                "b" => Frames::Labelled,
                _ => Frames::Pass,
            },
            Mode::MissingTree
            | Mode::MissingBuildStamp
            | Mode::MismatchedBuildStamp
            | Mode::MalformedBuilder
            | Mode::DirtyTree
            | Mode::MismatchedTree
            | Mode::ShiftingTree => Frames::Pass,
            Mode::MismatchThenError => match slot {
                "a" => Frames::Mismatch,
                _ => Frames::Pass,
            },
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
        if matches!(self.mode, Mode::SlowOverrun) && slot == "base" && call == 1 {
            tokio::time::sleep(Duration::from_millis(1_300)).await;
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
        if matches!(self.mode, Mode::MismatchThenError) && slot == "a" && call > 1 {
            return Err(RunnerFailure {
                reason: "The candidate runner failed after its first replay.".into(),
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

/// A deterministic 40-hex object id derived from a label, for fake git trees.
fn fake_object_id(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        out.push_str(&format!("{byte:02x}"));
    }
    while out.len() < 40 {
        out.push('0');
    }
    out.truncate(40);
    out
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
        mutation_boundary: false,
    }]
}
