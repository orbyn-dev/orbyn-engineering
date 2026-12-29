//! Identity shared by the forge list readers and Planner's read-only cache lookups.
use super::super::forge::PullFilter;
use orbyn_contracts::Project;

pub(super) fn project(project: &Project, filter: &PullFilter, disabled: &[String]) -> String {
    crate::util::swr::key(&[
        &project.id,
        &format!("{filter:?}"),
        &project.path,
        &disabled.join(","),
    ])
}

pub(super) fn all<'a>(
    projects: impl Iterator<Item = &'a Project>,
    filter: &PullFilter,
    disabled: &[String],
) -> String {
    let covered: Vec<_> = projects.map(|p| format!("{}={}", p.id, p.path)).collect();
    crate::util::swr::key(&[
        "all",
        &format!("{filter:?}"),
        &covered.join(","),
        &disabled.join(","),
    ])
}
