# OrbynMobile (iOS 17+ / macOS 14+ SwiftPM Companion)

Native SwiftUI & Swift 6 companion library for Orbyn Engineering (`Needs You` governance inbox, live `Team Collaboration Strip`, `Session Plan`, and `Diff Preview`).

## Build & Test

Run directly from `mobile/ios/`:

```bash
swift build && swift test
```

The package targets `.iOS(.v17)` and `.macOS(.v14)` with zero `UIKit`-only compile dependencies so all models, theme tokens, SSE parser, HTTP client, and SwiftUI views build and test natively on macOS and iOS.

## Architecture

- `Theme/OrbynTheme.swift`: `Light`, `Dark`, and `Dim` appearance tokens matching `web/src/styles/tokens.css`, `Geist` / `JetBrains Mono` typography helpers with `.monospacedDigit()`, and `accessibilityReduceMotion`-aware spring curves.
- `Models/OrbynModels.swift`: `Sendable`, `Codable`, `Equatable` DTOs mirroring `crates/orbyn-contracts` (`ApprovalItem`, `DelegatedBotSummary`, `TeamCollabStripModel`, `SessionPlanState`, `FileDiff`, `ThreadSummary`, `MobileEvent`).
- `Client/SseLineParser.swift`: Bounded (`1 MiB` frame cap) incremental SSE parser handling `CRLF`/`LF`/`CR`, comments, and multi-line `data:` frames.
- `Client/OrbynClient.swift`: `actor OrbynClient` enforcing HTTPS (or loopback-only HTTP), `Bearer` authorization, write-only `x-orbyn-person` routing, and strict path-segment percent encoding.
- `Components/BotFaceView.swift` & `TeamCollabStripView.swift`: Vector `Shape` avatars for all 6 bot shapes (`diamond`, `block`, `squircle`, `shield`, `hex`, `cloud`) and 7 bot states (`idle`, `thinking`, `coding`, `reviewing`, `waiting`, `done`, `failed`), plus animated `──▶` handoff connectors.
- `Views/`: `NeedsYouView`, `ThreadView`, `SessionPlanView`, `DiffPreviewView`, and `OrbynCompanionRootView`.

## `orbyn-mobile-ffi` (UniFFI) Integration

`OrbynClient` accepts any `OrbynFFIBridge` conformance (`PureSwiftOrbynFFIBridge` by default). To wire in the compiled Rust `orbyn-mobile-ffi` XCFramework:

1. Generate Swift UniFFI bindings (`orbyn_mobile_ffi.swift` + `OrbynMobileFFI.xcframework`) and add the binary target to `Package.swift`.
2. Implement `OrbynFFIBridge` forwarding `validateEndpointURL`, `encodePathSegment`, `validateHeaderSecret`, and `decode*` calls to the generated UniFFI functions.
3. Pass that bridge instance into `OrbynClient(configuration: ..., bridge: UniFFIOrbynBridge())`.
