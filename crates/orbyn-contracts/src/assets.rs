//! Asset URLs (parity R2): the existing route an attachment or render owner already
//! serves. There is no asset store and no second URL identity; the owner named here
//! keeps its own auth, deletion and cross-thread rules (docs/architecture.md, "Assets").

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire! {
/// Which existing owner an asset URL names.
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum AssetResource {
    /// An attachment the composer uploaded. Its bytes are served at
    /// `/api/attachments/{id}/content`.
    Attachment { id: String },
    /// A published render. Its thread is part of the route because renders live in
    /// that thread's own folder; another thread's render id is not found.
    Render { thread_id: String, id: String },
}
}

wire! {
/// `POST /api/assets/url`: a service-relative route, never an absolute or
/// caller-supplied URL.
pub struct AssetUrl {
    pub url: String,
}
}
