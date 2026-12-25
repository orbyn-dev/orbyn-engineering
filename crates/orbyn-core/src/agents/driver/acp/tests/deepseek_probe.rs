use orbyn_contracts::AuthState;

use super::*;

fn external_deepseek_driver(id: &str) -> AcpDriver {
    let known = crate::agents::engines::known::known_engine("deepseek").unwrap();
    let mut engine = known.as_custom();
    engine.id = id.into();
    engine.target = std::env::current_exe()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    AcpDriver::known(engine, known)
}

#[test]
fn external_deepseek_probe_checks_env_secrets_and_dsh_home_never_not_applicable() {
    let temp = crate::testing::TempDir::new();
    let launch_dsh = temp.path().join("launch-dsh");
    let ambient_dsh = temp.path().join("ambient-dsh");
    let home = temp.path().join("home");
    let default_dsh = home.join(".dsh");
    std::fs::create_dir_all(&launch_dsh).unwrap();
    std::fs::create_dir_all(&ambient_dsh).unwrap();
    std::fs::create_dir_all(&default_dsh).unwrap();

    let empty = external_deepseek_driver("deepseek");
    let probe = empty.deepseek_probe_with(None, None, Some(&home));
    assert_eq!(probe.auth, Some(AuthState::LoggedOut));
    assert!(probe.path.is_some(), "an installed dsh reports its path");

    let with_secret = external_deepseek_driver("deepseek:work")
        .with_launch_secrets(vec![("DEEPSEEK_API_KEY".into(), "sk-inst".into())]);
    assert_eq!(
        with_secret
            .deepseek_probe_with(None, None, Some(&home))
            .auth,
        Some(AuthState::LoggedIn)
    );

    // Fallback to ~/.dsh/.credentials.yaml when neither launch_env nor ambient DSH_HOME is set.
    std::fs::write(
        default_dsh.join(".credentials.yaml"),
        "deepseek-official:\n  apiKey: sk-home\n",
    )
    .unwrap();
    assert_eq!(
        empty.deepseek_probe_with(None, None, Some(&home)).auth,
        Some(AuthState::LoggedIn)
    );

    // Ambient DSH_HOME shadows ~/.dsh when present.
    assert_eq!(
        empty
            .deepseek_probe_with(None, Some(ambient_dsh.as_os_str()), Some(&home))
            .auth,
        Some(AuthState::LoggedOut)
    );
    std::fs::write(
        ambient_dsh.join(".env"),
        "DEEPSEEK_API_KEY=sk-ambient-dsh\n",
    )
    .unwrap();
    assert_eq!(
        empty
            .deepseek_probe_with(None, Some(ambient_dsh.as_os_str()), Some(&home))
            .auth,
        Some(AuthState::LoggedIn)
    );

    // launch_env["DSH_HOME"] shadows ambient DSH_HOME.
    let with_launch_home = external_deepseek_driver("deepseek").with_launch_env(vec![(
        "DSH_HOME".into(),
        launch_dsh.to_string_lossy().into_owned(),
    )]);
    assert_eq!(
        with_launch_home
            .deepseek_probe_with(None, Some(ambient_dsh.as_os_str()), Some(&home))
            .auth,
        Some(AuthState::LoggedOut)
    );
    std::fs::write(
        launch_dsh.join(".credentials.yaml"),
        "deepseek-official:\n  apiKey: sk-launch-dsh\n",
    )
    .unwrap();
    assert_eq!(
        with_launch_home
            .deepseek_probe_with(None, Some(ambient_dsh.as_os_str()), Some(&home))
            .auth,
        Some(AuthState::LoggedIn)
    );
}

#[tokio::test]
async fn acp_driver_probe_returns_logged_in_or_out_for_external_deepseek() {
    let driver = external_deepseek_driver("deepseek")
        .with_launch_secrets(vec![("DEEPSEEK_API_KEY".into(), "sk-live".into())]);
    let probe = driver.probe().await;
    assert_eq!(probe.auth, Some(AuthState::LoggedIn));

    let blank_driver = external_deepseek_driver("deepseek")
        .with_launch_secrets(vec![("DEEPSEEK_API_KEY".into(), String::new())]);
    let blank_probe = blank_driver.probe().await;
    assert_eq!(blank_probe.auth, Some(AuthState::LoggedOut));
}
