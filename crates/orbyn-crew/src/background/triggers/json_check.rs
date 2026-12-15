use std::cell::RefCell;
use std::fmt;

use serde::de::{DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Number, Value};

use super::validate::{join, kind_of, object, problem, safe_key};
use super::walk::{walk_template, walk_trigger};
use super::{FILE_MAX, PROBLEMS_MAX, Problem, TEMPLATES_MAX, TRIGGERS_MAX, TriggerDef};

/// Reads the `background` section of `.orbyn/crew.json`: every trigger it defines, checked, or every problem at once.
///
/// `Ok` with no triggers covers a file with no `background` section: another slice's sections are not this parser's to
/// refuse. An empty or oversized file, invalid JSON, an unknown field, trigger kind or template, a missing or over-cap
/// budget, a schedule closer than [`SCHEDULE_MIN_MINUTES`], a name that collides with an earlier one after
/// [`normalized`], hidden, credential-shaped or instruction-shaped text, a key written twice inside `background` and a template that tries to
/// allow commands are all refused. At most [`PROBLEMS_MAX`] problems are listed, then one line counts the rest.
pub fn parse_and_validate(text: &str) -> Result<Vec<TriggerDef>, Vec<Problem>> {
    check(text).map_err(|mut problems| {
        if problems.len() > PROBLEMS_MAX {
            let more = problems.len() - PROBLEMS_MAX;
            problems.truncate(PROBLEMS_MAX);
            problem(
                &mut problems,
                "background",
                format!("and {more} more problems, not shown"),
            );
        }
        problems
    })
}

/// Where a key was met, for naming a duplicate.
struct Path<'a> {
    parent: Option<&'a Path<'a>>,
    seg: Seg<'a>,
}

enum Seg<'a> {
    Key(&'a str),
    Index(usize),
}

/// Whether a key written at `at` belongs to the `background` section (or is that section's own key). A key written twice
/// anywhere else is not this file's concern, so it is neither reported nor a reason to refuse.
fn in_background(at: Option<&Path<'_>>, key: &str) -> bool {
    let mut root = None;
    let mut next = at;
    while let Some(path) = next {
        root = Some(path);
        next = path.parent;
    }
    match root {
        Some(path) => matches!(path.seg, Seg::Key("background")),
        None => key == "background",
    }
}

fn render(at: Option<&Path<'_>>, key: &str) -> String {
    let mut segs = Vec::new();
    let mut next = at;
    while let Some(path) = next {
        segs.push(&path.seg);
        next = path.parent;
    }
    let mut field = String::new();
    for seg in segs.into_iter().rev() {
        match seg {
            Seg::Key(key) => field = join(&field, &safe_key(key)),
            Seg::Index(at) => field.push_str(&format!("[{at}]")),
        }
    }
    join(&field, &safe_key(key))
}

/// Parses JSON into a [`Value`] the way `serde_json` does, and notes each key an object writes twice (which a plain
/// parse would silently resolve to the last one).
#[derive(Clone, Copy)]
struct Checked<'a> {
    at: Option<&'a Path<'a>>,
    dups: &'a RefCell<Vec<String>>,
}

const DUPLICATES_MAX: usize = 20;

impl<'de> DeserializeSeed<'de> for Checked<'_> {
    type Value = Value;
    fn deserialize<D: serde::Deserializer<'de>>(self, de: D) -> Result<Value, D::Error> {
        de.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Checked<'_> {
    type Value = Value;
    fn expecting(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("any JSON value")
    }
    fn visit_bool<E>(self, value: bool) -> Result<Value, E> {
        Ok(Value::Bool(value))
    }
    fn visit_i64<E>(self, value: i64) -> Result<Value, E> {
        Ok(Value::Number(value.into()))
    }
    fn visit_u64<E>(self, value: u64) -> Result<Value, E> {
        Ok(Value::Number(value.into()))
    }
    fn visit_f64<E>(self, value: f64) -> Result<Value, E> {
        Ok(Number::from_f64(value).map_or(Value::Null, Value::Number))
    }
    fn visit_str<E>(self, value: &str) -> Result<Value, E> {
        Ok(Value::String(value.to_owned()))
    }
    fn visit_string<E>(self, value: String) -> Result<Value, E> {
        Ok(Value::String(value))
    }
    fn visit_none<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = {
            let child = Path {
                parent: self.at,
                seg: Seg::Index(items.len()),
            };
            seq.next_element_seed(Checked {
                at: Some(&child),
                dups: self.dups,
            })?
        } {
            items.push(item);
        }
        Ok(Value::Array(items))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<Value, A::Error> {
        let mut map = Map::new();
        while let Some(key) = access.next_key::<String>()? {
            if map.contains_key(&key)
                && in_background(self.at, &key)
                && self.dups.borrow().len() < DUPLICATES_MAX
            {
                self.dups.borrow_mut().push(render(self.at, &key));
            }
            let value = {
                let child = Path {
                    parent: self.at,
                    seg: Seg::Key(&key),
                };
                access.next_value_seed(Checked {
                    at: Some(&child),
                    dups: self.dups,
                })?
            };
            map.insert(key, value);
        }
        Ok(Value::Object(map))
    }
}

fn check(text: &str) -> Result<Vec<TriggerDef>, Vec<Problem>> {
    let mut out = Vec::new();
    // Length before trim: an oversize file is refused without being scanned.
    if text.len() > FILE_MAX {
        problem(
            &mut out,
            "background",
            format!(
                "the file is {} bytes; the most is {FILE_MAX}, so it is not read",
                text.len()
            ),
        );
        return Err(out);
    }
    if text.trim().is_empty() {
        problem(
            &mut out,
            "background",
            "the file is empty; it needs a JSON object with a `background` section",
        );
        return Err(out);
    }
    let dups = RefCell::new(Vec::new());
    let mut de = serde_json::Deserializer::from_str(text);
    let parsed = Checked {
        at: None,
        dups: &dups,
    }
    .deserialize(&mut de)
    .and_then(|value| de.end().map(|()| value));
    let value: Value = match parsed {
        Ok(value) => value,
        Err(error) => {
            problem(
                &mut out,
                "background",
                format!(
                    "is not valid JSON (line {}, column {})",
                    error.line(),
                    error.column()
                ),
            );
            return Err(out);
        }
    };
    for key in dups.into_inner() {
        problem(
            &mut out,
            &key,
            "is written twice; JSON keeps only the last, so the file is refused",
        );
    }
    let Value::Object(top) = value else {
        problem(
            &mut out,
            "background",
            format!("{}, expected a JSON object", kind_of(&value)),
        );
        return Err(out);
    };
    let Some(section) = top.get("background") else {
        return Ok(Vec::new());
    };
    let Some(section) = object(
        &mut out,
        "background",
        section,
        &["version", "templates", "triggers"],
        "an object {version, templates, triggers}",
    ) else {
        return Err(out);
    };
    match section.get("version").filter(|value| !value.is_null()) {
        Some(Value::Number(version)) if version.as_u64() == Some(1) => {}
        Some(Value::Number(version)) => problem(
            &mut out,
            "background.version",
            format!("{version} is not supported; this version reads 1"),
        ),
        Some(value) => problem(
            &mut out,
            "background.version",
            format!("{}, expected 1", kind_of(value)),
        ),
        None => problem(&mut out, "background.version", "missing, expected 1"),
    }

    let mut declared: Vec<String> = Vec::new();
    if let Some(value) = section.get("templates") {
        match value.as_array() {
            Some(items) => {
                if items.len() > TEMPLATES_MAX {
                    problem(
                        &mut out,
                        "background.templates",
                        format!("{} templates; the most is {TEMPLATES_MAX}", items.len()),
                    );
                }
                for (at_index, item) in items.iter().enumerate().take(TEMPLATES_MAX) {
                    walk_template(&mut out, &mut declared, at_index, item);
                }
            }
            None => problem(
                &mut out,
                "background.templates",
                format!(
                    "{}, expected an array of {{id, description}}",
                    kind_of(value)
                ),
            ),
        }
    }

    let mut defs: Vec<TriggerDef> = Vec::new();
    let mut names: Vec<(String, String)> = Vec::new();
    match section.get("triggers") {
        Some(Value::Array(items)) => {
            if items.len() > TRIGGERS_MAX {
                problem(
                    &mut out,
                    "background.triggers",
                    format!("{} triggers; the most is {TRIGGERS_MAX}", items.len()),
                );
            }
            for (at_index, item) in items.iter().enumerate().take(TRIGGERS_MAX) {
                if let Some(def) = walk_trigger(&mut out, &declared, &mut names, at_index, item) {
                    defs.push(def);
                }
            }
        }
        Some(value) => problem(
            &mut out,
            "background.triggers",
            format!("{}, expected an array of triggers", kind_of(value)),
        ),
        None => {}
    }

    if out.is_empty() { Ok(defs) } else { Err(out) }
}
