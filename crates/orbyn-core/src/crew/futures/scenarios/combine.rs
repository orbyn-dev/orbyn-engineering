use super::*;
use FuturesBehavior::{ExplicitOverride, FollowPolicy, ImmediatePolicy, OfflineAccess};

#[derive(Clone, Copy)]
struct Candidate {
    preserve: bool,
    offline: bool,
}

impl Candidate {
    fn observe(self, fixture: &Fixture, online: bool) -> Option<Setting> {
        if !online {
            return self.offline.then_some(fixture.initial_default);
        }
        Some(if self.preserve {
            fixture.initial_default
        } else {
            fixture.future_default
        })
    }

    fn preview(self, fixture: &Fixture) -> Value {
        json!({
            "choice":if self.preserve { ExplicitOverride } else { FollowPolicy },
            "availability":if self.offline { OfflineAccess } else { ImmediatePolicy },
            "afterChange":self.observe(fixture,true),
            "whileDisconnected":self.observe(fixture,false),
        })
    }

    fn check(self, fixture: &Fixture, behavior: FuturesBehavior) -> Value {
        let (online, expected) = match behavior {
            ExplicitOverride => (true, Some(fixture.initial_default)),
            FollowPolicy => (true, Some(fixture.future_default)),
            OfflineAccess => (false, Some(fixture.initial_default)),
            // A disconnected client cannot know the policy, so it must not
            // serve a stale value when immediate enforcement is required.
            ImmediatePolicy => (false, None),
        };
        let actual = self.observe(fixture, online);
        json!({"behavior":behavior, "online":online, "expected":expected, "actual":actual, "passed":actual==expected})
    }
}

pub(super) fn synthesize(fixture: Fixture, behaviors: &[FuturesBehavior]) -> Result<Value, String> {
    if !(2..=4).contains(&behaviors.len())
        || behaviors
            .iter()
            .enumerate()
            .any(|(i, b)| behaviors[..i].contains(b))
    {
        return Err("Choose two to four distinct behaviors.".into());
    }
    let a = Candidate {
        preserve: true,
        offline: false,
    };
    let b = Candidate {
        preserve: false,
        offline: true,
    };
    let previews = [a.preview(&fixture), b.preview(&fixture)];
    let conflict = if behaviors.contains(&OfflineAccess) && behaviors.contains(&ImmediatePolicy) {
        Some((
            "The client is offline when the policy changes. Serve cached data or wait for the new policy?",
            OfflineAccess,
            ImmediatePolicy,
        ))
    } else if behaviors.contains(&ExplicitOverride) && behaviors.contains(&FollowPolicy) {
        Some((
            "The saved override and the new organization default differ. Which should apply?",
            ExplicitOverride,
            FollowPolicy,
        ))
    } else {
        None
    };
    if let Some((reason, left, right)) = conflict {
        return Ok(json!({
            "outcome":"decision", "reason":reason, "previews":previews, "behaviors":behaviors,
            "patch":null, "checks":[],
            "counterexample":{
                "initial":fixture.initial_default, "newPolicy":fixture.future_default,
                "steps":["Save an explicit choice", if left == OfflineAccess { "Disconnect" } else { "Stay online" }, "Change the organization default", "Read the setting"],
                "requirements":[a.check(&fixture,left), a.check(&fixture,right)]
            }
        }));
    }
    let merged = Candidate {
        preserve: behaviors.contains(&ExplicitOverride),
        offline: behaviors.contains(&OfflineAccess),
    };
    let checks = behaviors
        .iter()
        .map(|behavior| merged.check(&fixture, *behavior))
        .collect::<Vec<_>>();
    let passed = checks.iter().all(|check| check["passed"] == true);
    let result = merged.preview(&fixture);
    let operations = ["choice", "availability", "afterChange", "whileDisconnected"]
        .into_iter()
        .filter(|field| previews[0][*field] != result[*field])
        .map(|field| json!({"op":"replace","path":format!("/{field}"),"value":result[field]}))
        .collect::<Vec<_>>();
    Ok(json!({
        "outcome":if passed { "completed" } else { "inconclusive" },
        "reason":if passed { "The combined model satisfied all selected examples." } else { "The combined model failed one or more selected examples." },
        "previews":previews, "behaviors":behaviors, "checks":checks, "counterexample":null,
        "patch":passed.then(|| json!({
            "target":"synthetic settings model",
            "base":previews[0],
            "operations":operations,
            "result":result
        }))
    }))
}
