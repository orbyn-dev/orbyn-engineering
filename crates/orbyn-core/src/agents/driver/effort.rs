//! The shared `effort` model option, used by several driver catalogs.

use orbyn_contracts::{ModelOption, ModelOptionValue};

/// An `effort` option from the levels a model reports, in its order.
pub(crate) fn effort_option<'a>(
    levels: impl IntoIterator<Item = &'a str>,
    default: Option<&str>,
) -> ModelOption {
    ModelOption {
        id: crate::agents::selection::EFFORT.into(),
        label: "Effort".into(),
        values: levels
            .into_iter()
            .map(|id| ModelOptionValue {
                id: id.to_owned(),
                label: effort_label(id),
                default: Some(id) == default,
                description: None,
            })
            .collect(),
    }
}

fn effort_label(id: &str) -> String {
    match id {
        "xhigh" => "Extra high".to_owned(),
        other => {
            let mut chars = other.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(chars).collect()
            })
        }
    }
}
