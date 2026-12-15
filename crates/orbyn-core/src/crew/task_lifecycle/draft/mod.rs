//! What `crew_start` tells a lead about its drafts: the JSON Schema the tool lists and, when a draft
//! does not parse, every problem at once. serde stops at the first one, so a lead that learns the
//! shape one error at a time needs a call per mistake. The walk here only reads the raw JSON; it
//! never accepts anything the real types refuse (the real parse still runs first and last).

use serde_json::{Value, json};

pub(in crate::crew) const KINDS: [&str; 7] = [
    "plan",
    "implement",
    "review",
    "test",
    "research",
    "ui",
    "docs",
];
pub(in crate::crew) const EFFECTS: [&str; 6] = [
    "read_repo",
    "write_leased",
    "run_checks",
    "run_commands",
    "network",
    "install_dependencies",
];
pub(in crate::crew) const MODES: [&str; 2] = ["read", "write"];
pub(in crate::crew) const ASSIGNERS: [&str; 2] = ["person", "lead"];
pub(in crate::crew) const CHECK_KINDS: [&str; 18] = [
    "command",
    "test",
    "lint",
    "typecheck",
    "custom_script",
    "file_scope",
    "diff_size",
    "schema",
    "http_probe",
    "preview",
    "visual_compare",
    "repo_required",
    "manual",
    "screenshot_only",
    "accessibility_audit",
    "performance_budget",
    "secret_scan",
    "licence_scan",
];

/// The core adds these; a draft does not carry them.
pub(super) const STAMPED: [&str; 7] = [
    "type",
    "v",
    "id",
    "crew_id",
    "author",
    "created_at",
    "run_id",
];

/// One complete, valid `crew_start` call. A test parses it, so it stays true.
pub(in crate::crew) fn example() -> Value {
    json!({
        "brief": {
            "kind": "implement",
            "outcome": "Add a --dry-run flag to scripts/deploy.sh that prints the steps and changes nothing.",
            "inputs": [{ "kind": "path", "path": "scripts/deploy.sh" }],
            "files": [
                { "path": "scripts/deploy.sh", "mode": "write" },
                { "path": "docs/deploy.md", "mode": "write" }
            ],
            "allowed_effects": ["read_repo", "write_leased", "run_checks"],
            "stop_when": ["The flag works and docs/deploy.md mentions it."],
            "budget": { "turns": 30, "minutes": 20 }
        },
        "answer_key": {
            "checks": [
                { "id": "scope", "kind": "file_scope",
                  "params": { "only": ["scripts/deploy.sh", "docs/deploy.md"] },
                  "proves": "Only the leased files changed." },
                { "id": "dry-run", "kind": "command",
                  "params": { "run": "sh scripts/deploy.sh --dry-run" },
                  "proves": "The dry run exits 0.",
                  "does_not_prove": "That a real deploy works." }
            ],
            "protected_paths": []
        }
    })
}

pub(super) fn string_array(items: &[&str]) -> Value {
    json!({ "type": "string", "enum": items })
}

/// The JSON Schema of the `brief` draft.
pub(in crate::crew) fn brief_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["kind", "outcome", "inputs", "files", "allowed_effects", "stop_when", "budget"],
        "properties": {
            "kind": string_array(&KINDS),
            "outcome": { "type": "string", "minLength": 1, "maxLength": 4000 },
            "inputs": {
                "type": "array", "maxItems": 64,
                "items": { "anyOf": [
                    { "type": "object", "additionalProperties": false, "required": ["kind", "text"],
                      "properties": { "kind": { "enum": ["text"] },
                          "text": { "type": "string", "minLength": 1, "maxLength": 8000 } } },
                    { "type": "object", "additionalProperties": false, "required": ["kind", "path"],
                      "properties": { "kind": { "enum": ["path"] },
                          "path": { "type": "string", "description": "repo-relative, no leading slash or .." } } },
                    { "type": "object", "additionalProperties": false, "required": ["kind", "ref"],
                      "properties": { "kind": { "enum": ["ref"] },
                          "ref": { "type": "string", "pattern": "^sha256:[0-9a-f]{64}$" } } }
                ] }
            },
            "files": {
                "type": "array", "maxItems": 256,
                "description": "The files the worker may touch. A path, or a directory ending in /**.",
                "items": { "type": "object", "additionalProperties": false, "required": ["path", "mode"],
                    "properties": { "path": { "type": "string" }, "mode": string_array(&MODES) } }
            },
            "allowed_effects": {
                "type": "array", "uniqueItems": true, "items": string_array(&EFFECTS)
            },
            "stop_when": {
                "type": "array", "minItems": 1, "maxItems": 16,
                "items": { "type": "string", "minLength": 1, "maxLength": 1000 }
            },
            "budget": {
                "type": "object", "additionalProperties": false, "required": ["turns", "minutes"],
                "properties": {
                    "turns": { "type": "integer", "minimum": 1, "maximum": 1000 },
                    "minutes": { "type": "integer", "minimum": 1, "maximum": 1440 }
                }
            },
            "needs": {
                "type": "array", "maxItems": 16, "uniqueItems": true,
                "items": { "type": "string", "description": "a lowercase capability such as image or mcp" }
            },
            "engine": {
                "type": "object", "additionalProperties": false, "required": ["id", "assigned_by"],
                "properties": {
                    "id": { "type": "string", "description": "a lowercase engine id" },
                    "model": { "type": "string" },
                    "assigned_by": string_array(&ASSIGNERS),
                    "tag": { "type": "string", "minLength": 1, "maxLength": 1000 }
                }
            },
            "refs": {
                "type": "array", "maxItems": 64,
                "items": { "type": "string", "pattern": "^sha256:[0-9a-f]{64}$" }
            }
        }
    })
}

/// The JSON Schema of the `answer_key` draft.
pub(in crate::crew) fn answer_key_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["checks", "protected_paths"],
        "properties": {
            "checks": {
                "type": "array", "minItems": 1,
                "items": {
                    "type": "object", "additionalProperties": false,
                    "required": ["id", "kind", "params", "proves"],
                    "properties": {
                        "id": { "type": "string", "description": "letters, digits, . _ : -, up to 128" },
                        "kind": string_array(&CHECK_KINDS),
                        "params": {
                            "type": "object",
                            "description": "By kind. command, test, lint, typecheck, custom_script: {run, expect_exit?}. \
                                file_scope: {only: [path]}. diff_size: {max_files?, max_lines?}. \
                                schema: {schema, instance}: one self-contained JSON Schema and the JSON instance to validate against it. \
                                http_probe: {url (loopback), expect_status}. \
                                preview: {serve (the command that serves the page), url (loopback), screenshot?}. screenshot_only: {url (loopback), screenshot?}. accessibility_audit: {url (loopback), impact? (serious default; moderate raises the bar, never lowers it)}. \
                                visual_compare: {frame, baseline (a protected repository PNG), serve, url (loopback), tolerance_permille? (only tightens 1 = 0.1% of pixels)}. performance_budget: {serve, url (loopback), metric (total_bytes|js_bytes|dom_nodes|lcp_ms), max}. \
                                repo_required: {name?, note?}: runs the repository's own checks (.orbyn/crew.json checks[].run). \
                                manual: {name?, note?}. secret_scan: {}: the changed files, for recognised secrets. licence_scan: {}."
                        },
                        "proves": { "type": "string", "minLength": 1, "maxLength": 1000 },
                        "does_not_prove": { "type": "string", "minLength": 1, "maxLength": 1000 }
                    }
                }
            },
            "protected_paths": {
                "type": "array", "maxItems": 256,
                "description": "Files the checks rely on that the worker must not change; never a file the brief leases for write.",
                "items": { "type": "string" }
            }
        }
    })
}

mod walk;

pub(in crate::crew) use walk::problems;
