# ADR 0003: Implement the Android IME with a hidden EditText and 33 ms polling

- Status: Accepted
- Date: 2026-12-11
- Deciders: Android port maintainers
- Scope: `winit/src/android/ime.rs`, `winit/src/ime_text.rs`,
  `winit/android/ImeBridge.java`

## Context

winit does not dispatch `WindowEvent::Ime` on Android, and the native-activity
backend exposes no `InputConnection` (`winit/src/android/ime.rs:1-6`). Without a
real view the soft keyboard cannot attach, composing text (pinyin candidates)
cannot be reported, and password fields cannot be configured. The event loop
must keep running on its own thread: only the Java main thread may touch views.

## Decision

- The bridge posts Rust work to the Java main thread through
  `Activity.runOnUiThread` and creates one hidden `EditText` there
  (`winit/android/ImeBridge.java:10`, `winit/src/android/ime.rs:624`).
- The Rust event loop polls while an input field is focused, every 33 ms
  (`winit/src/android/ime.rs:22-23`, `:220`; scheduled in
  `winit/src/lib.rs:505-506`).
- Each poll reads `Editable.toString()`, the selection and the composing span
  (`ime.rs:375`), converts the Java string into an owned Rust `String`
  (`:388`) and diffs it against a mirror plus the last preedit in
  `winit/src/ime_text.rs`, emitting `Preedit` or `Commit` (and backspaces for a
  deleted suffix).
- Java selection/composing indices are UTF-16 code units; `utf16_to_byte`
  converts them to UTF-8 byte offsets before slicing
  (`winit/src/ime_text.rs:75-84`).
- The input purpose maps to `TYPE_CLASS_TEXT` and the password variations
  (`ime.rs:25-30`). Every view mutation is posted to the UI thread
  (`ime.rs:423`); the native thread never touches the editor.

## Consequences

- Typing latency is bounded by the 33 ms poll rather than by keystrokes. The
  timer only runs while a field is active (`ime.rs:210`), so an idle app does
  not wake every frame.
- There is no key-level stream from the IME. Hardware keys and shortcuts follow
  winit's separate path.
- The `EditText` belongs to one activity. `reset_for_reentry` drops the stored
  global reference before a recreated activity installs a fresh helper
  (`ime.rs:35-45`, `winit/src/lib.rs:214-216`).
- `adb shell input text` does not exercise this path on some builds (HANDOFF-ALL.md
  §25.5), so IME acceptance remains manual/on-device.
- Polling can miss an intermediate state if the keyboard changes twice within
  33 ms; the mirror design only needs the final text, so this is acceptable.
