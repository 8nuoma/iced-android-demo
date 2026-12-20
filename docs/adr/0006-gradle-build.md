# ADR 0006: build through Gradle, not cargo-apk

## Status

Accepted.

## Context

The first Android pipeline used `cargo-apk` and then repaired its output by
hand: decode the APK with `apktool`, compile Kotlin into a DEX, inject the DEX,
patch the manifest, re-align and re-sign. That worked, but it depended on a
tool whose last release predates the current NDK and which no longer receives
maintenance, and every Android packaging concern (DEX, resources, signing,
bundles) lived in repository scripts.

`cargo-apk` also made the build non-standard: it wrote every architecture into
one directory, its errors were opaque, and it did not give editors or
`rust-analyzer` a normal Cargo project to inspect.

## Decision

Build the APK and AAB with the Android Gradle plugin.

- Cargo still produces the cdylib for one ABI at a time.
- Gradle compiles the Kotlin bridge from the same sources the legacy path uses,
  merges the cdylib, compiles resources, runs D8/R8, signs and packages.
- `tools/build-gradle.ps1` maps the ABI to the Rust target, sets the NDK
  cross-compilation variables, strips release libraries and passes the signing
  key through `ICED_*` environment variables.
- The legacy `tools/build-apk.ps1` and `tools/build-aab.ps1` stay until the
  Gradle path has the same coverage.

## Consequences

- The toolchain is maintained: Gradle, AGP, the Kotlin compiler and the
  packaging steps have regular releases and documented upgrade paths.
- Signing, resources, bundles and the manifest come from one build system
  instead of repository scripts, and the keystore stays outside version
  control.
- The project is a standard Gradle project, so Android Studio can open it and
  `gradlew` builds reproduce the artifact without `cargo-apk`.
- The Gradle cache is large and the first build needs network access; `-Offline`
  covers repeat builds on a warm cache.
- Package size grows slightly: AGP stores the native library uncompressed for
  16 KB page compatibility, while the legacy path compressed it.
- Release lint is disabled in the Gradle build because the lint artifacts are
  not part of the offline cache; `tools/gate.ps1`, ktlint, detekt and
  `tools/android-audit.ps1` cover the same ground.
