//! A local metadata index of the skills library and the device-local skills area.
//!
//! The index is built outside the chat render path from the library catalog and the
//! device area, and published as one complete immutable snapshot. Search and discovery
//! read the snapshot; file metadata is checked before a lookup, and only a changed
//! library is rescanned. A failed scan keeps the previous good snapshot. A partial scan
//! carries forward a previously known entry and reports the inventory as incomplete
//! instead of treating the failed read as a confirmed removal.
//!
//! Every entry records its origin, stable identity (origin + name), relative path,
//! description digest, body digest and the digests of the files beside its SKILL.md, so
//! an assignment can pin source, path and content rather than a name alone.
//!
//! Optional discovery is bounded: a rendered catalog carries at most
//! DISCOVERY_MAX_SUGGESTIONS suggestions and DISCOVERY_MAX_TOKENS tokens, whichever
//! binds first. With no tokenizer, each rendered byte is counted as at most half a
//! token (CONSERVATIVE_BYTES_PER_TOKEN), including JSON formatting and page metadata.
//! Entries left out stay reachable through pagination.
//!
//! The implementation is split by owner: types (identity and snapshot shape),
//! device (device area enumeration), scan
//! (filesystem read, digests, change detection and partial-scan retention), store
//! (atomic publication and coalesced rescans) and discovery (ranking, pagination and
//! the bounded catalog).

mod device;
mod discovery;
mod scan;
mod store;
mod types;

pub use discovery::{discovery, search_all, token_bound};
pub use store::SkillIndexStore;
pub use types::{
    DiscoverySkill, IndexedSkill, SkillFileDigest, SkillIndex, SkillOmission, SkillOrigin,
};

/// Most suggestions one rendered catalog page may carry.
pub const DISCOVERY_MAX_SUGGESTIONS: usize = 8;
/// Largest rendered catalog, in conservative token units.
pub const DISCOVERY_MAX_TOKENS: usize = 1_000;
/// With no tokenizer, one token is counted as at most this many rendered bytes. The
/// bound is deliberately below the common four-bytes-per-token heuristic.
pub const CONSERVATIVE_BYTES_PER_TOKEN: usize = 2;

#[cfg(test)]
mod tests;
