//! Resolve Messages mode and effort separately. A gateway alias never proves
//! it implements the same request contract as the upstream model.
use orbyn_harness::{AnthropicRequestOptions, HarnessModelDetails};

use super::connections::ManagedProviderProfile;

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct MessagesThinking {
    adaptive: bool,
    manual: bool,
    disabled: bool,
    native_effort: bool,
    direct_levels: Option<&'static [&'static str]>,
}

type Facts<'a> = [Option<&'a HarnessModelDetails>; 2];

impl MessagesThinking {
    pub fn for_model(profile: &ManagedProviderProfile, id: &str) -> Self {
        let settings = profile.model_settings.get(id);
        Self::resolve(
            &profile.normalized_route,
            id,
            [
                settings.and_then(|s| s.overrides.as_ref()),
                settings.and_then(|s| s.detected.as_ref()),
            ],
        )
    }

    fn resolve(route: &str, id: &str, facts: Facts<'_>) -> Self {
        let direct = reqwest::Url::parse(route).is_ok_and(|u| {
            u.scheme() == "https"
                && u.host_str() == Some("api.anthropic.com")
                && u.port().is_none()
                && u.username().is_empty()
                && u.password().is_none()
        });
        let direct_levels: Option<&'static [&'static str]> = match (direct, id) {
            (true, "claude-opus-4-6" | "claude-sonnet-4-6") => {
                Some(&["low", "medium", "high", "max"])
            }
            (true, "claude-opus-4-7" | "claude-opus-4-8") => {
                Some(&["low", "medium", "high", "xhigh", "max"])
            }
            _ => None,
        };
        let details = || facts.into_iter().flatten();
        let adaptive = details()
            .find_map(|d| d.supports_adaptive_thinking)
            .unwrap_or(direct_levels.is_some());
        let manual = details().find_map(|d| d.supports_manual_thinking) == Some(true);
        let disabled = details()
            .find_map(|d| d.supports_disabled_thinking)
            .unwrap_or(direct_levels.is_some());
        let native_effort =
            direct || adaptive || details().any(|d| d.supports_manual_thinking == Some(false));
        Self {
            adaptive,
            manual,
            disabled,
            native_effort,
            direct_levels,
        }
    }

    pub fn levels(self, facts: Facts<'_>) -> Vec<String> {
        let mut values = Vec::new();
        if self.disabled {
            values.push("off".into());
        }
        if self.adaptive || self.manual {
            values.push("on".into());
        }
        let details = || facts.into_iter().flatten();
        for level in ["low", "medium", "high", "xhigh", "max"] {
            if level == "xhigh" && !self.adaptive && self.direct_levels.is_none() {
                continue;
            }
            if self
                .direct_levels
                .is_some_and(|levels| !levels.contains(&level))
            {
                continue;
            }
            if self.direct_levels.is_none() && !details().any(|d| d.effort_levels.is_some()) {
                continue;
            }
            if details().all(|d| {
                d.effort_levels
                    .as_ref()
                    .is_none_or(|levels| levels.iter().any(|s| s == level))
            }) {
                values.push(level.into());
            }
        }
        values
    }

    pub fn configure(self, effort: Option<&str>, opts: &mut AnthropicRequestOptions) {
        let Some(level) = effort else { return };
        if level == "off" && self.disabled {
            opts.adaptive_thinking = Some(false);
        } else if level == "on" && !self.adaptive && self.manual {
            opts.thinking_budget_tokens = Some(1024);
        } else if self.native_effort {
            opts.thinking_budget_tokens = None;
            if self.adaptive {
                opts.adaptive_thinking = Some(true);
            }
            if level != "on" {
                opts.output_effort = Some(level.into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_manual_mode_is_independent_of_output_effort() {
        let d = HarnessModelDetails {
            supports_manual_thinking: Some(true),
            supports_adaptive_thinking: Some(false),
            effort_levels: Some(vec![]),
            ..Default::default()
        };
        let facts = [None, Some(&d)];
        let model = MessagesThinking::resolve("https://api.anthropic.com", "legacy", facts);
        assert_eq!(model.levels(facts), ["on"]);
        let mut opts = AnthropicRequestOptions::default();
        model.configure(Some("on"), &mut opts);
        assert_eq!(opts.thinking_budget_tokens, Some(1024));
        assert_eq!(opts.adaptive_thinking, None);
        assert_eq!(opts.output_effort, None);
    }

    #[test]
    fn exact_origin_and_model_only() {
        let direct = "https://api.anthropic.com/v1/messages";
        let opus = "claude-opus-4-7";
        let facts = [None, None];
        for route in [
            "http://api.anthropic.com",
            "https://api.anthropic.com:1234",
            "https://api.anthropic.com.example",
        ] {
            assert!(
                MessagesThinking::resolve(route, opus, facts)
                    .levels(facts)
                    .is_empty()
            );
        }
        assert!(
            MessagesThinking::resolve(direct, "claude-opus-4-7-custom", facts)
                .levels(facts)
                .is_empty()
        );
        let model = MessagesThinking::resolve(direct, opus, facts);
        assert_eq!(
            model.levels(facts),
            ["off", "on", "low", "medium", "high", "xhigh", "max"]
        );
        assert_eq!(
            MessagesThinking::resolve(direct, "claude-sonnet-4-6", facts).levels(facts),
            ["off", "on", "low", "medium", "high", "max"]
        );
        let mut opts = AnthropicRequestOptions {
            thinking_budget_tokens: Some(16384),
            ..Default::default()
        };
        model.configure(Some("xhigh"), &mut opts);
        assert_eq!(opts.thinking_budget_tokens, None);
        assert_eq!(opts.adaptive_thinking, Some(true));
        assert_eq!(opts.output_effort.as_deref(), Some("xhigh"));
    }

    #[test]
    fn reported_modes_and_levels_narrow_fallback_and_preserve_legacy_gateways() {
        let d = HarnessModelDetails {
            supports_adaptive_thinking: Some(false),
            supports_disabled_thinking: Some(false),
            effort_levels: Some(vec!["medium".into()]),
            ..Default::default()
        };
        let facts = [None, Some(&d)];
        for (route, native) in [
            ("https://api.anthropic.com", true),
            ("https://proxy.example", false),
        ] {
            let m = MessagesThinking::resolve(route, "claude-opus-4-7", facts);
            assert_eq!(m.levels(facts), ["medium"]);
            let mut opts = AnthropicRequestOptions {
                thinking_budget_tokens: Some(4096),
                ..Default::default()
            };
            m.configure(Some("medium"), &mut opts);
            assert_eq!(opts.adaptive_thinking, None);
            assert_eq!(opts.output_effort.is_some(), native);
            assert_eq!(opts.thinking_budget_tokens.is_some(), !native);
        }
    }
}
