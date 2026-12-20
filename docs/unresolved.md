# Unresolved Android verification items

Items that cannot be closed on this machine, with the evidence gathered and the
exact blocker. Each entry names what was attempted and what would close it.

## 16 KB page size on device

- **Build side verified.** The arm64 `libandroid_demo.so` has four `PT_LOAD`
  segments with `align 0x4000`, the 16 KB requirement:
  `llvm-readelf -l target/aarch64-linux-android/release/libandroid_demo.so | grep LOAD`
  prints `0x4000` for every segment.
- **Blocker:** the only phone on hand is a 4 KB-page Android 14 device, and no
  16 KB system image is installed. The emulator cannot boot here (next entry).
- **To close:** install the APK on a 16 KB-page device or a 16 KB emulator image
  and check `adb shell getconf PAGESIZE` reports 16384 while the app runs.

## Emulator (any API level)

- The SDK has one image, `system-images/android-35/google_apis/x86_64`, and an
  AVD named `api35`.
- `emulator -avd api35 -no-window -gpu off` exits 1 with
  `x86_64 emulation currently requires hardware acceleration!` and
  `Android Emulator hypervisor driver is not installed on this machine`.
- The AEHD package is present under `extras/google/Android_Emulator_Hypervisor_Driver`.
  `pnputil /add-driver aehd.Inf /install` returns
  `Unable to install driver package: Access is denied` (exit 5), because the
  driver install needs an interactive UAC prompt that this session cannot
  answer. `silent_install.bat` fails the same way through its `runas` path.
- **Blocker:** no usable hypervisor (WHPX/AEHD) and no permission to load a
  kernel driver. TCG is not a fallback for x86_64 images.
- **To close:** run on a machine with WHPX or AEHD installed, or install the
  driver as an interactive administrator and reboot.

## API 26 to 33 runtime

- **Blocker:** no system images for those levels are installed, and the emulator
  cannot boot. The phone runs Android 14 (API 34).
- **To close:** one device or emulator per band (26, 30, 33) running
  `tools/verify-c2.ps1`; the code already branches on `SDK_INT` for 26, 27, 29,
  30, 31, 33 and 35.

## Media resumption (MediaBrowserService)

- The service implements the contract (`onGetRoot`/`onLoadChildren`, session
  token, notification), and the class superclass check passes in
  `tools/android-audit.ps1`.
- **Blocker:** the OEM SystemUI reports `useMediaResumption=false`
  (`dumpsys notification` media controls), so the platform never offers
  resumption regardless of the service. The demo also has no browse client.
- **To close:** a stock Android device with a MediaBrowser client that calls
  `MediaBrowserCompat.connect` and `subscribe`.

## Vulkan to GL automatic fallback

- The GL path is verified by forcing it (`WGPU_BACKEND=gl`), and the fallback
  loop lives in `wgpu/src/window/compositor.rs`.
- **Blocker:** the phone exposes Vulkan, so the loop never needs the second
  backend. There is no Vulkan-less device or emulator here, and removing Vulkan
  from a device is not possible through adb.
- **To close:** run on a device whose Vulkan adapter enumeration fails (or a
  build flag that hides Vulkan) and confirm the compositor starts on GL without
  `WGPU_BACKEND`.

## Release App Links verification state

- A release-key-signed APK was built with
  `tools/build-apk.ps1 -AppLinkHost 8nuoma.github.io -Keystore examples/android/release.keystore -KeyAlias iced-android-demo -StorePass iced-android-demo -KeyPass iced-android-demo`.
- `apksigner verify --print-certs` reports
  `E4:7B:7F:62:61:B7:97:C2:CA:9E:DA:C2:DE:DF:3D:E2:03:95:24:29:AB:DA:32:81:6A:6F:C2:E7:03:F9:03:1C`,
  which matches the release fingerprint already published at
  `https://8nuoma.github.io/.well-known/assetlinks.json`.
- `pm get-app-links rs.iced.android_demo` still reports
  `8nuoma.github.io: none` after `pm verify-app-links --re-verify` and after an
  install through the Play installer name.
- **Blocker:** this ROM's domain-verification service never records a response.
  With `pm set-app-links-user-selection ... true 8nuoma.github.io` the link
  routes to the app (`am start -a VIEW -d https://8nuoma.github.io/hello`
  focuses `rs.iced.activity.IcedActivity`), so routing and the manifest filter
  are correct; only the automatic verification state is missing.
- **To close:** install the release APK on a stock Android image and confirm
  `pm get-app-links` reports `verified` for the domain.

## armv7 ABI (resolved)

- **Resolved.** `rustup target add` fails because the configured mirror returns
  404 for `rust-std-1.100.0-armv7-linux-androideabi.tar.xz`; the official
  distribution carries it. `tools/install-armv7-std.ps1` downloads the matching
  component and installs it into the active sysroot.
- `build-apk.ps1` and `build-aab.ps1` accept `armeabi-v7a`; the APK is built at
  `target/armeabi-v7a/release/iced-android-demo-service.apk` (7,132,473 bytes).
- Verified on the phone: it installs with `primaryCpuAbi=armeabi-v7a`,
  `tools/verify-c2.ps1` passes 7/7, and `tools/android-audit.ps1` passes
  37 checks with `lib/armeabi-v7a/libandroid_demo.so`.
