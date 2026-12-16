//! Which tier a role needs, and which of an engine's own models fills a tier.

use orbyn_contracts::{ModelInfo, RouteTier};

pub use orbyn_crew::routing::tiers::*;

/// ACP assignments add only the explicitly assigned tier to the engine's
/// existing builder admission. They do not promote siblings or other models.
pub(in crate::crew) fn acp_model<'a>(
    config: &RouterConfig,
    view: &crate::crew::view::EngineView,
    models: &'a [ModelInfo],
    tier: RouteTier,
    named: Option<&str>,
    image: bool,
) -> Result<(&'a ModelInfo, Option<RouteTier>), Unfit> {
    acp_model_for(config, &view.id, view.tier, models, tier, named, image)
}
