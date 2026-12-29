use serde_json::{Value, json};

/// Only the canonical levels shared by DeepSeek Chat and Messages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DeepSeekThinking {
    #[default]
    ProviderDefault,
    Off,
    On,
    Low,
    High,
    Max,
}

impl DeepSeekThinking {
    pub fn from_effort(raw: Option<&str>) -> Result<Self, &'static str> {
        match raw.unwrap_or_default().trim().to_ascii_lowercase().as_str() {
            "" | "auto" | "default" => Ok(Self::ProviderDefault),
            "medium" => Err(
                "DeepSeek does not offer Medium. Select Default, Off, On, Low, High or Max in the effort menu.",
            ),
            "off" => Ok(Self::Off),
            "on" => Ok(Self::On),
            "low" => Ok(Self::Low),
            "high" => Ok(Self::High),
            "max" => Ok(Self::Max),
            _ => Err("Unsupported DeepSeek thinking effort. Choose a supported level."),
        }
    }

    pub(super) fn active(self, inherited: bool) -> bool {
        match self {
            Self::ProviderDefault => inherited,
            Self::Off => false,
            _ => true,
        }
    }

    pub(super) fn apply(self, payload: &mut Value, route: super::DeepSeekRouteKind) {
        let effort = match self {
            Self::ProviderDefault => return,
            Self::Off => {
                payload["thinking"] = json!({"type":"disabled"});
                payload
                    .as_object_mut()
                    .expect("request object")
                    .remove("reasoning_effort");
                return;
            }
            Self::On => None,
            Self::Low => Some("low"),
            Self::High => Some("high"),
            Self::Max => Some("max"),
        };
        payload["thinking"] = json!({"type":"enabled"});
        if let Some(level) = effort {
            match route {
                super::DeepSeekRouteKind::ChatCompletions => {
                    payload["reasoning_effort"] = json!(level)
                }
                super::DeepSeekRouteKind::AnthropicMessages => {
                    payload["output_config"] = json!({"effort":level})
                }
            }
        }
    }
}

#[test]
fn saved_medium_requires_reselection_and_defaults_omit_overrides() {
    assert!(
        DeepSeekThinking::from_effort(Some("medium"))
            .unwrap_err()
            .contains("Select Default")
    );
    for raw in [None, Some("default"), Some("auto"), Some("")] {
        assert_eq!(
            DeepSeekThinking::from_effort(raw),
            Ok(DeepSeekThinking::ProviderDefault)
        );
    }
}
