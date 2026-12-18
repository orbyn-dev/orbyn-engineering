use serde_json::Value;

use super::{
    CanonicalTokens, ParsedUsage, Provider, anthropic_tokens, codex_tokens, deepseek_tokens,
    generic_tokens, merge_anthropic, openai_tokens, parsed,
};

/// Stream usage assembly. Each frame is observed once; the latest cumulative usage wins, so
/// a repeated final frame or a repeated `message_delta` never increases totals. Usage from
/// an interrupted stream is preserved when the provider supplied it before the stream ended.
pub struct UsageStream {
    provider: Provider,
    start: Option<CanonicalTokens>,
    usage: Option<CanonicalTokens>,
    raw: Option<Value>,
    first_usage: Option<Value>,
}

impl UsageStream {
    pub fn new(provider: Provider) -> Self {
        Self {
            provider,
            start: None,
            usage: None,
            raw: None,
            first_usage: None,
        }
    }

    /// Observes one decoded frame. Returns true when it carried usage.
    pub fn observe(&mut self, frame: &Value) -> bool {
        let kind = frame.get("type").and_then(Value::as_str);
        match self.provider {
            Provider::Anthropic => self.observe_anthropic(kind, frame),
            _ => self.observe_openai(kind, frame),
        }
    }

    fn observe_anthropic(&mut self, kind: Option<&str>, frame: &Value) -> bool {
        let usage = match kind {
            Some("message_start") => frame.pointer("/message/usage"),
            Some("message_delta") | Some("message") => frame.get("usage"),
            Some("error") => frame.get("usage"),
            _ => None,
        };
        let Some(usage) = usage.filter(|value| value.is_object()) else {
            return false;
        };
        let Some(tokens) = anthropic_tokens(usage) else {
            return false;
        };
        if self.first_usage.is_none() {
            self.first_usage = Some(usage.clone());
        }
        match kind {
            Some("message_start") => {
                self.start = Some(tokens);
                if self.usage.is_none() {
                    self.usage = Some(tokens);
                }
            }
            _ => {
                let base = self.start.unwrap_or_default();
                self.usage = Some(merge_anthropic(base, tokens));
            }
        }
        let mut combined = match self.raw.take() {
            Some(Value::Object(map)) => map,
            _ => serde_json::Map::new(),
        };
        let label = match kind {
            Some("message_start") => "message_start",
            Some("error") => "error",
            _ => "message_delta",
        };
        combined.insert(label.to_owned(), usage.clone());
        self.raw = Some(Value::Object(combined));
        true
    }

    fn observe_openai(&mut self, kind: Option<&str>, frame: &Value) -> bool {
        let usage = frame
            .get("usage")
            .filter(|value| value.is_object())
            .or_else(|| {
                frame
                    .pointer("/response/usage")
                    .filter(|value| value.is_object())
            });
        let _ = kind;
        let Some(usage) = usage else {
            return false;
        };
        let tokens = match self.provider {
            Provider::DeepSeek => deepseek_tokens(usage),
            Provider::Codex => codex_tokens(usage)
                .map(|(tokens, _)| tokens)
                .or_else(|| openai_tokens(usage)),
            Provider::Acp
            | Provider::Pi
            | Provider::Muse
            | Provider::Cursor
            | Provider::Generic => {
                let input_is_inclusive = matches!(
                    self.provider,
                    Provider::Acp | Provider::Cursor | Provider::Muse
                );
                generic_tokens(usage, input_is_inclusive).or_else(|| openai_tokens(usage))
            }
            _ => openai_tokens(usage),
        };
        let Some(tokens) = tokens else {
            return false;
        };
        self.usage = Some(tokens);
        if self.first_usage.is_none() {
            self.first_usage = Some(usage.clone());
        }
        self.raw = Some(usage.clone());
        true
    }

    /// The stream's single usage event. `None` when the provider supplied no usage at all.
    pub fn finish(self) -> Option<ParsedUsage> {
        let tokens = self.usage?;
        let raw = self.raw.clone().unwrap_or(Value::Null);
        let evidence = self.first_usage.unwrap_or(raw);
        let provider = self.provider;
        let mut usage = parsed(provider, &evidence, tokens, "increment", "billable");
        usage.raw_usage = self.raw.map(|value| value.to_string());
        Some(usage)
    }
}
