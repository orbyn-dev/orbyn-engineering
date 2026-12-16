//! Protobuf decoding and model normalization for Antigravity conversation history.

use std::collections::HashMap;

use super::super::Tokens;

#[derive(Clone, Copy)]
pub(super) enum Field<'a> {
    Varint(u64),
    Bytes(&'a [u8]),
}

pub(super) fn decode_fields<'a>(
    bytes: &'a [u8],
    wanted: &[u32],
) -> Result<HashMap<u32, Vec<Field<'a>>>, ()> {
    let mut offset = 0usize;
    let mut out: HashMap<u32, Vec<Field<'a>>> = HashMap::new();
    let varint = |off: &mut usize| -> Result<u64, ()> {
        let mut value = 0u64;
        for shift in (0..70).step_by(7) {
            let byte = *bytes.get(*off).ok_or(())?;
            *off += 1;
            if shift == 63 && byte > 1 {
                return Err(());
            }
            value |= u64::from(byte & 0x7f) << shift;
            if byte < 0x80 {
                return Ok(value);
            }
        }
        Err(())
    };
    while offset < bytes.len() {
        let tag = varint(&mut offset)?;
        let number = u32::try_from(tag >> 3).map_err(|_| ())?;
        if number == 0 {
            return Err(());
        }
        let field = match tag & 7 {
            0 => Field::Varint(varint(&mut offset)?),
            1 => {
                offset = offset
                    .checked_add(8)
                    .filter(|&e| e <= bytes.len())
                    .ok_or(())?;
                continue;
            }
            5 => {
                offset = offset
                    .checked_add(4)
                    .filter(|&e| e <= bytes.len())
                    .ok_or(())?;
                continue;
            }
            2 => {
                let len = usize::try_from(varint(&mut offset)?).map_err(|_| ())?;
                if len > bytes.len() - offset {
                    return Err(());
                }
                let slice = &bytes[offset..offset + len];
                offset += len;
                if !wanted.contains(&number) {
                    continue;
                }
                Field::Bytes(slice)
            }
            _ => return Err(()),
        };
        if wanted.contains(&number) {
            out.entry(number).or_default().push(field);
        }
    }
    Ok(out)
}

fn num_at(fields: &HashMap<u32, Vec<Field<'_>>>, key: u32) -> u64 {
    match fields.get(&key).and_then(|v| v.first()) {
        Some(Field::Varint(n)) => *n,
        _ => 0,
    }
}

pub(super) fn bytes_at<'a>(fields: &'a HashMap<u32, Vec<Field<'a>>>, key: u32) -> Option<&'a [u8]> {
    match fields.get(&key).and_then(|v| v.first()) {
        Some(Field::Bytes(b)) => Some(*b),
        _ => None,
    }
}

fn text_at(fields: &HashMap<u32, Vec<Field<'_>>>, key: u32) -> Result<String, ()> {
    match bytes_at(fields, key) {
        None => Ok(String::new()),
        Some(bytes) => std::str::from_utf8(bytes)
            .map(|s| s.trim().to_owned())
            .map_err(|_| ()),
    }
}

pub(super) fn proto_timestamp(fields: &HashMap<u32, Vec<Field<'_>>>) -> Option<i64> {
    let seconds = num_at(fields, 1);
    if seconds == 0 {
        return None;
    }
    i64::try_from(seconds)
        .ok()?
        .checked_mul(1000)?
        .checked_add(i64::try_from(num_at(fields, 2) / 1_000_000).ok()?)
}

pub(super) fn model_id_fallback(id: u64) -> Option<&'static str> {
    Some(match id {
        246 => "gemini-2.5-pro",
        312 => "gemini-2.5-flash",
        313 | 329 => "gemini-2.5-flash-thinking",
        330 => "gemini-2.5-flash-lite",
        281 | 282 => "claude-sonnet-4",
        290 | 291 => "claude-opus-4",
        333 | 334 => "claude-sonnet-4-5",
        340 | 341 => "claude-haiku-4-5",
        342 => "gpt-oss-120b-medium",
        1026 => "claude-opus-4-6",
        1035 => "claude-sonnet-4-6",
        1016 | 1036 | 1037 => "gemini-3.1-pro",
        1018 | 1047 | 1084 => "gemini-3-flash-preview",
        1020 => "gemini-3.5-flash-medium",
        1021 => "gemini-3.1-flash-image",
        1050 => "gemini-3.1-flash-lite",
        1071 => "gemini-3.6-flash-high",
        1072 => "gemini-3.6-flash-medium",
        1073 => "gemini-3.6-flash-low",
        1132 | 1133 => "gemini-3.5-flash-high",
        1187 => "gemini-3.5-flash-extra-low",
        1196 | 1266 => "gemini-3.6-flash",
        1298 => "gemini-3.7-flash-high",
        1299 => "gemini-3.7-flash-medium",
        1300 => "gemini-3.7-flash-low",
        1301 => "gemini-3.7-flash-tiered",
        1318 => "gemini-3.8-flash-high",
        1319 => "gemini-3.8-flash-medium",
        1320 => "gemini-3.8-flash-low",
        1322 => "gemini-3.8-flash-tiered",
        1402 => "claude-opus-5-5",
        1417..=1419 => "gemini-4-argon",
        1427 | 1437 => "gemini-4-carbon",
        1525..=1527 => "gemini-4-hydrogen",
        1532 | 1533 => "gemini-4-neon",
        1537 => "gemini-pro-orchestrator-neon",
        1667 => "gemini-pro-orchestrator",
        1669 => "gemini-4-hydrogen-orchestrator",
        1681 => "gemini-pro-orchestrator-argon",
        _ => return None,
    })
}

/// Normalizes Antigravity effort and routing variant model IDs to their base pricing model.
pub(crate) fn antigravity_rate_model(model: &str) -> String {
    let base = if model.starts_with("gemini-") && model.ends_with("-h") {
        &model[..model.len() - 2]
    } else {
        [
            "-extra-low",
            "-low",
            "-medium",
            "-high",
            "-tiered",
            "-control",
            "-thinking",
            "-agent",
            "-orchestrator",
            "-trial",
            "-n",
            "-r",
        ]
        .into_iter()
        .find_map(|s| model.strip_suffix(s))
        .unwrap_or(model)
    };
    if is_gemini3_flash_agent(model) {
        return "gemini-3.5-flash".to_owned();
    }
    match model {
        "gemini-3.7-flash-safety-le" => "gemini-3.7-flash".to_owned(),
        "gemini-pro-orchestrator-neon" => "gemini-4-neon".to_owned(),
        "gemini-pro-orchestrator-argon" | "gemini-pro-orchestrator-g1-pro" => {
            "gemini-4-argon".to_owned()
        }
        "gemini-pro-orchestrator" => "gemini-4-carbon".to_owned(),
        _ if base == "gemini-3-flash" => "gemini-3-flash-preview".to_owned(),
        _ => base.to_owned(),
    }
}

fn is_gemini3_flash_agent(model: &str) -> bool {
    matches!(
        model,
        "gemini-3-flash-agent"
            | "gemini-3-flash-agent-a"
            | "gemini-3-flash-agent-b"
            | "gemini-3-flash-a"
            | "gemini-3-flash-b"
    )
}

fn normalize_model_name(raw: &str) -> String {
    if raw.is_empty() {
        return String::new();
    }
    let lower = raw.trim().to_ascii_lowercase();
    let collapsed = match lower.rfind('(') {
        Some(open) if lower.ends_with(')') => format!(
            "{}-{}",
            lower[..open].trim_end(),
            &lower[open + 1..lower.len() - 1]
        ),
        _ => lower,
    };
    let dashed = collapsed.split_whitespace().collect::<Vec<_>>().join("-");
    if let Some(rest) = dashed.strip_prefix("claude-") {
        let parts: Vec<&str> = rest.splitn(3, '-').collect();
        if parts.len() >= 2
            && parts[0].bytes().next().is_some_and(|b| b.is_ascii_digit())
            && matches!(parts[1], "sonnet" | "opus" | "haiku")
        {
            let tail = parts.get(2).map(|t| format!("-{t}")).unwrap_or_default();
            return format!("claude-{}-{}{tail}", parts[1], parts[0]).replace('.', "-");
        }
    }
    dashed
}

pub(super) fn is_concrete_model(model: &str) -> bool {
    if is_gemini3_flash_agent(model) {
        return false;
    }
    if let Some(rest) = model.strip_prefix("gemini-") {
        return rest.bytes().next().is_some_and(|b| b.is_ascii_digit());
    }
    ["claude-sonnet-", "claude-opus-", "claude-haiku-"]
        .into_iter()
        .any(|p| {
            model
                .strip_prefix(p)
                .is_some_and(|r| r.bytes().next().is_some_and(|b| b.is_ascii_digit()))
        })
        || model.starts_with("gpt-")
}

pub(super) fn remember_model(
    models: &mut HashMap<u64, Option<String>>,
    id: u64,
    model: Option<&str>,
) {
    match models.get(&id).cloned() {
        None => {
            models.insert(id, model.map(str::to_owned));
        }
        Some(prev) if prev.as_deref() != model => {
            let ok = matches!((prev.as_deref(), model), (Some(a), Some(b)) if antigravity_rate_model(a) == antigravity_rate_model(b));
            if !ok {
                models.insert(id, None);
            }
        }
        _ => {}
    }
}

pub(super) struct ParsedUsage {
    pub(super) model_id: u64,
    pub(super) tokens: Tokens,
    pub(super) keys: Vec<String>,
}

pub(super) struct ParsedMetadata {
    pub(super) model: String,
    pub(super) model_id: u64,
    pub(super) timestamp_ms: Option<i64>,
    pub(super) usages: Vec<ParsedUsage>,
}

fn parse_usage_fields(bytes: &[u8]) -> Result<ParsedUsage, ()> {
    let f = decode_fields(bytes, &[1, 2, 3, 4, 5, 7, 9, 10, 11, 12])?;
    let tokens = Tokens {
        input: num_at(&f, 2),
        output: num_at(&f, 3).max(num_at(&f, 9).saturating_add(num_at(&f, 10))),
        cache_read: num_at(&f, 5),
        cache_write: num_at(&f, 4),
    };
    let mut keys = Vec::new();
    for key in [11u32, 12, 7] {
        let id = text_at(&f, key)?;
        if !id.is_empty() {
            keys.push(format!("antigravity:{key}:{id}"));
        }
    }
    Ok(ParsedUsage {
        model_id: num_at(&f, 1),
        tokens,
        keys,
    })
}

pub(super) fn parse_metadata(bytes: &[u8], step: bool) -> Result<ParsedMetadata, ()> {
    let root = decode_fields(bytes, if step { &[1, 8, 9, 24, 28] } else { &[1] })?;
    let data_owned;
    let data = if step {
        &root
    } else {
        data_owned = decode_fields(bytes_at(&root, 1).ok_or(())?, &[3, 4, 9, 17, 19, 21])?;
        &data_owned
    };
    let model_owned;
    let model_fields = if step {
        model_owned = bytes_at(data, 24)
            .map(|b| decode_fields(b, &[1, 8, 12]))
            .transpose()?
            .unwrap_or_default();
        &model_owned
    } else {
        data
    };

    let mut usages = Vec::new();
    let mut primary_model_id = 0u64;
    if let Some(usage_bytes) = bytes_at(data, if step { 9 } else { 4 }) {
        let parsed = parse_usage_fields(usage_bytes)?;
        primary_model_id = parsed.model_id;
        usages.push(parsed);
    }
    for retry in data
        .get(&(if step { 28 } else { 17 }))
        .into_iter()
        .flatten()
    {
        let Field::Bytes(rb) = retry else {
            return Err(());
        };
        if let Some(ub) = bytes_at(&decode_fields(rb, &[2])?, 2) {
            usages.push(parse_usage_fields(ub)?);
        }
    }
    let names = [
        normalize_model_name(&text_at(model_fields, if step { 12 } else { 19 })?),
        normalize_model_name(&text_at(model_fields, if step { 8 } else { 21 })?),
    ];
    let model = names
        .iter()
        .find(|n| is_concrete_model(n))
        .or_else(|| {
            names
                .iter()
                .find(|n| !n.is_empty() && !n.starts_with("model_") && !n.starts_with("model-"))
        })
        .cloned()
        .unwrap_or_default();
    let mut model_id = num_at(model_fields, if step { 1 } else { 3 });
    if model_id == 0 {
        model_id = primary_model_id;
    }
    let ts = |b: Option<&[u8]>| {
        b.and_then(|s| decode_fields(s, &[1, 2]).ok())
            .and_then(|f| proto_timestamp(&f))
    };
    let timestamp_ms = if step {
        ts(bytes_at(data, 8)).or_else(|| ts(bytes_at(data, 1)))
    } else {
        bytes_at(data, 9)
            .and_then(|w| decode_fields(w, &[4]).ok())
            .and_then(|w| ts(bytes_at(&w, 4)))
    };
    Ok(ParsedMetadata {
        model,
        model_id,
        timestamp_ms,
        usages,
    })
}
