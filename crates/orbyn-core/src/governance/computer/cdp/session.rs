use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use tokio_tungstenite::connect_async;

use super::*;
use crate::error::Result;
use crate::host::process::ManagedChild;

impl BrowserSession {
    pub async fn launch(path: &Path, profile: &Path, options: LaunchOptions) -> Result<Self> {
        let start::Started { child, stderr, url } =
            start::start(path, profile, options.headless, options.in_process_gpu).await?;
        stderr.startup_complete();
        let mut session = Self::connect(&url, Some(child)).await?;
        session._stderr = Some(stderr);
        Ok(session)
    }

    /// Attaches to a browser-level WebSocket endpoint.
    pub async fn connect(url: &str, child: Option<ManagedChild>) -> Result<Self> {
        let (socket, _) = connect_async(url).await.map_err(failed)?;
        let mut session = Self {
            connection: Connection::new(socket),
            session_id: String::new(),
            _child: child,
            _stderr: None,
        };
        let targets = session.browser_call("Target.getTargets", json!({})).await?;
        let page = targets
            .get("targetInfos")
            .and_then(Value::as_array)
            .and_then(|targets| {
                targets
                    .iter()
                    .find(|target| target.get("type").and_then(Value::as_str) == Some("page"))
            })
            .and_then(|target| target.get("targetId").and_then(Value::as_str))
            .map(str::to_owned);
        let target_id = match page {
            Some(id) => id,
            None => session
                .browser_call("Target.createTarget", json!({ "url": "about:blank" }))
                .await?
                .get("targetId")
                .and_then(Value::as_str)
                .ok_or_else(|| failed("no page target"))?
                .to_owned(),
        };
        session.session_id = session
            .browser_call(
                "Target.attachToTarget",
                json!({ "targetId": target_id, "flatten": true }),
            )
            .await?
            .get("sessionId")
            .and_then(Value::as_str)
            .ok_or_else(|| failed("no page session"))?
            .to_owned();
        session.connection.client.state().session_id = session.session_id.clone();
        session.call("Page.enable", json!({})).await?;
        session
            .call("Page.setLifecycleEventsEnabled", json!({ "enabled": true }))
            .await?;
        let tree = session.call("Page.getFrameTree", json!({})).await?;
        if let Some(id) = tree.pointer("/frameTree/frame/id").and_then(Value::as_str) {
            session.connection.client.state().document.frame = id.to_owned();
        }
        Ok(session)
    }

    /// True while the main frame is between a navigation starting and its load stopping, which
    /// the document's own `readyState` cannot say before the new document commits.
    pub fn main_frame_loading(&self) -> bool {
        self.connection.client.state().document.loading
    }

    pub fn document_generation(&self) -> u64 {
        self.connection.client.state().document.generation
    }

    pub fn on_document_change(&mut self, notify: impl Fn() + Send + Sync + 'static) {
        self.connection.client.state().on_document_change = Some(std::sync::Arc::new(notify));
    }

    async fn browser_call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.send(method, params, None, false, CALL_TIMEOUT).await
    }

    async fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.call_within(method, params, CALL_TIMEOUT).await
    }

    async fn call_within(&mut self, method: &str, params: Value, limit: Duration) -> Result<Value> {
        let session = self.session_id.clone();
        self.send(method, params, Some(session), false, limit).await
    }

    /// Gives up as soon as the page opens a dialog, which would hold the reply.
    async fn call_unless_dialog_within(
        &mut self,
        method: &str,
        params: Value,
        limit: Duration,
    ) -> Result<Value> {
        let session = self.session_id.clone();
        self.send(method, params, Some(session), true, limit).await
    }

    async fn send(
        &mut self,
        method: &str,
        params: Value,
        session: Option<String>,
        unless_dialog: bool,
        limit: Duration,
    ) -> Result<Value> {
        self.connection
            .client
            .send(method, params, session, unless_dialog, limit)
            .await
    }

    async fn evaluate(&mut self, expression: &str) -> Result<Value> {
        self.evaluate_within(expression, CALL_TIMEOUT).await
    }

    /// A page-side read with its own limit, for a caller that must not hold its
    /// page while a document swap drops the reply.
    async fn evaluate_within(&mut self, expression: &str, limit: Duration) -> Result<Value> {
        let reply = self
            .call_within(
                "Runtime.evaluate",
                json!({ "expression": expression, "returnByValue": true }),
                limit,
            )
            .await?;
        if reply.get("exceptionDetails").is_some() {
            return Err(failed("the page raised an error"));
        }
        Ok(reply
            .pointer("/result/value")
            .cloned()
            .unwrap_or(Value::Null))
    }

    pub async fn is_alive(&mut self) -> bool {
        self.evaluate("1").await.is_ok()
    }

    pub async fn current_url(&mut self) -> Result<String> {
        Ok(self
            .evaluate("location.href")
            .await?
            .as_str()
            .unwrap_or("about:blank")
            .to_owned())
    }

    pub async fn navigate(&mut self, url: &str) -> Result<Value> {
        self.navigate_checked(url).await?.map_err(failed)
    }

    /// Like `navigate`, but a load the network refused comes back as the browser's own
    /// code (`net::ERR_CONNECTION_REFUSED`) rather than as a failure of the control.
    pub async fn navigate_checked(
        &mut self,
        url: &str,
    ) -> Result<std::result::Result<Value, String>> {
        self.connection.client.state().navigation_events.clear();
        let reply = self.call("Page.navigate", json!({ "url": url })).await?;
        if let Some(error) = reply.get("errorText").and_then(Value::as_str) {
            return Ok(Err(error.to_owned()));
        }
        // A reply without a frame is the main frame.
        let frame = reply.get("frameId").and_then(Value::as_str).map_or_else(
            || self.connection.client.state().document.frame.clone(),
            str::to_owned,
        );
        let loader = reply.get("loaderId").and_then(Value::as_str);
        self.wait_for_navigation(&frame, loader).await;
        Ok(Ok(json!({ "url": self.current_url().await? })))
    }

    /// Ends a load still in flight. With none, it changes nothing.
    pub async fn stop_loading(&mut self) -> Result<()> {
        self.call("Page.stopLoading", json!({})).await.map(|_| ())
    }

    /// Correlate readiness with this navigation, including signals received while
    /// awaiting Page.navigate's reply. A stale load from another loader is not readiness.
    async fn wait_for_navigation(&mut self, frame: &str, loader: Option<&str>) {
        let mut wait = NavigationWait::new(frame, loader);
        self.wait_for_signal(LOAD_TIMEOUT, |event| wait.observe(event))
            .await;
    }

    /// Load completion is best effort; a slow page is still navigated.
    async fn wait_for_load(&mut self, limit: Duration) {
        self.wait_for_signal(limit, |event| {
            matches!(
                event.get("method").and_then(Value::as_str),
                Some("Page.loadEventFired" | "Page.navigatedWithinDocument")
            )
        })
        .await;
    }

    async fn wait_for_signal(&self, limit: Duration, mut ready: impl FnMut(&Value) -> bool) {
        let client = &self.connection.client;
        let _ = tokio::time::timeout(limit, async {
            loop {
                // Register before checking the queue: an event received between
                // those steps must wake us rather than wait for another event.
                let changed = client.changed.notified();
                tokio::pin!(changed);
                changed.as_mut().enable();
                let buffered = std::mem::take(&mut client.state().navigation_events);
                if buffered.iter().any(&mut ready) || client.is_closed() {
                    return;
                }
                changed.await;
            }
        })
        .await;
        client.state().navigation_events.clear();
    }

    pub async fn history(&mut self) -> Result<HistoryState> {
        self.history_within(CALL_TIMEOUT).await
    }

    /// A history read with its own limit; see `title_within`.
    pub async fn history_within(&mut self, limit: Duration) -> Result<HistoryState> {
        let reply = self
            .call_within("Page.getNavigationHistory", json!({}), limit)
            .await?;
        Ok(read_history(&reply))
    }

    /// Goes one web page back or forward. At the end of history it stays put.
    pub async fn step_history(&mut self, back: bool) -> Result<HistoryState> {
        let state = self.history().await?;
        let target = if back { state.back } else { state.forward };
        let Some(entry) = target else {
            return Ok(state);
        };
        self.connection.client.state().navigation_events.clear();
        self.call("Page.navigateToHistoryEntry", json!({ "entryId": entry }))
            .await?;
        self.wait_for_load(HISTORY_LOAD_TIMEOUT).await;
        self.history().await
    }

    pub async fn text(&mut self) -> Result<Value> {
        let value = self
            .evaluate("document.body ? document.body.innerText : ''")
            .await?;
        Ok(json!({ "text": value }))
    }

    pub async fn screenshot(&mut self) -> Result<Value> {
        let reply = self
            .call("Page.captureScreenshot", json!({ "format": "png" }))
            .await?;
        Ok(json!({ "format": "png", "data": reply.get("data") }))
    }

    /// One frame for a preview, as base64 JPEG.
    pub async fn frame(&mut self, quality: u32) -> Result<String> {
        self.pending_frame(quality).await
    }

    /// An owned capture future; waiting for it does not borrow the page-session lock.
    /// Its connection handle cannot extend the browser child's lifetime.
    pub fn pending_frame(
        &self,
        quality: u32,
    ) -> impl std::future::Future<Output = Result<String>> + Send + use<> {
        let client = self.connection.client.clone();
        let session = self.session_id.clone();
        async move {
            let reply = client
                .send(
                    "Page.captureScreenshot",
                    json!({ "format": "jpeg", "quality": quality }),
                    Some(session),
                    false,
                    FRAME_TIMEOUT,
                )
                .await?;
            reply
                .get("data")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| failed("the browser returned no frame"))
        }
    }

    pub async fn set_viewport(&mut self, width: u32, height: u32) -> Result<()> {
        self.call(
            "Emulation.setDeviceMetricsOverride",
            json!({ "width": width, "height": height, "deviceScaleFactor": 1, "mobile": false }),
        )
        .await
        .map(|_| ())
    }

    /// Lays the page out `zoom` times larger in the same frame size.
    pub async fn set_view(
        &mut self,
        width: u32,
        height: u32,
        zoom: f64,
        mobile: bool,
    ) -> Result<()> {
        self.call(
            "Emulation.setDeviceMetricsOverride",
            json!({
                "width": (f64::from(width) / zoom).round(),
                "height": (f64::from(height) / zoom).round(),
                "deviceScaleFactor": zoom,
                "mobile": mobile,
            }),
        )
        .await?;
        self.call(
            "Emulation.setTouchEmulationEnabled",
            json!({ "enabled": mobile }),
        )
        .await
        .map(|_| ())
    }

    /// Answers the page's open `alert`, `confirm` or `prompt`. False if none was open.
    pub async fn answer_dialog(&mut self, accept: bool, text: Option<&str>) -> Result<bool> {
        let mut params = json!({ "accept": accept });
        if let Some(text) = text {
            params["promptText"] = json!(text);
        }
        match self.call("Page.handleJavaScriptDialog", params).await {
            Ok(_) => Ok(true),
            Err(error) if error.to_string().contains("No dialog is showing") => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// `light` or `dark` for `prefers-color-scheme`; anything else follows the system.
    pub async fn set_appearance(&mut self, appearance: &str) -> Result<()> {
        let value = if matches!(appearance, "light" | "dark") {
            appearance
        } else {
            ""
        };
        self.call(
            "Emulation.setEmulatedMedia",
            json!({ "features": [{ "name": "prefers-color-scheme", "value": value }] }),
        )
        .await
        .map(|_| ())
    }

    pub async fn reload(&mut self, hard: bool) -> Result<()> {
        self.call("Page.reload", json!({ "ignoreCache": hard }))
            .await
            .map(|_| ())
    }

    pub async fn clear(&mut self, cookies: bool, cache: bool) -> Result<()> {
        if cookies {
            self.call("Network.clearBrowserCookies", json!({})).await?;
        }
        if cache {
            self.call("Network.clearBrowserCache", json!({})).await?;
        }
        Ok(())
    }

    /// The page's title.
    pub async fn title(&mut self) -> Result<String> {
        self.title_within(CALL_TIMEOUT).await
    }

    /// The page's title with its own limit. A title read sent as the document swaps
    /// can go unanswered, and the caller's page is held for the whole wait, so a
    /// periodic reader gives it a short one and reads again on its next look.
    pub async fn title_within(&mut self, limit: Duration) -> Result<String> {
        Ok(self
            .evaluate_within("document.title", limit)
            .await?
            .as_str()
            .unwrap_or_default()
            .to_owned())
    }

    /// Runs a page-side read and hands back its value.
    pub async fn read(&mut self, expression: &str) -> Result<Value> {
        self.read_within(expression, CALL_TIMEOUT).await
    }

    /// A page-side read with its own limit; see `title_within`.
    pub async fn read_within(&mut self, expression: &str, limit: Duration) -> Result<Value> {
        self.evaluate_within(expression, limit).await
    }

    /// Runs a read in a world of its own, which shares the page's DOM but not its
    /// scripts, so the page cannot replace what the read calls. Fails at once
    /// while a dialog holds the page rather than wait behind it.
    pub async fn isolated_read(&mut self, expression: &str) -> Result<Value> {
        self.isolated_read_within(expression, CALL_TIMEOUT).await
    }

    /// An isolated read with its own limit; see `title_within`.
    pub async fn isolated_read_within(
        &mut self,
        expression: &str,
        limit: Duration,
    ) -> Result<Value> {
        let (generation, world, frame) = {
            let state = self.connection.client.state();
            (
                state.document.generation,
                state.document.world,
                state.document.frame.clone(),
            )
        };
        let context = match world {
            Some((made, context)) if made == generation => context,
            _ => {
                let world = self
                    .call_unless_dialog_within(
                        "Page.createIsolatedWorld",
                        json!({ "frameId": frame, "worldName": "orbyn-read" }),
                        limit,
                    )
                    .await?;
                let context = world
                    .get("executionContextId")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| failed("no isolated world"))?;
                self.connection.client.state().document.world = Some((generation, context));
                context
            }
        };
        let reply = self
            .call_unless_dialog_within(
                "Runtime.evaluate",
                json!({ "expression": expression, "returnByValue": true, "contextId": context }),
                limit,
            )
            .await
            .inspect_err(|_| self.connection.client.state().document.world = None)?;
        if reply.get("exceptionDetails").is_some() {
            return Err(failed("the page raised an error"));
        }
        Ok(reply
            .pointer("/result/value")
            .cloned()
            .unwrap_or(Value::Null))
    }

    /// The bridge events seen since the last look, oldest first.
    pub fn take_events(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.connection.client.state().kept)
    }

    /// A browser-wide DevTools call, such as where downloads go.
    pub async fn browser_command(&mut self, method: &str, params: Value) -> Result<Value> {
        self.browser_call(method, params).await
    }

    /// A DevTools input call, for a person driving a preview.
    pub async fn input(&mut self, method: &str, params: Value) -> Result<()> {
        self.call(method, params).await.map(|_| ())
    }

    /// Clicks through input events, so the page sees a trusted click.
    pub async fn click(&mut self, selector: &str) -> Result<Value> {
        self.click_point(selector).await?;
        Ok(json!({ "clicked": selector }))
    }

    /// The point actually dispatched, used by the preview's content-free cue.
    pub async fn click_point(&mut self, selector: &str) -> Result<(f64, f64)> {
        let locate = format!(
            "(() => {{ const el = document.querySelector({}); if (!el) return null; \
             el.scrollIntoView({{block: 'center'}}); const box = el.getBoundingClientRect(); \
             return {{ x: box.x + box.width / 2, y: box.y + box.height / 2 }}; }})()",
            Value::String(selector.to_owned())
        );
        let point = self.evaluate(&locate).await?;
        let (Some(x), Some(y)) = (
            point.get("x").and_then(Value::as_f64),
            point.get("y").and_then(Value::as_f64),
        ) else {
            return Err(failed(format!("nothing matches {selector}")));
        };
        for kind in ["mousePressed", "mouseReleased"] {
            self.call(
                "Input.dispatchMouseEvent",
                json!({ "type": kind, "x": x, "y": y, "button": "left", "clickCount": 1 }),
            )
            .await?;
        }
        Ok((x, y))
    }
}
