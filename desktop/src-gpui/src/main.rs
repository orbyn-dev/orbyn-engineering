//! CLI entry point for `orbyn-gpui-host` verification and theme inspection.

use std::collections::HashSet;
use std::process::ExitCode;

use orbyn_contracts::{IdeDockState, IdeMode};
use orbyn_gpui_host::bridge::{DEFAULT_HANDLER_NAME, document_start_script};
use orbyn_gpui_host::layout::{HostLayoutState, WindowSize};
use orbyn_gpui_host::themes::{OrbynTheme, OrbynTypography};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--print-themes") => {
            print_themes();
            ExitCode::SUCCESS
        }
        Some("--check") => match run_checks() {
            Ok(()) => {
                println!("orbyn-gpui-host: checks passed (themes, bridge, layout)");
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("orbyn-gpui-host: check failed: {err}");
                ExitCode::FAILURE
            }
        },
        Some("--help" | "-h") | None => {
            println!("Usage: orbyn-gpui-host [--print-themes | --check]");
            ExitCode::SUCCESS
        }
        Some(other) => {
            eprintln!(
                "Unknown argument: {other}\nUsage: orbyn-gpui-host [--print-themes | --check]"
            );
            ExitCode::from(2)
        }
    }
}

fn print_themes() {
    let typography = OrbynTypography::default();
    let entries: Vec<serde_json::Value> = OrbynTheme::ALL
        .iter()
        .map(|theme| {
            let parsed = theme.parsed_theme().expect("embedded theme JSON is valid");
            serde_json::json!({
                "id": theme.id(),
                "name": parsed.get("name"),
                "type": parsed.get("type"),
                "editorBackground": parsed.pointer("/colors/editor.background"),
                "sideBarBackground": parsed.pointer("/colors/sideBar.background"),
            })
        })
        .collect();

    let output = serde_json::json!({
        "typography": typography,
        "themes": entries,
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&output).expect("JSON serialization succeeds")
    );
}

fn run_checks() -> Result<(), String> {
    let mut backgrounds = HashSet::new();
    for theme in OrbynTheme::ALL {
        let raw = theme.theme_json();
        if raw.contains("var(") {
            return Err(format!(
                "theme {} contains unresolved CSS var()",
                theme.id()
            ));
        }
        let parsed = theme
            .parsed_theme()
            .map_err(|err| format!("theme {} failed to parse: {err}", theme.id()))?;
        let bg = parsed
            .pointer("/colors/editor.background")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| format!("theme {} missing colors.editor.background", theme.id()))?;
        backgrounds.insert(bg.to_string());
    }
    if backgrounds.len() != OrbynTheme::ALL.len() {
        return Err("themes must have distinct editor.background colors".to_string());
    }

    let script = document_start_script(DEFAULT_HANDLER_NAME);
    if !script.contains("window.__TAURI_INTERNALS__")
        || !script.contains("window.webkit.messageHandlers")
        || !script.contains("__orbynBridgeResolve")
    {
        return Err("document_start_script missing required bridge hooks".to_string());
    }

    let mut layout = HostLayoutState::new(1, IdeMode::Ade, IdeDockState::Docked);
    let win = WindowSize {
        width: 1500,
        height: 900,
    };
    let ade = layout.webview_bounds(win);
    if !ade.visible || ade.x != 0 || ade.width != win.width {
        return Err("ADE layout invariant failed".to_string());
    }
    layout.handle_shortcut("mod+alt+e");
    let docked = layout.webview_bounds(win);
    if !docked.visible || docked.width != 380 || layout.webview_id() != 1 {
        return Err("IDE docked layout invariant failed".to_string());
    }
    layout.handle_shortcut("mod+l");
    let hidden = layout.webview_bounds(win);
    if hidden.visible || layout.webview_id() != 1 {
        return Err("IDE hidden layout invariant failed".to_string());
    }

    Ok(())
}
