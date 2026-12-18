//! Compiled Kernel boundary for Streaming Voice configuration reads (`voice.config.read.v1`)
//! and immutable status snapshot projection (`voice.status.adapter.v1`).
//!
//! Strictly read-only: zero audio device capture, zero writes, zero `&Core` handles.
//! `VoiceService`, `open_live_audio`, `VoiceSession`, and `VoiceTranscriptRouter` remain
//! 100% host-owned.

use orbyn_contracts::{VoiceConfig, VoiceStatus};

use crate::error::{CoreError, Result};
use crate::plugins::kernel::{
    BuildResult, Call, HOST_API, IntegrationDescriptor, KernelPluginDescriptor, QueryHandler,
    ReadQuery, RegistryBuilder, RequestScope, ScopeKind, ScopedReader,
};
use crate::store::Store;

pub(crate) const VOICE_CONFIG_QUERY_KEY: &str = "voice.config.read.v1";
pub(crate) const VOICE_STATUS_ADAPTER_KEY: &str = "voice.status.adapter.v1";

pub(crate) const INTEGRATION: IntegrationDescriptor = IntegrationDescriptor {
    id: "orbyn.voice.status-adapter",
    key: VOICE_STATUS_ADAPTER_KEY,
    domain: "voice",
};

fn cancelled() -> CoreError {
    CoreError::Internal("the voice config read was cancelled before completion".into())
}

/// Narrow read-only reader for persisted Streaming Voice configuration.
/// Holds no audio device handle, no `&Core`, and exposes no write methods.
pub(crate) struct VoiceConfigReader<'a> {
    store: &'a Store,
    scope: RequestScope<'a>,
}

impl<'a> VoiceConfigReader<'a> {
    pub(crate) fn for_device(store: &'a Store) -> Self {
        Self {
            store,
            scope: RequestScope::device(),
        }
    }

    fn voice_config(&self) -> Result<VoiceConfig> {
        self.store.voice_config()
    }
}

impl<'a> ScopedReader<'a> for VoiceConfigReader<'a> {
    fn scope(&self) -> RequestScope<'a> {
        self.scope
    }
}

pub(crate) struct VoiceConfigReadQuery;

impl ReadQuery for VoiceConfigReadQuery {
    const KEY: &'static str = VOICE_CONFIG_QUERY_KEY;
    const SCOPE: ScopeKind = ScopeKind::Device;
    type Input = ();
    type Output = VoiceConfig;
    type Reader<'a> = VoiceConfigReader<'a>;
}

pub(crate) const VOICE_CONFIG_PLUGIN: KernelPluginDescriptor = KernelPluginDescriptor {
    id: "orbyn.voice.config",
    version: "1.0.0",
    host_api: HOST_API,
    scope: ScopeKind::Device,
    provides: VOICE_CONFIG_QUERY_KEY,
    requires: &[],
    client_view: None,
};

struct VoiceConfigHandler;

impl QueryHandler<VoiceConfigReadQuery> for VoiceConfigHandler {
    fn read(&self, call: Call<'_, VoiceConfigReadQuery>) -> Result<VoiceConfig> {
        if call.cancel.is_cancelled() {
            return Err(cancelled());
        }
        let config = call.reader.voice_config()?;
        if call.cancel.is_cancelled() {
            return Err(cancelled());
        }
        Ok(config)
    }
}

pub(crate) fn register_kernel(builder: &mut RegistryBuilder) -> BuildResult<()> {
    builder.register_query::<VoiceConfigReadQuery>(VOICE_CONFIG_PLUGIN, |_| {
        Ok(Box::new(VoiceConfigHandler) as Box<dyn QueryHandler<VoiceConfigReadQuery>>)
    })
}

/// Pure immutable status snapshot projection for `voice.status.adapter.v1`.
///
/// Never touches microphone capture, audio threads, or `VoiceService` lifecycle; enforces
/// the consent/disabled invariant (`config.enabled == false => ready == false`).
pub(crate) fn project_voice_status(config: &VoiceConfig, mut snapshot: VoiceStatus) -> VoiceStatus {
    if !config.enabled {
        snapshot.ready = false;
    }
    snapshot
}
