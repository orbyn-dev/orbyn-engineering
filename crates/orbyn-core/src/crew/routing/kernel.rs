//! Compiled Kernel routing proposer (`crew.routing.propose.v1`).
//! Pure proposal boundary: immutable snapshots only, zero `&Core`/`&Store` handles, zero writes.

use orbyn_contracts::RouteDecision;

use crate::crew::routing::router::{RouteFailure, RouteInput, route};
use crate::crew::score::EvalHistory;
use crate::crew::tiers::RouterConfig;
use crate::crew::view::EngineView;
use crate::plugins::kernel::IntegrationDescriptor;

pub(crate) const ROUTING_INTEGRATION_KEY: &str = "crew.routing.propose.v1";
pub(crate) const INTEGRATION: IntegrationDescriptor = IntegrationDescriptor {
    id: "orbyn.crew.routing-proposer",
    key: ROUTING_INTEGRATION_KEY,
    domain: "crew",
};

/// Pure routing proposal over immutable snapshots (no I/O, no DB writes, no worker launches).
pub(crate) fn propose_route(
    input: &RouteInput<'_>,
    engines: &[EngineView],
    config: &RouterConfig,
    history: &EvalHistory,
) -> Result<RouteDecision, RouteFailure> {
    route(input, engines, config, history)
}
