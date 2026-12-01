//! Muse Code on the engine host: the known engine, the family that is always there,
//! and the two modes it may run. No real `muse` exists here, so this checks the wiring
//! rather than a model turn.

use std::sync::Arc;

use orbyn_contracts::PermissionMode;

use crate::agents::driver::EngineDriver;
use crate::agents::driver::acp::AcpDriver;
use crate::agents::driver::host::delta::DeltaMapper;
use crate::agents::driver::host::{HostConfig, HostHub};
use crate::agents::engines::known::known_engine;
use crate::agents::permission_modes::{effective, offered};

fn inner(known: &'static crate::agents::engines::known::KnownEngine) -> Arc<dyn EngineDriver> {
    Arc::new(AcpDriver::known(known.as_custom(), known))
}

#[test]
fn muse_is_a_known_host_engine_with_supervised_and_full_access_only() {
    let known = known_engine("muse").expect("muse is a known engine");
    assert_eq!(known.programs, ["muse"]);
    assert!(known.args.is_empty(), "the host family runs `muse serve`");
    assert!(known.asks);
    assert!(
        DeltaMapper::for_family("muse").is_some(),
        "the core maps Muse deltas"
    );
    assert_eq!(
        offered(known.id),
        [PermissionMode::Supervised, PermissionMode::FullAccess]
    );
    assert_eq!(
        effective(&offered(known.id), PermissionMode::AutoEdits),
        PermissionMode::Supervised,
        "a saved Auto edits never starts as one"
    );
    let config = HostConfig::from_env(Some("/x/orbyn-engine-host".into()), Some("0")).unwrap();
    let hub = HostHub::new(&config);
    assert!(hub.knows("muse"), "Muse needs no flag");
    if !hub.runs_on_host("muse") {
        return;
    }
    let rust = inner(known);
    let hosted = hub.wrap("muse", rust.clone(), "muse".into());
    assert!(!Arc::ptr_eq(&hosted, &rust), "Muse runs through the family");
    let capabilities = hosted.descriptor().capabilities;
    assert_eq!(
        capabilities.permission_modes,
        [PermissionMode::Supervised, PermissionMode::FullAccess]
    );
    assert!(capabilities.approvals && capabilities.managed);
}
