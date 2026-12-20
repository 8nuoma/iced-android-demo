# ADR 0002: Commit a hand-built classes.dex guarded by a pinned class allowlist

- Status: Accepted
- Date: 2026-12-11
- Deciders: Android port maintainers
- Scope: `winit/android/build-classes-dex.ps1`, `winit/android/classes.dex`

## Context

The APK root `classes.dex` is built offline by
`winit/android/build-classes-dex.ps1` and committed as a binary
(`winit/android/classes.dex`). A checkout, a CI job and the device never run
Gradle, `kotlinc` or `d8`: the DEX is an input, not a build product of the app.

JNI resolves classes and members by name and descriptor. An anonymous class
(`IcedActivity$1`), a renamed nested helper, or a class dropped by `d8` does not
fail on the Rust side at compile time; it fails at runtime, often silently. The
port already hit this: the activity package grew implicit classes that the Rust
side could not address, which is why the build pins the package
(`winit/android/build-classes-dex.ps1:175`).

## Decision

`build-classes-dex.ps1` compiles `classes-src/**/*.kt` (and Java when present),
`d8`s the result together with the pinned Kotlin stdlib jar, and refuses to write
the DEX unless all of the following hold:

- every descriptor enumerated from the compiler output and the stdlib jar is
  present (`:333`);
- the activity package contains only the explicit names in
  `$pinnedActivityDescriptors` (`:179`, `:339`), so an anonymous or new
  nested class fails the build;
- the service package contains only `rs.iced.service.AudioService` and its
  nested classes (`:200`, `:343`);
- the anchors `IcedActivity`, `IcedActivity$Event` and `AudioService` exist
  (`:169`);
- `class_defs_size` read back with `dexdump -f` equals the enumerated count
  (`:407`);
- the only extra classes are `$$ExternalSynthetic…` d8 desugaring products
  (`:431`).

## Consequences

- Adding a nested class to `IcedActivity` or adding a second service is a
  two-step change: edit the source and extend the allowlist. Otherwise the
  build fails.
- The committed DEX is reviewable only through its size, hash and class count.
  Output is deterministic: inputs are sorted and no timestamp is written
  (`:24`).
- Kotlin upgrades change the class set. The script enumerates the stdlib jar
  instead of hard-coding a count, so the expected set follows the jar.
- The DEX check does not catch JNI method renames. Those are caught by the
  `javap -p -s` descriptor comparison used during the Kotlin migration
  (HANDOFF-ALL.md §22.1) and by on-device smoke tests.
- `--debug` output for a d8/metadata failure is kept under
  `.tmp/classes-dex/d8.log`; the committed DEX must be rebuilt, never patched by
  hand.
