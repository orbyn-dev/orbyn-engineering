//! Codex MCP server editing through the Config ownership profile file: bounded write-only
//! add/update/rename/remove operations. Reads, previews, results and errors carry server
//! names and transport kinds only; command, args, URL, env, headers and tokens are never
//! echoed. `env`, headers and any other server fields are preserved untouched.

use std::collections::{BTreeMap, BTreeSet};

use orbyn_contracts::{
    ConfigMcpAction, ConfigMcpChange, ConfigMcpEdit, ConfigMcpServer, ConfigMcpTransport,
};
use toml_edit::{DocumentMut, Item, Table, Value, value};

pub(crate) const MAX_SERVERS: usize = 64;
const MAX_NAME: usize = 120;
const MAX_COMMAND: usize = 1024;
const MAX_ARGS: usize = 32;
const MAX_ARG: usize = 512;
const MAX_URL: usize = 2048;

/// What the file contains for `mcp_servers`, read as names and transport kinds only.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct McpState {
    pub servers: Vec<ConfigMcpServer>,
    /// True when `mcp_servers` is not a standard table, a server entry is not a table, or a
    /// server has both/neither `command` and `url`. Such content is preserved untouched.
    pub structured: bool,
    /// The whole `mcp_servers` table text, kept in memory only so a locked restore can tell
    /// whether any server value (including write-only command/args/url/env) would change. It is
    /// never serialized, returned or logged.
    pub raw: Option<String>,
    // Missing or malformed origins may never authorize carrying stored credentials forward.
    protected_origins: BTreeMap<String, Option<String>>,
}

fn transport_of(table: &Table) -> ConfigMcpTransport {
    let command = table.get("command").and_then(Item::as_str).is_some();
    let url = table.get("url").and_then(Item::as_str).is_some();
    match (command, url) {
        (true, false) => ConfigMcpTransport::Stdio,
        (false, true) => ConfigMcpTransport::Http,
        _ => ConfigMcpTransport::Unknown,
    }
}

/// Reads the current MCP table. Names are returned as stored and sorted; values never are.
pub(crate) fn state(root: &Table) -> McpState {
    let Some(item) = root.get("mcp_servers") else {
        return McpState::default();
    };
    let raw = Some(item.to_string());
    let Some(table) = item.as_table() else {
        return McpState {
            servers: Vec::new(),
            structured: true,
            raw,
            ..Default::default()
        };
    };
    let mut protected_origins = BTreeMap::new();
    let mut structured = false;
    let mut servers = Vec::new();
    for (name, item) in table.iter() {
        if let Some(server) = item.as_table()
            && ["http_headers", "env_http_headers", "bearer_token_env_var"]
                .iter()
                .any(|key| server.contains_key(key))
        {
            protected_origins.insert(
                name.to_owned(),
                server
                    .get("url")
                    .and_then(Item::as_str)
                    .and_then(http_origin),
            );
        }
        let transport = item
            .as_table()
            .map(transport_of)
            .unwrap_or(ConfigMcpTransport::Unknown);
        if transport == ConfigMcpTransport::Unknown {
            structured = true;
        }
        servers.push(ConfigMcpServer {
            name: name.to_owned(),
            transport,
        });
    }
    servers.sort_by(|left, right| left.name.cmp(&right.name));
    McpState {
        servers,
        protected_origins,
        structured,
        raw,
    }
}

/// A validated, concrete MCP operation ready to apply to the document.
#[derive(Clone, Debug)]
pub(crate) enum McpOp {
    Add {
        name: String,
        transport: ConfigMcpTransport,
        command: Option<String>,
        args: Vec<String>,
        url: Option<String>,
    },
    Update {
        name: String,
        rename_to: Option<String>,
        transport: ConfigMcpTransport,
        command: Option<String>,
        args: Option<Vec<String>>,
        url: Option<String>,
    },
    Remove {
        name: String,
    },
}

/// A previewed/applied operation: names, transports and whether write-only connection fields
/// were supplied, never their values.
#[derive(Clone, Debug)]
pub(crate) struct McpPlan {
    pub ops: Vec<McpOp>,
    pub changes: Vec<ConfigMcpChange>,
}

fn clean_name(raw: &str) -> Result<String, String> {
    let name = raw.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
        return Err("An MCP server name must be 1 to 120 printable characters.".to_owned());
    }
    Ok(name.to_owned())
}

fn clean_command(raw: &str, name: &str) -> Result<String, String> {
    let command = raw.trim();
    if command.is_empty()
        || command.chars().count() > MAX_COMMAND
        || command.chars().any(char::is_control)
    {
        return Err(format!(
            "The command for MCP server `{name}` must be 1 to 1024 printable characters."
        ));
    }
    Ok(command.to_owned())
}

fn check_args(args: &[String], name: &str) -> Result<(), String> {
    if args.len() > MAX_ARGS {
        return Err(format!(
            "MCP server `{name}` can have at most 32 arguments."
        ));
    }
    if args
        .iter()
        .any(|arg| arg.chars().count() > MAX_ARG || arg.chars().any(char::is_control))
    {
        return Err(format!(
            "Each argument for MCP server `{name}` must be at most 512 printable characters."
        ));
    }
    Ok(())
}

fn http_origin(raw: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(raw).ok()?;
    matches!(parsed.scheme(), "http" | "https").then(|| parsed.origin().ascii_serialization())
}

fn clean_url(raw: &str, name: &str) -> Result<String, String> {
    let url = raw.trim();
    let lower = url.to_ascii_lowercase();
    if url.is_empty()
        || url.chars().count() > MAX_URL
        || url
            .chars()
            .any(|character| character.is_control() || character.is_whitespace())
        || !(lower.starts_with("https://") || lower.starts_with("http://"))
    {
        return Err(format!(
            "The URL for MCP server `{name}` must start with http:// or https:// and be at most 2048 characters."
        ));
    }
    Ok(url.to_owned())
}

fn choose_transport(
    transport: Option<ConfigMcpTransport>,
    name: &str,
) -> Result<ConfigMcpTransport, String> {
    match transport {
        Some(ConfigMcpTransport::Stdio) => Ok(ConfigMcpTransport::Stdio),
        Some(ConfigMcpTransport::Http) => Ok(ConfigMcpTransport::Http),
        _ => Err(format!(
            "Choose a transport for MCP server `{name}`: stdio or http."
        )),
    }
}

/// Validates and plans MCP operations against the current names/transports. Every error is a
/// 400 validation message and never contains a command, argument or URL value.
pub(crate) fn plan(state: &McpState, edits: &[ConfigMcpEdit]) -> Result<McpPlan, String> {
    let mut names: BTreeMap<String, ConfigMcpTransport> = state
        .servers
        .iter()
        .map(|server| (server.name.clone(), server.transport))
        .collect();
    let mut touched = BTreeSet::new();
    let mut ops = Vec::new();
    let mut changes = Vec::new();
    for edit in edits {
        let name = clean_name(&edit.name)?;
        if !touched.insert(name.clone()) {
            return Err(format!("MCP server `{name}` is listed twice."));
        }
        match edit.action {
            ConfigMcpAction::Add => {
                if edit.rename_to.is_some() {
                    return Err("Only an update can rename an MCP server.".to_owned());
                }
                let transport = choose_transport(edit.transport, &name)?;
                if names.contains_key(&name) {
                    return Err(format!("MCP server `{name}` already exists."));
                }
                if names.len() >= MAX_SERVERS {
                    return Err("The Codex profile can have at most 64 MCP servers.".to_owned());
                }
                let (command, args, url) = match transport {
                    ConfigMcpTransport::Stdio => {
                        if edit.url.is_some() {
                            return Err(format!("The stdio MCP server `{name}` cannot set a URL."));
                        }
                        let Some(raw) = edit.command.as_deref() else {
                            return Err(format!("The stdio MCP server `{name}` needs a command."));
                        };
                        let command = clean_command(raw, &name)?;
                        let args = edit.args.clone().unwrap_or_default();
                        check_args(&args, &name)?;
                        (Some(command), args, None)
                    }
                    ConfigMcpTransport::Http => {
                        if edit.command.is_some() || edit.args.is_some() {
                            return Err(format!(
                                "The http MCP server `{name}` cannot set a command or arguments."
                            ));
                        }
                        let Some(raw) = edit.url.as_deref() else {
                            return Err(format!("The http MCP server `{name}` needs a URL."));
                        };
                        let url = clean_url(raw, &name)?;
                        (None, Vec::new(), Some(url))
                    }
                    ConfigMcpTransport::Unknown => unreachable!("choose_transport rejects unknown"),
                };
                names.insert(name.clone(), transport);
                ops.push(McpOp::Add {
                    name: name.clone(),
                    transport,
                    command,
                    args,
                    url,
                });
                changes.push(ConfigMcpChange {
                    action: ConfigMcpAction::Add,
                    name,
                    rename_to: None,
                    transport: Some(transport),
                    transport_before: None,
                    connection_changed: true,
                });
            }
            ConfigMcpAction::Update => {
                let Some(current) = names.get(&name).copied() else {
                    return Err(format!("MCP server `{name}` was not found."));
                };
                let mut rename_to = None;
                if let Some(raw) = edit.rename_to.as_deref() {
                    let renamed = clean_name(raw).map_err(|_| {
                        format!(
                            "Use a 1 to 120 character printable name when renaming MCP server `{name}`."
                        )
                    })?;
                    if renamed != name {
                        if names.contains_key(&renamed) {
                            return Err(format!("MCP server `{renamed}` already exists."));
                        }
                        if !touched.insert(renamed.clone()) {
                            return Err(format!("MCP server `{renamed}` is listed twice."));
                        }
                        rename_to = Some(renamed);
                    }
                }
                let requested = match edit.transport {
                    Some(transport) => choose_transport(Some(transport), &name)?,
                    None => current,
                };
                let transport_changed = requested != current;
                let (command, args, url, connection_changed) = match requested {
                    ConfigMcpTransport::Stdio => {
                        if edit.url.is_some() {
                            return Err(format!("The stdio MCP server `{name}` cannot set a URL."));
                        }
                        let command = edit
                            .command
                            .as_deref()
                            .map(|raw| clean_command(raw, &name))
                            .transpose()?;
                        if let Some(args) = edit.args.as_ref() {
                            check_args(args, &name)?;
                        }
                        if transport_changed && command.is_none() {
                            return Err(format!("The stdio MCP server `{name}` needs a command."));
                        }
                        let changed = command.is_some() || edit.args.is_some();
                        (command, edit.args.clone(), None, changed)
                    }
                    ConfigMcpTransport::Http => {
                        if edit.command.is_some() || edit.args.is_some() {
                            return Err(format!(
                                "The http MCP server `{name}` cannot set a command or arguments."
                            ));
                        }
                        let url = edit
                            .url
                            .as_deref()
                            .map(|raw| clean_url(raw, &name))
                            .transpose()?;
                        if transport_changed && url.is_none() {
                            return Err(format!("The http MCP server `{name}` needs a URL."));
                        }
                        if let Some(new_url) = &url
                            && let Some(old) = state.protected_origins.get(&name)
                            && (old.is_none() || *old != http_origin(new_url))
                        {
                            return Err("Remove the saved HTTP headers or token before changing this MCP server's origin.".to_owned());
                        }
                        let changed = url.is_some();
                        (None, None, url, changed)
                    }
                    ConfigMcpTransport::Unknown => unreachable!("choose_transport rejects unknown"),
                };
                if rename_to.is_none() && !transport_changed && !connection_changed {
                    return Err("An MCP server update must change the name, transport, command, arguments or URL.".to_owned());
                }
                if let Some(renamed) = rename_to.clone() {
                    names.remove(&name);
                    names.insert(renamed.clone(), requested);
                } else {
                    names.insert(name.clone(), requested);
                }
                ops.push(McpOp::Update {
                    name: name.clone(),
                    rename_to: rename_to.clone(),
                    transport: requested,
                    command,
                    args,
                    url,
                });
                changes.push(ConfigMcpChange {
                    action: ConfigMcpAction::Update,
                    name,
                    rename_to,
                    transport: Some(requested),
                    transport_before: Some(current),
                    connection_changed,
                });
            }
            ConfigMcpAction::Remove => {
                if edit.rename_to.is_some() {
                    return Err("Only an update can rename an MCP server.".to_owned());
                }
                if edit.transport.is_some()
                    || edit.command.is_some()
                    || edit.args.is_some()
                    || edit.url.is_some()
                {
                    return Err(format!(
                        "A removal cannot set other fields for MCP server `{name}`."
                    ));
                }
                let Some(current) = names.remove(&name) else {
                    return Err(format!("MCP server `{name}` was not found."));
                };
                ops.push(McpOp::Remove { name: name.clone() });
                changes.push(ConfigMcpChange {
                    action: ConfigMcpAction::Remove,
                    name,
                    rename_to: None,
                    transport: None,
                    transport_before: Some(current),
                    connection_changed: false,
                });
            }
        }
    }
    Ok(McpPlan { ops, changes })
}

fn ensure_table<'a>(table: &'a mut Table, key: &str) -> Result<&'a mut Table, String> {
    let item = table.entry(key).or_insert_with(toml_edit::table);
    item.as_table_mut()
        .ok_or_else(|| "The Codex profile's `mcp_servers` is not a table.".to_owned())
}

fn set_string(table: &mut Table, key: &str, text: &str) {
    if let Some(item) = table.get_mut(key) {
        let decor = item.as_value().map(|old| old.decor().clone());
        let mut value = Value::from(text);
        if let Some(decor) = decor {
            *value.decor_mut() = decor;
        }
        *item = Item::Value(value);
    } else {
        table.insert(key, value(text));
    }
}

fn set_args(table: &mut Table, args: &[String]) {
    if args.is_empty() {
        table.remove("args");
        return;
    }
    let mut array = toml_edit::Array::new();
    for arg in args {
        array.push(arg.as_str());
    }
    table.insert("args", Item::Value(Value::Array(array)));
}

/// Applies validated operations to the Codex document. Only the target server remains' fields
/// and the write-only connection fields change; `env`, headers and any other server fields are
/// preserved untouched, as are every other table, key and comment.
pub(crate) fn apply(doc: &mut DocumentMut, ops: &[McpOp]) -> Result<(), String> {
    for op in ops {
        match op {
            McpOp::Add {
                name,
                transport,
                command,
                args,
                url,
            } => {
                let servers = ensure_table(doc.as_table_mut(), "mcp_servers")?;
                let table = ensure_table(servers, name)?;
                match transport {
                    ConfigMcpTransport::Stdio => {
                        if let Some(command) = command {
                            set_string(table, "command", command);
                        }
                        set_args(table, args);
                    }
                    ConfigMcpTransport::Http => {
                        if let Some(url) = url {
                            set_string(table, "url", url);
                        }
                    }
                    ConfigMcpTransport::Unknown => {}
                }
            }
            McpOp::Update {
                name,
                rename_to,
                transport,
                command,
                args,
                url,
            } => {
                let servers = ensure_table(doc.as_table_mut(), "mcp_servers")?;
                let table = servers
                    .get_mut(name)
                    .and_then(Item::as_table_mut)
                    .ok_or_else(|| {
                        "The MCP server is no longer in the Codex profile.".to_owned()
                    })?;
                match transport {
                    ConfigMcpTransport::Stdio => {
                        table.remove("url");
                        if let Some(command) = command {
                            set_string(table, "command", command);
                        }
                        if let Some(args) = args {
                            set_args(table, args);
                        }
                    }
                    ConfigMcpTransport::Http => {
                        table.remove("command");
                        table.remove("args");
                        if let Some(url) = url {
                            set_string(table, "url", url);
                        }
                    }
                    ConfigMcpTransport::Unknown => {}
                }
                if let Some(renamed) = rename_to
                    && let Some((_, item)) = servers.remove_entry(name)
                {
                    servers.insert(renamed, item);
                }
            }
            McpOp::Remove { name } => {
                if let Some(servers) = doc
                    .as_table_mut()
                    .get_mut("mcp_servers")
                    .and_then(Item::as_table_mut)
                {
                    servers.remove(name);
                }
            }
        }
    }
    Ok(())
}

/// Names/transports changed between two reads (used by whole-file restore, where values are
/// never reported and a rename cannot be told from an add/remove pair).
pub(crate) fn diff(before: &McpState, after: &McpState) -> Vec<ConfigMcpChange> {
    let before: BTreeMap<_, _> = before
        .servers
        .iter()
        .map(|server| (server.name.as_str(), server.transport))
        .collect();
    let after: BTreeMap<_, _> = after
        .servers
        .iter()
        .map(|server| (server.name.as_str(), server.transport))
        .collect();
    let mut names: BTreeSet<&str> = before.keys().copied().collect();
    names.extend(after.keys().copied());
    let mut changes = Vec::new();
    for name in names {
        match (before.get(name), after.get(name)) {
            (None, Some(transport)) => changes.push(ConfigMcpChange {
                action: ConfigMcpAction::Add,
                name: name.to_owned(),
                rename_to: None,
                transport: Some(*transport),
                transport_before: None,
                connection_changed: false,
            }),
            (Some(transport), None) => changes.push(ConfigMcpChange {
                action: ConfigMcpAction::Remove,
                name: name.to_owned(),
                rename_to: None,
                transport: None,
                transport_before: Some(*transport),
                connection_changed: false,
            }),
            (Some(before_transport), Some(after_transport))
                if before_transport != after_transport =>
            {
                changes.push(ConfigMcpChange {
                    action: ConfigMcpAction::Update,
                    name: name.to_owned(),
                    rename_to: None,
                    transport: Some(*after_transport),
                    transport_before: Some(*before_transport),
                    connection_changed: false,
                });
            }
            _ => {}
        }
    }
    changes
}
