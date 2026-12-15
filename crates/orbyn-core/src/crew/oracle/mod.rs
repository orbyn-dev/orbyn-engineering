//! The independent oracle (Preview, slice 4m).

mod api;
pub use orbyn_crew::oracle::{gate, key, settings, tools};

#[cfg(any(test, feature = "test-support"))]
pub use api::GateHook;
pub use api::OracleRunnerHook;
pub(crate) use api::Slot;
#[cfg(any(test, feature = "test-support"))]
pub use gate::ScriptedGate;
pub use gate::{
    AfterFailure, Check, Gate, GateStop, Mutant, MutantRun, MutationGate, NOT_VALIDATED_LABEL,
    Verdict, after_failure, label, survivor_is_covered,
};
pub use key::{Engine, Given, Independence, asks_person, independence};
pub use settings::{
    MAX_ROUNDS, ProjectOracleSettings, ROUNDS, RunnerKind, Settings, proposed, wants_key,
};
pub use tools::{
    Language, NOT_INSTALLED_MESSAGE, NoGate, Tool, binary_for, detect_languages, language_name,
    parse_tool_command, ready, setup_hint_for, tool_for,
};
