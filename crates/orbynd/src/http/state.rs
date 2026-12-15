//! Shared state for every handler.

use std::path::PathBuf;
use std::sync::Arc;

use orbyn_core::Core;
use orbyn_core::agents::driver::claude::account::auth::ClaudeAuthManager;

use crate::http::access::Access;

/// The actor recorded for anything arriving over the local API.
pub const LOCAL_USER: &str = "user";

#[derive(Clone)]
pub struct AppState {
    pub images: Arc<orbyn_core::browser::remote_images::ImageProxy>,
    pub core: Arc<Core>,
    pub claude_auth: Arc<ClaudeAuthManager>,
    pub access: Arc<Access>,
    pub remote: bool,
    pub ui_dir: Option<PathBuf>,
}

impl AppState {
    pub fn new(
        core: Arc<Core>,
        access: Arc<Access>,
        remote: bool,
        ui_dir: Option<PathBuf>,
    ) -> Self {
        Self {
            images: Arc::default(),
            core,
            claude_auth: Arc::default(),
            access,
            remote,
            ui_dir,
        }
    }
}
