use std::path::PathBuf;

use orbyn_contracts::{Attachment, AttachmentSource};

use super::{
    MAX_ATTACHMENTS, MAX_FILE_BYTES, MAX_IMAGE_BYTES, MAX_IMAGES_TOTAL,
    MAX_SOURCE_ACCESSIBLE_TEXT_CHARS, MAX_SOURCE_APP_ID_CHARS, MAX_SOURCE_APP_NAME_CHARS,
    MAX_SOURCE_CAPTURED_AT_CHARS, MAX_SOURCE_WINDOW_TITLE_CHARS, safe_name,
};
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::util::{new_id, now};

fn is_image(mime: &str) -> bool {
    mime.starts_with("image/")
}

fn unsupported_source_type() -> CoreError {
    CoreError::Refused {
        status: 422,
        code: "unsupported_type",
        message: "Only an image can carry a Snap Shot source.".into(),
        detail: serde_json::Value::Null,
    }
}

/// Checks an attachment source against its limits, counted in characters.
fn check_source(source: &AttachmentSource) -> Result<()> {
    let AttachmentSource::SnapShot {
        captured_at,
        app_name,
        window_title,
        app_id,
        accessible_text,
    } = source;
    if app_name.is_empty() {
        return Err(CoreError::Invalid(
            "Give the Snap Shot its app's name.".into(),
        ));
    }
    if captured_at.is_empty() {
        return Err(CoreError::Invalid(
            "The Snap Shot's captured time is missing.".into(),
        ));
    }
    let fields: [(&'static str, &str, usize); 5] = [
        ("app_name", app_name.as_str(), MAX_SOURCE_APP_NAME_CHARS),
        (
            "window_title",
            window_title.as_str(),
            MAX_SOURCE_WINDOW_TITLE_CHARS,
        ),
        (
            "app_id",
            app_id.as_deref().unwrap_or_default(),
            MAX_SOURCE_APP_ID_CHARS,
        ),
        (
            "accessible_text",
            accessible_text.as_deref().unwrap_or_default(),
            MAX_SOURCE_ACCESSIBLE_TEXT_CHARS,
        ),
        (
            "captured_at",
            captured_at.as_str(),
            MAX_SOURCE_CAPTURED_AT_CHARS,
        ),
    ];
    for (field, text, limit) in fields {
        if text.chars().count() > limit {
            return Err(CoreError::SourceTooLarge { field, limit });
        }
    }
    Ok(())
}

pub(super) fn check_limits(existing: &[Attachment], mime: &str, size: u64) -> Result<()> {
    if existing.len() >= MAX_ATTACHMENTS {
        return Err(CoreError::Invalid(
            "A thread can hold 100 attachments.".into(),
        ));
    }
    if is_image(mime) {
        if size > MAX_IMAGE_BYTES {
            return Err(CoreError::Invalid("Images can be up to 10 MiB.".into()));
        }
        let total: u64 = existing
            .iter()
            .filter(|attachment| is_image(&attachment.mime))
            .map(|attachment| attachment.size)
            .sum();
        if total + size > MAX_IMAGES_TOTAL {
            return Err(CoreError::Invalid("Images can total up to 80 MiB.".into()));
        }
    } else if size > MAX_FILE_BYTES {
        return Err(CoreError::Invalid("Files can be up to 50 MiB.".into()));
    }
    Ok(())
}

impl Core {
    fn attachments_dir(&self) -> PathBuf {
        self.config.data_dir.join("attachments")
    }

    /// Stores an upload. The record exists only once the bytes are in place, so a
    /// message can never reference a half-written file.
    pub fn add_attachment(
        &self,
        thread_id: &str,
        name: &str,
        mime: &str,
        bytes: &[u8],
    ) -> Result<Attachment> {
        self.store.thread(thread_id)?;
        let existing: Vec<Attachment> = self
            .store
            .list_attachments(thread_id)?
            .into_iter()
            .map(|(attachment, _)| attachment)
            .collect();
        check_limits(&existing, mime, bytes.len() as u64)?;
        let id = new_id();
        let name = safe_name(name);
        let dir = self.attachments_dir();
        std::fs::create_dir_all(&dir)?;
        let path = dir.join(format!("{id}-{name}"));
        let partial = dir.join(format!("{id}.partial"));
        std::fs::write(&partial, bytes)?;
        std::fs::rename(&partial, &path)?;
        let attachment = Attachment {
            id,
            thread_id: thread_id.to_owned(),
            name,
            mime: mime.to_owned(),
            size: bytes.len() as u64,
            created_at: now(),
            source: None,
        };
        if let Err(error) = self
            .store
            .add_attachment(&attachment, &path.to_string_lossy())
        {
            let _ = std::fs::remove_file(&path);
            return Err(error);
        }
        Ok(attachment)
    }

    pub fn remove_attachment(&self, id: &str) -> Result<()> {
        let path = self.store.remove_attachment(id)?;
        let _ = std::fs::remove_file(path);
        Ok(())
    }

    /// The route that serves an attachment's bytes, for `POST /api/assets/url`. The store's
    /// own record and stored file are the existence rule, so a removed, unknown or missing
    /// id is not found; the route is the content route the owner already serves and keeps
    /// its rule, including that an attachment answers by id with no project in the path.
    pub fn attachment_url(&self, id: &str) -> Result<String> {
        let (_, path) = self.store.attachment(id)?;
        if !std::fs::metadata(&path).is_ok_and(|meta| meta.is_file()) {
            return Err(CoreError::NotFound("attachment".into()));
        }
        Ok(format!("/api/attachments/{id}/content"))
    }

    /// Keeps what the page knows about an image's origin, before it is sent. An attachment a
    /// queued message or a run already names is no longer a draft, so it answers like an
    /// unknown one.
    pub fn set_attachment_source(
        &self,
        attachment_id: &str,
        source: AttachmentSource,
    ) -> Result<Attachment> {
        let (attachment, _) = self.store.attachment(attachment_id)?;
        if self
            .store
            .attachment_is_sent(attachment_id, &attachment.thread_id)?
        {
            return Err(CoreError::NotFound("attachment".into()));
        }
        if !is_image(&attachment.mime) {
            return Err(unsupported_source_type());
        }
        check_source(&source)?;
        self.store.set_attachment_source(attachment_id, &source)?;
        Ok(self.store.attachment(attachment_id)?.0)
    }
}
