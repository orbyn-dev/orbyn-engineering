//! Promptless Claude CLI control probes for the model catalog and limits.

use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio_util::codec::{FramedRead, LinesCodec};

use super::args::{CAPABILITY_ENV, capability_args};
use super::catalog::{probe_failed, read_control};
use super::{ClaudeDriver, EXIT_GRACE, MAX_INITIALIZE_BYTES};
use crate::agents::driver::ProbeDir;
use crate::agents::driver::pipes::{resolve_engine, spawn_engine_with};
use crate::error::Result;
use crate::util::write_private;

const INITIALIZE_TIMEOUT: Duration = Duration::from_secs(10);
pub(super) const INITIALIZE_ID: &str = "orbyn-capabilities";
pub(super) const USAGE_ID: &str = "orbyn-usage";
const USAGE_TIMEOUT: Duration = Duration::from_secs(4);

impl ClaudeDriver {
    /// Environment for capability probes and one-shot text generation: capability defaults,
    /// per-instance account/router settings, plain launch env, and bound secrets.
    pub(super) fn capability_env(&self) -> Vec<(String, zeroize::Zeroizing<String>)> {
        let mut env: Vec<(String, zeroize::Zeroizing<String>)> = CAPABILITY_ENV
            .iter()
            .map(|(k, v)| ((*k).to_owned(), zeroize::Zeroizing::new((*v).to_owned())))
            .collect();
        env.extend(
            self.instance_env(false)
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v)),
        );
        env.extend(
            self.launch_env
                .iter()
                .map(|(name, value)| (name.clone(), zeroize::Zeroizing::new(value.clone()))),
        );
        env.extend(
            self.launch_secrets
                .iter()
                .map(|(name, value)| (name.clone(), zeroize::Zeroizing::new(value.clone()))),
        );
        env
    }

    /// Reads the CLI's `initialize` response from a process that never gets a
    /// prompt, in an empty folder of its own.
    pub(super) async fn initialize(&self) -> Result<Value> {
        self.control_probe(false).await
    }

    /// Asks the CLI for its capabilities and, when `usage` is set, its usage report.
    pub(super) async fn control_probe(&self, usage: bool) -> Result<Value> {
        let command = resolve_engine(&self.program)?;
        let dir = ProbeDir::new()?;
        let mcp_config = dir.path().join("mcp.json");
        let settings = dir.path().join("settings.json");
        write_private(
            &mcp_config,
            json!({ "mcpServers": {} }).to_string().as_bytes(),
        )?;
        write_private(
            &settings,
            json!({ "disableAllHooks": true }).to_string().as_bytes(),
        )?;
        let args = capability_args(&mcp_config, &settings);
        let owned_env = self.capability_env();
        let env: Vec<(&str, &str)> = owned_env
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        let mut process = spawn_engine_with(&command, &args, dir.path(), &env)?;
        let mut stream = FramedRead::new(
            process.stdout,
            LinesCodec::new_with_max_length(MAX_INITIALIZE_BYTES),
        );
        let response = async {
            let requests = if usage {
                vec![
                    (INITIALIZE_ID, "initialize", INITIALIZE_TIMEOUT),
                    (USAGE_ID, "get_usage", USAGE_TIMEOUT),
                ]
            } else {
                vec![(INITIALIZE_ID, "initialize", INITIALIZE_TIMEOUT)]
            };
            let mut answer = Value::Null;
            for (id, subtype, deadline) in requests {
                let frame = json!({ "type": "control_request", "request_id": id,
                    "request": { "subtype": subtype } });
                answer = tokio::time::timeout(deadline, async {
                    process
                        .stdin
                        .write_all(format!("{frame}\n").as_bytes())
                        .await?;
                    process.stdin.flush().await?;
                    read_control(&mut stream, id).await
                })
                .await
                .map_err(|_| probe_failed())??;
            }
            Ok(answer)
        }
        .await;
        drop(process.stdin);
        drop(stream);
        // A control-only probe has no turn to preserve. Always stop and reap it,
        // including malformed replies and deadline failures, before its cwd goes.
        process.child.terminate();
        if !matches!(
            tokio::time::timeout(EXIT_GRACE, process.child.wait()).await,
            Ok(Ok(_))
        ) && !matches!(
            tokio::time::timeout(EXIT_GRACE, process.child.child_mut().kill()).await,
            Ok(Ok(()))
        ) {
            return Err(probe_failed());
        }
        response
    }
}
