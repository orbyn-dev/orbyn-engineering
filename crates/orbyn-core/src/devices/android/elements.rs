//! Show elements (H26): the labelled elements on an Android screen, from
//! `adb exec-out uiautomator dump /dev/tty`. iOS has no read and answers
//! `action_unsupported` before any tool runs.
//!
//! **UNVERIFIED:** the dump was only ever run against the fake tool, never a real
//! adb or emulator. The parser reads the `<node ... />` tags defensively: a node
//! whose bounds do not parse is skipped, and a dump with no `<hierarchy` and
//! `</hierarchy>` is `tool_failed`. A node with neither a description nor text is a
//! container and is not listed. Labels are cut to 200 characters, a password field
//! never shows its text, and every label goes through Orbyn's locked secret set
//! (`Redactor::locked`, no setting reaches it) before it is sent.

use std::time::Instant;

use orbyn_contracts::{DeviceElement, DeviceElements, DevicePlatform, DeviceState, ElementBounds};

use crate::devices::{
    Devices, STDOUT_CAP, action_unsupported, device_not_booted, device_not_found, log_action,
    tool_failed, tool_missing,
};
use crate::error::Result;
use crate::redaction::{Redactor, cut_safely};

/// At most this many elements are sent; `truncated` says when more were on screen.
const MAX_ELEMENTS: usize = 500;
/// A label is cut to this many characters.
const MAX_LABEL: usize = 200;
const PASSWORD_LABEL: &str = "[hidden: password field]";

impl Devices {
    /// The labelled elements on the screen now. Android only. A read: it takes no writer slot.
    pub async fn elements(&self, id: &str) -> Result<DeviceElements> {
        let started = Instant::now();
        let Some(reference) = crate::devices::DeviceRef::parse(id) else {
            log_action("elements", "invalid", None, started.elapsed());
            return Err(device_not_found());
        };
        if reference.platform != DevicePlatform::Android {
            log_action("elements", &reference.id, None, started.elapsed());
            return Err(action_unsupported());
        }
        let (device, tool_id) = match self.resolve_tool_device(&reference).await {
            Ok(found) => found,
            Err(error) => {
                log_action("elements", &reference.id, None, started.elapsed());
                return Err(error);
            }
        };
        if device.state != DeviceState::Booted {
            log_action("elements", &reference.id, None, started.elapsed());
            return Err(device_not_booted());
        }
        let Some(tool) = self.tool_for(&device) else {
            log_action("elements", &reference.id, None, started.elapsed());
            return Err(tool_missing(device.platform));
        };
        let mut exit = None;
        let argv = uiautomator_dump(&tool_id);
        let result = self
            .execute(
                &tool,
                device.platform,
                &[argv],
                self.timeouts.action,
                STDOUT_CAP,
                &mut exit,
            )
            .await;
        log_action("elements", &reference.id, exit, started.elapsed());
        let stdout = result?;
        parse_dump(&String::from_utf8_lossy(&stdout)).ok_or_else(tool_failed)
    }
}

// UNVERIFIED: `adb -s <serial> exec-out uiautomator dump /dev/tty`.
fn uiautomator_dump(serial: &str) -> Vec<String> {
    ["-s", serial, "exec-out", "uiautomator", "dump", "/dev/tty"]
        .iter()
        .map(|part| (*part).to_owned())
        .collect()
}

/// The elements of one dump, or `None` when the text holds no complete hierarchy.
fn parse_dump(text: &str) -> Option<DeviceElements> {
    let start = text.find("<hierarchy")?;
    let end = text[start..].find("</hierarchy>")? + start;
    let body = &text[start..end];
    let redactor = Redactor::locked();
    let mut elements = Vec::new();
    let mut truncated = false;
    let mut rest = body;
    while let Some(open) = rest.find("<node") {
        let after = &rest[open + "<node".len()..];
        // A tag name ends at whitespace; `<nodes` is not a node.
        if !after.starts_with(char::is_whitespace) {
            rest = after;
            continue;
        }
        let close = tag_end(after)?;
        let tag = &after[..close];
        rest = &after[close..];
        let Some(element) = element(tag, redactor) else {
            continue;
        };
        if elements.len() == MAX_ELEMENTS {
            truncated = true;
            break;
        }
        elements.push(element);
    }
    Some(DeviceElements {
        elements,
        truncated,
    })
}

/// The index of the `>` that ends a tag, skipping any inside a quoted value.
fn tag_end(tag: &str) -> Option<usize> {
    let mut quote = None;
    for (at, c) in tag.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(open), c) if c == open => quote = None,
            (None, '>') => return Some(at),
            _ => {}
        }
    }
    None
}

fn element(tag: &str, redactor: &Redactor) -> Option<DeviceElement> {
    let bounds = bounds(&attribute(tag, "bounds")?)?;
    let description = attribute(tag, "content-desc").unwrap_or_default();
    let text = attribute(tag, "text").unwrap_or_default();
    let label = if description.trim().is_empty() {
        text
    } else {
        description
    };
    let label = clean(&label);
    if label.is_empty() {
        return None;
    }
    let label = if attribute(tag, "password").as_deref() == Some("true") {
        PASSWORD_LABEL.to_owned()
    } else {
        // Hide values first, then cut, so a cut never leaves the front of a secret.
        cut_safely(&redactor.labelled(&label), MAX_LABEL)
    };
    let class = attribute(tag, "class").unwrap_or_default();
    let role = class.rsplit('.').next().unwrap_or_default().to_owned();
    Some(DeviceElement {
        label,
        role,
        bounds,
    })
}

/// One attribute's decoded value. The match needs a space before the name, so `text` never reads
/// the tail of `content-desc`.
fn attribute(tag: &str, name: &str) -> Option<String> {
    let needle = format!(" {name}=\"");
    let from = tag.find(&needle)? + needle.len();
    let len = tag[from..].find('"')?;
    Some(decode(&tag[from..from + len]))
}

fn decode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let decoded = tail.find(';').filter(|end| *end <= 8).and_then(|end| {
            let entity = &tail[1..end];
            let c = match entity {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                _ => {
                    let number = entity.strip_prefix('#')?;
                    let code = match number.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                        None => number.parse().ok()?,
                    };
                    char::from_u32(code)?
                }
            };
            Some((c, end + 1))
        });
        match decoded {
            Some((c, used)) => {
                out.push(c);
                rest = &tail[used..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Control characters and runs of whitespace become one space, so a label is one line.
fn clean(label: &str) -> String {
    label
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// `[l,t][r,b]`, or `None` for any other shape.
fn bounds(text: &str) -> Option<ElementBounds> {
    let inner = text.strip_prefix('[')?.strip_suffix(']')?;
    let (first, second) = inner.split_once("][")?;
    let (left, top) = first.split_once(',')?;
    let (right, bottom) = second.split_once(',')?;
    Some(ElementBounds {
        left: left.trim().parse().ok()?,
        top: top.trim().parse().ok()?,
        right: right.trim().parse().ok()?,
        bottom: bottom.trim().parse().ok()?,
    })
}
