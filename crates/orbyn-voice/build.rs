fn main() {
    println!("cargo:rerun-if-changed=src/asr/macos_speech_bridge.m");
    println!("cargo:rerun-if-changed=src/tts_macos.m");
    println!("cargo:rerun-if-changed=src/audio_aec_macos.m");

    #[cfg(target_os = "macos")]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        cc::Build::new()
            .file("src/asr/macos_speech_bridge.m")
            .file("src/tts_macos.m")
            .file("src/audio_aec_macos.m")
            .flag("-fobjc-arc")
            .compile("orbyn_macos_speech");
        println!("cargo:rustc-link-lib=framework=Speech");
        println!("cargo:rustc-link-lib=framework=AVFoundation");
        println!("cargo:rustc-link-lib=framework=Foundation");
    }
}
