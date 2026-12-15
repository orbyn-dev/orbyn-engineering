use orbyn_contracts::Thread;
use serde_json::{Value, json};

use super::super::preview::{page_act, wait_target};
use super::super::{number, text};
use crate::app::Core;
use crate::error::{CoreError, Result};

impl Core {
    pub(super) async fn run_preview_tool(
        &self,
        own: &Thread,
        actor: &str,
        name: &str,
        args: &Value,
    ) -> Result<Value> {
        Ok(match name {
            "orbyn_preview_list" => json!(self.previews.list(&own.id)),
            "orbyn_preview_open" => {
                let size = |key: &str| {
                    args.get(key)
                        .and_then(Value::as_u64)
                        .and_then(|value| u32::try_from(value).ok())
                };
                let url = text(args, "url")?;
                let opened = self.open_preview(
                    &own.id,
                    url,
                    (size("width"), size("height")),
                    actor,
                    crate::browser::preview::OpenHow::default(),
                );
                let opened = opened.await?;
                // The agent asked for a page, not for a tab to retry in: a refused address is an error,
                // and the tab it would otherwise have to close is closed here.
                if let ("failed", Some(why)) = (opened.load.as_str(), &opened.load_error) {
                    let _ = self.previews.close(&own.id, &opened.id);
                    return Err(CoreError::Computer(format!(
                        "Couldn’t load {}: {} ({})",
                        why.url, why.reason, why.code
                    )));
                }
                json!(opened)
            }
            "orbyn_preview_navigate" => {
                let tab = self.own_preview(own, args)?;
                if let Some(url) = args.get("url").and_then(Value::as_str) {
                    self.previews.wait_agent_turn(&own.id, &tab).await?;
                    let moved = self.previews.navigate(&own.id, &tab, url).await?;
                    // A page the network refused is not a successful visit.
                    if let ("failed", Some(why)) = (moved.load.as_str(), &moved.load_error) {
                        return Err(CoreError::Computer(format!(
                            "Couldn’t load {}: {} ({})",
                            why.url, why.reason, why.code
                        )));
                    }
                    json!(moved)
                } else {
                    let back = args.get("back").and_then(Value::as_bool);
                    let back = back.ok_or_else(|| {
                        CoreError::Invalid("Name a url, or back true or false.".into())
                    })?;
                    self.previews.wait_agent_turn(&own.id, &tab).await?;
                    json!(self.previews.step(&own.id, &tab, back).await?)
                }
            }
            "orbyn_preview_resize" => {
                let tab = self.own_preview(own, args)?;
                let side = |key: &str| {
                    u32::try_from(number(args, key)?)
                        .map_err(|_| CoreError::Invalid(format!("{key} is too large.")))
                };
                let (width, height) = (side("width")?, side("height")?);
                self.previews.wait_agent_turn(&own.id, &tab).await?;
                json!(self.previews.resize(&own.id, &tab, width, height).await?)
            }
            "orbyn_preview_status" => {
                let tab = self.own_preview(own, args)?;
                let tabs = self.previews.list(&own.id);
                json!(tabs.into_iter().find(|view| view.id == tab))
            }
            "orbyn_preview_snapshot" => {
                let tab = self.own_preview(own, args)?;
                let max_elements = args.get("max_elements").and_then(Value::as_u64);
                self.previews.wait_agent_turn(&own.id, &tab).await?;
                json!(self.previews.snapshot(&own.id, &tab, max_elements).await?)
            }
            "orbyn_preview_wait_for" => {
                let tab = self.own_preview(own, args)?;
                let (selector, wanted) = wait_target(args)?;
                let timeout = args.get("timeout_ms").and_then(Value::as_u64);
                self.previews.wait_agent_turn(&own.id, &tab).await?;
                json!(
                    self.previews
                        .wait_for(
                            &own.id,
                            &tab,
                            selector.as_deref(),
                            wanted.as_deref(),
                            timeout
                        )
                        .await?
                )
            }
            "orbyn_preview_act" => {
                let tab = self.own_preview(own, args)?;
                let step = page_act(args)?;
                self.previews.wait_agent_turn(&own.id, &tab).await?;
                json!(self.previews.act(&own.id, &tab, &step).await?)
            }
            "orbyn_preview_evaluate" => {
                let tab = self.own_preview(own, args)?;
                let expression = text(args, "expression")?;
                self.previews.wait_agent_turn(&own.id, &tab).await?;
                json!(self.previews.evaluate(&own.id, &tab, expression).await?)
            }
            "orbyn_preview_set_appearance" => {
                let tab = self.own_preview(own, args)?;
                let view = orbyn_contracts::PreviewView {
                    zoom: None,
                    appearance: Some(text(args, "appearance")?.to_owned()),
                    mobile: None,
                };
                self.previews.wait_agent_turn(&own.id, &tab).await?;
                json!(self.previews.set_view(&own.id, &tab, &view).await?)
            }
            "orbyn_preview_dialog" => {
                let tab = self.own_preview(own, args)?;
                let accept = args
                    .get("accept")
                    .and_then(Value::as_bool)
                    .ok_or_else(|| CoreError::Invalid("Say whether to accept.".into()))?;
                let answer = args.get("text").and_then(Value::as_str);
                self.previews.wait_agent_turn(&own.id, &tab).await?;
                let handled = self.previews.answer_dialog(&own.id, &tab, accept, answer);
                json!({ "handled": handled.await? })
            }
            "orbyn_preview_close" => {
                let tab = self.own_preview(own, args)?;
                self.previews.wait_agent_turn(&own.id, &tab).await?;
                self.previews.close(&own.id, &tab)?;
                json!({ "closed": true })
            }
            "orbyn_preview_recording_start" => {
                let tab = self.own_preview(own, args)?;
                self.previews.wait_agent_turn(&own.id, &tab).await?;
                self.start_preview_recording(&own.id, &tab, Default::default())?;
                json!({ "recording": true })
            }
            "orbyn_preview_recording_stop" => {
                let tab = self.own_preview(own, args)?;
                self.previews.wait_agent_turn(&own.id, &tab).await?;
                json!(self.previews.stop_recording(&own.id, &tab).await?)
            }
            other => return Err(CoreError::NotFound(format!("tool {other}"))),
        })
    }
}
