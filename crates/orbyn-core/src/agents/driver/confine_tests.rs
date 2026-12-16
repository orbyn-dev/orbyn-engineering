//! Confinement tests for `spawn_engine_confined`, kept in `orbyn-core` so `orbyn-host`
//! stays free of any dependency on `orbyn-core::agents`.

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::OsString;
    use std::path::PathBuf;

    use crate::agents::driver::pipes::spawn_engine_confined;
    use crate::host::confine::Confinement;

    struct RawTempDir(PathBuf);
    impl RawTempDir {
        fn new(prefix: &str) -> Self {
            Self(std::env::temp_dir().join(format!("{prefix}{}", crate::util::new_id())))
        }
    }
    impl Drop for RawTempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    struct Setup {
        _guard: RawTempDir,
        data: PathBuf,
        rules: Confinement,
    }

    fn setup() -> Setup {
        // Not canonicalised on purpose: `/var/folders/...` is a link to `/private/var`.
        let _guard = RawTempDir::new("orbyn-confine-");
        let data = _guard.0.join("data");
        for dir in [
            "runs/mine",
            "runs/other",
            "workspace/repo/p",
            "workspace/lib",
        ] {
            std::fs::create_dir_all(data.join(dir)).unwrap();
        }
        for (file, text) in [
            ("orbyn.sqlite3", "store"),
            ("service.json", "{}"),
            ("runs/mine/mcp.json", "mine"),
            ("runs/other/mcp.json", "other"),
            ("workspace/lib/skill.md", "skill"),
        ] {
            std::fs::write(data.join(file), text).unwrap();
        }
        let rules = Confinement::new(
            &data,
            &data.join("runs/mine"),
            &[&data.join("workspace/lib")],
            &[&data.join("workspace/repo/p")],
        )
        .unwrap();
        Setup {
            _guard,
            data,
            rules,
        }
    }

    #[tokio::test]
    async fn the_spawn_path_restricts_a_piped_engine_and_drops_the_data_folder_variable() {
        let s = setup();
        let data = std::fs::canonicalize(&s.data).unwrap();
        let sh = crate::host::process::resolve("sh").unwrap();
        let script = format!(
            "test -z \"$ORBYN_DATA_DIR\" && cat '{}' || echo denied",
            data.join("orbyn.sqlite3").display()
        );
        let args = [OsString::from("-c"), OsString::from(script)];
        // SAFETY of the test: the variable is only read by the spawned child.
        let process = spawn_engine_confined(
            &sh,
            &args,
            &data.join("workspace/repo/p"),
            &[],
            Some(&s.rules),
        );
        let mut process = process.expect("starts under the restriction");
        let mut out = String::new();
        tokio::io::AsyncReadExt::read_to_string(&mut process.stdout, &mut out)
            .await
            .unwrap();
        process.child.wait().await.unwrap();
        assert_eq!(out.trim(), "denied");
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::ffi::OsString;
    use std::path::PathBuf;

    use crate::agents::driver::pipes::spawn_engine_confined;
    use crate::host::confine::Confinement;
    use crate::testing::TempDir;

    struct Setup {
        _guard: TempDir,
        data: PathBuf,
        rules: Confinement,
    }

    fn setup() -> Setup {
        let guard = TempDir::new();
        let base = std::fs::canonicalize(guard.path()).unwrap();
        let data = base.join("data");
        for dir in [
            "runs/mine",
            "runs/other",
            "workspace/repo/p",
            "workspace/lib",
        ] {
            std::fs::create_dir_all(data.join(dir)).unwrap();
        }
        for (file, text) in [
            ("orbyn.sqlite3", "store"),
            ("service.json", "{}"),
            ("runs/mine/mcp.json", "mine"),
            ("runs/other/mcp.json", "other"),
            ("workspace/lib/skill.md", "skill"),
        ] {
            std::fs::write(data.join(file), text).unwrap();
        }
        let rules = Confinement::new(
            &data,
            &data.join("runs/mine"),
            &[&data.join("workspace/lib")],
            &[&data.join("workspace/repo/p")],
        )
        .unwrap();
        Setup {
            _guard: guard,
            data,
            rules,
        }
    }

    #[tokio::test]
    async fn piped_engine_spawn_is_confined_and_scrubs_data_dir_env() {
        let s = setup();
        let sh = crate::host::process::resolve("sh").unwrap();
        let script = format!(
            "test -z \"$ORBYN_DATA_DIR\" && cat '{}' || echo denied",
            s.data.join("orbyn.sqlite3").display()
        );
        let args = [OsString::from("-c"), OsString::from(script)];
        let mut process =
            spawn_engine_confined(&sh, &args, &s.rules.allow_write[0], &[], Some(&s.rules))
                .expect("starts under Linux confinement");
        let mut out = String::new();
        tokio::io::AsyncReadExt::read_to_string(&mut process.stdout, &mut out)
            .await
            .unwrap();
        process.child.wait().await.unwrap();
        assert_eq!(out.trim(), "denied");
    }
}
