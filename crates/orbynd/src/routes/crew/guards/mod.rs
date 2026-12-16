//! The guard of each state-changing route, as `(method, path, guard)`. The paths are `orbyn_core::crew::changes::STATE_CHANGING`
//! with `{id}` for the task; the route-table test checks the two agree and that every route is listed there or in `READS`.
//!
//! The rows are split across `base_a` and `base_b` only so each file stays under the size cap;
//! `BASE_GUARDS` composes them in order and `guards` adds the Counterexamples block.

#[cfg(test)]
mod base_a;
#[cfg(test)]
mod base_b;

/// Every state-changing Crew route's guard, as `(method, path, guard)`: the two row groups in
/// order, before the Counterexamples block.
#[cfg(test)]
static BASE_GUARDS: std::sync::LazyLock<Vec<(&'static str, &'static str, &'static str)>> =
    std::sync::LazyLock::new(|| {
        base_a::ROWS
            .iter()
            .chain(base_b::ROWS.iter())
            .copied()
            .collect()
    });

/// Every state-changing Crew route and its guard: the base list plus the Counterexamples block.
#[cfg(test)]
pub fn guards() -> Vec<(&'static str, &'static str, &'static str)> {
    let mut all =
        Vec::with_capacity(BASE_GUARDS.len() + super::counterexample_guards::GUARDS.len());
    all.extend_from_slice(BASE_GUARDS.as_slice());
    all.extend_from_slice(super::counterexample_guards::GUARDS);
    all
}
