//! The always-denied list, enforced in code (SPEC.md section 7.1, N1 to N10).

mod connect;
#[allow(unused_imports)]
pub(in crate::crew::autopilot) use orbyn_crew::autopilot::hard::{
    Ctx, context, n2, n3, n7, resolve_real_path, rules_git, short_has, tools, writes, written,
};
pub use orbyn_crew::autopilot::hard::{RULES, Refusal, Scene};

use orbyn_contracts::ActionKind;

pub use connect::account_refused;

/// The first rule an action breaks, if any. The order puts the account and the secrets first.
pub fn refuse(
    kind: ActionKind,
    target: &str,
    paths: &[String],
    scene: &Scene<'_>,
) -> Option<Refusal> {
    orbyn_crew::autopilot::hard::refuse_with(kind, target, paths, scene, account_refused)
}

pub(super) fn refuse_in(ctx: &Ctx<'_>) -> Option<Refusal> {
    orbyn_crew::autopilot::hard::refuse_in_with(ctx, account_refused)
}

#[cfg(test)]
mod tests;
