//! Phase 1 stub: expressive Orbyn Bot Face avatar & spring-animated status halo.

/// Semantic role identity for an Orbyn Crew bot face.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BotRole {
    Chief,
    Build,
    Designer,
    Review,
    Qa,
    Research,
}

/// Placeholder descriptor for Phase 1 `BotFace` rendering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BotFaceSpec {
    pub role: BotRole,
    pub size_px: u16,
}

impl BotFaceSpec {
    /// Creates a standard bot face specification.
    pub const fn new(role: BotRole, size_px: u16) -> Self {
        Self { role, size_px }
    }
}
