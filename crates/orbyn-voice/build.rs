fn main() {
    for path in [
        "src/asr/macos_speech_bridge.m",
        "src/asr/macos_speech_analyzer.swift",
        "src/asr/macos_speech_analyzer_stub.c",
        "src/tts_macos.m",
        "src/audio_aec_macos.m",
    ] {
        println!("cargo:rerun-if-changed={path}");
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
            .file("src/asr/macos_speech_bridge.m")
            .file("src/tts_macos.m")
            .file("src/audio_aec_macos.m")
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

    fn cmd_stdout(bin: &str, args: &[&str]) -> Option<String> {
        let out = Command::new(bin).args(args).output().ok()?;
        let s = out
            .status
            .success()
            .then(|| String::from_utf8(out.stdout).ok())??;
        let t = s.trim();
        (!t.is_empty()).then(|| t.to_owned())
    }

    fn try_compile_swift_speech_analyzer() -> bool {
        let major = cmd_stdout("xcrun", &["--show-sdk-version"])
            .and_then(|v| v.split('.').next()?.parse::<u32>().ok());
        if major.is_none_or(|m| m < 26) || cmd_stdout("swiftc", &["--version"]).is_none() {
            return false;
        }
        let (Some(sdk), Ok(out_dir)) = (
            cmd_stdout("xcrun", &["--show-sdk-path"]).map(PathBuf::from),
            std::env::var("OUT_DIR").map(PathBuf::from),
        ) else {
            return false;
        };
        let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
            Ok("aarch64") | Err(_) => "arm64",
            Ok(other) => other,
        };
        let deploy = std::env::var("MACOSX_DEPLOYMENT_TARGET")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| "14.0".into());
        let triple = format!("{arch}-apple-macosx{}", deploy.trim());
        let (obj, archive) = (
            out_dir.join("macos_speech_analyzer.o"),
            out_dir.join("liborbyn_macos_speech_analyzer.a"),
        );
        let ok = Command::new("swiftc")
            .args([
                "-emit-object",
                "-parse-as-library",
                "-O",
                "-target",
                &triple,
            ])
            .arg("-sdk")
            .arg(&sdk)
            .arg("src/asr/macos_speech_analyzer.swift")
            .arg("-o")
            .arg(&obj)
            .status()
            .expect("failed to execute swiftc")
            .success();
        assert!(ok, "swiftc failed compiling macos_speech_analyzer.swift");
        let ar_ok = Command::new("ar")
            .args(["rcs"])
            .arg(&archive)
            .arg(&obj)
            .status()
            .expect("failed to execute ar")
            .success();
        assert!(ar_ok, "ar failed creating liborbyn_macos_speech_analyzer.a");
        println!("cargo:rustc-link-search=native={}", out_dir.display());
        println!("cargo:rustc-link-lib=static=orbyn_macos_speech_analyzer");
        let toolchain = cmd_stdout("xcode-select", &["-p"]).map(|d| {
            PathBuf::from(d).join("Toolchains/XcodeDefault.xctoolchain/usr/lib/swift/macosx")
        });
        for dir in [
            Some(sdk.join("usr/lib/swift")),
            toolchain,
            Some(PathBuf::from("/usr/lib/swift")),
        ]
        .into_iter()
        .flatten()
        {
            if dir.is_dir() {
                println!("cargo:rustc-link-search=native={}", dir.display());
            }
        }
        true
    }
}
