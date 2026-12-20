# ADR 0001: Package Android builds with cargo-apk and apktool, without Gradle

- Status: Accepted
- Date: 2026-12-11
- Deciders: Android port maintainers
- Scope: `examples/android`, `tools/pack-apk.ps1`, `tools/build-apk.ps1`

## Context

The port must produce an installable APK from a Rust workspace on a machine where
the Gradle distribution cannot be fetched (HANDOFF-ALL.md §3.3 documents that
HTTPS works only through the Rust toolchain, `gh` and Node's fetch). The
repository has no `build.gradle`, `build.gradle.kts` or `settings.gradle`; its
Android build metadata lives in `examples/android/Cargo.toml:43` and is read
by `cargo apk`.

`cargo apk` alone cannot express what the app needs. It emits the platform
`android.app.NativeActivity`, `android:hasCode="false"` and no root
`classes.dex`. A `<service>`, `<provider>`, `<receiver>`, the activity attributes
(`singleTask`, `supportsPictureInPicture`, `resizeableActivity`,
`enableOnBackInvokedCallback`) and the intent filters therefore cannot be
declared at build time. `tools/pack-apk.ps1:1` exists to add exactly those
facts after the native build.

## Decision

Use a two-stage pipeline and no Gradle:

1. `cargo apk build -p android_demo --target <triple>` produces the native APK.
2. `tools/pack-apk.ps1` decodes it with apktool 3.0.3
   (`tools/pack-apk.ps1:87`), rewrites the manifest (`:148`, `:354`),
   injects the committed `winit/android/classes.dex` (`:628`), rebuilds with
   apktool (`:632`) and re-signs with aapt2/zipalign/apksigner (`:94`).
3. `tools/build-apk.ps1 -Abi <abi>` wraps both stages and keeps one output
   directory per ABI, so an x86_64 build cannot overwrite the arm64 APK
   (`tools/build-apk.ps1:35`, `:124`, `:155`).

The AAB is produced from the packaged APK by `tools/build-aab.ps1` (apktool +
aapt2 proto + bundletool), not by Gradle or AGP.

## Consequences

- There is no Gradle task graph, dependency resolution, variant model or AGP
  manifest merger. Every manifest fact must be written by `pack-apk.ps1` and
  asserted against the artifact by `tools/android-audit.ps1` (37 checks).
- `pack-apk.ps1` must stay idempotent and tolerate an already-processed APK
  (`tools/pack-apk.ps1:354`).
- A `cargo apk` panic after signing is expected; `build-apk.ps1` treats a
  freshly written APK as success (`tools/build-apk.ps1:15`, `:147`).
- Android Studio, `./gradlew` and Play publishing tasks are unavailable. Play
  Console steps remain manual (upload-key registration, data-safety form, ...;
  HANDOFF-ALL.md §25.4).
- Upgrading apktool or build-tools is a compatibility event: rerun the audit and
  the full gate. The versions are pinned in `pack-apk.ps1`.
