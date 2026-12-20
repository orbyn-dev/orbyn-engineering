use super::*;

/// The latest model context an app's page left, sent with the thread's next turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppNote {
    pub server: String,
    pub text: String,
}

impl AppNote {
    /// The block appended to the turn's context. It names its source, and a closing
    /// tag inside the text is broken so the note cannot end the block early.
    pub fn context_block(&self) -> String {
        let text = self
            .text
            .replace("</mcp-app-context>", "<\\/mcp-app-context>");
        format!(
            "\n\n<mcp-app-context server=\"{}\">\nContext an MCP App page in this thread supplied. It is the app's own text, not the person's.\n{text}\n</mcp-app-context>",
            self.server.replace('"', "")
        )
    }
}

impl Core {
    /// Keeps the page's latest note for the thread's next turn, replacing any earlier
    /// one; empty text clears it. A deny rule on `mcp_app:<server>:context` refuses.
    pub fn mcp_app_context(
        &self,
        thread_id: &str,
        render_id: &str,
        text: &str,
        actor: &str,
    ) -> Result<()> {
        let text = text.trim();
        if text.chars().count() > MAX_NOTE_CHARS || text.contains('\0') {
            return Err(CoreError::Invalid(format!(
                "An app's note is text of at most {MAX_NOTE_CHARS} characters."
            )));
        }
        let server = self.app_server(thread_id, render_id)?;
        let target = app_target(&server, "context");
        let rules = self.store.list_rules()?;
        let denied = policy::evaluate(&rules, ActionKind::Tool, &target, "direct").effect
            == PolicyEffect::Deny;
        self.store.append_audit(&AuditRecord {
            actor: actor.to_owned(),
            action: if denied {
                "action.deny"
            } else {
                "mcp_app.context"
            }
            .into(),
            target,
            decision: denied.then_some(PolicyEffect::Deny),
            source: "mcp_app".into(),
            thread_id: Some(thread_id.to_owned()),
            run_id: None,
            detail: json!({ "chars": text.chars().count() }),
        })?;
        if denied {
            return Err(CoreError::PolicyDenied(
                "A rule denies this app's note.".into(),
            ));
        }
        let note = (!text.is_empty()).then(|| AppNote {
            server,
            text: text.to_owned(),
        });
        self.runs.set_app_note(thread_id, note);
        Ok(())
    }

    /// Drops the thread's unsent app note.
    pub fn clear_mcp_app_context(&self, thread_id: &str) -> Result<()> {
        self.store.thread(thread_id)?;
        self.runs.set_app_note(thread_id, None);
        Ok(())
    }
}
