fn main() {
    // `screencapturekit` links Swift libraries from `/usr/lib/swift`; a dependency's own link
    // arguments do not propagate to test/bin targets, so pass the rpath here on macOS.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
    }
}
