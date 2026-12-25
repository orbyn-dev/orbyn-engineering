//! What a Code Mode script may call: the inner Orbyn tools plus a Crew worker's own restore
//! tools (F5 `crew_restore_plan` and the K9 recorded-context pair). Search, describe and every
//! inner call share this one list.

use super::{hidden_names, is_inner_tool, redact_tool_names};
use crate::app::Core;
use crate::tools::mcp::McpBinding;
use serde_json::{Value, json};

impl Core {
    /// The specs a script of this caller may call: never Code Mode, and for a Crew worker only its
    /// allow list. For a worker every string in a spec is redacted of names it may not use, so search
    /// and describe never name one; for anything else the specs come back unmodified.
    pub(super) fn code_callable(&self, binding: &McpBinding) -> Vec<Value> {
        let specs = crate::tools::mcp_tools::tool_specs(self.devices.tools_available())
            .filter(|spec| spec["name"].as_str().is_some_and(is_inner_tool));
        let own = binding.scope.thread_id.as_str();
        let is_worker = self.is_crew_worker(binding).unwrap_or(true);
        let is_channel_bot = self.is_channel_bot_thread(own);
        if !is_worker && !is_channel_bot {
            let mut callable: Vec<Value> = specs.collect();
            if self.should_expose_tell_user_tool(binding) {
                callable.push(crate::crew::channel_runner::chief_comms::tell_user_tool_spec());
            }
            return callable;
        }
        let args = json!({ "thread_id": own });
        let mut callable: Vec<Value> = if is_worker {
            let hidden = hidden_names(own, self.devices.tools_available());
            specs
                .filter(|spec| {
                    let name = spec["name"].as_str().unwrap_or_default();
                    crate::crew::worker_refusal(name, &args, own).is_none()
                })
                .map(|mut spec| {
                    redact_tool_names(&mut spec, &hidden);
                    spec
                })
                .collect()
        } else {
            specs.collect()
        };
        // The worker's own F5/K9 restore tools are inner-callable too; every other Crew tool stays
        // out of scripts (not inner, or refused by the same allow list).
        callable.extend(
            self.crew_tool_specs_for_thread(own, binding)
                .into_iter()
                .filter(|spec| {
                    let name = spec["name"].as_str().unwrap_or_default();
                    is_inner_tool(name) && crate::crew::worker_refusal(name, &args, own).is_none()
                }),
        );
        callable
    }
}
