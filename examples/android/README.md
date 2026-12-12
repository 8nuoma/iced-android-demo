# iced on Android

A minimal counter app that runs on desktop and Android.

## Prerequisites

- Rust with the Android targets:

  ```sh
  rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
  ```

  If the configured mirror lacks the armv7 standard library, run
  `tools\install-armv7-std.ps1`, which fetches that component from
  static.rust-lang.org and installs it into the active toolchain.

- Android SDK and NDK, with `ANDROID_HOME` and `ANDROID_NDK_HOME` set.
- JDK 17 or newer, with `JAVA_HOME` set.
- Gradle 8.9: `tools/build-gradle.ps1` looks for `tools/gradle-8.9` beside the
  repository and falls back to `gradle` on `PATH`. The project also ships a
  wrapper, so `examples/android/gradle/gradlew` works once the distribution is
  cached.

## Build and run

The Gradle project in `examples/android/gradle` is the primary build. Rust
produces the cdylib, Gradle compiles the Kotlin bridge, merges the native
library and signs the package. The activity extends GameActivity
(`androidx.games:games-activity` 2.0.2, pinned to the native GameActivity
version bundled with `android-activity` 0.6); the Java and native halves must
stay on the same version, or `RegisterNatives` aborts at startup.

```powershell
# Debug APK -> target/arm64-v8a/gradle/app-debug.apk
powershell -NoProfile -ExecutionPolicy Bypass -File tools\build-gradle.ps1 -Abi arm64-v8a
```

A release APK uses the keystore that `examples/android/release.keystore`
points at. The file is git ignored; generate it once:

```sh
keytool -genkeypair -keystore examples/android/release.keystore \
  -storepass iced-android-demo -keypass iced-android-demo \
  -alias iced-android-demo -keyalg RSA -keysize 2048 \
  -validity 10000 -dname "CN=iced android demo"
```

Pass it through the environment, never through the build file:

```powershell
$env:ICED_KEYSTORE = "examples/android/release.keystore"
$env:ICED_KEYSTORE_PASSWORD = "iced-android-demo"
$env:ICED_KEY_ALIAS = "iced-android-demo"
$env:ICED_KEY_PASSWORD = "iced-android-demo"

powershell -NoProfile -ExecutionPolicy Bypass -File tools\build-gradle.ps1 -Abi arm64-v8a -Release
# target/arm64-v8a/gradle/app-release.apk
```

`-Bundle` produces an AAB instead, and `-Offline` refuses network access so
only the Gradle cache is used. `gradlew` takes the same `-Pabi` and
`-Pprofile` properties if you prefer the wrapper:

```powershell
cd examples\android\gradle
.\gradlew.bat :app:assembleRelease -Pabi=arm64-v8a -Pprofile=release
```

The release APK carries the unstripped library unless the script strips it;
`tools/build-gradle.ps1 -Release` runs `llvm-strip` before Gradle packages, so
the artifact is about 15 MB. The debug APK keeps symbols and is much larger.

### Historical cargo-apk path

`tools/build-apk.ps1` built through `cargo-apk` and packed the DEX by hand
while the app still used `NativeActivity`. The activity now extends
GameActivity, so that script produces a package whose manifest no longer
matches the sources; it is kept for reference only.

The script builds the requested ABI, copies the cargo-apk output to
`target/<abi>/`, injects `winit/android/classes.dex` through `pack-apk.ps1`, and
prints the native entries it verified. The emulator needs the `x86_64` artifact:
the `arm64-v8a` one cannot be installed there.

Google Play wants an App Bundle rather than an APK. `tools\build-aab.ps1` wraps
the release APK into one without Gradle: it decodes the resources, links them in
the bundle's proto format, copies the dex and the native libraries into a `base`
module, signs the bundle with the upload key and validates the archive with
`bundletool`:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File tools\build-aab.ps1 -Abi arm64-v8a
# target/arm64-v8a/release/iced-android-demo.aab

# also build and extract a universal APK from the bundle, to check that it installs
powershell -NoProfile -ExecutionPolicy Bypass -File tools\build-aab.ps1 -Abi arm64-v8a -UniversalApk
```

A bundle assembled from one APK carries only that APK's `lib/<abi>/`, so Play
refuses the devices that need another ABI. `-AdditionalAbis` packs the native
libraries of more ABIs into the same `base` module; the manifest, the resources
and the dex still come from the `-Abi` APK, because `lib/<abi>/` is the only ABI
specific part of the archive. The default is no additional ABI, which keeps a
plain `-Abi` build a single-ABI bundle:

```powershell
# one bundle that covers phones (arm64-v8a) and the emulator (x86_64)
powershell -NoProfile -ExecutionPolicy Bypass -File tools\build-aab.ps1 -Abi arm64-v8a -AdditionalAbis x86_64
# target/arm64-v8a/release/iced-android-demo.aab
#   base/lib/arm64-v8a/libandroid_demo.so
#   base/lib/x86_64/libandroid_demo.so
```

Every additional ABI needs its own release APK first, so the bundle is built
after both:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File tools\build-apk.ps1 -Abi arm64-v8a -Release
powershell -NoProfile -ExecutionPolicy Bypass -File tools\build-apk.ps1 -Abi x86_64 -Release
```

The script reads the assembled archive back and fails when an expected
`lib/<abi>/` directory is missing: a bundle without it still validates and
installs on the other ABIs, so the mistake would only surface as Play rejecting
the devices that need the missing one.

### Upload key

Play App Signing keeps the app signing key at Google. The developer signs the
uploaded bundle with an upload key, Play verifies that signature, and Play
re-signs the APKs it delivers with the app signing key; the app signing key
therefore never has to exist on this machine. `tools\build-gradle.ps1 -Bundle`
signs the bundle with the `ICED_*` environment variables above. The legacy
`tools\build-aab.ps1` signs with `jarsigner` and defaults to the release
keystore that `cargo-apk` already signs the APKs with, so a local build uploads
without extra arguments:

| Parameter | Default | Meaning |
| --- | --- | --- |
| `-Keystore` | `examples\android\release.keystore` | Keystore with the upload key; a relative path is resolved against the repository. |
| `-KeyAlias` | `iced-android-demo` | Alias of the upload key inside the keystore. |
| `-StorePass` | `iced-android-demo` | Keystore password. |
| `-KeyPass` | `iced-android-demo` | Password of the upload key itself. |

A separate upload key is passed through the same parameters, and the same key
also signs the universal APK that `-UniversalApk` builds:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File tools\build-aab.ps1 -Abi arm64-v8a -AdditionalAbis x86_64 `
  -Keystore D:\keys\upload.jks -KeyAlias upload -StorePass <store password> -KeyPass <key password>
```

The bundle is signed before `bundletool validate` runs, so the validated artifact
is the one to upload. `-UniversalApk` additionally runs
`bundletool build-apks --mode=universal` with the same key and extracts
`universal.apk`, whose native entries are checked against the ABIs of the bundle.

The script needs `tools\bundletool-all.jar` (the bundletool release, used both to
validate and to build the universal APK) and `tools\apktool\apktool.jar`; the
bundletool jar is not in the repository.

The desktop entry point is behind the `desktop` feature, because a package that
ships a binary and a `cdylib` makes `cargo apk` pick the binary artifact and
panic:

```sh
cargo run -p android_demo --features desktop
```

## How the entry point works

On Android the system activity calls `android_main` instead of `main`. The
example declares it in `src/lib.rs` with the `winit` activity type:

```rust
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "C" fn android_main(
    _app: winit::platform::android::activity::AndroidApp,
) {
    // ...
}
```

The crate is built as a `cdylib` so the APK can load it. The `winit`
dependency enables the `android-native-activity` feature, which is also
enabled by `iced_winit` for Android targets.

## Process reuse

`android_main` runs once per process start, and the demo keeps that process
alive instead of ending it:

- Back sends the task to the background instead of finishing the activity, so
  the runtime, its platform bridges and any foreground audio service stay up.
- Starting the app again reuses the same process and only brings the window
  back. Logcat keeps showing `android_main entered (entry 1, ...)` with no
  second entry, and `pidof rs.iced.android_demo` returns the same pid.
- The window that comes back is a new native window; the runtime rebuilds the
  surface through the existing suspend/resume path.

Returning from `android_main` instead of calling `std::process::exit(0)` is also
what avoids the exit-time `SIGABRT`: exiting the process while ART was tearing
the activity down raced that teardown.

Finishing the activity is the one path this device cannot handle: on some Android 14 builds
the finishing activity reports `Activity pause timeout`, its `onDestroy` never
arrives and the next launch gets no native window, so back backgrounds the task
instead. Destroying the activity for a real configuration change does work:
package with `tools/pack-apk.ps1 -AllowActivityRecreate` (drops `orientation`
and `screenSize` from `configChanges`), rotate the device, and the same process
enters `android_main` again with `activity generation 2` while the window is
rebuilt.

`tools/verify-c2.ps1` on a connected device checks the reuse contract end to end
(process survives back, relaunch reuses the same pid, the window is focused
again, no crash record):

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File tools\verify-c2.ps1
```

## Notes

- Rendering uses `wgpu` with the Vulkan backend. Devices without a usable
  Vulkan driver need `iced` built with the `tiny-skia` feature instead.
- The desktop binary is still built for host targets, so `cargo check
  --workspace` works on any platform.
