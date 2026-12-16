use serde_json::Value;

/// The latest reset among windows at their limit.
/// Only the subscription windows and the plan leave the driver. The reply also
/// carries an account ID, upsell copy and reset-credit offers, which are dropped.
pub(super) fn limit_fields(report: Value) -> Value {
    const KEPT: [&str; 3] = ["rateLimits", "rateLimitsByLimitId", "planType"];
    match report {
        Value::Object(fields) => Value::Object(
            fields
                .into_iter()
                .filter(|(key, _)| KEPT.contains(&key.as_str()))
                .collect(),
        ),
        _ => Value::Null,
    }
}

pub(super) fn spent_window_reset(params: &Value) -> Option<i64> {
    let bucket = params
        .pointer("/rateLimitsByLimitId/codex")
        .filter(|value| !value.is_null())
        .or_else(|| params.get("rateLimits"))?;
    ["primary", "secondary"]
        .iter()
        .filter_map(|name| bucket.get(*name))
        .filter(|window| {
            window
                .get("usedPercent")
                .and_then(Value::as_f64)
                .unwrap_or(0.0)
                >= 100.0
        })
        .filter_map(|window| window.get("resetsAt").and_then(Value::as_i64))
        .max()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn spent_window_reset_prefers_codex_bucket_over_rate_limits_fallback() {
        let with_model_bucket = json!({
            "rateLimits": { "primary": { "usedPercent": 100, "resetsAt": 999 } },
            "rateLimitsByLimitId": {
                "codex": { "primary": { "usedPercent": 20, "resetsAt": 111 } }
            }
        });
        assert_eq!(spent_window_reset(&with_model_bucket), None);

        let codex_spent = json!({
            "rateLimits": { "primary": { "usedPercent": 100, "resetsAt": 999 } },
            "rateLimitsByLimitId": {
                "codex": { "secondary": { "usedPercent": 100, "resetsAt": 450 } }
            }
        });
        assert_eq!(spent_window_reset(&codex_spent), Some(450));

        let fallback_only = json!({
            "rateLimits": { "primary": { "usedPercent": 100, "resetsAt": 500 } }
        });
        assert_eq!(spent_window_reset(&fallback_only), Some(500));
    }
}
