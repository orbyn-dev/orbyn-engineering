use std::collections::HashSet;

use orbyn_contracts::{
    SemCertifyResponse, SemChangeKind, SemDiffChange, SemDiffResponse, SemDiffSummary,
    SemEntityRef, SemFindMatch, SemFindResponse, SemImpactResponse,
};
use serde_json::{Map, Value};

// --- JSON decoding helpers ---

fn field<'a>(map: &'a Map<String, Value>, keys: &[&str]) -> Option<&'a Value> {
    keys.iter()
        .find_map(|k| map.get(*k))
        .filter(|v| !v.is_null())
}

fn opt_str(map: &Map<String, Value>, keys: &[&str]) -> Option<String> {
    field(map, keys).and_then(Value::as_str).map(str::to_owned)
}

fn str_or_empty(map: &Map<String, Value>, keys: &[&str]) -> String {
    opt_str(map, keys).unwrap_or_default()
}

fn opt_u32(map: &Map<String, Value>, keys: &[&str]) -> Option<u32> {
    field(map, keys)
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
}

fn lines_pair(map: &Map<String, Value>) -> (Option<u32>, Option<u32>) {
    let Some(arr) = field(map, &["lines"]).and_then(Value::as_array) else {
        return (None, None);
    };
    let at = |i: usize| {
        arr.get(i)
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
    };
    (at(0), at(1))
}

fn parse_change_kind(raw: &str) -> SemChangeKind {
    match raw.trim().to_ascii_lowercase().as_str() {
        "added" => SemChangeKind::Added,
        "modified" => SemChangeKind::Modified,
        "deleted" => SemChangeKind::Deleted,
        "renamed" => SemChangeKind::Renamed,
        "moved" => SemChangeKind::Moved,
        "reordered" => SemChangeKind::Reordered,
        _ => SemChangeKind::Unknown,
    }
}

fn decode_summary(value: Option<&Value>) -> SemDiffSummary {
    let Some(Value::Object(m)) = value else {
        return SemDiffSummary::default();
    };
    let u = |keys: &[&str]| opt_u32(m, keys).unwrap_or(0);
    SemDiffSummary {
        file_count: u(&["fileCount", "filesChanged", "file_count"]),
        added: u(&["added"]),
        modified: u(&["modified"]),
        deleted: u(&["deleted"]),
        renamed: u(&["renamed"]),
        moved: u(&["moved"]),
        reordered: u(&["reordered"]),
        total: u(&["total", "entitiesChanged"]),
    }
}

fn decode_diff_change(value: &Value) -> std::result::Result<SemDiffChange, String> {
    let m = value
        .as_object()
        .ok_or_else(|| "Expected object in diff changes.".to_owned())?;
    let (ls, le) = lines_pair(m);
    Ok(SemDiffChange {
        entity_id: str_or_empty(m, &["entityId", "id", "entity_id"]),
        change_type: parse_change_kind(&str_or_empty(m, &["changeType", "change_type", "change"])),
        entity_type: str_or_empty(m, &["entityType", "type", "entity_type"]),
        entity_name: str_or_empty(m, &["entityName", "name", "entity", "entity_name"]),
        file_path: str_or_empty(m, &["filePath", "file", "file_path"]),
        old_file_path: opt_str(m, &["oldFilePath", "old_file_path", "oldFile"]),
        old_entity_name: opt_str(m, &["oldEntityName", "old_entity_name", "oldName"]),
        start_line: opt_u32(m, &["startLine", "line", "start_line"]).or(ls),
        end_line: opt_u32(m, &["endLine", "end_line"]).or(le),
        old_start_line: opt_u32(m, &["oldStartLine", "old_start_line"]),
        old_end_line: opt_u32(m, &["oldEndLine", "old_end_line"]),
        structural_change: field(m, &["structuralChange", "structural_change"])
            .and_then(Value::as_bool),
    })
}

fn decode_entity_ref(value: &Value) -> std::result::Result<SemEntityRef, String> {
    let m = value
        .as_object()
        .ok_or_else(|| "Expected entity object.".to_owned())?;
    let (ls, le) = lines_pair(m);
    Ok(SemEntityRef {
        entity_id: opt_str(m, &["entityId", "id", "entity_id"]).filter(|s| !s.is_empty()),
        entity_type: str_or_empty(m, &["entityType", "type", "entity_type"]),
        name: str_or_empty(m, &["name", "entity", "entityName", "entity_name"]),
        file_path: str_or_empty(m, &["filePath", "file", "file_path"]),
        start_line: opt_u32(m, &["startLine", "line", "start_line"]).or(ls),
        end_line: opt_u32(m, &["endLine", "end_line"]).or(le),
    })
}

fn decode_array<T>(
    value: Option<&Value>,
    decode: fn(&Value) -> std::result::Result<T, String>,
) -> std::result::Result<Vec<T>, String> {
    let Some(Value::Array(items)) = value else {
        return Ok(Vec::new());
    };
    items.iter().map(decode).collect()
}

type EntityKey = (
    Option<String>,
    String,
    String,
    String,
    Option<u32>,
    Option<u32>,
);

fn entity_key(item: &SemEntityRef) -> EntityKey {
    (
        item.entity_id.clone(),
        item.entity_type.clone(),
        item.name.clone(),
        item.file_path.clone(),
        item.start_line,
        item.end_line,
    )
}

#[derive(Default)]
struct ImpactAcc {
    version: Option<String>,
    entities: Vec<SemEntityRef>,
    seen_entities: HashSet<EntityKey>,
    tests: Vec<SemEntityRef>,
    seen_tests: HashSet<EntityKey>,
    files: Vec<String>,
    seen_files: HashSet<String>,
}

impl ImpactAcc {
    fn push_file(&mut self, path: &str) {
        if !path.is_empty() && self.seen_files.insert(path.to_owned()) {
            self.files.push(path.to_owned());
        }
    }

    fn push_ref(&mut self, is_test: bool, item: SemEntityRef) {
        self.push_file(&item.file_path);
        let key = entity_key(&item);
        let (out, seen) = if is_test {
            (&mut self.tests, &mut self.seen_tests)
        } else {
            (&mut self.entities, &mut self.seen_entities)
        };
        if seen.insert(key) {
            out.push(item);
        }
    }

    fn push_test_val(&mut self, value: &Value) -> std::result::Result<(), String> {
        if let Some(path) = value.as_str() {
            if !path.is_empty() {
                self.push_ref(
                    true,
                    SemEntityRef {
                        entity_id: None,
                        entity_type: "test".to_owned(),
                        name: path.to_owned(),
                        file_path: path.to_owned(),
                        start_line: None,
                        end_line: None,
                    },
                );
            }
            Ok(())
        } else {
            self.push_ref(true, decode_entity_ref(value)?);
            Ok(())
        }
    }
}

fn absorb_impact_value(
    value: Value,
    tests_only: bool,
    acc: &mut ImpactAcc,
) -> std::result::Result<(), String> {
    match value {
        Value::Array(items) => {
            for item in items {
                absorb_impact_value(item, tests_only, acc)?;
            }
        }
        Value::String(_) => acc.push_test_val(&value)?,
        Value::Object(m) => {
            const WRAPPERS: &[&str] = &[
                "entity",
                "dependencies",
                "dependents",
                "impact",
                "affectedEntities",
                "affected_entities",
                "tests",
                "affectedTests",
                "affected_tests",
                "affectedFiles",
                "affected_files",
            ];
            if !WRAPPERS.iter().any(|k| m.contains_key(*k))
                && (m.contains_key("name") || m.contains_key("entityId") || m.contains_key("file"))
            {
                acc.push_ref(tests_only, decode_entity_ref(&Value::Object(m))?);
                return Ok(());
            }
            if acc.version.is_none() {
                acc.version = opt_str(&m, &["version"]);
            }
            if let Some(Value::Object(impact)) = m.get("impact") {
                for row in decode_array(impact.get("entities"), decode_entity_ref)? {
                    acc.push_ref(false, row);
                }
                if let Some(Value::Array(items)) = impact.get("tests") {
                    for item in items {
                        acc.push_test_val(item)?;
                    }
                }
                if let Some(Value::Array(files)) = impact.get("files") {
                    for f in files.iter().filter_map(Value::as_str) {
                        acc.push_file(f);
                    }
                }
            }
            for key in ["affectedEntities", "affected_entities", "dependents"] {
                for row in decode_array(m.get(key), decode_entity_ref)? {
                    acc.push_ref(false, row);
                }
            }
            for key in ["tests", "affectedTests", "affected_tests"] {
                if let Some(Value::Array(items)) = m.get(key) {
                    for item in items {
                        acc.push_test_val(item)?;
                    }
                }
            }
            for key in ["affectedFiles", "affected_files"] {
                if let Some(Value::Array(files)) = m.get(key) {
                    for f in files.iter().filter_map(Value::as_str) {
                        acc.push_file(f);
                    }
                }
            }
        }
        _ => return Err("Unexpected JSON value in sem impact output.".to_owned()),
    }
    Ok(())
}

fn absorb_find_item(item: &Value, out: &mut Vec<SemFindMatch>) -> std::result::Result<(), String> {
    let m = item
        .as_object()
        .ok_or_else(|| "Expected object in sem find array.".to_owned())?;
    if let Some(Value::Array(batch)) = m.get("matches") {
        for sub in batch {
            absorb_find_item(sub, out)?;
        }
        return Ok(());
    }
    if let Some(Value::Array(entries)) = m.get("entries")
        && let Some(entity_name) = m.get("entity").and_then(Value::as_str)
    {
        let mut target_ref: Option<SemEntityRef> = None;
        let mut related = Vec::new();
        for entry in entries {
            let role = entry
                .as_object()
                .and_then(|e| e.get("role"))
                .and_then(Value::as_str);
            let decoded = decode_entity_ref(entry)?;
            if role == Some("target") && target_ref.is_none() {
                target_ref = Some(decoded);
            } else {
                related.push(decoded);
            }
        }
        let fallback_id = opt_str(m, &["entityId", "id", "entity_id"]);
        let target = target_ref.unwrap_or_else(|| SemEntityRef {
            entity_id: fallback_id.clone(),
            entity_type: opt_str(m, &["entityType", "type", "entity_type"]).unwrap_or_default(),
            name: entity_name.to_owned(),
            file_path: opt_str(m, &["filePath", "file", "file_path"]).unwrap_or_default(),
            start_line: opt_u32(m, &["startLine", "line", "start_line"]),
            end_line: opt_u32(m, &["endLine", "end_line"]),
        });
        out.push(SemFindMatch {
            entity_id: target.entity_id.or(fallback_id).unwrap_or_default(),
            entity_type: target.entity_type,
            name: if target.name.is_empty() {
                entity_name.to_owned()
            } else {
                target.name
            },
            file_path: target.file_path,
            start_line: target.start_line,
            end_line: target.end_line,
            related,
        });
        return Ok(());
    }
    let (base, related_val) = if let Some(entity) = m.get("entity") {
        (entity, field(m, &["related", "callers", "refs", "context"]))
    } else {
        (item, m.get("related"))
    };
    let r = decode_entity_ref(base)?;
    let related = decode_array(related_val, decode_entity_ref)?;
    out.push(SemFindMatch {
        entity_id: r.entity_id.unwrap_or_default(),
        entity_type: r.entity_type,
        name: r.name,
        file_path: r.file_path,
        start_line: r.start_line,
        end_line: r.end_line,
        related,
    });
    Ok(())
}

// --- Command output parsers ---

pub(super) fn parse_diff_output(
    stdout: &str,
    range: Option<String>,
    staged: bool,
) -> std::result::Result<SemDiffResponse, String> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return Err("sem diff produced empty output.".to_owned());
    }
    let root: Value =
        serde_json::from_str(trimmed).map_err(|e| format!("Failed to parse sem diff JSON: {e}"))?;
    let m = root
        .as_object()
        .ok_or_else(|| "Expected JSON object from sem diff.".to_owned())?;
    Ok(SemDiffResponse {
        available: true,
        local_only: true,
        version: opt_str(m, &["version"]),
        range,
        staged,
        summary: decode_summary(m.get("summary")),
        changes: decode_array(m.get("changes"), decode_diff_change)?,
        fallback_reason: None,
    })
}

pub(super) fn parse_impact_output(
    stdout: &str,
    target: String,
    tests_only: bool,
) -> std::result::Result<SemImpactResponse, String> {
    let trimmed = stdout.trim();
    let mut acc = ImpactAcc::default();
    if !trimmed.is_empty() {
        if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
            absorb_impact_value(value, tests_only, &mut acc)?;
        } else {
            for line in trimmed.lines().map(str::trim).filter(|l| !l.is_empty()) {
                let value: Value = serde_json::from_str(line)
                    .map_err(|e| format!("Failed to parse sem impact JSON/NDJSON: {e}"))?;
                absorb_impact_value(value, tests_only, &mut acc)?;
            }
        }
    }
    Ok(SemImpactResponse {
        available: true,
        local_only: true,
        version: acc.version,
        target,
        tests_only,
        affected_entities: acc.entities,
        affected_tests: acc.tests,
        affected_files: acc.files,
        fallback_reason: None,
    })
}

fn decode_untouched_callers(
    value: Option<&Value>,
) -> std::result::Result<Vec<SemEntityRef>, String> {
    let Some(Value::Array(items)) = value else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |item: SemEntityRef| {
        if seen.insert(entity_key(&item)) {
            out.push(item);
        }
    };
    for item in items {
        if let Some(Value::Array(callers)) = item.as_object().and_then(|m| m.get("callers")) {
            for caller in callers {
                push(decode_entity_ref(caller)?);
            }
        } else {
            push(decode_entity_ref(item)?);
        }
    }
    Ok(out)
}

pub(super) fn parse_certify_output(
    stdout: &str,
    range: String,
) -> std::result::Result<SemCertifyResponse, String> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return Err("sem certify produced empty output.".to_owned());
    }
    let root: Value = serde_json::from_str(trimmed)
        .map_err(|e| format!("Failed to parse sem certify JSON: {e}"))?;
    let m = root
        .as_object()
        .ok_or_else(|| "Expected JSON object from sem certify.".to_owned())?;
    let affected_tests = field(m, &["affectedTests", "affected_tests"])
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|v| {
                    v.as_str()
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .or_else(|| {
                            decode_entity_ref(v)
                                .ok()
                                .map(|r| {
                                    if r.file_path.is_empty() {
                                        r.name
                                    } else {
                                        r.file_path
                                    }
                                })
                                .filter(|s| !s.is_empty())
                        })
                })
                .collect()
        })
        .unwrap_or_default();
    let limits = field(m, &["limits"]).map(|v| match v.as_str() {
        Some(s) => s.to_owned(),
        None => v.to_string(),
    });
    Ok(SemCertifyResponse {
        available: true,
        local_only: true,
        version: opt_str(m, &["version"]),
        range,
        summary: decode_summary(m.get("summary")),
        changed_entities: decode_array(
            field(m, &["entities", "changedEntities", "changed_entities"]),
            decode_diff_change,
        )?,
        untouched_callers: decode_untouched_callers(field(
            m,
            &["untouchedCallers", "untouched_callers"],
        ))?,
        affected_tests,
        no_test_reaches: field(m, &["noTestReaches", "no_test_reaches"])
            .and_then(Value::as_bool)
            .unwrap_or(false),
        limits,
        fallback_reason: None,
    })
}

pub(super) fn parse_find_output(
    stdout: &str,
    query: String,
) -> std::result::Result<SemFindResponse, String> {
    let trimmed = stdout.trim();
    let mut matches = Vec::new();
    if !trimmed.is_empty() {
        let value: Value = serde_json::from_str(trimmed)
            .map_err(|e| format!("Failed to parse sem find JSON: {e}"))?;
        match &value {
            Value::Array(items) => {
                for item in items {
                    absorb_find_item(item, &mut matches)?;
                }
            }
            Value::Object(m) => {
                if let Some(Value::Array(list)) = m.get("candidates").or_else(|| m.get("matches")) {
                    for item in list {
                        absorb_find_item(item, &mut matches)?;
                    }
                } else if m.contains_key("entity") {
                    absorb_find_item(&value, &mut matches)?;
                } else if m.get("resolved").and_then(Value::as_bool) != Some(false) {
                    return Err("Unexpected sem find JSON object shape.".to_owned());
                }
            }
            _ => return Err("Unexpected sem find JSON output.".to_owned()),
        }
    }
    Ok(SemFindResponse {
        available: true,
        local_only: true,
        version: None,
        query,
        matches,
        fallback_reason: None,
    })
}
