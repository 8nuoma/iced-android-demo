# ADR 0005: JNI boundary contract between Rust and the Kotlin/Java bridges

- Status: Accepted
- Date: 2026-12-11
- Deciders: Android port maintainers
- Scope: `winit/src/android/**`, `winit/src/android_protocol.rs`,
  `winit/android/**`

## Context

The port crosses JNI in both directions with no generated bindings and no shared
IDL. Class names, method names, field names and JVM signatures are the ABI. Two
DEX files load differently: the root `classes.dex` ships inside the APK, while
`ime.dex` is embedded in the Rust binary and loaded in memory
(`winit/src/android/dex.rs:15`, `:31`). The activity event queue is written on
the Java main thread and drained on the Rust event-loop thread
(`winit/android/classes-src/rs/iced/activity/IcedActivity.kt:40-47`).

Without one written contract the same rules were repeated in module comments and
drifted. The audit flagged this as the single most likely source of silent
runtime failures.

## Decision

Adopt one contract, maintained in `docs/jni-contract.md`:

- **Modules.** `classes.dex` owns the activity, files, notifications, system,
  accessibility and audio service. `ime.dex` owns `ImeBridge`, `SystemUiBridge`
  and `PlatformBridge` (all in package `rs.iced.ime`).
- **Threads.** The Java main thread is the only writer of views and Activity
  state; the Rust event-loop thread is the only reader. View mutations are
  posted with `runOnUiThread` (`SystemUiBridge.java:12-31`,
  `ImeBridge.java:10`); framework reads that the docs mark unguarded (for
  example `View.getRootWindowInsets`) are direct (`system_ui.rs:10-19`).
- **Errors.** A missing bridge or activity maps to
  `PlatformError::NotRunning`; every JNI or platform rejection maps to
  `PlatformError::Rejected(message)` (`error.rs:20`,
  `activity.rs:1104`). Each failed call describes and clears the pending
  Java exception before the next call (`activity.rs:1145`).
- **Data.** Scalars, `String`, `String[]` and `boolean[]` cross as JNI values and
  are copied into owned Rust values inside one local frame. No Java reference
  outlives the call. The accessibility tree uses a `0x1f`/`0x1e` string payload
  (`accessibility.rs:21-23`).
- **Activity handle.** Re-read `activity_as_ptr()` on every call; never cache
  the `JObject` (`activity.rs:843`).
- **Constants.** `EVENT_*` values are duplicated on purpose and must match; an
  unknown `type` is logged and skipped (`android_protocol.rs:8-10`, `:71-86`).

## Consequences

- Renaming a bridge class or member is a breaking API change even though both
  sides still compile. Both sides must change, the DEX must be rebuilt, and the
  class must stay inside the allowlist (ADR 0002).
- Adding a `static` method where Rust calls an instance method surfaces as
  `Rejected` at runtime, not as a compile error.
- The boundary has no host test. Acceptance is `cargo check`/clippy plus
  on-device evidence; `tools/android-audit.ps1` inspects the installed artifact.
- One document now owns the invariants, so module comments state only their
  module-specific traps and do not repeat the general contract.
