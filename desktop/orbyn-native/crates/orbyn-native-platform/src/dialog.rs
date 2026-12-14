//! Native OS file and folder picker abstractions.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// File type filter for native open/save dialogs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileFilter {
    pub name: String,
    pub extensions: Vec<String>,
}

/// Options for opening one or more files / folders via a native OS dialog.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenFileOptions {
    pub title: Option<String>,
    pub starting_directory: Option<PathBuf>,
    pub allow_multiple: bool,
    pub can_choose_directories: bool,
    pub filters: Vec<FileFilter>,
}

/// Options for saving a file via a native OS dialog.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveFileOptions {
    pub title: Option<String>,
    pub starting_directory: Option<PathBuf>,
    pub default_name: Option<String>,
    pub filters: Vec<FileFilter>,
}

/// Trait abstracting native OS file/folder pickers.
pub trait FileDialogBridge: Send + Sync {
    /// Prompts the user to pick one or more files/folders.
    fn open_files(&self, options: &OpenFileOptions) -> Result<Vec<PathBuf>, String>;
    /// Prompts the user to choose a save destination path.
    fn save_file(&self, options: &SaveFileOptions) -> Result<Option<PathBuf>, String>;
}

/// No-op file dialog bridge returning empty selections without spawning UI.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopFileDialogBridge;

impl FileDialogBridge for NoopFileDialogBridge {
    fn open_files(&self, _options: &OpenFileOptions) -> Result<Vec<PathBuf>, String> {
        Ok(Vec::new())
    }

    fn save_file(&self, _options: &SaveFileOptions) -> Result<Option<PathBuf>, String> {
        Ok(None)
    }
}
