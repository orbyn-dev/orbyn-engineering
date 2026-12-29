fn main() {
    let files = [
        "src/asr/macos_speech_bridge.m",
        "src/asr/macos_speech_analyzer.swift",
        "src/asr/macos_speech_analyzer_stub.c",
        "src/tts_macos.m",
        "src/audio_aec_macos.m",
    ];
    for p in files {
        println!("cargo:rerun-if-changed={p}");
    }
    println!("cargo:rerun-if-env-changed=MACOSX_DEPLOYMENT_TARGET");
    #[cfg(target_os = "macos")]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        macos::compile();
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::path::PathBuf;
    use std::process::Command;

    pub(super) fn compile() {
        cc::Build::new()
            .files([
                "src/asr/macos_speech_bridge.m",
                "src/tts_macos.m",
                "src/audio_aec_macos.m",
            ])
            .flag("-fobjc-arc")
            .compile("orbyn_macos_speech");
        if !try_compile_swift_speech_analyzer() {
            cc::Build::new()
                .file("src/asr/macos_speech_analyzer_stub.c")
                .compile("orbyn_macos_speech_analyzer");
        }
        for fw in ["Speech", "AVFoundation", "Foundation"] {
            println!("cargo:rustc-link-lib=framework={fw}");
        }
    }

    fn stdout(bin: &str, args: &[&str]) -> Option<String> {
        let out = Command::new(bin).args(args).output().ok()?;
        let s = out
            .status
            .success()
            .then(|| String::from_utf8(out.stdout).ok())??;
        (!s.trim().is_empty()).then(|| s.trim().to_owned())
    }

    fn run(bin: &str, args: &[&str]) {
        assert!(
            Command::new(bin).args(args).status().expect(bin).success(),
            "{bin} failed"
        );
    }

    fn try_compile_swift_speech_analyzer() -> bool {
        let ver = stdout("xcrun", &["--sdk", "macosx", "--show-sdk-version"]);
        if ver
            .and_then(|v| v.split('.').next()?.parse::<u32>().ok())
            .is_none_or(|m| m < 26)
            || stdout("swiftc", &["--version"]).is_none()
        {
            return false;
        }
        let Some(sdk) = stdout("xcrun", &["--sdk", "macosx", "--show-sdk-path"]) else {
            return false;
        };
        let Ok(out) = std::env::var("OUT_DIR") else {
            return false;
        };
        let raw_arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
        let arch = match raw_arch.as_str() {
            "aarch64" | "" => "arm64",
            other => other,
        };
        let raw_dep = std::env::var("MACOSX_DEPLOYMENT_TARGET").unwrap_or_default();
        let dep_m = raw_dep
            .trim()
            .split('.')
            .next()
            .and_then(|m| m.parse::<u32>().ok());
        let dep = if dep_m.is_some_and(|m| m >= 12) {
            raw_dep.trim()
        } else {
            "13.0"
        };
        let (obj, arc) = (
            format!("{out}/macos_speech_analyzer.o"),
            format!("{out}/liborbyn_macos_speech_analyzer.a"),
        );
        let target = format!("{arch}-apple-macosx{dep}");
        run(
            "swiftc",
            &[
                "-emit-object",
                "-parse-as-library",
                "-O",
                "-target",
                &target,
                "-sdk",
                &sdk,
                "src/asr/macos_speech_analyzer.swift",
                "-o",
                &obj,
            ],
        );
        run("ar", &["rcs", &arc, &obj]);
        println!("cargo:rustc-link-search=native={out}");
        println!("cargo:rustc-link-lib=static=orbyn_macos_speech_analyzer");
        println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
        let mut dirs = vec![PathBuf::from(&sdk).join("usr/lib/swift")];
        if let Some(dev) = stdout("xcode-select", &["-p"]).map(PathBuf::from) {
            dirs.extend([
                dev.join("Toolchains/XcodeDefault.xctoolchain/usr/lib/swift/macosx"),
                dev.join("usr/lib/swift/macosx"),
            ]);
        }
        for dir in dirs.into_iter().filter(|d| d.is_dir()) {
            println!("cargo:rustc-link-search=native={}", dir.display());
        }
        true
    }
}
