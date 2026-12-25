mod delegation;
mod lifecycle;
mod review;
mod routing;
mod turn_window;
mod worker_event_recovery;

use orbyn_contracts::{
    BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, ProjectCrewProfile,
    ProjectCrewProfileState, ThreadPostRequest,
};

pub(super) fn ready_profile() -> ProjectCrewProfile {
    let mut p = ProjectCrewProfile::unconfigured("proj-1");
    p.state = ProjectCrewProfileState::Ready;
    p.roster = vec![
        CrewBotConfig {
            id: "builder".to_owned(),
            name: "Builder".to_owned(),
            role: CrewBotRole::Builder,
            face_shape: BotFaceShape::Squircle,
            face_style: Default::default(),
            face_color: "#4F8EF7".to_owned(),
            provider: "codex".to_owned(),
            model: "default".to_owned(),
            effort: BotEffort::High,
            worktree_isolated: true,
            enabled: true,
            skill_profile: None,
        },
        CrewBotConfig {
            id: "reviewer".to_owned(),
            name: "Reviewer".to_owned(),
            role: CrewBotRole::Reviewer,
            face_shape: BotFaceShape::Hex,
            face_style: Default::default(),
            face_color: "#22C55E".to_owned(),
            provider: "claude".to_owned(),
            model: "default".to_owned(),
            effort: BotEffort::High,
            worktree_isolated: false,
            enabled: true,
            skill_profile: None,
        },
        CrewBotConfig {
            id: "designer".to_owned(),
            name: "Designer".to_owned(),
            role: CrewBotRole::Designer,
            face_shape: BotFaceShape::Circle,
            face_style: Default::default(),
            face_color: "#A855F7".to_owned(),
            provider: "claude".to_owned(),
            model: "default".to_owned(),
            effort: BotEffort::Medium,
            worktree_isolated: true,
            enabled: true,
            skill_profile: None,
        },
    ];
    p
}

fn post_req(text: &str) -> ThreadPostRequest {
    ThreadPostRequest {
        project_id: "proj-1".to_owned(),
        text: text.to_owned(),
        mode: None,
        reply_to_task_id: None,
        run_solo_once: false,
        estimated_files: None,
        requires_new_test: false,
        target_bot_id: None,
    }
}
