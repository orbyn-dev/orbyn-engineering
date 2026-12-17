//! Read-only probes for `fx`: multi-backend status, per-backend models, and per-cwd default.
//! Never opens an `fx acp` session, which fx would persist under `~/.fx`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use futures_util::future::join_all;
use orbyn_contracts::{AuthState, ModelInfo, ModelOption};
use serde_json::Value;
use tokio::io::AsyncReadExt;
use tokio::process::Command;

use super::probe::Captured;
use crate::agents::driver::ModelCatalog;
use crate::error::{CoreError, Result};
use crate::host::process::{ResolvedCommand, resolve};

const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_CAPTURE: u64 = 256 * 1024;
pub(crate) const FX_DEFAULT_MODEL_SLUG: &str = "default";
pub(crate) const FX_DEFAULT_EFFORT: &str = "medium";
pub(crate) const FX_DEFAULT_EFFORT_LEVELS: &[&str] = &["low", "medium", "high", "xhigh", "max"];
pub(crate) const FX_BUILT_IN_BACKENDS: &[(&str, &str, &str)] = &[
    ("gateway", "Vercel AI Gateway", "fx login"),
    ("google", "Google", "fx login google"),
    ("codex", "Codex subscription", "fx login codex"),
    ("grok", "Grok subscription", "fx login grok"),
];

#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FxProbe {
    pub auth: AuthState,
    pub modes: Option<Vec<String>>,
}
impl Default for FxProbe {
    fn default() -> Self {
        Self {
            auth: AuthState::Unknown,
            modes: None,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FxStatusJson {
    pub auth: AuthState,
    pub auth_label: Option<String>,
    pub auth_help: Option<String>,
    pub model: Option<String>,
    pub model_source: Option<String>,
    pub modes: Option<Vec<String>>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FxListedModel {
    pub id: String,
    pub name: String,
    pub efforts: Option<Vec<String>>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FxSubProvider {
    pub name: String,
    pub unavailable_reason: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FxBackendProbe {
    pub id: String,
    pub name: String,
    pub signed_in: Option<bool>,
    pub sign_in_hint: String,
    pub models: Option<Vec<FxListedModel>>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FxFullProbe {
    pub auth: AuthState,
    pub auth_label: Option<String>,
    pub modes: Option<Vec<String>>,
    pub default_model_label: Option<String>,
    pub backends: Vec<FxBackendProbe>,
    pub sub_providers: Vec<FxSubProvider>,
    pub problem: Option<String>,
}
#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FxModelChoice {
    pub backend: String,
    pub model: String,
}

fn non_empty(raw: Option<&str>) -> Option<String> {
    let s = raw?.trim();
    (!s.is_empty()).then(|| s.to_owned())
}

/// Reads custom `providers` keys from `$FX_HOME/settings.json` (else `$HOME/.fx/settings.json`).
pub(crate) fn read_configured_backends(fx_home: Option<&Path>, home: Option<&Path>) -> Vec<String> {
    let profile = fx_home
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .or_else(|| {
            home.filter(|p| !p.as_os_str().is_empty())
                .map(|h| h.join(".fx"))
        });
    let text = profile.and_then(|p| std::fs::read_to_string(p.join("settings.json")).ok());
    let val = text.and_then(|t| serde_json::from_str::<Value>(&t).ok());
    let Some(map) = val.as_ref().and_then(|v| v.get("providers")?.as_object()) else {
        return Vec::new();
    };
    map.keys()
        .filter(|id| {
            let mut b = id.bytes();
            let valid = b.next().is_some_and(|c| c.is_ascii_alphabetic())
                && b.all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'));
            valid
                && !FX_BUILT_IN_BACKENDS
                    .iter()
                    .any(|(x, _, _)| x.eq_ignore_ascii_case(id))
        })
        .cloned()
        .collect()
}

/// Runs an fx command under `child_env::for_engine` with env overlays, neutral cwd, and 256 KiB cap.
pub(crate) async fn capture_fx(
    cmd: &ResolvedCommand,
    args: &[&str],
    env_overrides: &[(&str, &str)],
    cwd: Option<&Path>,
    timeout: Duration,
) -> Option<Captured> {
    let mut child = Command::new(&cmd.program);
    let cwd = cwd.map_or_else(std::env::temp_dir, Path::to_path_buf);
    child.args(&cmd.prefix).args(args).current_dir(cwd);
    child
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    crate::host::child_env::for_engine(child.as_std_mut());
    child.envs(env_overrides.iter().copied());
    let mut proc = child.spawn().ok()?;
    let mut lo = proc.stdout.take()?.take(MAX_CAPTURE);
    let mut le = proc.stderr.take()?.take(MAX_CAPTURE);
    let read = async {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        tokio::try_join!(lo.read_to_end(&mut out), le.read_to_end(&mut err)).ok()?;
        let st = match proc.try_wait().ok()? {
            Some(s) => s,
            None if out.len() as u64 >= MAX_CAPTURE || err.len() as u64 >= MAX_CAPTURE => {
                proc.start_kill().ok()?;
                proc.wait().await.ok()?
            }
            None => proc.wait().await.ok()?,
        };
        Some((st, out, err))
    };
    let (st, out, err) = tokio::time::timeout(timeout, read).await.ok()??;
    Some(Captured {
        status: st.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out).into_owned(),
        stderr: String::from_utf8_lossy(&err).into_owned(),
    })
}

pub(crate) fn is_unknown_fx_backend(o: &Captured) -> bool {
    let low = format!("{}\n{}", o.stdout, o.stderr).to_ascii_lowercase();
    o.status != 0
        && (low.contains("unknown provider") || low.contains("unknown configured provider"))
}

/// Parses `fx status --json` output (and plain-text signed-out fallbacks).
pub(crate) fn parse_fx_status_json(status: i32, text: &str) -> FxStatusJson {
    let mut res = FxStatusJson {
        auth: AuthState::Unknown,
        auth_label: None,
        auth_help: None,
        model: None,
        model_source: None,
        modes: None,
    };
    let Ok(v) = serde_json::from_str::<Value>(text.trim()) else {
        let low = text.to_ascii_lowercase();
        let keys = ["missing", "logged out", "unauthenticated", "fx login"];
        if status != 0 && keys.iter().any(|k| low.contains(k)) {
            res.auth = AuthState::LoggedOut;
        }
        return res;
    };
    match v.get("auth") {
        Some(Value::String(s)) => {
            if let Some(t) = non_empty(Some(s)) {
                let out = [
                    "missing",
                    "none",
                    "unauthenticated",
                    "logged_out",
                    "logged-out",
                ];
                if out.contains(&t.to_ascii_lowercase().as_str()) {
                    res.auth = AuthState::LoggedOut;
                } else {
                    res.auth = AuthState::LoggedIn;
                    res.auth_label = Some(t);
                }
            }
        }
        Some(Value::Bool(true)) => res.auth = AuthState::LoggedIn,
        Some(Value::Bool(false) | Value::Null) => res.auth = AuthState::LoggedOut,
        Some(Value::Object(o)) => match o.get("authenticated").or_else(|| o.get("loggedIn")) {
            Some(Value::Bool(true)) => res.auth = AuthState::LoggedIn,
            Some(Value::Bool(false)) => res.auth = AuthState::LoggedOut,
            _ => {}
        },
        _ => {}
    }
    res.auth_help = non_empty(v.get("auth_help").and_then(Value::as_str));
    res.model = non_empty(v.get("model").and_then(Value::as_str));
    res.model_source = non_empty(v.get("model_source").and_then(Value::as_str));
    res.modes = v.get("modes").and_then(Value::as_array).map(|a| {
        a.iter()
            .filter_map(|x| non_empty(x.as_str().or_else(|| x.get("id")?.as_str())))
            .collect()
    });
    res
}

/// Maps `fx status --json`'s `model_source` back to a backend id (`gateway` when omitted).
pub(crate) fn fx_status_backend(model_source: Option<&str>) -> String {
    let Some(src) = non_empty(model_source) else {
        return "gateway".into();
    };
    FX_BUILT_IN_BACKENDS
        .iter()
        .find(|(_, n, _)| *n == src)
        .map_or(src, |(id, _, _)| (*id).into())
}

/// Parses `fx models --json` into ordered, deduplicated models with display names and efforts.
pub(crate) fn parse_fx_models_json(text: &str) -> Option<Vec<FxListedModel>> {
    let v: Value = serde_json::from_str(text.trim()).ok()?;
    let ids = v.get("ids")?.as_array()?;
    let metas = v.get("models").and_then(Value::as_array);
    let (mut seen, mut out) = (HashSet::new(), Vec::new());
    for raw in ids {
        let Some(id) = non_empty(raw.as_str()).filter(|id| seen.insert(id.clone())) else {
            continue;
        };
        let meta = metas.and_then(|arr| {
            arr.iter().find(|e| {
                non_empty(e.get("id").and_then(Value::as_str)).as_deref() == Some(id.as_str())
            })
        });
        let name = meta
            .and_then(|e| non_empty(e.get("name")?.as_str()))
            .unwrap_or_else(|| id.clone());
        let efforts = meta.and_then(|e| e.get("efforts")?.as_array()).map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        });
        out.push(FxListedModel { id, name, efforts });
    }
    Some(out)
}

/// Builds `effort` option: prepends `auto`, defaults to `medium` else `auto`,
/// falls back to `FX_DEFAULT_EFFORT_LEVELS` when `None`, returns `None` for `Some(&[])`.
pub(crate) fn fx_effort_option(efforts: Option<&[String]>) -> Option<ModelOption> {
    let levels: Vec<&str> = match efforts {
        Some(xs) => xs
            .iter()
            .map(String::as_str)
            .filter(|s| !s.is_empty() && *s != "auto")
            .collect(),
        None => FX_DEFAULT_EFFORT_LEVELS.to_vec(),
    };
    if levels.is_empty() {
        return None;
    }
    let def = if levels.contains(&FX_DEFAULT_EFFORT) {
        FX_DEFAULT_EFFORT
    } else {
        "auto"
    };
    let mut opt =
        crate::agents::driver::effort_option(std::iter::once("auto").chain(levels), Some(def));
    for v in &mut opt.values {
        if v.id == "xhigh" {
            v.label = "Extra High".into();
        }
    }
    Some(opt)
}

async fn probe_one_backend(
    cmd: &ResolvedCommand,
    id: String,
    name: String,
    login: Option<&'static str>,
) -> Option<FxBackendProbe> {
    let env = [
        ("FX_PROVIDER", id.as_str()),
        ("FX_MODEL", FX_DEFAULT_MODEL_SLUG),
    ];
    let out = capture_fx(cmd, &["status", "--json"], &env, None, PROBE_TIMEOUT).await;
    if out.as_ref().is_some_and(is_unknown_fx_backend) {
        return None;
    }
    let st = out.map(|o| parse_fx_status_json(o.status, status_body(&o)));
    let signed_in = st.as_ref().and_then(|s| match s.auth {
        AuthState::LoggedIn => Some(true),
        AuthState::LoggedOut => Some(false),
        _ => None,
    });
    let models = match signed_in {
        Some(false) => None,
        _ => capture_fx(cmd, &["models", "--json"], &env, None, PROBE_TIMEOUT)
            .await
            .filter(|o| o.status == 0)
            .and_then(|o| parse_fx_models_json(&o.stdout)),
    };
    let sign_in_hint = match login {
        Some(c) => format!("Signed out. Run `{c}` on this machine."),
        None => st
            .and_then(|s| s.auth_help)
            .unwrap_or_else(|| "fx has no credential for this backend.".into()),
    };
    Some(FxBackendProbe {
        id,
        name,
        signed_in,
        sign_in_hint,
        models,
    })
}

fn assemble_full_probe(base: FxStatusJson, backends: Vec<FxBackendProbe>) -> FxFullProbe {
    let def_id = fx_status_backend(base.model_source.as_deref());
    let def_b = backends.iter().find(|b| b.id == def_id);
    let default_model_label = base.model.as_deref().map(|id| {
        def_b
            .and_then(|b| b.models.as_deref()?.iter().find(|m| m.id == id))
            .map_or_else(|| id.to_owned(), |m| m.name.clone())
    });
    let sub_providers = backends
        .iter()
        .map(|b| FxSubProvider {
            name: b.name.clone(),
            unavailable_reason: (b.signed_in == Some(false)).then(|| b.sign_in_hint.clone()),
        })
        .collect();
    let (auth, auth_label) = match backends.iter().find(|b| b.signed_in == Some(true)) {
        Some(b) if base.auth != AuthState::LoggedIn => (AuthState::LoggedIn, Some(b.name.clone())),
        _ => (base.auth, base.auth_label),
    };
    let list_err = !backends.iter().any(|b| b.signed_in != Some(false))
        || backends
            .iter()
            .any(|b| b.signed_in != Some(false) && b.models.is_none());
    let problem = match auth {
        AuthState::LoggedOut => Some("Run `fx login` to sign in.".into()),
        AuthState::Unknown => {
            Some("fx is installed but login state could not be determined.".into())
        }
        _ if def_b.is_some_and(|b| b.signed_in == Some(false)) => {
            let n = &def_b.unwrap().name;
            Some(format!(
                "fx's default backend, {n}, is signed out. Pick a model on another backend or sign in."
            ))
        }
        _ if list_err => Some(
            "fx is installed but model listing failed. Model options may be incomplete.".into(),
        ),
        _ => None,
    };
    FxFullProbe {
        auth,
        auth_label,
        modes: base.modes,
        default_model_label,
        backends,
        sub_providers,
        problem,
    }
}

fn status_body(o: &Captured) -> &str {
    if o.stdout.trim().is_empty() {
        return &o.stderr;
    }
    &o.stdout
}

/// Probes baseline `fx status --json` plus all built-in and configured custom backends concurrently.
pub(crate) async fn probe_fx_full(program: &str) -> FxFullProbe {
    let Some(cmd) = resolve(program) else {
        return assemble_full_probe(parse_fx_status_json(0, ""), Vec::new());
    };
    let fx = std::env::var_os("FX_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let home = crate::tools::claude_skills::home();
    probe_fx_full_with(
        &cmd,
        read_configured_backends(fx.as_deref(), home.as_deref()),
    )
    .await
}

async fn probe_fx_full_with(cmd: &ResolvedCommand, custom_ids: Vec<String>) -> FxFullProbe {
    let base_fut = async {
        match capture_fx(cmd, &["status", "--json"], &[], None, PROBE_TIMEOUT).await {
            Some(o) => parse_fx_status_json(o.status, status_body(&o)),
            None => parse_fx_status_json(0, ""),
        }
    };
    let targets = FX_BUILT_IN_BACKENDS
        .iter()
        .map(|&(id, name, login)| (id.to_owned(), name.to_owned(), Some(login)))
        .chain(custom_ids.into_iter().map(|id| (id.clone(), id, None)));
    let futs = targets.map(|(i, n, l)| probe_one_backend(cmd, i, n, l));
    let (base, probed) = tokio::join!(base_fut, join_all(futs));
    assemble_full_probe(base, probed.into_iter().flatten().collect())
}

pub(crate) fn build_fx_model_catalog(probe: &FxFullProbe) -> ModelCatalog {
    let mk = |id: String, label, desc, eff: Option<&[String]>| ModelInfo {
        is_default: id == FX_DEFAULT_MODEL_SLUG,
        id,
        label,
        description: desc,
        custom: false,
        options: fx_effort_option(eff).into_iter().collect(),
        input_modalities: Vec::new(),
        context_window: None,
        supports_tools: None,
        upgrade: None,
    };
    let def = probe.default_model_label.as_deref();
    let def_label = def.map_or_else(|| "Default".into(), |l| format!("Default ({l})"));
    let mut models = vec![mk(FX_DEFAULT_MODEL_SLUG.into(), def_label, None, None)];
    for b in probe.backends.iter().filter(|b| b.signed_in != Some(false)) {
        for m in b.models.as_deref().unwrap_or_default() {
            let (id, name, desc) = (
                format!("{}:{}", b.id, m.id),
                m.name.clone(),
                Some(b.name.clone()),
            );
            models.push(mk(id, name, desc, m.efforts.as_deref()));
        }
    }
    ModelCatalog::engine(models)
}

pub(crate) async fn probe_fx_models(program: &str) -> Result<Option<ModelCatalog>> {
    resolve(program).ok_or_else(|| {
        CoreError::EngineUnavailable("fx is not installed or not on PATH.".into())
    })?;
    let full = probe_fx_full(program).await;
    if full.auth == AuthState::Unknown && full.backends.iter().all(|b| b.models.is_none()) {
        return Ok(None);
    }
    Ok(Some(build_fx_model_catalog(&full)))
}

#[allow(dead_code)]
pub(crate) async fn read_fx_default_choice(program: &str, cwd: &Path) -> Option<FxModelChoice> {
    let o = capture_fx(
        &resolve(program)?,
        &["status", "--json"],
        &[],
        Some(cwd),
        PROBE_TIMEOUT,
    )
    .await?;
    let p = (o.status == 0).then(|| parse_fx_status_json(o.status, &o.stdout))?;
    Some(FxModelChoice {
        backend: fx_status_backend(p.model_source.as_deref()),
        model: p.model?,
    })
}

#[allow(dead_code)]
pub(crate) fn parse_fx_status(status: i32, text: &str) -> FxProbe {
    let p = parse_fx_status_json(status, text);
    FxProbe {
        auth: p.auth,
        modes: p.modes,
    }
}

#[allow(dead_code)]
pub(crate) async fn probe_fx_status(program: &str) -> FxProbe {
    let Some(cmd) = resolve(program) else {
        return FxProbe::default();
    };
    capture_fx(&cmd, &["status", "--json"], &[], None, PROBE_TIMEOUT)
        .await
        .map_or_else(FxProbe::default, |o| {
            parse_fx_status(o.status, status_body(&o))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    #[test]
    fn backends_models_efforts_and_auth_promotion() {
        let dir = TempDir::new();
        let (home, fx) = (dir.path().join("home"), dir.path().join("fx"));
        std::fs::create_dir_all(home.join(".fx")).unwrap();
        std::fs::create_dir_all(&fx).unwrap();
        let h = r#"{"providers":{"local":{},"ep_1":{},"Gateway":{},"1bad":{},"a:b":{}}}"#;
        std::fs::write(home.join(".fx/settings.json"), h).unwrap();
        assert!(read_configured_backends(None, Some(&home)) == ["ep_1", "local"]);
        let f = r#"{"providers":{"corp":{},"codex":{}}}"#;
        std::fs::write(fx.join("settings.json"), f).unwrap();
        assert!(read_configured_backends(Some(&fx), Some(&home)) == ["corp"]);

        let raw = r#"{"ids":["g/1","o/2","m/3","c/4","g/1"],"models":[{"id":"g/1","name":"G1","efforts":["low","medium","high"]},{"id":"o/2","name":"O2","efforts":["low","high"]},{"id":"m/3","name":"M3","efforts":[]},{"id":"c/4","name":null,"efforts":null}]}"#;
        let ms = parse_fx_models_json(raw).unwrap();
        assert!(ms.len() == 4 && ms[0].name == "G1" && ms[3].name == "c/4");
        let e0 = fx_effort_option(ms[0].efforts.as_deref()).unwrap().values;
        assert!(e0[0].id == "auto" && !e0[0].default && e0[2].id == "medium" && e0[2].default);
        assert!(fx_effort_option(ms[1].efforts.as_deref()).unwrap().values[0].default);
        assert!(fx_effort_option(ms[2].efforts.as_deref()).is_none());
        let fb = fx_effort_option(ms[3].efforts.as_deref()).unwrap().values;
        assert!(fb.len() == 6 && fb[0].id == "auto" && fb[2].id == "medium" && fb[2].default);

        let base = parse_fx_status_json(0, r#"{"auth":"missing","model":"grok"}"#);
        let m = FxListedModel {
            id: "gpt-5".into(),
            name: "GPT 5".into(),
            efforts: None,
        };
        let mk = |id: &str, name: &str, si, models| FxBackendProbe {
            id: id.into(),
            name: name.into(),
            signed_in: si,
            sign_in_hint: "Out".into(),
            models,
        };
        let gw = mk("gateway", "Vercel AI Gateway", Some(false), None);
        let cx = mk("codex", "Codex subscription", Some(true), Some(vec![m]));
        let full = assemble_full_probe(base, vec![gw, cx]);
        assert_eq!(full.auth, AuthState::LoggedIn);
        assert!(full.problem.as_deref().unwrap().contains("Gateway"));
        assert_eq!(full.auth_label.as_deref(), Some("Codex subscription"));
        assert_eq!(build_fx_model_catalog(&full).models[1].id, "codex:gpt-5");
        let cap = Captured {
            status: 1,
            stdout: String::new(),
            stderr: "unknown configured provider".into(),
        };
        assert!(is_unknown_fx_backend(&cap));
        assert_eq!(fx_status_backend(None), "gateway");
        assert_eq!(fx_status_backend(Some("Google")), "google");
        assert_eq!(fx_status_backend(Some("local")), "local");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn nonzero_signed_out_backend_skips_models() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new();
        let (script, marker) = (dir.path().join("fx-out"), dir.path().join("called"));
        let body = format!(
            "#!/bin/sh\n[ \"$1\" = \"status\" ] && printf 'fx: logged out\\n' >&2 && exit 1\n[ \"$1\" = \"models\" ] && : > \"{}\"\nexit 0\n",
            marker.display()
        );
        std::fs::write(&script, body).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let cmd = resolve(&script.to_string_lossy()).unwrap();
        let p = probe_one_backend(&cmd, "codex".into(), "Codex".into(), None).await;
        assert!(p.unwrap().signed_in == Some(false) && !marker.exists());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn probes_backends_skips_unknown_and_reads_per_cwd_default() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new();
        let (script, work) = (dir.path().join("fake-fx"), dir.path().join("project"));
        std::fs::create_dir_all(&work).unwrap();
        let body = "#!/bin/sh\nif [ \"$1\" = \"status\" ]; then\n  case \"$FX_PROVIDER\" in\n    \"\") case \"$PWD\" in */project) printf '{\"auth\":\"fx login\",\"model\":\"g4\",\"model_source\":\"Google\"}' ;; *) printf '{\"auth\":\"fx login\",\"model\":\"c1\",\"modes\":[{\"id\":\"ask\"}]}' ;; esac ;;\n    gateway) printf '{\"auth\":\"fx login\"}' ;;\n    google) printf 'fx: unknown configured provider\\n' >&2; exit 1 ;;\n    codex|grok) printf '{\"auth\":\"missing\"}' ;;\n    local) printf '{\"auth\":\"missing\",\"auth_help\":\"No local token.\"}' ;;\n  esac; exit 0\nfi\n[ \"$1\" = \"models\" ] && printf '{\"ids\":[\"c1\"],\"models\":[{\"id\":\"c1\",\"name\":\"Claude\",\"efforts\":[\"low\",\"medium\"]}]}' && exit 0\nexit 2\n";
        std::fs::write(&script, body).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let prog = script.to_string_lossy();
        let full = probe_fx_full_with(&resolve(&prog).unwrap(), vec!["local".into()]).await;
        let names: Vec<&str> = full.sub_providers.iter().map(|s| s.name.as_str()).collect();
        assert!(full.default_model_label.as_deref() == Some("Claude") && names.len() == 4);
        assert!(names[0] == "Vercel AI Gateway" && names[3] == "local");
        assert!(full.sub_providers[3].unavailable_reason.as_deref() == Some("No local token."));
        let choice = read_fx_default_choice(&prog, &work).await.unwrap();
        assert!(choice.backend == "google" && choice.model == "g4");
    }
}
