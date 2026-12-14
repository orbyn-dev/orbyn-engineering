//! Origin-guarded WebView bridge for `OrbynWebview` inside the GPUI / RSCode host.
//!
//! Enforces two invariants:
//! 1. Only exact loopback `http` origins matching the local `orbynd` port may invoke bridge commands.
//! 2. Only two commands exist on the bridge: `"person_key"` and `"crew_presence"`.

use std::net::{Ipv4Addr, Ipv6Addr};

use serde_json::Value;
use thiserror::Error;
use url::{Host, Url};

/// Strict allowlist of commands exposed to `OrbynWebview`.
pub const ALLOWED_COMMANDS: [&str; 2] = ["person_key", "crew_presence"];

/// Default WebKit message handler name injected into `OrbynWebview`.
pub const DEFAULT_HANDLER_NAME: &str = "orbynBridge";

/// Error returned when constructing an [`OrbynOriginGuard`] from an untrusted URL.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum OriginGuardError {
    #[error("invalid orbynd URL: {0}")]
    InvalidUrl(#[from] url::ParseError),
    #[error("orbynd URL must use http scheme")]
    NonHttpScheme,
    #[error("orbynd URL must not embed credentials")]
    EmbeddedCredentials,
    #[error("orbynd URL must target loopback (127.0.0.1, localhost, or [::1])")]
    NonLoopbackHost,
    #[error("orbynd URL must specify a valid port")]
    MissingPort,
}

/// Validates that a WebView message origin is strictly loopback (`127.0.0.1`, `localhost`,
/// or `[::1]`), uses `http`, and matches the exact `orbynd` port.
///
/// Prevents external origins and VS Code extension webviews (`vscode-webview://`) from
/// calling the Orbyn bridge, replacing RSCode's Windows `HOST_SITE` filter for `OrbynWebview`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OrbynOriginGuard {
    expected_port: u16,
}

impl OrbynOriginGuard {
    /// Builds an origin guard bound to the exact port of a loopback `http` `orbynd` URL.
    pub fn from_orbynd_url(orbynd_url: &str) -> Result<Self, OriginGuardError> {
        let parsed = Url::parse(orbynd_url)?;
        validate_loopback_http(&parsed)?;
        let port = parsed.port().ok_or(OriginGuardError::MissingPort)?;
        Ok(Self {
            expected_port: port,
        })
    }

    /// Builds an origin guard directly for a known loopback port.
    pub const fn for_port(expected_port: u16) -> Self {
        Self { expected_port }
    }

    /// Returns the exact loopback port accepted by this guard.
    pub const fn expected_port(&self) -> u16 {
        self.expected_port
    }

    /// Returns `true` only when `origin` is `http` on `127.0.0.1`, `localhost`, or `[::1]`
    /// with the exact `orbynd` port and no embedded credentials.
    pub fn is_allowed(&self, origin: &str) -> bool {
        let Ok(parsed) = Url::parse(origin) else {
            return false;
        };
        if validate_loopback_http(&parsed).is_err() {
            return false;
        }
        parsed.port_or_known_default() == Some(self.expected_port)
    }
}

fn validate_loopback_http(url: &Url) -> Result<(), OriginGuardError> {
    if url.scheme() != "http" {
        return Err(OriginGuardError::NonHttpScheme);
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(OriginGuardError::EmbeddedCredentials);
    }
    let is_loopback = match url.host() {
        Some(Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(addr)) => addr == Ipv4Addr::LOCALHOST,
        Some(Host::Ipv6(addr)) => addr == Ipv6Addr::LOCALHOST,
        None => false,
    };
    if !is_loopback {
        return Err(OriginGuardError::NonLoopbackHost);
    }
    Ok(())
}

/// Generates the cross-platform `DocumentStart` JS shim injecting
/// `window.__TAURI_INTERNALS__ = { invoke(command, args) }`.
///
/// Messages are posted via `window.webkit.messageHandlers[handler_name].postMessage`
/// (with WebView2 `window.chrome.webview.postMessage` fallback on Windows) and
/// promises are settled by `Native::evaluate` calling `window.__orbynBridgeResolve`.
pub fn document_start_script(handler_name: &str) -> String {
    let encoded_handler =
        serde_json::to_string(handler_name).expect("string JSON encoding never fails");
    format!(
        r#"(function () {{
  if (window.__TAURI_INTERNALS__ && typeof window.__TAURI_INTERNALS__.invoke === "function") {{
    return;
  }}
  var HANDLER = {encoded_handler};
  var nextId = 1;
  var pending = new Map();

  Object.defineProperty(window, "__orbynBridgeResolve", {{
    value: function (id, ok, payload) {{
      var entry = pending.get(id);
      if (!entry) return;
      pending.delete(id);
      if (ok) entry.resolve(payload);
      else entry.reject(payload);
    }},
    writable: false,
    configurable: false,
  }});

  function postToHost(message) {{
    var webkitHandler =
      window.webkit &&
      window.webkit.messageHandlers &&
      window.webkit.messageHandlers[HANDLER];
    if (webkitHandler && typeof webkitHandler.postMessage === "function") {{
      webkitHandler.postMessage(message);
      return true;
    }}
    var chromeWebview = window.chrome && window.chrome.webview;
    if (chromeWebview && typeof chromeWebview.postMessage === "function") {{
      chromeWebview.postMessage(message);
      return true;
    }}
    return false;
  }}

  Object.defineProperty(window, "__TAURI_INTERNALS__", {{
    value: Object.freeze({{
      invoke: function (command, args) {{
        return new Promise(function (resolve, reject) {{
          var id = nextId++;
          pending.set(id, {{ resolve: resolve, reject: reject }});
          var sent = false;
          try {{
            sent = postToHost({{
              id: id,
              command: String(command),
              args: args === undefined ? null : args,
            }});
          }} catch (err) {{
            pending.delete(id);
            reject(err);
            return;
          }}
          if (!sent) {{
            pending.delete(id);
            reject("unavailable");
          }}
        }});
      }},
    }}),
    writable: false,
    configurable: false,
  }});
}})();"#
    )
}

/// Callback interface used by [`BridgeDispatcher`] to confirm a person for `crew_presence`.
pub trait PresenceHandler: Send + Sync {
    /// Confirms the given `hold_id` with a native OS prompt and returns a one-time nonce.
    fn confirm(&self, hold_id: &str) -> Result<String, String>;
}

/// Strict 2-command bridge dispatcher for `OrbynWebview`.
pub struct BridgeDispatcher {
    origin_guard: OrbynOriginGuard,
    person_key: Option<String>,
    presence: Box<dyn PresenceHandler>,
}

impl BridgeDispatcher {
    /// Creates a new dispatcher enforcing `origin_guard` and delegating `crew_presence`.
    pub fn new(
        origin_guard: OrbynOriginGuard,
        person_key: Option<String>,
        presence: Box<dyn PresenceHandler>,
    ) -> Self {
        Self {
            origin_guard,
            person_key,
            presence,
        }
    }

    /// Dispatches a bridge call from `origin`.
    ///
    /// Rejects non-matching origins with `"forbidden_origin"` and any command outside
    /// `["person_key", "crew_presence"]` with `"unsupported_command"`.
    pub fn dispatch(
        &self,
        origin: &str,
        command: &str,
        args: Option<&Value>,
    ) -> Result<Value, String> {
        if !self.origin_guard.is_allowed(origin) {
            return Err("forbidden_origin".to_string());
        }

        match command {
            "person_key" => self
                .person_key
                .clone()
                .map(Value::String)
                .ok_or_else(|| "unavailable".to_string()),
            "crew_presence" => {
                let hold_id = args
                    .and_then(|v| v.get("holdId"))
                    .and_then(Value::as_str)
                    .filter(|id| !id.is_empty() && id.len() <= 256)
                    .ok_or_else(|| "invalid_hold_id".to_string())?;
                self.presence.confirm(hold_id).map(Value::String)
            }
            _ => Err("unsupported_command".to_string()),
        }
    }

    /// Formats the `Native::evaluate` JS call that settles a pending invoke promise.
    pub fn eval_response_script(call_id: u64, result: &Result<Value, String>) -> String {
        let (ok, payload) = match result {
            Ok(value) => (
                true,
                serde_json::to_string(value).unwrap_or_else(|_| "null".into()),
            ),
            Err(code) => (
                false,
                serde_json::to_string(code).unwrap_or_else(|_| "\"error\"".into()),
            ),
        };
        format!("window.__orbynBridgeResolve({call_id}, {ok}, {payload});")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct MockPresence {
        calls: Arc<AtomicUsize>,
        reply: Result<String, String>,
    }

    impl PresenceHandler for MockPresence {
        fn confirm(&self, hold_id: &str) -> Result<String, String> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.reply.clone().map(|nonce| format!("{nonce}:{hold_id}"))
        }
    }

    #[test]
    fn origin_guard_allows_exact_loopback_port_only() {
        let guard = OrbynOriginGuard::from_orbynd_url("http://127.0.0.1:4242").expect("valid");
        assert_eq!(guard.expected_port(), 4242);

        assert!(guard.is_allowed("http://127.0.0.1:4242"));
        assert!(guard.is_allowed("http://127.0.0.1:4242/threads"));
        assert!(guard.is_allowed("http://localhost:4242"));
        assert!(guard.is_allowed("http://LOCALHOST:4242/"));
        assert!(guard.is_allowed("http://[::1]:4242"));

        // Reject wrong port, wrong scheme, extension origins, file URLs, and spoofed hosts.
        assert!(!guard.is_allowed("http://127.0.0.1:4243"));
        assert!(!guard.is_allowed("http://localhost:80"));
        assert!(!guard.is_allowed("https://127.0.0.1:4242"));
        assert!(!guard.is_allowed("https://example.com"));
        assert!(!guard.is_allowed("https://example.com:4242"));
        assert!(!guard.is_allowed("vscode-webview://1234abcd"));
        assert!(!guard.is_allowed("file:///Users/test/index.html"));
        assert!(!guard.is_allowed("http://localhost.evil.com:4242"));
        assert!(!guard.is_allowed("http://127.0.0.1.evil.com:4242"));
        assert!(!guard.is_allowed("http://127.0.0.2:4242"));
        assert!(!guard.is_allowed("http://user:pass@127.0.0.1:4242"));
        assert!(!guard.is_allowed("not-a-url"));
    }

    #[test]
    fn origin_guard_requires_explicit_port() {
        assert_eq!(
            OrbynOriginGuard::from_orbynd_url("http://127.0.0.1"),
            Err(OriginGuardError::MissingPort)
        );
    }

    #[test]
    fn document_start_script_injects_tauri_internals_and_webkit_handler() {
        let script = document_start_script(DEFAULT_HANDLER_NAME);
        assert!(script.contains("window.__TAURI_INTERNALS__"));
        assert!(script.contains("window.webkit.messageHandlers"));
        assert!(script.contains("postMessage"));
        assert!(script.contains("__orbynBridgeResolve"));
        assert!(script.contains("\"orbynBridge\""));
    }

    #[test]
    fn dispatcher_enforces_origin_and_two_command_allowlist() {
        let calls = Arc::new(AtomicUsize::new(0));
        let dispatcher = BridgeDispatcher::new(
            OrbynOriginGuard::for_port(4242),
            Some("launch-person-key-xyz".to_string()),
            Box::new(MockPresence {
                calls: Arc::clone(&calls),
                reply: Ok("nonce-abc".to_string()),
            }),
        );

        // Valid origin + allowed commands succeed.
        assert_eq!(
            dispatcher.dispatch("http://127.0.0.1:4242", "person_key", None),
            Ok(json!("launch-person-key-xyz"))
        );
        let args = json!({ "holdId": "hold-42" });
        assert_eq!(
            dispatcher.dispatch("http://localhost:4242", "crew_presence", Some(&args)),
            Ok(json!("nonce-abc:hold-42"))
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // Arbitrary commands are rejected with "unsupported_command".
        for forbidden_cmd in ["restart_core", "pick_folder", "eval", "snapshot_take", ""] {
            assert_eq!(
                dispatcher.dispatch("http://127.0.0.1:4242", forbidden_cmd, None),
                Err("unsupported_command".to_string())
            );
        }

        // Forbidden origins never receive person_key or invoke PresenceHandler.
        for bad_origin in [
            "http://127.0.0.1:9999",
            "https://attacker.example",
            "vscode-webview://ext-id",
            "file:///tmp/x.html",
            "http://localhost.evil.com:4242",
        ] {
            let pk_res = dispatcher.dispatch(bad_origin, "person_key", None);
            assert_eq!(pk_res, Err("forbidden_origin".to_string()));
            assert!(!format!("{pk_res:?}").contains("launch-person-key-xyz"));

            let pres_res = dispatcher.dispatch(bad_origin, "crew_presence", Some(&args));
            assert_eq!(pres_res, Err("forbidden_origin".to_string()));
        }
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "forbidden origins must never reach PresenceHandler"
        );
    }

    #[test]
    fn eval_response_script_formats_ok_and_err_safely() {
        let ok_js = BridgeDispatcher::eval_response_script(7, &Ok(json!("nonce-1")));
        assert_eq!(ok_js, "window.__orbynBridgeResolve(7, true, \"nonce-1\");");

        let err_js =
            BridgeDispatcher::eval_response_script(8, &Err("forbidden_origin".to_string()));
        assert_eq!(
            err_js,
            "window.__orbynBridgeResolve(8, false, \"forbidden_origin\");"
        );
    }
}
