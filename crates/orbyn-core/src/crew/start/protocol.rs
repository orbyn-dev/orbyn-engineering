//! Protocol (scheduled/background and person-started) version 2 selection on a launch.
//!
//! The resolved choice travels with the `Launch`; the worker's model, effort and options come
//! from it, and the route decision records the model the worker actually runs when the router
//! could not pin it in the brief (a model id that is not a protocol token).

use orbyn_contracts::{CrewError, CrewObject, CrewShortText, RouteDecision};

use super::invalid;
use crate::crew::profile::protocol_selection::{ProtocolChoice, ProtocolSelection};

/// What a launch should do about a protocol selection.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum ProtocolLaunch {
    /// Not a protocol selection launch: the router and the ordinary worker selection apply.
    #[default]
    Router,
    /// Use this resolved v2 selection for the worker (the brief pins its provider).
    Selected(ProtocolChoice),
    /// The roster selection cannot be used as saved: hold the task for a person and start no
    /// worker.
    Unavailable { reason: String },
}

impl From<ProtocolSelection> for ProtocolLaunch {
    fn from(selection: ProtocolSelection) -> Self {
        match selection {
            ProtocolSelection::Selected(choice) => Self::Selected(choice),
            ProtocolSelection::Unavailable { reason, .. } => Self::Unavailable { reason },
            ProtocolSelection::None => Self::Router,
        }
    }
}

impl ProtocolLaunch {
    pub(crate) fn selection(&self) -> Option<&ProtocolChoice> {
        match self {
            Self::Selected(choice) => Some(choice),
            _ => None,
        }
    }

    pub(crate) fn unavailable(&self) -> Option<&str> {
        match self {
            Self::Unavailable { reason } => Some(reason),
            _ => None,
        }
    }
}

/// Make the route decision name the model the protocol selection runs. The selected provider
/// is pinned in the brief so the router chose it; a model id the brief could not carry (not a
/// protocol token) is recorded here, in both the decision and its requested model, and the
/// decision's content address is recomputed.
pub(crate) fn reconcile_route(
    decision: &mut RouteDecision,
    protocol: &ProtocolLaunch,
) -> Result<(), CrewError> {
    let ProtocolLaunch::Selected(choice) = protocol else {
        return Ok(());
    };
    if decision.engine.as_str() != choice.provider {
        return Err(invalid(format!(
            "the route chose '{}' instead of the selected provider '{}'",
            decision.engine.as_str(),
            choice.provider
        )));
    }
    let Some(model) = &choice.model else {
        return Ok(());
    };
    if decision.model.as_str() == model {
        return Ok(());
    }
    let short = CrewShortText::new(model.clone())
        .map_err(|why| invalid(format!("selection model: {why}")))?;
    decision.model = short.clone();
    if let Some(requested) = decision.requested.as_mut() {
        requested.model = Some(short);
    }
    decision.id = CrewObject::RouteDecision(decision.clone()).computed_id()?;
    Ok(())
}
