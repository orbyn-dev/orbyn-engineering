fn main() {
    // `orbyn-computer` links Swift libraries from `/usr/lib/swift` via `screencapturekit`;
    // dependency link arguments do not propagate to binary/test targets, so pass the rpath here.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
    }
}
