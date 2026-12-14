# Orbyn Android Companion

Native Kotlin + Jetpack Compose companion for Orbyn (`minSdk = 26`, `compileSdk = 35`).

## Requirements

- JDK 17
- Android SDK 35 (Android Studio Ladybug+ or command-line `sdkmanager`)
- Gradle 8.9+ (via Android Studio or `gradle wrapper`)

## Build & Unit Tests

```bash
cd mobile/android
./gradlew testDebugUnitTest
./gradlew assembleDebug
```

## `orbyn-mobile-ffi` (UniFFI / JNA) Integration

`OrbynClient` defaults to the pure-Kotlin `HttpUrlConnectionTransport` and accepts an
`OrbynFfiBridge` implementation backed by `orbyn-mobile-ffi`:

1. Build native shared libraries for Android ABIs with `cargo-ndk`:
   ```bash
   cargo ndk -t arm64-v8a -t x86_64 -o app/src/main/jniLibs build --release -p orbyn-mobile-ffi
   ```
2. Generate Kotlin UniFFI bindings into `app/src/main/java/uniffi/orbyn_mobile_ffi/` and add JNA (`net.java.dev.jna:jna:5.15.0@aar`) to `app/build.gradle.kts`.
3. Implement `dev.orbyn.mobile.client.OrbynFfiBridge` delegating to the generated UniFFI client on `Dispatchers.IO`, preserving `CancellationException` propagation and `x-orbyn-person` write-route isolation.
