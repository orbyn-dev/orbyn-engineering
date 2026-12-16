pub(super) mod approvals;
pub(super) mod autopilot;
pub(super) mod background;
pub(super) mod review;
pub(super) mod tasks;

use orbyn_core::CoreError;
use orbyn_core::crew::Page;

use crate::http::QueryMap;

pub(super) fn number(query: &QueryMap, name: &str) -> Result<Option<u32>, CoreError> {
    query
        .0
        .get(name)
        .map(|text| {
            text.parse::<u32>()
                .map_err(|_| CoreError::Invalid(format!("{name} is a whole number")))
        })
        .transpose()
}

pub(super) fn page(query: &QueryMap) -> Result<Page, CoreError> {
    Page::new(number(query, "limit")?, number(query, "offset")?)
}

/// The person's UTC offset in minutes, as the daily digest takes it. Absent means UTC.
pub(super) fn offset_minutes(query: &QueryMap) -> Result<i32, CoreError> {
    query
        .0
        .get("utc_offset_minutes")
        .map(|text| {
            text.parse::<i32>()
                .map_err(|_| CoreError::Invalid("utc_offset_minutes is a whole number".into()))
        })
        .transpose()
        .map(|offset| offset.unwrap_or(0))
}

pub(super) fn required(query: &QueryMap, name: &str) -> Result<String, CoreError> {
    query
        .0
        .get(name)
        .cloned()
        .ok_or_else(|| CoreError::Invalid(format!("{name} is required")))
}
