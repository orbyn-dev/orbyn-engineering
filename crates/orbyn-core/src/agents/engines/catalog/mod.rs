mod bundled;
pub mod catalog_cache;
pub mod instances;
pub mod known;
pub mod manifest;
pub(crate) mod pi_args;
pub mod vendor_pages;

/// Engine ids Orbyn owns itself: a stored custom engine row cannot replace them.
pub fn is_builtin_engine(id: &str) -> bool {
    matches!(id, "claude" | "codex" | "deepseek")
}
