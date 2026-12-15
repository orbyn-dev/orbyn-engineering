#[path = "../support/cli_capture.rs"]
#[allow(dead_code)]
mod cli_capture;
#[path = "../support/mod.rs"]
mod support;

mod account_startup;
mod cli;
mod confined_cli;
mod lifecycle_cli;
mod service_systemd;
mod startup;
mod triage_cli;
mod uninstall_systemd;
