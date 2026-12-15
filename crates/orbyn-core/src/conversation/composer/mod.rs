//! What a message needs before it can be sent: attachments and their limits,
//! mention lookups and the slash command list. Attachments live in app data,
//! never in a target.

use crate::error::{CoreError, Result};

mod attachments;
mod commands;
mod mentions;

#[cfg(test)]
mod tests;

pub const MAX_PROMPT_CHARS: usize = 120_000;
pub const MAX_ATTACHMENTS: usize = 100;
pub const MAX_IMAGE_BYTES: u64 = 10 * 1024 * 1024;
pub const MAX_IMAGES_TOTAL: u64 = 80 * 1024 * 1024;
pub const MAX_FILE_BYTES: u64 = 50 * 1024 * 1024;
pub const MAX_SOURCE_APP_NAME_CHARS: usize = 255;
pub const MAX_SOURCE_WINDOW_TITLE_CHARS: usize = 1_000;
pub const MAX_SOURCE_APP_ID_CHARS: usize = 255;
pub const MAX_SOURCE_ACCESSIBLE_TEXT_CHARS: usize = 32_000;
pub const MAX_SOURCE_CAPTURED_AT_CHARS: usize = 64;

pub fn check_prompt(prompt: &str) -> Result<()> {
    if prompt.trim().is_empty() {
        return Err(CoreError::Invalid("Enter a prompt to start a run.".into()));
    }
    if prompt.chars().count() > MAX_PROMPT_CHARS {
        return Err(CoreError::Invalid(format!(
            "Messages can be up to {MAX_PROMPT_CHARS} characters."
        )));
    }
    Ok(())
}

/// The file name alone, so a name cannot steer where the upload lands.
pub(crate) fn safe_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = base
        .chars()
        .map(|c| if c.is_control() { '_' } else { c })
        .collect();
    let trimmed = cleaned.trim().trim_start_matches('.');
    if trimmed.is_empty() {
        "attachment".to_owned()
    } else {
        trimmed.chars().take(200).collect()
    }
}
