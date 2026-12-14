//! Canonical Orbyn Bot Face state specifications synced with `botFaces` in `native-tokens.json`.

use serde::{Deserialize, Serialize};

/// Canonical GPU-animated states for an Orbyn Bot Face indicator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BotFaceState {
    Idle,
    Thinking,
    Coding,
    Reviewing,
    Waiting,
    Done,
    Failed,
}

impl BotFaceState {
    /// All canonical bot face states in token order.
    pub const ALL: [Self; 7] = [
        Self::Idle,
        Self::Thinking,
        Self::Coding,
        Self::Reviewing,
        Self::Waiting,
        Self::Done,
        Self::Failed,
    ];

    /// Stable lowercase identifier matching `botFaces` keys in `native-tokens.json`.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Thinking => "thinking",
            Self::Coding => "coding",
            Self::Reviewing => "reviewing",
            Self::Waiting => "waiting",
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }

    /// Returns the canonical [`BotFaceSpec`] for this state.
    pub const fn spec(self) -> BotFaceSpec {
        bot_face_spec(self)
    }
}

/// Animation and token specification for a single [`BotFaceState`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct BotFaceSpec {
    pub state: BotFaceState,
    pub label: &'static str,
    pub role: &'static str,
    pub animation: &'static str,
    pub duration_ms: u32,
    pub gpu_properties: &'static [&'static str],
    pub ring_token: &'static str,
    pub accent_token: &'static str,
}

const GPU_TRANSFORM_OPACITY: &[&str] = &["transform", "opacity"];

/// Returns the canonical [`BotFaceSpec`] for `state`.
pub const fn bot_face_spec(state: BotFaceState) -> BotFaceSpec {
    match state {
        BotFaceState::Idle => BotFaceSpec {
            state: BotFaceState::Idle,
            label: "Idle",
            role: "chief",
            animation: "blink-breathe",
            duration_ms: 4500,
            gpu_properties: GPU_TRANSFORM_OPACITY,
            ring_token: "roles.chief",
            accent_token: "roles.chief",
        },
        BotFaceState::Thinking => BotFaceSpec {
            state: BotFaceState::Thinking,
            label: "Thinking",
            role: "researcher",
            animation: "orbital-glance",
            duration_ms: 3200,
            gpu_properties: GPU_TRANSFORM_OPACITY,
            ring_token: "roles.researcher",
            accent_token: "semantic.purple",
        },
        BotFaceState::Coding => BotFaceSpec {
            state: BotFaceState::Coding,
            label: "Coding",
            role: "builder",
            animation: "rhythmic-pulse",
            duration_ms: 2000,
            gpu_properties: GPU_TRANSFORM_OPACITY,
            ring_token: "roles.builder",
            accent_token: "semantic.accent",
        },
        BotFaceState::Reviewing => BotFaceSpec {
            state: BotFaceState::Reviewing,
            label: "Reviewing",
            role: "reviewer",
            animation: "scan-sweep",
            duration_ms: 2400,
            gpu_properties: GPU_TRANSFORM_OPACITY,
            ring_token: "roles.reviewer",
            accent_token: "semantic.green",
        },
        BotFaceState::Waiting => BotFaceSpec {
            state: BotFaceState::Waiting,
            label: "Waiting",
            role: "builder",
            animation: "amber-breathe",
            duration_ms: 2600,
            gpu_properties: GPU_TRANSFORM_OPACITY,
            ring_token: "semantic.amberBorder",
            accent_token: "semantic.amber",
        },
        BotFaceState::Done => BotFaceSpec {
            state: BotFaceState::Done,
            label: "Done",
            role: "reviewer",
            animation: "spring-settle",
            duration_ms: 900,
            gpu_properties: GPU_TRANSFORM_OPACITY,
            ring_token: "semantic.greenBorder",
            accent_token: "semantic.green",
        },
        BotFaceState::Failed => BotFaceSpec {
            state: BotFaceState::Failed,
            label: "Failed",
            role: "builder",
            animation: "calm-alert",
            duration_ms: 1800,
            gpu_properties: GPU_TRANSFORM_OPACITY,
            ring_token: "semantic.redBorder",
            accent_token: "semantic.red",
        },
    }
}

/// All canonical bot face specifications in token order.
pub const BOT_FACE_SPECS: [BotFaceSpec; 7] = [
    bot_face_spec(BotFaceState::Idle),
    bot_face_spec(BotFaceState::Thinking),
    bot_face_spec(BotFaceState::Coding),
    bot_face_spec(BotFaceState::Reviewing),
    bot_face_spec(BotFaceState::Waiting),
    bot_face_spec(BotFaceState::Done),
    bot_face_spec(BotFaceState::Failed),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_bot_face_specs_only_animate_gpu_composited_properties() {
        for spec in BOT_FACE_SPECS {
            assert_eq!(spec.gpu_properties, &["transform", "opacity"]);
            assert!(spec.duration_ms > 0);
            assert_eq!(spec.state.spec(), spec);
        }
    }
}
