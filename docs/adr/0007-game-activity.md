# ADR 0007: GameActivity as the Android activity base

## Status

Accepted.

## Context

The backend used `NativeActivity`, the platform class that runs native code
without Java. That kept the first port small, but it also cut the application
off from the classes built on `Activity`: AndroidX, AppCompat theming, the
GameActivity input and text-input helpers, and any library that expects an
`AppCompatActivity` subclass. Winit already exposes an `android-game-activity`
feature that delegates to the same `android-activity` crate, so the gap was in
the project configuration rather than in the runtime.

## Decision

Use `GameActivity` as the activity base.

- Winit's default Android backend is `android-game-activity`, and the three
  Android examples select it explicitly.
- `IcedActivity` extends `com.google.androidgamesdk.GameActivity` and the
  manifest carries the AppCompat theme that class requires.
- `androidx.games:games-activity` is pinned to `2.0.2`, the version whose
  native library matches the GameActivity C++ sources bundled with
  `android-activity` 0.6. The Java and native halves must be the same version:
  a newer Java class registers a different native method table and the process
  aborts with `RegisterNatives failed for com/google/androidgamesdk/GameActivity`.
- The library name moves to the application metadata, because `GameActivity`
  reads `android.app.lib_name` from the application, not from the activity.
- The fork's `activity_generation()` extension, which lets `iced` distinguish
  the second `android_main` entry, is implemented in the GameActivity glue as
  well: a process-wide counter is read when the glue entry starts.

## Consequences

- AndroidX and AppCompat are available to the application, and the activity is
  an `AppCompatActivity`, so themes, fragments and AndroidX libraries can be
  used without leaving the native entry point.
- GameActivity handles input and text input through its own native glue, which
  is the path Google maintains for games.
- The legacy `cargo-apk` scripts build a `NativeActivity` package; they no
  longer match these sources. The Gradle build is the supported path.
- Debug builds carry the unstripped debug cdylib and are several hundred
  megabytes; release builds strip it and stay in the usual size range.
- The GameActivity version pin is load-bearing: bumping the Maven artifact
  requires bumping the corresponding native sources in `android-activity`.
