use std::path::Path;

use orbyn_contracts::{Mentions, ThreadMention};

use crate::app::Core;
use crate::error::Result;
use crate::source_control::git::git;

const MAX_FILE_RESULTS: usize = 50;
const MAX_THREAD_RESULTS: usize = 20;
const MAX_WALKED_FILES: usize = 50_000;

impl Core {
    pub async fn mentions(&self, thread_id: &str, query: &str) -> Result<Mentions> {
        let thread = self.store.thread(thread_id)?;
        let needle = query.to_lowercase();
        let driver = self.engines.driver(&thread.engine)?;
        let route = self.skills.route(
            &driver.descriptor().capabilities.skill_delivery,
            thread.skill_profile.as_deref(),
        );
        // A library still being set up has no skills, but files still resolve.
        let mut skills: Vec<String> = route
            .map(|route| route.selection)
            .unwrap_or_default()
            .into_iter()
            .filter(|name| name.to_lowercase().contains(&needle))
            .collect();
        let trusted = self
            .store
            .project(&thread.project_id)
            .is_ok_and(|project| project.trusted);
        for (name, _) in self.engine_skills(&driver.family(), Path::new(&thread.cwd), trusted) {
            if name.to_lowercase().contains(&needle) && !skills.contains(&name) {
                skills.push(name);
            }
        }
        let threads = self
            .store
            .list_threads(Some(&thread.project_id), false)?
            .into_iter()
            .filter(|other| other.id != thread.id)
            .filter(|other| other.title.to_lowercase().contains(&needle))
            .take(MAX_THREAD_RESULTS)
            .map(|other| ThreadMention {
                id: other.id,
                title: other.title,
            })
            .collect();
        Ok(Mentions {
            skills,
            files: matching_files(Path::new(&thread.cwd), &needle).await,
            threads,
        })
    }
}

/// Lower is better: a name match beats a path match, a prefix beats a substring,
/// and a shorter path breaks the tie.
fn match_rank(path: &str, needle: &str) -> Option<(u8, usize)> {
    let lower = path.to_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    let tier = if needle.is_empty() {
        3
    } else if name == needle {
        0
    } else if name.starts_with(needle) {
        1
    } else if name.contains(needle) {
        2
    } else if lower.contains(needle) {
        3
    } else {
        return None;
    };
    Some((tier, path.len()))
}

pub(super) fn rank_files(paths: impl Iterator<Item = String>, needle: &str) -> Vec<String> {
    let mut ranked: Vec<((u8, usize), String)> = paths
        .filter_map(|path| Some((match_rank(&path, needle)?, path)))
        .collect();
    ranked.sort();
    ranked
        .into_iter()
        .take(MAX_FILE_RESULTS)
        .map(|(_, path)| path)
        .collect()
}

/// A bounded walk for a folder Git does not track.
fn walk_files(root: &Path) -> Vec<String> {
    const SKIPPED: &[&str] = &[".git", "node_modules", "target", "dist", "build"];
    let mut found = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            if found.len() >= MAX_WALKED_FILES {
                return found;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if !SKIPPED.contains(&name) {
                    folders.push(entry.path());
                }
            } else if kind.is_file()
                && let Ok(relative) = entry.path().strip_prefix(root)
            {
                found.push(relative.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    found
}

/// Tracked and untracked paths, ignoring what the repository ignores.
async fn matching_files(checkout: &Path, needle: &str) -> Vec<String> {
    let listing = git(
        checkout,
        &[
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "-z",
        ],
    )
    .await;
    match listing {
        Ok(listing) => rank_files(
            listing
                .split(|byte| *byte == 0)
                .filter(|path| !path.is_empty())
                .map(|path| String::from_utf8_lossy(path).into_owned()),
            needle,
        ),
        Err(_) => {
            let root = checkout.to_path_buf();
            let walked = tokio::task::spawn_blocking(move || walk_files(&root))
                .await
                .unwrap_or_default();
            rank_files(walked.into_iter(), needle)
        }
    }
}
