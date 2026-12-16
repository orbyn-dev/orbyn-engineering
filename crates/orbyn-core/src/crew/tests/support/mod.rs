mod audit_edges;
#[cfg(debug_assertions)]
mod dev_seed;
pub(in crate::crew::tests) mod fake;
mod future_sizes;
pub(in crate::crew::tests) mod harness;
mod helper_attribution_compat_scrub;
mod helper_attribution_ownership;
mod helper_attribution_support;
mod oracle;

/// A coordinator's retry or continuation, never a direct person-to-worker send.
pub(super) fn queue_worker(core: &crate::Core, worker: &str, prompt: &str) {
    core.runs
        .enqueue_delegated(worker, prompt, &Default::default())
        .unwrap();
}

/// Exercise refusal of a person steer already in flight from an older session.
/// New person steers must fail admission before reaching the engine.
pub(super) fn legacy_steer(core: &crate::Core, worker: &str, text: &str) {
    assert!(matches!(
        core.runs.steer(worker, None, text),
        Err(crate::CoreError::Invalid(reason)) if reason.contains("read-only")
    ));
    assert!(core.runs.steer_live(worker, text, "user", |_| {}).unwrap());
}
