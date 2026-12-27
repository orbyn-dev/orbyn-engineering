//! Recheck the actual protocol payload on every call, including tool continuations.
use orbyn_harness::TurnImage;
use serde_json::Value;

use super::connections::ManagedProviderProfile;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct RequestBudget {
    pub(super) messages: super::messages_thinking::MessagesThinking,
    context: Option<u64>,
    input: Option<u64>,
    output: Option<u64>,
    explicit: bool,
}

impl RequestBudget {
    pub fn for_model(profile: &ManagedProviderProfile, id: &str, context: Option<u64>) -> Self {
        let messages = super::messages_thinking::MessagesThinking::for_model(profile, id);
        let Some(settings) = profile.model_settings.get(id) else {
            return Self {
                messages,
                context,
                ..Default::default()
            };
        };
        let facts = [settings.detected.as_ref(), settings.overrides.as_ref()];
        Self {
            messages,
            context,
            input: facts
                .into_iter()
                .flatten()
                .filter_map(|f| f.max_input_tokens)
                .min(),
            explicit: settings
                .overrides
                .as_ref()
                .and_then(|d| d.max_output_tokens)
                .is_some(),
            output: facts
                .into_iter()
                .flatten()
                .filter_map(|f| f.max_output_tokens)
                .min(),
        }
    }

    pub fn apply(self, body: &mut Value, key: &str, images: &[TurnImage]) -> Result<(), String> {
        if self.context.is_none() && self.input.is_none() && self.output.is_none() {
            return Ok(());
        }
        let existing = body[key].as_u64();
        let cap = existing.into_iter().chain(self.output).min();
        // Use the Messages default reserve when no response limit was supplied.
        let mut reserve = cap.unwrap_or(4096);
        let thinking = body
            .pointer("/thinking/budget_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        if reserve <= thinking {
            return Err("The response limit cannot fit the selected thinking effort. Lower effort or increase the response limit.".into());
        }
        if cap.is_some() || self.context.is_some() {
            body[key] = Value::from(reserve);
        }
        if self.context.is_none() && self.input.is_none() {
            return Ok(());
        }
        let estimate = estimate_input(body, images)?;
        if !self.explicit
            && let Some(limit) = self.context
        {
            // A provider maximum is a ceiling, not a request for that many tokens.
            let available = limit.saturating_sub(estimate);
            if available > thinking && available < reserve {
                reserve = available;
                body[key] = Value::from(reserve);
            }
        }
        if self.input.is_some_and(|limit| estimate > limit)
            || self
                .context
                .is_some_and(|limit| estimate.saturating_add(reserve) > limit)
        {
            return Err(format!(
                "Estimated input ({estimate} tokens) exceeds this model’s available space. Shorten the request, lower the response limit or choose a larger model."
            ));
        }
        Ok(())
    }
}

// Count one token per serialized UTF-8 byte as a conservative text estimate,
// including instructions, tool schemas, tool outputs and protocol metadata.
// Image encodings are transport bytes. Reserve vision tokens separately.
fn estimate_input(body: &Value, images: &[TurnImage]) -> Result<u64, String> {
    let mut bytes = serde_json::to_vec(body)
        .map_err(|_| "Cannot estimate model input.")?
        .len() as u64;
    for image in images {
        let encoded = (image.byte_len() as u64).div_ceil(3) * 4;
        // Estimate two tokens per started 32px square plus framing. Count
        // partial rows and columns, even for narrow or highly compressed images.
        let vision = image.dimensions().map_or(16_384, |(width, height)| {
            let patches = u64::from(width.div_ceil(32)) * u64::from(height.div_ceil(32));
            256 + 2 * patches
        });
        bytes = bytes.saturating_sub(encoded).saturating_add(vision);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn automatic_ceiling_leaves_space_for_input_and_accounts_for_images() {
        let budget = RequestBudget {
            context: Some(6144),
            output: Some(65536),
            ..Default::default()
        };
        let mut body = json!({"messages":[{"content":"hi"}]});
        budget.apply(&mut body, "max_tokens", &[]).unwrap();
        assert!((1..6144).contains(&body["max_tokens"].as_u64().unwrap()));
        let image = TurnImage::from_bytes(b"GIF89a".to_vec()).unwrap();
        assert!(budget.apply(&mut body, "max_tokens", &[image]).is_err());
    }

    #[test]
    fn decoded_footprint_controls_vision_reserve_even_for_compressed_pngs() {
        use base64::Engine;
        for side in [4, 2048] {
            let mut png = std::io::Cursor::new(Vec::new());
            image::DynamicImage::new_luma8(side, side)
                .write_to(&mut png, image::ImageFormat::Png)
                .unwrap();
            let bytes = png.into_inner();
            let data = base64::engine::general_purpose::STANDARD.encode(&bytes);
            let image = TurnImage::from_decoded_bytes(bytes, side, side).unwrap();
            let mut body = json!({"messages":[{"content":[{"type":"image_url","image_url":{"url":format!("data:image/png;base64,{data}")}}]}]});
            let budget = RequestBudget {
                context: Some(8192),
                output: Some(65536),
                ..Default::default()
            };
            let result = budget.apply(
                &mut body,
                "max_completion_tokens",
                std::slice::from_ref(&image),
            );
            if side == 4 {
                result.unwrap();
                let reserve = body["max_completion_tokens"].as_u64().unwrap();
                assert!(reserve > 4096);
                assert!(reserve + estimate_input(&body, &[image]).unwrap() <= 8192);
            } else {
                assert!(result.unwrap_err().contains("Estimated input"));
            }
        }
    }

    #[test]
    fn exact_fit_then_overflow_after_continuation() {
        let mut body = json!({"tools":[{"name":"test"}],"messages":[{"role":"user","content":"hello"}],"max_tokens":64});
        let input = estimate_input(&body, &[]).unwrap();
        let budget = RequestBudget {
            context: Some(input + 64),
            input: Some(input),
            output: Some(64),
            explicit: true,
            ..Default::default()
        };
        budget.apply(&mut body, "max_tokens", &[]).unwrap();
        assert!(
            RequestBudget {
                context: Some(input + 63),
                ..budget
            }
            .apply(&mut body, "max_tokens", &[])
            .is_err()
        );
        assert!(
            RequestBudget {
                input: Some(input - 1),
                ..budget
            }
            .apply(&mut body, "max_tokens", &[])
            .is_err()
        );
        body["messages"]
            .as_array_mut()
            .unwrap()
            .push(json!({"role":"tool","content":"new result"}));
        assert!(budget.apply(&mut body, "max_tokens", &[]).is_err());
    }

    #[test]
    fn caps_response_without_double_reserving_thinking_or_raising_limits() {
        let mut body = json!({"max_tokens":8192,"thinking":{"budget_tokens":1024}});
        let budget = RequestBudget {
            output: Some(2048),
            explicit: true,
            context: Some(2200),
            input: None,
            ..Default::default()
        };
        budget.apply(&mut body, "max_tokens", &[]).unwrap();
        assert_eq!(body["max_tokens"], 2048);
        assert!(
            RequestBudget {
                output: Some(1024),
                ..budget
            }
            .apply(&mut body, "max_tokens", &[])
            .is_err()
        );
        for key in ["max_output_tokens", "max_completion_tokens", "max_tokens"] {
            let mut payload = json!({});
            RequestBudget::default()
                .apply(&mut payload, key, &[])
                .unwrap();
            assert_eq!(payload, json!({}));
            budget.apply(&mut payload, key, &[]).unwrap();
            assert_eq!(payload[key], 2048);
        }
    }
}
