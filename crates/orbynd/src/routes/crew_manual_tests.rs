//! `POST /api/crew/tasks/{id}/checks/{check}/decide` over HTTP: the person layer is the only way in, the Preview flag hides it, and the
//! service token alone is not enough. The rules and the storage are `orbyn-core`'s (`crew::person_check` and its tests).

use orbyn_core::crew::changes::changes_crew_state;

const DECIDE: &str = "/api/crew/tasks/sha256:0/checks/chk-manual/decide";

/// The route changes a task's state, so Autopilot's N1 refuses an agent's request to it by path.
#[test]
fn the_decide_route_is_listed_as_a_state_changing_crew_route() {
    assert!(changes_crew_state(DECIDE));
}
