//! Crew `Person` route table for `routes::classes`, split into row groups so each file stays
//! under the size cap. The flattened order is autonomy, projects, then runtime.

mod autonomy;
mod projects;
mod runtime;

/// Crew autonomy and safety writes.
pub(super) const AUTONOMY: &[(&str, &str, &str)] = autonomy::PERSON;
/// Project- and thread-scoped Crew writes.
pub(super) const PROJECTS: &[(&str, &str, &str)] = projects::PERSON;
/// Crew flow, task and runtime writes.
pub(super) const RUNTIME: &[(&str, &str, &str)] = runtime::PERSON;
