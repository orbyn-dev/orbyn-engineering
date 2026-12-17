//! Read-only provider-native MCP, tool and permission policy: Codex `config.toml` MCP servers
//! and approval/sandbox settings, Claude `settings.json` permission counts/mode and project
//! `.mcp.json` server names. Names, counts and transport kinds only — commands, args, URLs,
//! env/headers, tokens, rule text and paths are never read into the view. Admin/MDM policy
//! owns MCP/permission policy when a local admin layer exists; values are then not shown.

use std::collections::BTreeMap;
use std::path::Path;

use orbyn_contracts::{
    NativeMcp, NativeMcpScope, NativeMcpServer, NativeMcpTransport, NativePermissions,
    NativePolicyOwner, ProviderNativePolicy,
};
use serde_json::Value;
use toml_edit::{DocumentMut, Item, Table};

use super::{AdapterKind, ProfilePlan, codex_admin};

const MAX_CONFIG_BYTES: u64 = 1024 * 1024;
const MAX_MCP_JSON_BYTES: u64 = 256 * 1024;
const MAX_MCP_SERVERS: usize = 50;
const MAX_NAME_CHARS: usize = 120;
const MAX_VALUE_CHARS: usize = 80;

const CODEX_CONFIG: &str = "Codex config.toml";
const CLAUDE_SETTINGS: &str = "Claude settings.json";
const CLAUDE_MCP: &str = "Project .mcp.json";
const CODEX_ADMIN: &str = "Codex admin requirements";
const CLAUDE_ADMIN: &str = "Claude managed policy settings";
const ADMIN_CAVEAT: &str = "Cloud-managed or macOS MDM admin policy is not read here.";
pub(crate) const ADMIN_REASON: &str = "Managed by your organization (admin/MDM policy). MCP and permission settings are read-only here and their effective values are not shown.";
pub(crate) const ADMIN_UNREADABLE_REASON: &str = "Admin policy settings exist but could not be read, so MCP and permission settings cannot be reported.";
const CODEX_UNREADABLE_REASON: &str =
    "The Codex config could not be read safely; MCP and permission settings are not reported.";
const CLAUDE_UNREADABLE_REASON: &str =
    "The Claude settings could not be read safely; MCP and permission settings are not reported.";
const CODEX_POINTER_NOTE: &str = "Read-only here. Config edits model and effort only; MCP and permission keys are preserved there, not edited.";
const CLAUDE_POINTER_NOTE: &str = "Read-only here. Config edits model and effort only in Claude settings.json; MCP and permission keys are preserved there, not edited. A project .mcp.json is not edited by Orbyn.";
pub(crate) const MISSING_CODEX_NOTE: &str =
    "No Codex config.toml was found; MCP and permission settings are not reported.";
const MISSING_CLAUDE_SETTINGS_NOTE: &str =
    "No Claude settings.json was found; permission settings are not reported.";
const NO_PROJECT_NOTE: &str = "Select a project to read its .mcp.json.";
const NO_MCP_FILE_NOTE: &str = "No project .mcp.json was found.";

fn clean(value: &str, max: usize) -> Option<String> {
    let cleaned: String = value
        .trim()
        .chars()
        .filter(|character| !character.is_control())
        .take(max)
        .collect();
    let cleaned = cleaned.trim();
    (!cleaned.is_empty()).then(|| cleaned.to_owned())
}

fn read_capped(path: &Path, max: u64) -> std::result::Result<Option<Vec<u8>>, ()> {
    let metadata = match std::fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(()),
    };
    if !metadata.is_file() || metadata.len() > max {
        return Err(());
    }
    std::fs::read(path).map(Some).map_err(|_| ())
}

fn admin_policy(
    owner: NativePolicyOwner,
    locks_unknown: bool,
    admin_source: &str,
    reason: &str,
) -> ProviderNativePolicy {
    ProviderNativePolicy {
        owner,
        read_only: true,
        admin_managed: true,
        locks_unknown,
        read_only_reason: Some(reason.to_owned()),
        source: None,
        admin_source: Some(admin_source.to_owned()),
        config_pointer: false,
        permissions: None,
        mcp: None,
        notes: vec![ADMIN_CAVEAT.to_owned()],
    }
}

fn unreadable_user_config(source: &str, reason: &str) -> ProviderNativePolicy {
    ProviderNativePolicy {
        owner: NativePolicyOwner::Unknown,
        read_only: true,
        admin_managed: false,
        locks_unknown: false,
        read_only_reason: Some(reason.to_owned()),
        source: Some(source.to_owned()),
        admin_source: None,
        config_pointer: false,
        permissions: None,
        mcp: None,
        notes: vec![ADMIN_CAVEAT.to_owned()],
    }
}

fn default_transport(table: &Table) -> NativeMcpTransport {
    if table.get("command").and_then(Item::as_str).is_some() {
        NativeMcpTransport::Stdio
    } else if table.get("url").and_then(Item::as_str).is_some() {
        NativeMcpTransport::Http
    } else {
        NativeMcpTransport::Unknown
    }
}

fn mcp_list(
    entries: BTreeMap<String, NativeMcpTransport>,
    source: &str,
    scope: NativeMcpScope,
) -> NativeMcp {
    let server_count = entries.len() as u32;
    let servers: Vec<NativeMcpServer> = entries
        .into_iter()
        .take(MAX_MCP_SERVERS)
        .map(|(name, transport)| NativeMcpServer { name, transport })
        .collect();
    let servers_omitted = server_count.saturating_sub(servers.len() as u32);
    NativeMcp {
        source: source.to_owned(),
        scope,
        server_count,
        servers,
        servers_omitted,
    }
}

fn active_profile(root: &Table) -> Option<&Table> {
    let name = root.get("profile")?.as_str()?;
    root.get("profiles")?.as_table()?.get(name)?.as_table()
}

fn codex_effective_string(
    root: &Table,
    profile: Option<&Table>,
    key: &str,
    notes: &mut Vec<String>,
) -> (Option<String>, bool, bool) {
    let mut seen = false;
    let mut structured = false;
    let mut value = None;
    for table in [profile, Some(root)].into_iter().flatten() {
        if let Some(item) = table.get(key) {
            seen = true;
            match item.as_str() {
                Some(text) => value = clean(text, MAX_VALUE_CHARS),
                None => structured = true,
            }
            break;
        }
    }
    if structured {
        notes.push(format!(
            "Codex `{key}` is a structured value; it is not shown here."
        ));
    }
    (value, seen, structured)
}

fn codex_mcp(root: &Table, profile: Option<&Table>, notes: &mut Vec<String>) -> NativeMcp {
    let mut entries = BTreeMap::new();
    for (label, item) in [
        ("config", root.get("mcp_servers")),
        (
            "active profile",
            profile.and_then(|table| table.get("mcp_servers")),
        ),
    ] {
        let Some(item) = item else { continue };
        let Some(table) = item.as_table() else {
            notes.push(format!(
                "`mcp_servers` in the Codex {label} is not a table; its servers are not reported."
            ));
            continue;
        };
        for (raw_name, server) in table.iter() {
            let Some(name) = clean(raw_name, MAX_NAME_CHARS) else {
                continue;
            };
            let transport = server
                .as_table()
                .map(default_transport)
                .unwrap_or(NativeMcpTransport::Unknown);
            entries.insert(name, transport);
        }
    }
    mcp_list(entries, CODEX_CONFIG, NativeMcpScope::Config)
}

/// Codex native policy from the effective config file (instance or shared per ownership).
pub(crate) fn codex(plan: &ProfilePlan) -> ProviderNativePolicy {
    let admin = plan
        .admin
        .as_ref()
        .map(codex_admin::read_admin)
        .unwrap_or_default();
    if admin.unknown {
        return admin_policy(
            NativePolicyOwner::Unknown,
            true,
            CODEX_ADMIN,
            ADMIN_UNREADABLE_REASON,
        );
    }
    if admin.present {
        return admin_policy(NativePolicyOwner::Admin, false, CODEX_ADMIN, ADMIN_REASON);
    }
    let raw = match read_capped(&plan.path, MAX_CONFIG_BYTES) {
        Ok(Some(raw)) => raw,
        Ok(None) => {
            return ProviderNativePolicy {
                owner: NativePolicyOwner::User,
                read_only: true,
                admin_managed: false,
                locks_unknown: false,
                read_only_reason: None,
                source: None,
                admin_source: None,
                config_pointer: false,
                permissions: None,
                mcp: None,
                notes: vec![MISSING_CODEX_NOTE.to_owned(), ADMIN_CAVEAT.to_owned()],
            };
        }
        Err(()) => return unreadable_user_config(CODEX_CONFIG, CODEX_UNREADABLE_REASON),
    };
    let Ok(text) = std::str::from_utf8(&raw) else {
        return unreadable_user_config(CODEX_CONFIG, CODEX_UNREADABLE_REASON);
    };
    let Ok(document) = text.parse::<DocumentMut>() else {
        return unreadable_user_config(CODEX_CONFIG, CODEX_UNREADABLE_REASON);
    };
    let root = document.as_table();
    let profile = active_profile(root);
    let mut notes = vec![CODEX_POINTER_NOTE.to_owned()];
    if plan.shared && plan.forced_read_only.is_some() {
        notes.push(
            "This connection's own Codex home could not be isolated; reading the shared Codex config. Editing is refused."
                .to_owned(),
        );
    } else if plan.shared {
        notes.push(
            "This is the shared Codex config used by connections without their own isolated home."
                .to_owned(),
        );
    } else {
        notes.push(
            "This connection has its own isolated Codex config; edits there do not change the shared config."
                .to_owned(),
        );
    }
    notes.push(ADMIN_CAVEAT.to_owned());
    let (approval_policy, approval_seen, _) =
        codex_effective_string(root, profile, "approval_policy", &mut notes);
    let (sandbox_mode, sandbox_seen, _) =
        codex_effective_string(root, profile, "sandbox_mode", &mut notes);
    let mcp = codex_mcp(root, profile, &mut notes);
    let config_pointer = plan.forced_read_only.is_none();
    ProviderNativePolicy {
        owner: NativePolicyOwner::User,
        read_only: true,
        admin_managed: false,
        locks_unknown: false,
        read_only_reason: plan.forced_read_only.clone(),
        source: Some(CODEX_CONFIG.to_owned()),
        admin_source: None,
        config_pointer,
        permissions: Some(NativePermissions {
            source: CODEX_CONFIG.to_owned(),
            approval_policy,
            sandbox_mode,
            default_mode: None,
            allow_count: None,
            deny_count: None,
            ask_count: None,
            additional_directories_count: None,
            configured: approval_seen || sandbox_seen,
        }),
        mcp: Some(mcp),
        notes,
    }
}

fn claude_managed_state(path: Option<&Path>) -> (bool, bool) {
    let Some(path) = path else {
        return (false, false);
    };
    let metadata = match std::fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return (false, false),
        Err(_) => return (true, true),
    };
    if !metadata.is_file() || metadata.len() > MAX_CONFIG_BYTES {
        return (true, true);
    }
    let Ok(text) = std::fs::read_to_string(path) else {
        return (true, true);
    };
    let readable = matches!(serde_json::from_str::<Value>(&text), Ok(Value::Object(_)));
    (true, !readable)
}

fn claude_mcp_transport(server: &Value) -> NativeMcpTransport {
    let Some(server) = server.as_object() else {
        return NativeMcpTransport::Unknown;
    };
    if let Some(kind) = server.get("type").and_then(Value::as_str) {
        return match kind.trim().to_ascii_lowercase().as_str() {
            "stdio" => NativeMcpTransport::Stdio,
            "http" | "streamable-http" => NativeMcpTransport::Http,
            "sse" => NativeMcpTransport::Sse,
            _ => NativeMcpTransport::Unknown,
        };
    }
    if server.get("command").and_then(Value::as_str).is_some() {
        NativeMcpTransport::Stdio
    } else if server.get("url").and_then(Value::as_str).is_some() {
        NativeMcpTransport::Http
    } else {
        NativeMcpTransport::Unknown
    }
}

fn claude_mcp(project_path: Option<&Path>, notes: &mut Vec<String>) -> Option<NativeMcp> {
    let Some(project_path) = project_path else {
        notes.push(NO_PROJECT_NOTE.to_owned());
        return None;
    };
    let path = project_path.join(".mcp.json");
    let metadata = match std::fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            notes.push(NO_MCP_FILE_NOTE.to_owned());
            return None;
        }
        Err(_) => {
            notes.push(
                "Project .mcp.json could not be read safely; MCP servers are not reported."
                    .to_owned(),
            );
            return None;
        }
    };
    if metadata.file_type().is_symlink() {
        notes.push("Project .mcp.json is a symbolic link; it is not read.".to_owned());
        return None;
    }
    if !metadata.is_file() || metadata.len() > MAX_MCP_JSON_BYTES {
        notes.push(
            "Project .mcp.json could not be read safely; MCP servers are not reported.".to_owned(),
        );
        return None;
    }
    let Ok(text) = std::fs::read_to_string(&path) else {
        notes.push(
            "Project .mcp.json could not be read safely; MCP servers are not reported.".to_owned(),
        );
        return None;
    };
    let Ok(Value::Object(object)) = serde_json::from_str::<Value>(&text) else {
        notes.push(
            "Project .mcp.json could not be read safely; MCP servers are not reported.".to_owned(),
        );
        return None;
    };
    let Some(servers) = object.get("mcpServers") else {
        notes.push("No mcpServers were found in project .mcp.json.".to_owned());
        return None;
    };
    let Some(servers) = servers.as_object() else {
        notes.push(
            "Project .mcp.json mcpServers is not an object; MCP servers are not reported."
                .to_owned(),
        );
        return None;
    };
    let entries: BTreeMap<String, NativeMcpTransport> = servers
        .iter()
        .filter_map(|(raw_name, server)| {
            clean(raw_name, MAX_NAME_CHARS).map(|name| (name, claude_mcp_transport(server)))
        })
        .collect();
    Some(mcp_list(entries, CLAUDE_MCP, NativeMcpScope::Project))
}

fn claude_permissions(text: &str, notes: &mut Vec<String>) -> Option<NativePermissions> {
    let Ok(Value::Object(object)) = serde_json::from_str::<Value>(text) else {
        return None;
    };
    let Some(permissions) = object.get("permissions") else {
        notes.push("No permission settings are configured in Claude settings.json.".to_owned());
        return Some(NativePermissions {
            source: CLAUDE_SETTINGS.to_owned(),
            approval_policy: None,
            sandbox_mode: None,
            default_mode: None,
            allow_count: None,
            deny_count: None,
            ask_count: None,
            additional_directories_count: None,
            configured: false,
        });
    };
    let Some(permissions) = permissions.as_object() else {
        notes.push(
            "Claude permissions has an unexpected shape; permission settings are not reported."
                .to_owned(),
        );
        return None;
    };
    let mut configured = false;
    let mut default_mode = None;
    if let Some(item) = permissions.get("defaultMode") {
        configured = true;
        default_mode = item.as_str().and_then(|mode| clean(mode, MAX_VALUE_CHARS));
    }
    let count = |key: &str, notes: &mut Vec<String>| -> Option<u32> {
        let item = permissions.get(key)?;
        match item {
            Value::Array(items) => Some(items.len() as u32),
            _ => {
                notes.push(format!(
                    "Claude permissions.{key} is not a list; its count is not reported."
                ));
                None
            }
        }
    };
    let allow_count = count("allow", notes);
    let deny_count = count("deny", notes);
    let ask_count = count("ask", notes);
    let additional_directories_count = count("additionalDirectories", notes);
    if permissions.contains_key("allow")
        || permissions.contains_key("deny")
        || permissions.contains_key("ask")
        || permissions.contains_key("additionalDirectories")
    {
        configured = true;
    }
    Some(NativePermissions {
        source: CLAUDE_SETTINGS.to_owned(),
        approval_policy: None,
        sandbox_mode: None,
        default_mode,
        allow_count,
        deny_count,
        ask_count,
        additional_directories_count,
        configured,
    })
}

/// Claude native policy: permission counts/mode from `settings.json` and project `.mcp.json`.
pub(crate) fn claude(plan: &ProfilePlan, project_path: Option<&Path>) -> ProviderNativePolicy {
    let (managed_present, managed_unknown) = claude_managed_state(plan.managed_policy.as_deref());
    if managed_unknown {
        return admin_policy(
            NativePolicyOwner::Unknown,
            true,
            CLAUDE_ADMIN,
            ADMIN_UNREADABLE_REASON,
        );
    }
    if managed_present {
        return admin_policy(NativePolicyOwner::Admin, false, CLAUDE_ADMIN, ADMIN_REASON);
    }
    let mut notes = vec![CLAUDE_POINTER_NOTE.to_owned(), ADMIN_CAVEAT.to_owned()];
    let raw = match read_capped(&plan.path, MAX_CONFIG_BYTES) {
        Ok(Some(raw)) => raw,
        Ok(None) => {
            notes.insert(0, MISSING_CLAUDE_SETTINGS_NOTE.to_owned());
            let mcp = claude_mcp(project_path, &mut notes);
            return ProviderNativePolicy {
                owner: NativePolicyOwner::User,
                read_only: true,
                admin_managed: false,
                locks_unknown: false,
                read_only_reason: None,
                source: None,
                admin_source: None,
                config_pointer: false,
                permissions: None,
                mcp,
                notes,
            };
        }
        Err(()) => return unreadable_user_config(CLAUDE_SETTINGS, CLAUDE_UNREADABLE_REASON),
    };
    let Ok(text) = std::str::from_utf8(&raw) else {
        return unreadable_user_config(CLAUDE_SETTINGS, CLAUDE_UNREADABLE_REASON);
    };
    if !matches!(serde_json::from_str::<Value>(text), Ok(Value::Object(_))) {
        return unreadable_user_config(CLAUDE_SETTINGS, CLAUDE_UNREADABLE_REASON);
    }
    let permissions = claude_permissions(text, &mut notes);
    let mcp = claude_mcp(project_path, &mut notes);
    let config_pointer = plan.forced_read_only.is_none();
    ProviderNativePolicy {
        owner: NativePolicyOwner::User,
        read_only: true,
        admin_managed: false,
        locks_unknown: false,
        read_only_reason: plan.forced_read_only.clone(),
        source: Some(CLAUDE_SETTINGS.to_owned()),
        admin_source: None,
        config_pointer,
        permissions,
        mcp,
        notes,
    }
}

/// Reads one supported profile's native policy; unsupported providers return `None`.
pub(crate) fn read(plan: &ProfilePlan, project_path: Option<&Path>) -> ProviderNativePolicy {
    match plan.kind {
        AdapterKind::CodexToml => codex(plan),
        AdapterKind::ClaudeJson => claude(plan, project_path),
    }
}
