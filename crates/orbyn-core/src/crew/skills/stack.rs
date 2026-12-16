//! Deterministic, zero-LLM repository stack auto-detection from project manifests.
//!
//! Reads only bounded local manifest files (`Cargo.toml`, `package.json`, `tsconfig.json`,
//! `pyproject.toml`, `go.mod`, `manifest.json`, `.github/workflows`, etc.) with no process
//! spawns and no network calls.

use std::collections::{BTreeSet, HashMap};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::UNIX_EPOCH;

use serde_json::Value;

const MAX_MANIFEST_BYTES: u64 = 256 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StackLanguage {
    Rust,
    TypeScript,
    JavaScript,
    Python,
    Go,
    Sql,
    Shell,
}

impl StackLanguage {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::TypeScript => "typescript",
            Self::JavaScript => "javascript",
            Self::Python => "python",
            Self::Go => "go",
            Self::Sql => "sql",
            Self::Shell => "shell",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StackFramework {
    React,
    Tauri,
    Astryx,
    AffectUi,
    Gsap,
    Playwright,
    ChromeMv3,
    McpSdk,
    AiSdk,
}

impl StackFramework {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::React => "react",
            Self::Tauri => "tauri",
            Self::Astryx => "astryx",
            Self::AffectUi => "affectui",
            Self::Gsap => "gsap",
            Self::Playwright => "playwright",
            Self::ChromeMv3 => "chrome_mv3",
            Self::McpSdk => "mcp_sdk",
            Self::AiSdk => "ai_sdk",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StackMarker {
    Language(StackLanguage),
    Framework(StackFramework),
    CiWorkflows,
    OrbynDesigns,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RepoStackProfile {
    pub languages: BTreeSet<StackLanguage>,
    pub frameworks: BTreeSet<StackFramework>,
    pub has_ci_workflows: bool,
    pub has_orbyn_designs: bool,
}

type StackFingerprint = Vec<(u64, u128)>;

static STACK_CACHE: OnceLock<Mutex<HashMap<PathBuf, (StackFingerprint, RepoStackProfile)>>> =
    OnceLock::new();

const FINGERPRINT_REL_PATHS: &[&str] = &[
    "Cargo.toml",
    "package.json",
    "tsconfig.json",
    "pyproject.toml",
    "requirements.txt",
    "go.mod",
    "manifest.json",
    "web/package.json",
    "web/tsconfig.json",
    "app/package.json",
    "desktop/src-tauri/Cargo.toml",
    ".github/workflows",
    "orbyn-designs",
    "AGENTS.md",
];

fn manifest_fingerprint(root: &Path) -> StackFingerprint {
    FINGERPRINT_REL_PATHS
        .iter()
        .map(|rel| {
            let p = root.join(rel);
            match std::fs::metadata(&p) {
                Ok(meta) => {
                    let nanos = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map(|d| d.as_nanos())
                        .unwrap_or(0);
                    (meta.len(), nanos)
                }
                Err(_) => (0, 0),
            }
        })
        .collect()
}

impl RepoStackProfile {
    /// Detects the repository stack deterministically from manifests under `root`.
    /// Never spawns a subprocess, never calls a model, and bounds every file read.
    pub fn detect(root: &Path) -> Self {
        let mut profile = Self::default();
        if !root.is_dir() {
            return profile;
        }

        let probe_dirs = [
            root.to_path_buf(),
            root.join("web"),
            root.join("app"),
            root.join("frontend"),
            root.join("client"),
            root.join("desktop/src-tauri"),
            root.join("src-tauri"),
            root.join("extension"),
            root.join("chrome-extension"),
            root.join("server"),
            root.join("backend"),
        ];

        for dir in &probe_dirs {
            if !dir.is_dir() {
                continue;
            }
            inspect_cargo(dir, &mut profile);
            inspect_package_json(dir, &mut profile);
            inspect_tsconfig(dir, &mut profile);
            inspect_python(dir, &mut profile);
            inspect_go(dir, &mut profile);
            inspect_chrome_manifest(dir, &mut profile);
        }

        inspect_ci_workflows(root, &mut profile);
        inspect_sql(root, &mut profile);
        inspect_shell(root, &mut profile);
        inspect_orbyn_designs(root, &mut profile);

        profile
    }

    /// Returns a cached `RepoStackProfile` for `root`, invalidating automatically when
    /// root manifest files or workflow directories change on disk (mtime/size fingerprint).
    pub fn detect_cached(root: &Path) -> Self {
        let key = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        let fp = manifest_fingerprint(&key);
        let cache = STACK_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        if let Ok(guard) = cache.lock()
            && let Some((cached_fp, hit)) = guard.get(&key)
            && *cached_fp == fp
        {
            return hit.clone();
        }
        let detected = Self::detect(&key);
        if let Ok(mut guard) = cache.lock() {
            if guard.len() >= 256 {
                guard.clear();
            }
            guard.insert(key, (fp, detected.clone()));
        }
        detected
    }

    pub fn has_marker(&self, marker: StackMarker) -> bool {
        match marker {
            StackMarker::Language(lang) => self.languages.contains(&lang),
            StackMarker::Framework(fw) => self.frameworks.contains(&fw),
            StackMarker::CiWorkflows => self.has_ci_workflows,
            StackMarker::OrbynDesigns => self.has_orbyn_designs,
        }
    }
}

fn read_bounded_utf8(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let file = File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(MAX_MANIFEST_BYTES).read_to_end(&mut buf).ok()?;
    String::from_utf8(buf).ok()
}

fn inspect_cargo(dir: &Path, profile: &mut RepoStackProfile) {
    let cargo_toml = dir.join("Cargo.toml");
    let Some(content) = read_bounded_utf8(&cargo_toml) else {
        return;
    };
    profile.languages.insert(StackLanguage::Rust);
    let lower = content.to_ascii_lowercase();
    if lower.contains("tauri") {
        profile.frameworks.insert(StackFramework::Tauri);
    }
    if lower.contains("rmcp") || lower.contains("modelcontextprotocol") {
        profile.frameworks.insert(StackFramework::McpSdk);
    }
    if lower.contains("rusqlite") || lower.contains("sqlx") || lower.contains("diesel") {
        profile.languages.insert(StackLanguage::Sql);
    }
}

fn inspect_package_json(dir: &Path, profile: &mut RepoStackProfile) {
    let pkg_path = dir.join("package.json");
    let Some(content) = read_bounded_utf8(&pkg_path) else {
        return;
    };
    profile.languages.insert(StackLanguage::JavaScript);
    let Ok(val) = serde_json::from_str::<Value>(&content) else {
        return;
    };
    let sections = [
        "dependencies",
        "devDependencies",
        "peerDependencies",
        "optionalDependencies",
    ];
    for section in sections {
        let Some(map) = val.get(section).and_then(Value::as_object) else {
            continue;
        };
        for dep in map.keys() {
            let d = dep.to_ascii_lowercase();
            if d == "typescript" || d == "ts-node" || d == "tsx" {
                profile.languages.insert(StackLanguage::TypeScript);
            }
            if d == "react" || d == "react-dom" || d == "next" {
                profile.frameworks.insert(StackFramework::React);
            }
            if d.starts_with("@tauri-apps/") {
                profile.frameworks.insert(StackFramework::Tauri);
            }
            if d.starts_with("@astryxdesign/") || d == "@astryxdesign" {
                profile.frameworks.insert(StackFramework::Astryx);
            }
            if d == "affectui" || d.starts_with("@affectui/") {
                profile.frameworks.insert(StackFramework::AffectUi);
            }
            if d == "gsap" || d == "@gsap/react" {
                profile.frameworks.insert(StackFramework::Gsap);
            }
            if d == "playwright" || d == "@playwright/test" || d == "playwright-core" {
                profile.frameworks.insert(StackFramework::Playwright);
            }
            if d == "@modelcontextprotocol/sdk" || d.starts_with("@modelcontextprotocol/") {
                profile.frameworks.insert(StackFramework::McpSdk);
            }
            if d == "ai"
                || d.starts_with("@ai-sdk/")
                || d == "@anthropic-ai/sdk"
                || d == "openai"
                || d == "@google/genai"
            {
                profile.frameworks.insert(StackFramework::AiSdk);
            }
        }
    }
}

fn inspect_tsconfig(dir: &Path, profile: &mut RepoStackProfile) {
    if dir.join("tsconfig.json").is_file() {
        profile.languages.insert(StackLanguage::TypeScript);
    }
}

fn inspect_python(dir: &Path, profile: &mut RepoStackProfile) {
    let mut found = false;
    let mut combined = String::new();
    for file in ["pyproject.toml", "requirements.txt", "setup.py"] {
        let p = dir.join(file);
        if let Some(text) = read_bounded_utf8(&p) {
            found = true;
            combined.push_str(&text.to_ascii_lowercase());
            combined.push('\n');
        }
    }
    if !found {
        return;
    }
    profile.languages.insert(StackLanguage::Python);
    if combined.contains("playwright") {
        profile.frameworks.insert(StackFramework::Playwright);
    }
    if combined.contains("fastmcp") || combined.contains("\"mcp\"") || combined.contains("mcp>=") {
        profile.frameworks.insert(StackFramework::McpSdk);
    }
    if combined.contains("anthropic")
        || combined.contains("openai")
        || combined.contains("pydantic-ai")
    {
        profile.frameworks.insert(StackFramework::AiSdk);
    }
}

fn inspect_go(dir: &Path, profile: &mut RepoStackProfile) {
    if dir.join("go.mod").is_file() {
        profile.languages.insert(StackLanguage::Go);
    }
}

fn inspect_chrome_manifest(dir: &Path, profile: &mut RepoStackProfile) {
    for candidate in [dir.join("manifest.json"), dir.join("public/manifest.json")] {
        let Some(text) = read_bounded_utf8(&candidate) else {
            continue;
        };
        if let Ok(val) = serde_json::from_str::<Value>(&text)
            && val.get("manifest_version").and_then(Value::as_u64) == Some(3)
        {
            profile.frameworks.insert(StackFramework::ChromeMv3);
            return;
        }
    }
}

fn inspect_ci_workflows(root: &Path, profile: &mut RepoStackProfile) {
    let wf_dir = root.join(".github/workflows");
    let Ok(entries) = std::fs::read_dir(&wf_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file()
            && matches!(
                path.extension().and_then(|e| e.to_str()),
                Some("yml" | "yaml")
            )
        {
            profile.has_ci_workflows = true;
            return;
        }
    }
}

fn inspect_sql(root: &Path, profile: &mut RepoStackProfile) {
    for dir in [
        root.join("migrations"),
        root.join("db/migrations"),
        root.join("sql"),
    ] {
        if dir.is_dir() {
            profile.languages.insert(StackLanguage::Sql);
            return;
        }
    }
}

fn inspect_shell(root: &Path, profile: &mut RepoStackProfile) {
    for dir in [root.to_path_buf(), root.join("scripts")] {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() && path.extension().and_then(|e| e.to_str()) == Some("sh") {
                profile.languages.insert(StackLanguage::Shell);
                return;
            }
        }
    }
}

fn inspect_orbyn_designs(root: &Path, profile: &mut RepoStackProfile) {
    if root.join("orbyn-designs").is_dir()
        || root.join(".orbyn/designs").is_dir()
        || (root.join("artifacts.json").is_file() && root.join("briefs").is_dir())
    {
        profile.has_orbyn_designs = true;
        return;
    }
    if let Some(agents_md) = read_bounded_utf8(&root.join("AGENTS.md"))
        && agents_md.contains("orbyn-designs")
    {
        profile.has_orbyn_designs = true;
    }
}
