# JNI boundary contract (Android port)

> Status: current as of commit `40c359b` (2026-12-11). Derived from the code, not
> from the handoff prose. If a change touches `winit/src/android/**`,
> `winit/src/android_protocol.rs` or `winit/android/**`, update this file in the
> same change.

This contract covers every call between the Rust platform layer and the
Kotlin/Java bridge. It does not cover the C ABI of the vendored
`android-activity` glue, which is a separate boundary.

## 1. Module layout and class loading

Two DEX files ship, and they are loaded differently:

| Class | Source | DEX | Loaded by | Rust entry |
|---|---|---|---|---|
| `rs.iced.activity.IcedActivity` | `winit/android/classes-src/rs/iced/activity/IcedActivity.kt` | APK root `classes.dex` | framework, from the manifest | `activity.rs:56` |
| `rs.iced.a11y.AccessibilityBridge` | `.../a11y/AccessibilityBridge.kt` | `classes.dex` | `activity.getClassLoader()` (`accessibility.rs:106`) | `accessibility.rs:19` |
| `rs.iced.files.UriAccess`, `PhotoCapture` | `.../files/*.kt` | `classes.dex` | activity class loader | `files.rs:38-40` |
| `rs.iced.files.FileProvider` | `.../files/FileProvider.kt` | `classes.dex` | ContentProvider component (no JNI) | — |
| `rs.iced.notify.NotificationBridge`, `ActionReceiver` | `.../notify/*.kt` | `classes.dex` | activity class loader | `notify.rs:58-60` |
| `rs.iced.system.ConfigurationBridge`, `SystemBridge`, `HingeBridge` | `.../system/*.kt` | `classes.dex` | activity class loader | `configuration.rs:26`, `system.rs:44` |
| `rs.iced.service.AudioService` | `.../service/AudioService.kt` | `classes.dex` | Service component + static calls | `service.rs:41`, `media.rs:49` |
| `rs.iced.ime.ImeBridge` | `.../ime/ImeBridge.java` | `classes.dex` | application class loader (`dex.rs`) | `ime.rs` |
| `rs.iced.ime.SystemUiBridge` | `.../ime/SystemUiBridge.java` | `classes.dex` | application class loader (`dex.rs`) | `system_ui.rs` |
| `rs.iced.ime.PlatformBridge` | `.../ime/PlatformBridge.java` | `classes.dex` | application class loader (`dex.rs`) | `platform.rs` |

Every bridge is a normal class of the application DEX; Gradle compiles the
sources under `winit/android/classes-src` once and the loader resolves them by
name. All three `rs.iced.ime` classes keep that package even though their names
name different concerns.

All classes are resolved through the activity's class loader, never through
`FindClass` on the native thread: a native thread does not see the application
class loader (for example `accessibility.rs` and `dex.rs`).

## 2. Thread ownership

Three threads matter:

- **Java main (UI) thread** — runs every `Activity` callback and every
  `Window`/`View` mutation.
- **Rust event-loop thread** — runs `android_main`, drains platform events and
  calls the bridges.
- **Framework threads** — e.g. the accessibility service or `ActionReceiver`
  broadcast; they only write queues.

Rules:

1. **The UI thread owns views.** `Window`/`View` writes from the Rust thread
   raise `CalledFromWrongThreadException` (`system_ui.rs:10-14`,
   `SystemUiBridge.java:12-31`). Post the work with
   `Activity.runOnUiThread(Runnable)`: `ImeBridge.java:10`,
   `SystemUiBridge.java:12-31`, `PlatformBridge.java:15-29`.
2. **System-service calls may run on the calling thread.** `PlatformBridge`
   calls vibration, notifications, permission checks and the launch intent
   directly; only Activity/Window work is posted (`PlatformBridge.java:19-29`).
3. **The Activity event queue is single-writer/single-reader.** The main thread
   is the only writer; Rust is the only reader through `pollEvent()`
   (`IcedActivity.kt:40-47`). `ConcurrentLinkedQueue` carries the hand-off, an
   `Event` is fully populated before it is enqueued and never mutated afterwards,
   and no JNI lock spans both sides (`activity.rs:26`).
4. **Reads are direct only when the framework does not guard them.**
   `View.getRootWindowInsets()` is a plain read (`system_ui.rs:13-14`); anything
   the framework documents as UI-thread-only goes through a posted runnable.
5. **No blocking on the UI thread.** Rust posts an action and returns; a native
   method (`ImeBridge.nativeRun`) runs on the UI thread and drains the queue
   (`ImeBridge.java:30`, `ime.rs:423`).

## 3. The activity re-read rule

`activity_as_ptr()` is re-read on **every** call; the `JObject` is never cached:

```rust
// winit/src/android/activity.rs:843
fn activity(app: &AndroidApp) -> Option<JObject<'static>> {
    let activity = app.activity_as_ptr();
    if activity.is_null() { None } else { /* borrow for this call only */ }
}
```

Android recreates the `Activity` after the app returns from the background; a
cached `JObject` would target a destroyed activity. Every module follows the
rule (16 files call `activity_as_ptr`), and `reset_for_reentry()` drops the
per-activity state — activity queue, IME editor, system-UI handles — before the
recreated activity initializes (`winit/src/lib.rs:214-216`,
`activity.rs:162`, `ime.rs:35-45`).

Only two kinds of references outlive a call: a `GlobalRef` to a **class** and a
`GlobalRef` to the posted **Runnable** singleton (`ime.rs:97`,
`accessibility.rs:30`). Neither aliases Activity state.

## 4. How errors cross

`PlatformError` has exactly two shapes (`error.rs:20`):

| Condition | Rust result | Where |
|---|---|---|
| Bridge not initialized, or no activity | `NotRunning` | `activity.rs:796`, each bridge's `init`-guarded getters |
| JNI call fails, method missing, Java throws, platform rejects | `Rejected("<operation> failed: <jni error kind>")` | `activity.rs:1104`, `error.rs:20` |
| Platform returns a non-error code (e.g. `RESULT_CANCELED`) | normal return carrying the code | `activity.rs:82` |
| Bridge cannot reach the system while handling a callback | `EVENT_FAILURE` (type 7) with `text` | `android_protocol.rs:26-27`, `IcedActivity.kt:83` |

Rules:

1. **Describe, then clear, a pending exception.** A failed JNI call leaves a
   Java exception pending, and a pending exception fails every later JNI call on
   that thread. `describe_failure` writes the throwable to logcat and clears it
   (`activity.rs:1145`; the rule is stated once in `error.rs:8`).
2. **Never let a JNI failure abort the event loop.** `drain()` logs and returns
   an empty vector (`activity.rs:293`); `init` failures leave the bridge
   uninitialized and log once (`ime.rs:48`,
   `accessibility.rs:41`).
3. **`NotRunning` is retryable, `Rejected` is a refusal** (`error.rs:16`).
   `Display` strings are user-facing and stable (`error.rs:33`).
4. A denied `POST_NOTIFICATIONS` is not an error; the platform silently drops
   the notification (`notify.rs:234`).

## 5. How strings, arrays and scalars cross

All values are copied into owned Rust values inside one local reference frame;
no `JObject` outlives the call.

| Rust type | Java/JNI | Read | Write | Null handling |
|---|---|---|---|---|
| `String` | `Ljava/lang/String;` | `env.get_string` (`activity.rs:946`) | `env.new_string` | `null` → `None` |
| `Vec<String>` | `[Ljava/lang/String;` | element loop (`activity.rs:972`) | `new_string_array` (`activity.rs:1060`) | `null` → empty; a null element → `""` so indices stay aligned with `granted` (`:1006`) |
| `Vec<bool>` | `[Z` | bulk region read (`activity.rs:1024`) | boolean array | `null` → empty |
| bytes | `[B` | `byte_array_from_slice` / region read | byte array | n/a |
| `i32`, `i64`, `f32`, `bool` | `I`, `J`, `F`, `Z` | `int_field` / `long` / `float_field` / `boolean_field` (`activity.rs:892`) | `JValue` | defaults documented per event |

Encoding rules:

- A Java `String` is UTF-16; the JNI boundary uses modified UTF-8. Rust always
  copies to an owned UTF-8 `String`.
- Java-reported text indices (`getSelectionStart`, composing spans) are **UTF-16
  code units**, not Rust byte offsets. They are converted with
  `utf16_to_byte` before slicing (`winit/src/ime_text.rs:75-84`). Mixing the two
  index spaces corrupts supplementary characters.
- Local frame capacity is 16 in `activity.rs:59` and 24 in `system_ui.rs:35`.
  The activity drain uses one frame **per record**, because the queue can hold
  more records than one frame has slots (`activity.rs:315`).

## 6. Wire formats

### 6.1 Activity event record (Java → Rust, pull)

`pollEvent()` returns one `rs.iced.activity.IcedActivity$Event` per call, or
`null` when the queue is empty (`activity.rs:356`). The record is read by
field **name and signature**, never by position (`activity.rs:381`):

| Field | Java type | Meaning |
|---|---|---|
| `type` | `I` | one of `EVENT_*` (see §7) |
| `requestCode` | `I` | echoed request code |
| `resultCode` | `I` | `Activity.RESULT_*` for result events |
| `data` | `String?` | result URI, deep link or `EXTRA_STREAM` URI |
| `text` | `String?` | shared text, `EXTRA_TEXT` or failure message |
| `mime` | `String?` | intent MIME type |
| `flags` | `I` | intent flags of an activity result |
| `permissions` | `String[]?` | requested permissions |
| `granted` | `boolean[]?` | grant state, index-aligned with `permissions` |
| `uris` | `String[]?` | every stream URI of a multi-file share |
| `flag` | `Z` | PiP state **and** multi-window state, per event kind |
| `level` | `I` | `TRIM_MEMORY_*` level |
| `x`, `y` | `F` | drop position, physical pixels |

The Java field list and the "read by name" rule are documented at
`IcedActivity.kt:268`. `flag` is read twice, once as
`in_picture_in_picture` and once as `in_multi_window`
(`activity.rs:407`). Records are FIFO; nothing is coalesced. An unknown
`type` is logged and skipped (`activity.rs:389`).

### 6.2 Accessibility snapshot (Rust → Java push; actions pulled back)

- Serialization: fields separated by `0x1f`, records by `0x1e`, eleven fields
  per record in order `id, role, label, value, left, top, right, bottom,
  checked, enabled, focused` (`accessibility.rs:21-23`,
  `AccessibilityBridge.kt:23`).
- `checked` is `-1` when the role has no checked state, else `0`/`1`;
  `enabled`/`focused` are `0`/`1`. Bounds are logical window coordinates;
  Java converts to screen pixels because only the view knows its position and
  density.
- The payload is published after a draw; an identical payload is not sent twice
  (`accessibility.rs:33`), and Java discards it when no accessibility service
  is active.
- Actions are recorded by Java and polled by Rust: `takeClick()` returns
  `"x,y"` (`accessibility.rs:220`), `takeScroll()` returns `"x,y,dy"`
  (`:320`), `takeText()` returns the replacement text (`:432`). Rust replays
  click/scroll through its normal pointer/wheel pipeline and text through the
  IME commit path.

### 6.3 Input method (Java → Rust, poll)

- The bridge creates the hidden `EditText` on the UI thread (`ime.rs:624`); Rust
  calls `getText()`, `getSelectionStart/End` and `BaseInputConnection
  .getComposingSpanStart/End` (`ime.rs:375`).
- Text is translated from "whole editor content" to incremental iced events by
  `ime_text::translate` (`ime.rs:458`, `winit/src/ime_text.rs:14-73`).
- Poll period is 33 ms while a field is focused (`ime.rs:22-23`), scheduled from
  `about_to_wait` (`winit/src/lib.rs:505-506`).
- UI work is queued as `UiAction` and posted as one runnable (`ime.rs:423`,
  `:479`).

### 6.4 Method-per-call bridges

Most bridges expose one method per platform operation, with scalar/String/array
parameters and a `void`, `int`, `String` or `boolean` return. There is no shared
mutable state except what the class documents (for example
`PlatformBridge`'s pending window fields, guarded by the instance monitor;
`PlatformBridge.java:25-29`). Request codes are caller-supplied and echoed
unchanged; the Kotlin side does not validate them.

## 7. Constants that must match

| Constant | Kotlin | Rust |
|---|---|---|
| `EVENT_ACTIVITY_RESULT` | 1 (`IcedActivity.kt:56`) | 1 (`android_protocol.rs:15`) |
| `EVENT_PERMISSION_RESULT` | 2 (`:59`) | 2 (`:17`) |
| `EVENT_NEW_INTENT` | 3 (`:62`) | 3 (`:19`) |
| `EVENT_PICTURE_IN_PICTURE` | 4 (`:65`) | 4 (`:21`) |
| `EVENT_CONFIGURATION(_CHANGED)` | 5 (`:68`) | 5 (`:23`) |
| `EVENT_BACK` | 6 (`:80`) | 6 (`:25`) |
| `EVENT_FAILURE` | 7 (`:83`) | 7 (`:27`) |
| `EVENT_RESUMED` | 8 (`:86`) | 8 (`:29`) |
| `EVENT_MULTI_WINDOW` | 9 (`:89`) | 9 (`:32`) |
| `EVENT_TRIM_MEMORY` | 10 (`:92`) | 10 (`:35`) |
| `EVENT_DRAG_DROP` | 11 (`:95`) | 11 (`:37`) |

Failure modes and traps:

- A changed number on one side is not a compile error. `from_type` returns
  `None` and the record is logged and dropped — the event disappears silently
  from the application's point of view (`android_protocol.rs:8-10`, `:71-86`).
- `RESULT_OK = -1` and `RESULT_CANCELED = 0` are Android's `Activity` result
  codes (`activity.rs:76-82`). Do **not** compare them with `IcedActivity.kt`'s
  private `RESULT_OK = 0`, `RESULT_NO_RESOLVER = -1`,
  `RESULT_NOT_PERSISTABLE = -2`: those are the return codes of
  `persistUriPermission`, a different namespace (`IcedActivity.kt:114`,
  `:700-730`).
- Request codes `1001..1006` are Rust constants (`activity.rs:85`) passed
  through as arguments; Kotlin only echoes them.
- Class-name strings in Rust and the Kotlin/Java `package` declarations are the
  same ABI. Renaming either side breaks the lookup at runtime.

## 8. Change checklist

1. Renamed or added a bridge member? Change both sides, rebuild the DEX, and
   keep the class inside the pinned allowlist (ADR 0002).
2. Added a nested class to a `classes.dex` component? Add it to
   `$pinnedActivityDescriptors` or the build fails.
3. Added an `EVENT_*` kind? Add both constants, both enum mappings, a protocol
   unit test, and a reader for any new field.
4. Added a field to `Event`? Use `@JvmField`, append it (do not renumber
   existing fields), and extend `read_event`.
5. Need an Activity/Window write from Rust? Post a runnable; do not call it
   directly.
6. Need Activity state? Re-read `activity_as_ptr()`; do not cache it.
7. New JNI call path? Clear the pending exception on failure and map it to
   `Rejected`.

## 9. Verification

```powershell
cargo check -p iced_winit --target aarch64-linux-android --no-default-features
cargo test -p iced_winit --lib --no-default-features   # protocol mapping tests
powershell -NoProfile -ExecutionPolicy Bypass -File winit\android\build-classes-dex.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File tools\android-audit.ps1
```

`tools/android-audit.ps1` reads the packaged artifact (manifest, DEX, native
libraries, signature) and is the check that the installed APK still contains the
expected classes; on-device logcat and the evidence in `artifacts/` cover the
calls themselves.
