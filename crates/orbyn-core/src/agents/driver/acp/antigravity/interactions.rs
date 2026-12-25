use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use orbyn_contracts::{Question, QuestionOption};
use serde_json::{Map, Value, json};

use super::{bound_text, direct_orbyn_mcp_tool, non_empty_str, proxied_mcp_tool};
use crate::agents::driver::MCP_SERVER_NAME;
use crate::conversation::questions::Answers;

const QUESTION_LABEL_LIMIT: usize = 512;
const QUESTION_TEXT_LIMIT: usize = 8_000;

pub(crate) fn is_user_input_request(params: &Value) -> bool {
    params
        .pointer("/toolCall/toolCallId")
        .and_then(Value::as_str)
        .is_some_and(|id| id.starts_with("interaction_"))
}

fn format_disambiguated_label(base: &str, n: usize, limit: Option<usize>) -> String {
    let suffix = format!(" ({n})");
    let Some(max) = limit else {
        return format!("{base}{suffix}");
    };
    let suffix_len = suffix.chars().count();
    if suffix_len < max {
        let avail = max - suffix_len;
        let prefix = if base.chars().count() <= avail {
            base.to_owned()
        } else if avail > 3 {
            bound_text(base, avail)
        } else {
            base.chars().take(avail).collect()
        };
        return format!("{prefix}{suffix}");
    }
    let compact = format!("({n})");
    if compact.chars().count() <= max {
        return compact;
    }
    n.to_string()
}

pub(super) fn disambiguate_labels(base_labels: &[String], limit: Option<usize>) -> Vec<String> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for l in base_labels {
        *counts.entry(l.as_str()).or_default() += 1;
    }
    let mut used: HashSet<String> = base_labels
        .iter()
        .filter(|l| counts.get(l.as_str()).copied().unwrap_or(0) == 1)
        .cloned()
        .collect();
    base_labels
        .iter()
        .enumerate()
        .map(|(idx, base)| {
            if counts.get(base.as_str()).copied().unwrap_or(0) <= 1 {
                return base.clone();
            }
            let mut n = idx + 1;
            loop {
                let candidate = format_disambiguated_label(base, n, limit);
                if used.insert(candidate.clone()) {
                    return candidate;
                }
                n += 1;
            }
        })
        .collect()
}

pub(crate) struct InteractionQuestion {
    pub(crate) question: Question,
    option_ids: Vec<(String, String)>,
}

impl InteractionQuestion {
    pub(crate) fn outcome(&self, answers: Option<Answers>) -> Value {
        let Some(picked) =
            answers.and_then(|a| a.get(&self.question.id).and_then(|v| v.first()).cloned())
        else {
            return json!({ "outcome": "cancelled" });
        };
        if let Some((_, id)) = self.option_ids.iter().find(|(_, id)| *id == picked) {
            return json!({ "outcome": "selected", "optionId": id });
        }
        let matching: Vec<&str> = self
            .option_ids
            .iter()
            .filter(|(l, _)| *l == picked)
            .map(|(_, id)| id.as_str())
            .collect();
        match matching.as_slice() {
            [id] => json!({ "outcome": "selected", "optionId": id }),
            _ => json!({ "outcome": "cancelled" }),
        }
    }
}

pub(crate) fn extract_user_input_question(params: &Value) -> Option<InteractionQuestion> {
    let tool_call_id = is_user_input_request(params).then(|| {
        params
            .pointer("/toolCall/toolCallId")
            .and_then(Value::as_str)
    })??;
    let raw_options = params
        .get("options")?
        .as_array()
        .filter(|o| !o.is_empty())?;
    let (mut seen_ids, mut base_labels, mut ids) = (HashSet::new(), Vec::new(), Vec::new());
    for opt in raw_options {
        let id = non_empty_str(opt.get("optionId"))?;
        if !seen_ids.insert(id.to_owned()) {
            return None;
        }
        base_labels.push(bound_text(
            non_empty_str(opt.get("name")).unwrap_or(id),
            QUESTION_LABEL_LIMIT,
        ));
        ids.push(id.to_owned());
    }
    let labels = disambiguate_labels(&base_labels, Some(QUESTION_LABEL_LIMIT));
    let (mut options, mut option_ids) = (
        Vec::with_capacity(labels.len()),
        Vec::with_capacity(labels.len()),
    );
    for (label, id) in labels.into_iter().zip(ids) {
        options.push(QuestionOption {
            label: label.clone(),
            description: label.clone(),
        });
        option_ids.push((label, id));
    }
    let title = non_empty_str(params.pointer("/toolCall/title")).unwrap_or("Choose an option.");
    Some(InteractionQuestion {
        question: Question {
            id: tool_call_id.to_owned(),
            header: "Question".into(),
            question: bound_text(title, QUESTION_TEXT_LIMIT),
            options,
            multi_select: false,
            allow_other: false,
            secret: false,
        },
        option_ids,
    })
}

pub(crate) struct ElicitationForm {
    pub(crate) questions: Vec<Question>,
    label_to_const: HashMap<String, HashMap<String, String>>,
    required: HashSet<String>,
}

impl ElicitationForm {
    pub(crate) fn respond(&self, answers: Option<Answers>) -> Value {
        let Some(answers) = answers else {
            return json!({ "action": "cancel" });
        };
        let mut content = Map::new();
        for q in &self.questions {
            let other_id = format!("{}_other", q.id);
            let Some(values) = answers.get(&q.id) else {
                if self.required.contains(&q.id) || self.required.contains(&other_id) {
                    return json!({ "action": "cancel" });
                }
                continue;
            };
            let mapping = self.label_to_const.get(&q.id);
            if q.multi_select {
                let (mut selected, mut extra) = (Vec::new(), Vec::new());
                for item in values {
                    if let Some(val) = mapping.and_then(|m| m.get(item)) {
                        if !selected.contains(val) {
                            selected.push(val.clone());
                        }
                    } else if !item.is_empty() {
                        extra.push(item.clone());
                    }
                }
                if !selected.is_empty() || values.is_empty() {
                    content.insert(q.id.clone(), json!(selected));
                }
                if !extra.is_empty() {
                    content.insert(other_id.clone(), json!(extra.join("\n")));
                }
                if self.required.contains(&q.id) && !content.contains_key(&q.id) {
                    return json!({ "action": "cancel" });
                }
            } else if let Some(ans) = values.first() {
                if let Some(val) = mapping.and_then(|m| m.get(ans)) {
                    content.insert(q.id.clone(), json!(val));
                } else if let Some((val, attach)) =
                    mapping.and_then(|m| split_attachment_answer(ans, m))
                {
                    content.insert(q.id.clone(), json!(val));
                    content.insert(other_id.clone(), json!(attach));
                } else if !ans.is_empty() {
                    content.insert(other_id.clone(), json!(ans));
                }
                if self.required.contains(&q.id)
                    && !content.contains_key(&q.id)
                    && !content.contains_key(&other_id)
                {
                    return json!({ "action": "cancel" });
                }
            } else if self.required.contains(&q.id) {
                return json!({ "action": "cancel" });
            }
            if self.required.contains(&other_id) && !content.contains_key(&other_id) {
                return json!({ "action": "cancel" });
            }
        }
        json!({ "action": "accept", "content": content })
    }
}

fn split_attachment_answer<'a>(
    answer: &'a str,
    map: &HashMap<String, String>,
) -> Option<(String, &'a str)> {
    map.iter()
        .filter_map(|(label, val)| {
            let attach = answer.strip_prefix(label.as_str())?.strip_prefix("\n\n")?;
            let valid = !attach.is_empty()
                && attach.lines().all(|l| {
                    l.starts_with("Attached file \"") || l.starts_with("Attached image \"")
                });
            valid.then(|| (label.len(), val.clone(), attach))
        })
        .max_by_key(|(len, _, _)| *len)
        .map(|(_, val, attach)| (val, attach))
}

pub(crate) fn extract_elicitation_form(params: &Value) -> Option<ElicitationForm> {
    let schema = (params.get("mode").and_then(Value::as_str) == Some("form"))
        .then(|| params.get("requestedSchema"))??;
    let props = schema.get("properties")?.as_object()?;
    let mut items: Vec<(usize, String, &Value)> = Vec::new();
    for (id, field) in props {
        let Some(rest) = id
            .strip_prefix('q')
            .filter(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit()))
        else {
            continue;
        };
        let other = props.get(&format!("{id}_other"))?.as_object()?;
        if other.get("type").and_then(Value::as_str) != Some("string")
            || other.get("title").and_then(Value::as_str) != Some("Other")
        {
            return None;
        }
        items.push((rest.parse::<usize>().ok()?, id.clone(), field));
    }
    if items.is_empty() {
        return None;
    }
    items.sort_by_key(|(idx, _, _)| *idx);
    let (mut questions, mut label_to_const) = (Vec::with_capacity(items.len()), HashMap::new());
    for (pos, (_, id, field)) in items.into_iter().enumerate() {
        let (multi_select, entries) = match field.get("type").and_then(Value::as_str)? {
            "string" => (
                false,
                field.get("oneOf")?.as_array().filter(|a| !a.is_empty())?,
            ),
            "array" => (
                true,
                field
                    .pointer("/items/anyOf")?
                    .as_array()
                    .filter(|a| !a.is_empty())?,
            ),
            _ => return None,
        };
        let (options, mapping) = build_ask_question_options(entries)?;
        let title = non_empty_str(field.get("title")).unwrap_or("");
        let desc = non_empty_str(field.get("description")).unwrap_or("");
        let header = if desc.is_empty() {
            format!("Question {}", pos + 1)
        } else {
            desc.to_owned()
        };
        let question = if title.is_empty() {
            params
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("Choose an option.")
                .to_owned()
        } else {
            title.to_owned()
        };
        label_to_const.insert(id.clone(), mapping);
        questions.push(Question {
            id,
            header,
            question,
            options,
            multi_select,
            allow_other: true,
            secret: false,
        });
    }
    let required = schema
        .get("required")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect();
    Some(ElicitationForm {
        questions,
        label_to_const,
        required,
    })
}

fn build_ask_question_options(
    entries: &[Value],
) -> Option<(Vec<QuestionOption>, HashMap<String, String>)> {
    let (mut base_labels, mut consts, mut descs) = (Vec::new(), Vec::new(), Vec::new());
    for entry in entries {
        let const_val = entry.get("const").and_then(Value::as_str)?;
        base_labels.push(
            non_empty_str(entry.get("title"))
                .unwrap_or(const_val)
                .to_owned(),
        );
        consts.push(const_val.to_owned());
        descs.push(non_empty_str(entry.get("description")).map(str::to_owned));
    }
    let labels = disambiguate_labels(&base_labels, None);
    let (mut options, mut mapping) = (Vec::with_capacity(entries.len()), HashMap::new());
    for ((label, const_val), desc) in labels.into_iter().zip(consts).zip(descs) {
        mapping.insert(label.clone(), const_val);
        options.push(QuestionOption {
            description: desc.unwrap_or_else(|| label.clone()),
            label,
        });
    }
    Some((options, mapping))
}

fn strip_tool_summary_obj(map: &mut Map<String, Value>) {
    map.remove("toolSummary");
    if map.get("name").and_then(Value::as_str).is_some()
        && let Some(args) = map.get_mut("arguments").and_then(Value::as_object_mut)
    {
        args.remove("toolSummary");
    }
}

pub(crate) fn tool_raw_input<'a>(update: &'a Value) -> Option<Cow<'a, Value>> {
    let raw_input = update.get("rawInput")?;
    if !raw_input.is_object() {
        return Some(Cow::Borrowed(raw_input));
    }
    let should_strip = match update.get("title").and_then(Value::as_str) {
        None => true,
        Some(t) => {
            (proxied_mcp_tool(t).is_some()
                && raw_input.get("ServerName").and_then(Value::as_str) == Some(MCP_SERVER_NAME))
                || direct_orbyn_mcp_tool(t).is_some()
        }
    };
    if !should_strip {
        return Some(Cow::Borrowed(raw_input));
    }
    let mut next = raw_input.clone();
    if let Some(map) = next.as_object_mut() {
        strip_tool_summary_obj(map);
        if let Some(args) = map.get_mut("Arguments").and_then(Value::as_object_mut) {
            strip_tool_summary_obj(args);
        }
    }
    Some(Cow::Owned(next))
}

fn is_generic_subagent_tool(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "subagent"
            | "invoke_subagent"
            | "start_subagent"
            | "delegate_task"
            | "task"
            | "agent"
            | "spawn_agent"
            | "run_subagent"
            | "runsubagent"
    )
}

fn antigravity_subagent_title(title: &str) -> Option<&'static str> {
    match title.trim() {
        "Running start_subagent" | "Run start_subagent?" | "Run start_subagent" => {
            Some("start_subagent")
        }
        "Running invoke_subagent" | "Run invoke_subagent?" | "Run invoke_subagent" => {
            Some("invoke_subagent")
        }
        _ => None,
    }
}

fn swarm_action(update: &Value) -> Option<&str> {
    non_empty_str(update.pointer("/_meta/antigravity/swarm/action"))
        .or_else(|| non_empty_str(update.pointer("/rawInput/action")))
}

fn is_swarm_ref(title: &str, update: &Value) -> bool {
    update
        .pointer("/_meta/antigravity/swarm/tool")
        .and_then(Value::as_str)
        == Some("swarm")
        || matches!(
            title.trim(),
            "swarm" | "Running swarm" | "Run swarm?" | "Run swarm"
        )
}

fn other_or_none_kind(update: &Value) -> bool {
    match update.get("kind").and_then(Value::as_str) {
        None => true,
        Some(k) => k.eq_ignore_ascii_case("other") || k.eq_ignore_ascii_case("subagent"),
    }
}

pub(crate) fn is_swarm_candidate(title: &str, update: &Value) -> bool {
    update.pointer("/_meta/is_mcp_tool_call") != Some(&Value::Bool(true))
        && other_or_none_kind(update)
        && is_swarm_ref(title, update)
        && swarm_action(update).is_none()
}

pub(crate) fn subagent_tool_name(title: &str, update: &Value) -> Option<String> {
    if update.pointer("/_meta/is_mcp_tool_call") == Some(&Value::Bool(true)) {
        return None;
    }
    if other_or_none_kind(update) && is_swarm_ref(title, update) {
        return swarm_action(update)
            .is_some_and(|a| a.eq_ignore_ascii_case("add"))
            .then(|| "swarm".to_owned());
    }
    if other_or_none_kind(update)
        && let Some(tool) = antigravity_subagent_title(title)
    {
        return Some(tool.to_owned());
    }
    if is_generic_subagent_tool(title) {
        return Some(title.trim().to_owned());
    }
    for ptr in [
        "/_meta/toolName",
        "/_meta/claudeCode/toolName",
        "/_meta/tool_name",
        "/name",
    ] {
        if let Some(name) =
            non_empty_str(update.pointer(ptr)).filter(|n| is_generic_subagent_tool(n))
        {
            return Some(name.to_owned());
        }
    }
    non_empty_str(update.get("kind"))
        .is_some_and(|k| k.eq_ignore_ascii_case("subagent"))
        .then(|| {
            if title.trim().is_empty() {
                "subagent".to_owned()
            } else {
                title.trim().to_owned()
            }
        })
}

pub(crate) fn merge_subagent_output(
    model: &mut Option<String>,
    transcript_path: &mut Option<String>,
    update: &Value,
) -> bool {
    let mut changed = false;
    let raw = update.get("rawOutput");
    for (key, slot) in [("model", model), ("conversation_id", transcript_path)] {
        if let Some(val) = non_empty_str(raw.and_then(|v| v.get(key)))
            && slot.as_deref() != Some(val)
        {
            *slot = Some(val.to_owned());
            changed = true;
        }
    }
    changed
}

pub(crate) async fn answer_elicitation(
    rpc: &crate::agents::driver::rpc::RpcClient,
    id: Value,
    form: ElicitationForm,
    events: &tokio::sync::mpsc::Sender<crate::agents::driver::EngineEvent>,
    cancel: &tokio_util::sync::CancellationToken,
) {
    let answers = crate::agents::driver::ask_question(events, form.questions.clone()).await;
    let reply = if cancel.is_cancelled() {
        json!({ "action": "cancel" })
    } else {
        form.respond(answers)
    };
    let _ = rpc.respond(id, reply).await;
}

pub(crate) async fn answer_user_input(
    rpc: &crate::agents::driver::rpc::RpcClient,
    id: Value,
    iq: InteractionQuestion,
    events: &tokio::sync::mpsc::Sender<crate::agents::driver::EngineEvent>,
    cancel: &tokio_util::sync::CancellationToken,
) {
    let answers = crate::agents::driver::ask_question(events, vec![iq.question.clone()]).await;
    let outcome = if cancel.is_cancelled() {
        json!({ "outcome": "cancelled" })
    } else {
        iq.outcome(answers)
    };
    let _ = rpc.respond(id, json!({ "outcome": outcome })).await;
}
