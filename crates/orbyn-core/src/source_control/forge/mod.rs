//! Thin `Core` orchestration adapter over [`orbyn_scm::forge`].

pub use orbyn_scm::forge::*;

mod status;

#[cfg(test)]
mod tests;
