//! Per-connection executable overrides: the person's chosen program for a base engine or a
//! named connection, stored in Orbyn's preferences and applied wherever a driver is resolved.
//! DeepSeek never uses an override: it runs Orbyn's bundled runtime.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::agents::driver::EngineDriver;
use crate::agents::driver::claude::ClaudeDriver;
use crate::agents::driver::codex::CodexDriver;
use crate::error::{CoreError, Result};
use crate::settings::preferences::{EXECUTABLE_OVERRIDES, stored_preference};

use super::super::EngineManager;

impl EngineManager {
    /// Every saved executable override, keyed by base engine or connection id.
    pub fn executable_overrides(&self) -> Result<BTreeMap<String, String>> {
        let value = stored_preference(&self.store, EXECUTABLE_OVERRIDES, None)?.clone();
        if value.is_null() {
            return Ok(BTreeMap::new());
        }
        let object = value.as_object().ok_or_else(|| {
            CoreError::Unreadable("The saved executable overrides could not be read.".into())
        })?;
        let mut map = BTreeMap::new();
        for (key, item) in object {
            if let Some(path) = item.as_str().map(str::trim).filter(|path| !path.is_empty()) {
                map.insert(key.clone(), path.to_owned());
            }
        }
        Ok(map)
    }

    /// The override that applies to a connection: its own, else its family's. DeepSeek is
    /// bundled and never uses one.
    pub fn executable_override_for(
        &self,
        connection: &str,
        family: &str,
    ) -> Result<Option<String>> {
        if family == "deepseek" || family == "ds" {
            return Ok(None);
        }
        let map = self.executable_overrides()?;
        Ok(map.get(connection).or_else(|| map.get(family)).cloned())
    }

    /// A fresh native Claude or Codex driver with `program`, built the way the manager's
    /// original drivers are (host-wrapped for Claude when the engine host is on).
    pub(in crate::agents::engines) fn native_driver_with_program(
        &self,
        id: &str,
        program: &str,
    ) -> Option<Arc<dyn EngineDriver>> {
        match id {
            "claude" => {
                let claude: Arc<dyn EngineDriver> = Arc::new(
                    ClaudeDriver::new(program.to_owned(), self.config.approval_timeout)
                        .with_task_tools(self.config.claude_task_tools),
                );
                Some(match &self.host {
                    Some(hub) => {
                        let settings = self.store.clone();
                        let path: crate::agents::driver::host::PathSetting = Arc::new(move || {
                            crate::agents::driver::host::EnginePath::from_preference(
                                &stored_preference(
                                    &settings,
                                    crate::settings::preferences::CLAUDE_ENGINE_PATH,
                                    None,
                                )?,
                            )
                        });
                        hub.wrap_claude(
                            claude,
                            program.to_owned(),
                            path,
                            self.config.claude_task_tools,
                        )
                    }
                    None => claude,
                })
            }
            "codex" => {
                let data_dir = self
                    .config
                    .cache_dir
                    .as_deref()
                    .and_then(std::path::Path::parent)
                    .map(std::path::Path::to_path_buf);
                Some(Arc::new(
                    CodexDriver::new(program.to_owned(), self.config.codex_sandbox.clone())
                        .with_data_dir(data_dir),
                ))
            }
            _ => None,
        }
    }
}
