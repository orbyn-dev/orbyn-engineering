//! Person-owned PTYs. No thread, thread transcript, command-block store or engine session.
use super::{CodeCheckout, CoreError, Result, sha256_hex};
use crate::host::terminal::{PtySession, PtySpec, TerminalLabel, default_shell};
use crate::util::new_id;
use orbyn_contracts::{OpenTerminal, TerminalInfo};
use std::sync::Arc;

impl CodeCheckout {
    fn owner(&self) -> String {
        let project = &self.target.project.id;
        let repo = self.repo.as_ref().unwrap_or(project);
        format!(
            "{}{}:{}:{}",
            Self::project_prefix(project),
            self.target.id,
            sha256_hex(repo.as_bytes()),
            self.revision
        )
    }

    pub(crate) fn project_prefix(project: &str) -> String {
        format!("checkout:{}:", sha256_hex(project.as_bytes()))
    }

    pub fn list_terminals(&self) -> Vec<TerminalInfo> {
        self.core.code_terminals.list(&self.owner())
    }

    pub async fn open_terminal(self, request: OpenTerminal, actor: &str) -> Result<TerminalInfo> {
        self.effect(actor, "code.terminal.open", move |checkout| {
            let manager = &checkout.core.code_terminals;
            let owner = checkout.owner();
            let group = request
                .split_of
                .as_ref()
                .map(|id| {
                    manager
                        .group_of(&owner, id)
                        .ok_or_else(|| CoreError::NotFound("terminal".into()))
                })
                .transpose()?;
            manager.open_named(
                &owner,
                &new_id(),
                TerminalLabel {
                    title: request.title,
                    group,
                    direction: request.direction,
                    script: None,
                },
                PtySpec {
                    program: default_shell(),
                    args: Vec::new(),
                    cwd: checkout.guard.root().to_owned(),
                    cols: request.cols.unwrap_or(120).clamp(1, 1000),
                    rows: request.rows.unwrap_or(32).clamp(1, 1000),
                    engine: false,
                },
            )
        })
        .await
    }

    pub fn rename_terminal(&self, id: &str, title: &str) -> Result<TerminalInfo> {
        self.core.code_terminals.rename(&self.owner(), id, title)
    }

    pub fn close_terminal(&self, id: &str) -> Result<()> {
        self.core.code_terminals.close_one(&self.owner(), id)
    }

    pub fn terminal(&self, id: &str) -> Result<Arc<PtySession>> {
        self.core
            .code_terminals
            .named(&self.owner(), id)
            .ok_or_else(|| CoreError::NotFound("terminal".into()))
    }

    /// The socket outlives its upgrade request. Recheck before forwarding input.
    pub fn allow_terminal_input(&self) -> Result<()> {
        self.writable()
    }
}
