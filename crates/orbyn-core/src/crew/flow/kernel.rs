//! Crew Flow Taskboard (`crew.flow_board.read.v1`) and Run page (`crew.flow_run.read.v1`)
//! as compiled Kernel read queries: narrow read-only SQLite readers, zero `&Core`, zero writes.

use std::{collections::BTreeMap, sync::Arc};

use orbyn_contracts::{FlowBoard, FlowColumnId, FlowRunPage, NeedsYouItem};

use crate::app::Core;
use crate::crew::Page;
use crate::error::{CoreError, Result};
use crate::plugins::kernel::*;
use crate::store::Store;

pub(crate) const FLOW_BOARD_QUERY_KEY: &str = "crew.flow_board.read.v1";
pub(crate) const FLOW_RUN_QUERY_KEY: &str = "crew.flow_run.read.v1";
type Filters = [Option<String>; 3];
type Waits = Arc<BTreeMap<String, NeedsYouItem>>;
pub(crate) type FlowBoardInput = (String, Filters, Option<FlowColumnId>, u32, Page, Waits);

pub(super) fn check_cancel(c: Option<CallCancel<'_>>) -> Result<()> {
    if c.is_some_and(|c| c.is_cancelled()) {
        return Err(CoreError::Internal("crew flow read cancelled".into()));
    }
    Ok(())
}

macro_rules! flow_query {
    ($r:ident, $q:ident, $p:ident, $k:expr, $id:expr, $in:ty, $out:ty, $c:expr) => {
        pub(crate) struct $r<'a>(&'a Store, RequestScope<'a>);
        impl<'a> $r<'a> {
            pub(crate) fn for_device(store: &'a Store) -> Self {
                Self(store, RequestScope::device())
            }
            pub(super) fn read(&self, i: &$in, c: CallCancel<'_>) -> Result<$out> {
                $c(self.0, i, Some(c))
            }
        }
        impl<'a> ScopedReader<'a> for $r<'a> {
            fn scope(&self) -> RequestScope<'a> {
                self.1
            }
        }
        pub(crate) struct $q;
        impl ReadQuery for $q {
            const KEY: &'static str = $k;
            const SCOPE: ScopeKind = ScopeKind::Device;
            type Input = $in;
            type Output = $out;
            type Reader<'a> = $r<'a>;
        }
        pub(crate) const $p: KernelPluginDescriptor = KernelPluginDescriptor {
            id: $id,
            version: "1.0.0",
            host_api: HOST_API,
            scope: ScopeKind::Device,
            provides: $k,
            requires: &[],
            client_view: None,
        };
        impl QueryHandler<$q> for $q {
            fn read(&self, call: Call<'_, $q>) -> Result<$out> {
                call.reader.read(&call.input, call.cancel)
            }
        }
    };
}

flow_query! {
    FlowBoardReader, FlowBoardReadQuery, FLOW_BOARD_PLUGIN,
    FLOW_BOARD_QUERY_KEY, "orbyn.crew.flow-board", FlowBoardInput, FlowBoard,
    Core::flow_board_from_store
}
flow_query! {
    FlowRunReader, FlowRunReadQuery, FLOW_RUN_PLUGIN,
    FLOW_RUN_QUERY_KEY, "orbyn.crew.flow-run", String, FlowRunPage,
    |s, id: &String, c| Core::flow_run_from_store(s, id, c)
}

pub(crate) fn register_kernel(b: &mut RegistryBuilder) -> BuildResult<()> {
    b.register_query::<FlowBoardReadQuery>(FLOW_BOARD_PLUGIN, |_| {
        Ok(Box::new(FlowBoardReadQuery))
    })?;
    b.register_query::<FlowRunReadQuery>(FLOW_RUN_PLUGIN, |_| Ok(Box::new(FlowRunReadQuery)))
}
