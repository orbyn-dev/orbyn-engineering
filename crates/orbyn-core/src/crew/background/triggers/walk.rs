use serde_json::Value;

use super::validate::{
    join, kind_of, object, one_of, problem, quoted, safe_key, text, token, whole,
};
use super::{
    Budget, DESCRIPTION_MAX, ENGINES_MAX, KIND_NAMES, MINUTES_MAX, NAME_MAX, Problem,
    SCHEDULE_MAX_MINUTES, SCHEDULE_MIN_MINUTES, SCHEDULE_STEP_MINUTES, SETTING_MAX, TEMPLATE_IDS,
    TURNS_MAX, TriggerDef, TriggerKind, normalized,
};

pub(super) fn walk_template(
    out: &mut Vec<Problem>,
    declared: &mut Vec<String>,
    at: usize,
    item: &Value,
) {
    let field = format!("background.templates[{at}]");
    let Some(map) = item.as_object() else {
        problem(
            out,
            &field,
            format!("{}, expected {{id, description}}", kind_of(item)),
        );
        return;
    };
    for key in map.keys() {
        if matches!(
            key.as_str(),
            "commands" | "allowed_commands" | "allow" | "run" | "scripts" | "shell" | "tools"
        ) {
            problem(
                out,
                &join(&field, &safe_key(key)),
                "a template cannot allow commands: the always-denied list is enforced in code and nothing in this file can widen it",
            );
        } else if key != "id" && key != "description" {
            problem(
                out,
                &join(&field, &safe_key(key)),
                "not a field; allowed: id, description",
            );
        }
    }
    let id = match map.get("id").filter(|value| !value.is_null()) {
        Some(value) => token(out, &join(&field, "id"), value, "a template id"),
        None => {
            problem(
                out,
                &join(&field, "id"),
                "missing, a template id such as fix_failing_ci",
            );
            None
        }
    };
    if let Some(id) = &id {
        if TEMPLATE_IDS.contains(&id.as_str()) {
            problem(
                out,
                &join(&field, "id"),
                format!("`{id}` is built in, so it is not declared again"),
            );
        } else if declared.contains(id) {
            problem(
                out,
                &join(&field, "id"),
                format!("`{id}` is declared twice"),
            );
        } else {
            declared.push(id.clone());
        }
    }
    match map.get("description").filter(|value| !value.is_null()) {
        Some(value) => {
            text(out, &join(&field, "description"), value, DESCRIPTION_MAX);
        }
        None => problem(
            out,
            &join(&field, "description"),
            format!("missing, a sentence for the person, 1 to {DESCRIPTION_MAX} characters"),
        ),
    }
}

fn walk_budget(out: &mut Vec<Problem>, field: &str, value: &Value) -> Option<Budget> {
    let map = object(out, field, value, &["turns", "minutes"], "{turns, minutes}")?;
    let turns = match map.get("turns").filter(|value| !value.is_null()) {
        Some(value) => whole(out, &join(field, "turns"), value, 1, TURNS_MAX, "turns"),
        None => {
            problem(
                out,
                &join(field, "turns"),
                "missing, a person sets the turns in the file; there is no default",
            );
            None
        }
    };
    let minutes = match map.get("minutes").filter(|value| !value.is_null()) {
        Some(value) => whole(
            out,
            &join(field, "minutes"),
            value,
            1,
            MINUTES_MAX,
            "minutes",
        ),
        None => {
            problem(
                out,
                &join(field, "minutes"),
                "missing, a person sets the minutes in the file; there is no default",
            );
            None
        }
    };
    Some(Budget {
        turns: turns?,
        minutes: minutes?,
    })
}

fn walk_engines(out: &mut Vec<Problem>, field: &str, value: &Value) -> Option<Vec<String>> {
    let Some(items) = value.as_array() else {
        problem(
            out,
            field,
            format!("{}, expected an array of engine ids", kind_of(value)),
        );
        return None;
    };
    if items.is_empty() {
        problem(out, field, "needs at least one engine id");
        return None;
    }
    if items.len() > ENGINES_MAX {
        problem(
            out,
            field,
            format!("{} engine ids; the most is {ENGINES_MAX}", items.len()),
        );
        return None;
    }
    let mut engines: Vec<String> = Vec::new();
    let mut fine = true;
    for (index, item) in items.iter().enumerate() {
        let field = format!("{field}[{index}]");
        match token(out, &field, item, "an engine id") {
            Some(engine) if engines.contains(&engine) => {
                problem(out, &field, format!("`{engine}` is named twice"));
                fine = false;
            }
            Some(engine) => engines.push(engine),
            None => fine = false,
        }
    }
    fine.then_some(engines)
}

pub(super) fn walk_trigger(
    out: &mut Vec<Problem>,
    declared: &[String],
    names: &mut Vec<(String, String)>,
    at_index: usize,
    item: &Value,
) -> Option<TriggerDef> {
    const KNOWN: [&str; 9] = [
        "name",
        "on",
        "template",
        "budget",
        "engines",
        "description",
        "every_minutes",
        "branch",
        "workflow",
    ];
    let field = format!("background.triggers[{at_index}]");
    let map = object(
        out,
        &field,
        item,
        &KNOWN,
        "{name, on, template, budget, engines, description}",
    )?;
    let before = out.len();

    let name = match map.get("name").filter(|value| !value.is_null()) {
        Some(value) => text(out, &join(&field, "name"), value, NAME_MAX),
        None => {
            problem(
                out,
                &join(&field, "name"),
                format!("missing, a name of 1 to {NAME_MAX} characters"),
            );
            None
        }
    };
    if let Some(name) = &name {
        let key = normalized(name);
        match names.iter().find(|(seen, _)| *seen == key) {
            Some((_, first)) => {
                problem(
                    out,
                    &join(&field, "name"),
                    format!(
                        "`{}` is the same as `{}` once case and spacing are ignored; names must differ",
                        quoted(name),
                        quoted(first)
                    ),
                );
            }
            None => names.push((key, name.clone())),
        }
    }

    let kind = match map.get("on").filter(|value| !value.is_null()) {
        Some(value) => {
            one_of(out, &join(&field, "on"), value, &KIND_NAMES).and_then(TriggerKind::parse)
        }
        None => {
            problem(
                out,
                &join(&field, "on"),
                format!("missing, one of {}", KIND_NAMES.join(", ")),
            );
            None
        }
    };

    let template = match map.get("template").filter(|value| !value.is_null()) {
        Some(value) => {
            let field = join(&field, "template");
            let template = text(out, &field, value, SETTING_MAX);
            if let Some(template) = &template {
                let known =
                    TEMPLATE_IDS.iter().any(|id| id == template) || declared.contains(template);
                if !known {
                    problem(
                        out,
                        &field,
                        format!(
                            "`{}` is not a template; use {} or one this file declares",
                            quoted(template),
                            TEMPLATE_IDS.join(", ")
                        ),
                    );
                    None
                } else {
                    Some(template.clone())
                }
            } else {
                None
            }
        }
        None => {
            problem(
                out,
                &join(&field, "template"),
                format!(
                    "missing, one of {} or one this file declares",
                    TEMPLATE_IDS.join(", ")
                ),
            );
            None
        }
    };

    let budget = match map.get("budget").filter(|value| !value.is_null()) {
        Some(value) => walk_budget(out, &join(&field, "budget"), value),
        None => {
            problem(
                out,
                &join(&field, "budget"),
                "missing, a person sets the turns and minutes in the file; there is no default",
            );
            None
        }
    };

    let engines = match map.get("engines").filter(|value| !value.is_null()) {
        Some(value) => walk_engines(out, &join(&field, "engines"), value),
        None => {
            problem(
                out,
                &join(&field, "engines"),
                "missing, the engine ids allowed to take the run",
            );
            None
        }
    };

    let description = match map.get("description").filter(|value| !value.is_null()) {
        Some(value) => text(out, &join(&field, "description"), value, DESCRIPTION_MAX),
        None => {
            problem(
                out,
                &join(&field, "description"),
                format!("missing, a sentence for the person, 1 to {DESCRIPTION_MAX} characters"),
            );
            None
        }
    };

    // Every setting a file may carry is shape-checked, whatever `on` says, so one bad file reports all it can.
    let every_value = map.get("every_minutes").filter(|value| !value.is_null());
    let branch_value = map.get("branch").filter(|value| !value.is_null());
    let workflow_value = map.get("workflow").filter(|value| !value.is_null());
    let every = every_value.map(|value| {
        let at = join(&field, "every_minutes");
        let minutes = whole(
            out,
            &at,
            value,
            SCHEDULE_MIN_MINUTES,
            SCHEDULE_MAX_MINUTES,
            "minutes between runs",
        )?;
        if minutes % SCHEDULE_STEP_MINUTES != 0 {
            problem(
                out,
                &at,
                format!(
                    "{minutes} is not a whole number of hours; use a multiple of {SCHEDULE_STEP_MINUTES} from {SCHEDULE_MIN_MINUTES} to {SCHEDULE_MAX_MINUTES}"
                ),
            );
            return None;
        }
        Some(minutes)
    });
    let branch_checked =
        branch_value.map(|value| text(out, &join(&field, "branch"), value, SETTING_MAX));
    let workflow_checked =
        workflow_value.map(|value| text(out, &join(&field, "workflow"), value, SETTING_MAX));

    let mut every_minutes = None;
    let mut branch = None;
    let mut workflow = None;
    if let Some(kind) = kind {
        let takes = kind.settings();
        for key in ["every_minutes", "branch", "workflow"] {
            if map.get(key).filter(|value| !value.is_null()).is_some() && !takes.contains(&key) {
                problem(
                    out,
                    &join(&field, key),
                    format!("a {} trigger has no {key} setting", kind.name()),
                );
            }
        }
        match kind {
            TriggerKind::Schedule => {
                every_minutes = match every {
                    Some(every) => every,
                    None => {
                        problem(
                            out,
                            &join(&field, "every_minutes"),
                            format!(
                                "missing, the minutes between runs, a multiple of {SCHEDULE_STEP_MINUTES} from {SCHEDULE_MIN_MINUTES} to {SCHEDULE_MAX_MINUTES}"
                            ),
                        );
                        None
                    }
                };
            }
            TriggerKind::CiFailed => {
                branch = branch_checked.flatten();
                workflow = workflow_checked.flatten();
            }
            TriggerKind::Manual => {}
        }
    }

    if out.len() > before {
        return None;
    }
    Some(TriggerDef {
        name: name?,
        kind: kind?,
        template: template?,
        budget: budget?,
        engines: engines?,
        description: description?,
        every_minutes,
        branch,
        workflow,
    })
}
