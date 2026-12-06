fn main() -> std::process::ExitCode {
    #[cfg(target_os = "linux")]
    orbyn_core::host::confine::linux::maybe_exec_confined_from_args();
    eprintln!("orbyn-confine: expected Linux __orbyn_confine_exec arguments");
    std::process::ExitCode::from(2)
}
