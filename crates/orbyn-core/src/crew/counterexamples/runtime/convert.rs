//! Wire-to-engine conversion for one Counterexamples replay.

use orbyn_contracts::{
    Confidence, CounterexampleFixture, CounterexampleSample, CounterexampleScenario, RunnerReply,
    RunnerSchedule, ScenarioCache, ScenarioRule, ScenarioStep, ScheduleOutcome, ScheduleSummary,
    ViolationKind,
};
use orbyn_crew::counterexamples::{
    Budget as EngineBudget, CacheMode, Confidence as EngineConfidence, FixtureKind, Rule,
    Sample as EngineSample, ScenarioItem as EngineItem, ScenarioSpec as EngineSpec,
    ScenarioStep as EngineStep, Schedule, ScheduleResult, Verdict,
    ViolationKind as EngineViolation,
};

pub(crate) struct Executed {
    pub(crate) result: ScheduleResult,
    pub(crate) sample_count: u32,
    pub(crate) duration_ms: u64,
    pub(crate) samples: Vec<CounterexampleSample>,
}

pub(crate) fn engine_fixture(fixture: CounterexampleFixture) -> FixtureKind {
    match fixture {
        CounterexampleFixture::ReviewsSwitchIdentity => FixtureKind::ReviewsSwitchIdentity,
        CounterexampleFixture::IssuesSwitchIdentity => FixtureKind::IssuesSwitchIdentity,
        CounterexampleFixture::InboxDraftPreservation => FixtureKind::InboxDraftPreservation,
        CounterexampleFixture::ChiefModelInheritance => FixtureKind::ChiefModelInheritance,
        CounterexampleFixture::ReviewsSwitchIdentityFixture => {
            FixtureKind::ReviewsSwitchIdentityFixture
        }
    }
}

pub(crate) fn engine_cache(cache: ScenarioCache) -> CacheMode {
    match cache {
        ScenarioCache::Cold => CacheMode::Cold,
        ScenarioCache::Warm => CacheMode::Warm,
    }
}

pub(crate) fn wire_cache(cache: CacheMode) -> ScenarioCache {
    match cache {
        CacheMode::Cold => ScenarioCache::Cold,
        CacheMode::Warm => ScenarioCache::Warm,
    }
}

pub(crate) fn engine_steps(steps: &[ScenarioStep]) -> Vec<EngineStep> {
    steps
        .iter()
        .map(|step| match step {
            ScenarioStep::Open => EngineStep::Open {},
            ScenarioStep::Select { item } => EngineStep::Select { item: item.clone() },
            ScenarioStep::WaitFor { item } => EngineStep::WaitFor { item: item.clone() },
        })
        .collect()
}

pub(crate) fn wire_steps(steps: &[EngineStep]) -> Vec<ScenarioStep> {
    steps
        .iter()
        .map(|step| match step {
            EngineStep::Open {} => ScenarioStep::Open,
            EngineStep::Select { item } => ScenarioStep::Select { item: item.clone() },
            EngineStep::WaitFor { item } => ScenarioStep::WaitFor { item: item.clone() },
        })
        .collect()
}

pub(crate) fn engine_spec(scenario: &CounterexampleScenario, budget: EngineBudget) -> EngineSpec {
    let rule = match scenario.spec.rule {
        ScenarioRule::Identity => Rule::identity(),
        ScenarioRule::Completion => Rule::Completion,
        ScenarioRule::Preservation => Rule::Preservation,
        ScenarioRule::Inheritance => Rule::Inheritance,
    };
    let mut spec = EngineSpec::new(
        scenario.title.clone(),
        engine_fixture(scenario.spec.fixture),
        scenario
            .spec
            .items
            .iter()
            .map(|item| EngineItem {
                key: item.key.clone(),
                label: item.label.clone(),
                title: item.title.clone(),
            })
            .collect(),
        rule,
        engine_steps(&scenario.spec.steps),
        engine_cache(scenario.spec.cache),
    );
    spec.budget = budget;
    spec
}

pub(crate) fn wire_schedule(schedule: &Schedule) -> RunnerSchedule {
    RunnerSchedule {
        id: schedule.id,
        label: schedule.label.clone(),
        steps: wire_steps(&schedule.steps),
        cache: wire_cache(schedule.cache),
        replies: schedule
            .replies
            .iter()
            .map(|reply| RunnerReply {
                item: reply.item.clone(),
                hold_ms: reply.hold_ms,
            })
            .collect(),
        seed: schedule.seed,
    }
}

pub(crate) fn engine_sample(sample: &CounterexampleSample) -> EngineSample {
    EngineSample {
        seq: sample.seq,
        t_ms: sample.t_ms,
        phase: sample.phase.clone(),
        selected: sample.selected.clone(),
        detail: sample.detail.clone(),
        body: sample.body.clone(),
        actions: sample.actions.clone(),
        loading: sample.loading,
        completed: sample.completed,
        mutation_boundary: sample.mutation_boundary,
    }
}

pub(crate) fn wire_sample(sample: &EngineSample) -> CounterexampleSample {
    CounterexampleSample {
        seq: sample.seq,
        t_ms: sample.t_ms,
        phase: sample.phase.clone(),
        selected: sample.selected.clone(),
        detail: sample.detail.clone(),
        body: sample.body.clone(),
        actions: sample.actions.clone(),
        loading: sample.loading,
        completed: sample.completed,
        mutation_boundary: sample.mutation_boundary,
    }
}

pub(crate) fn wire_outcome(verdict: Verdict) -> ScheduleOutcome {
    match verdict {
        Verdict::Pass => ScheduleOutcome::Pass,
        Verdict::Fail => ScheduleOutcome::Fail,
        Verdict::Inconclusive => ScheduleOutcome::Inconclusive,
    }
}

pub(crate) fn wire_violation(kind: EngineViolation) -> ViolationKind {
    match kind {
        EngineViolation::DetailMismatch => ViolationKind::DetailMismatch,
        EngineViolation::BodyMismatch => ViolationKind::BodyMismatch,
        EngineViolation::ActionMismatch => ViolationKind::ActionMismatch,
        EngineViolation::NotCompleted => ViolationKind::NotCompleted,
        EngineViolation::ObserverMissing => ViolationKind::ObserverMissing,
        EngineViolation::FixtureError => ViolationKind::FixtureError,
        EngineViolation::TimedOut => ViolationKind::TimedOut,
    }
}

pub(crate) fn wire_confidence(confidence: EngineConfidence) -> Confidence {
    match confidence {
        EngineConfidence::Repeatable => Confidence::Repeatable,
        EngineConfidence::Unstable => Confidence::Unstable,
        EngineConfidence::Inconclusive => Confidence::Inconclusive,
    }
}

pub(crate) fn summary_for(plan: &Schedule, executed: &Executed) -> ScheduleSummary {
    ScheduleSummary {
        id: plan.id,
        label: plan.label.clone(),
        cache: wire_cache(plan.cache),
        reply_order: plan.reply_order(),
        steps: plan.steps.len() as u32,
        outcome: wire_outcome(executed.result.verdict),
        violation: executed.result.violation.map(wire_violation),
        earliest: executed.result.earliest.as_ref().map(wire_sample),
        reason: executed.result.reason.clone(),
        samples: executed.sample_count,
        duration_ms: executed.duration_ms,
        completed: executed.result.completed,
    }
}
