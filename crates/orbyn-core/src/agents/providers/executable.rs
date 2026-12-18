//! Provider executable location and the person's per-connection executable override. The
//! chosen path is validated, saved, then applied wherever a driver is resolved; a file that is
//! missing or cannot run is saved and explained rather than silently ignored. DeepSeek runs
//! Orbyn's bundled runtime and cannot be pointed elsewhere.

use std::collections::BTreeMap;

use orbyn_contracts::{
    ExecutableValidation, ProviderExecutableRequest, ProviderExecutableView, ProviderReadiness,
    ReadinessRuntime, ReadinessStageStatus, ReadinessStep, RuntimeSource,
};
use serde_json::json;

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::settings::preferences::EXECUTABLE_OVERRIDES;

fn invalid_executable(message: &str) -> CoreError {
    CoreError::Refused {
        status: 422,
        code: "invalid_executable",
        message: message.to_owned(),
        detail: json!({}),
    }
}

/// Whether a file can be launched as a program. Missing and non-executable files are reported
/// with a plain explanation; running the program is the readiness probe's job.
pub(crate) fn validate_executable(path: &str) -> (ExecutableValidation, Option<String>) {
    let candidate = std::path::Path::new(path);
    let metadata = match std::fs::metadata(candidate) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return (
                ExecutableValidation::Missing,
                Some(format!("No executable exists at {path}.")),
            );
        }
        Err(error) => {
            return (
                ExecutableValidation::Missing,
                Some(format!(
                    "The executable at {path} could not be read: {error}."
                )),
            );
        }
    };
    if !metadata.is_file() {
        return (
            ExecutableValidation::NotExecutable,
            Some(format!("{path} is not a file.")),
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o111 == 0 {
            return (
                ExecutableValidation::NotExecutable,
                Some(format!("{path} is not executable.")),
            );
        }
    }
    #[cfg(windows)]
    {
        let extension = candidate
            .extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if !matches!(extension.as_str(), "exe" | "cmd" | "bat" | "com") {
            return (
                ExecutableValidation::NotExecutable,
                Some(format!(
                    "{path} is not a Windows program (.exe, .cmd, .bat or .com)."
                )),
            );
        }
    }
    (ExecutableValidation::Ok, None)
}

/// Combines the file check with the runtime stage the probe saw.
fn validation_for(
    path: Option<&str>,
    readiness: &ProviderReadiness,
) -> (ExecutableValidation, Option<String>) {
    let installed = readiness
        .stages
        .iter()
        .find(|stage| stage.step == ReadinessStep::RuntimeInstalled);
    let stage_detail = installed.and_then(|stage| stage.detail.clone());
    let (validation, explanation) = match path {
        Some(path) => validate_executable(path),
        None => (ExecutableValidation::Missing, None),
    };
    match validation {
        ExecutableValidation::Ok => match installed.map(|stage| stage.status) {
            Some(ReadinessStageStatus::Failed) => {
                (ExecutableValidation::Incompatible, stage_detail)
            }
            _ => (ExecutableValidation::Ok, None),
        },
        ExecutableValidation::Missing => {
            (ExecutableValidation::Missing, explanation.or(stage_detail))
        }
        other => (other, explanation),
    }
}

impl Core {
    fn executable_target(&self, engine_id: &str) -> Result<(String, String)> {
        let driver = self.engines.driver(engine_id)?;
        Ok((engine_id.to_owned(), driver.family()))
    }

    fn write_executable_overrides(&self, map: &BTreeMap<String, String>) -> Result<()> {
        let value = if map.is_empty() {
            None
        } else {
            Some(serde_json::to_value(map)?)
        };
        self.write_service_preference(EXECUTABLE_OVERRIDES, None, value)
    }

    /// The executable currently resolved for a connection: its saved override (or its
    /// family's), what the runtime probe saw, and whether that file can be used.
    pub async fn provider_executable(&self, engine_id: &str) -> Result<ProviderExecutableView> {
        let (engine, family) = self.executable_target(engine_id)?;
        let override_path = self.engines.executable_override_for(&engine, &family)?;
        let readiness = self.engine_readiness(&engine, true).await?;
        let mut runtime = readiness.runtime.clone();
        if let Some(path) = &override_path {
            runtime = ReadinessRuntime {
                source: RuntimeSource::External,
                path: Some(path.clone()),
                version: runtime.version,
            };
        }
        let (validation, explanation) = validation_for(runtime.path.as_deref(), &readiness);
        Ok(ProviderExecutableView {
            engine,
            runtime,
            validation,
            explanation,
            override_path,
        })
    }

    /// Saves an absolute executable path for a connection, then answers with what the runtime
    /// probe saw. DeepSeek is bundled and refused with `409 bundled_runtime`; a relative or empty
    /// path is `422 invalid_executable`; a changed `expected_current` is `409 executable_conflict`.
    pub async fn put_provider_executable(
        &self,
        engine_id: &str,
        request: &ProviderExecutableRequest,
    ) -> Result<ProviderExecutableView> {
        let (engine, family) = self.executable_target(engine_id)?;
        if family == "deepseek" || family == "ds" || engine == "deepseek" {
            return Err(CoreError::Refused {
                status: 409,
                code: "bundled_runtime",
                message: "DeepSeek runs Orbyn's bundled runtime and cannot be pointed at another executable."
                    .to_owned(),
                detail: json!({ "engine": engine }),
            });
        }
        let path = request.path.trim();
        if path.is_empty()
            || path.contains('\0')
            || path.len() > 4096
            || !std::path::Path::new(path).is_absolute()
        {
            return Err(invalid_executable(
                "Choose an absolute path to the executable file.",
            ));
        }
        let current = self.engines.executable_override_for(&engine, &family)?;
        if let Some(expected) = request
            .expected_current
            .as_deref()
            .map(str::trim)
            .filter(|expected| !expected.is_empty())
            && current.as_deref() != Some(expected)
        {
            return Err(CoreError::Refused {
                status: 409,
                code: "executable_conflict",
                message: "The executable override changed since it was read. Reload and try again."
                    .to_owned(),
                detail: json!({ "current": current }),
            });
        }
        let mut map = self.engines.executable_overrides()?;
        map.insert(engine.clone(), path.to_owned());
        self.write_executable_overrides(&map)?;
        self.engines.invalidate().await;
        self.provider_executable(&engine).await
    }

    /// Clears the override for a connection (its own, else its family's) and answers with the
    /// default resolution again.
    pub async fn delete_provider_executable(
        &self,
        engine_id: &str,
    ) -> Result<ProviderExecutableView> {
        let (engine, family) = self.executable_target(engine_id)?;
        let mut map = self.engines.executable_overrides()?;
        let mut changed = map.remove(&engine).is_some();
        if !changed && engine != family {
            changed = map.remove(&family).is_some();
        }
        if changed {
            self.write_executable_overrides(&map)?;
            self.engines.invalidate().await;
        }
        self.provider_executable(&engine).await
    }
}
