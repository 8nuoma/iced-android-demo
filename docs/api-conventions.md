# API conventions for `iced::android`

The Android surface follows the platform's own vocabulary so an Android
developer can map a call to the framework method without a translation table.
These are API-shape rules, not code-style rules.

## Rules

1. **Names mirror the framework.** A wrapper keeps the framework method's name:
   `set_requested_orientation` (`Activity.setRequestedOrientation`),
   `enter_picture_in_picture_mode` (`Activity.enterPictureInPictureMode`),
   `check_self_permission` (`Context.checkSelfPermission`),
   `request_permissions` (`Activity.requestPermissions`),
   `notify`, `cancel`, `cancel_all` (`NotificationManager`), `take_picture`
   (`MediaStore.ACTION_IMAGE_CAPTURE`).
2. **Callbacks keep the callback name.** Platform events are named after the
   method the platform called: `OnActivityResult`,
   `OnRequestPermissionsResult`, `OnNewIntent`,
   `OnPictureInPictureModeChanged`, `OnMultiWindowModeChanged`, `OnTrimMemory`,
   `OnConfigurationChanged`, `OnBackPressed`, `OnResume`.
3. **Constants keep the platform name and value.** `RESULT_OK` is `-1`,
   `RESULT_CANCELED` is `0`, `RESULT_FIRST_USER` is `1`, `PERMISSION_GRANTED`
   is `0`, `PERMISSION_DENIED` is `-1`, `IMPORTANCE_*` are `0..4` with
   `IMPORTANCE_UNSPECIFIED` at `-1000`, `UI_MODE_NIGHT_*` are `0x10`/`0x20`,
   `SCREEN_ORIENTATION_*` are `1`/`0`/`-1`.
4. **Boolean accessors** read as predicates: `is_*`, `has_*`, `should_*`.
   Mutators are `set_*`; there is no `get_*` prefix, because Rust getters are
   properties.
5. **One canonical name per operation.** The older polling helpers kept a
   distinct name (`request_permissions` used to poll, the event-based call was
   `request_permissions_with_result`); the event-based call now owns the
   framework name and the polling one is gone.
6. **Rust shapes where the platform throws.** Android raises exceptions; this
   surface returns `Result<_, PlatformError>` and documents the failure modes
   under `# Errors`. Callback results are delivered as queue events, not
   listeners, because the runtime owns one event loop.

## Renames applied

| Before | After | Platform equivalent |
| --- | --- | --- |
| `request_permissions_with_result` | `request_permissions` | `Activity.requestPermissions` |
| `notify_with` | `notify` | `NotificationManager.notify` |
| `cancel_all_notifications` | `cancel_all` | `NotificationManager.cancelAll` |
| `cancel_notification` | `cancel` | `NotificationManager.cancel` |
| `platform::notify` | `notify_simple` | `NotificationManager.notify` (minimal) |
| `set_orientation` | `set_requested_orientation` | `Activity.setRequestedOrientation` |
| `keep_screen_on` | `set_keep_screen_on` | `WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON` |
| `capture_photo` | `take_picture` | `MediaStore.ACTION_IMAGE_CAPTURE` |
| `enter_picture_in_picture` | `enter_picture_in_picture_mode` | `Activity.enterPictureInPictureMode` |
| `PlatformEvent::ActivityResult` | `PlatformEvent::OnActivityResult` | `onActivityResult` |
| `PlatformEvent::PermissionResult` | `PlatformEvent::OnRequestPermissionsResult` | `onRequestPermissionsResult` |
| `PlatformEvent::NewIntent` | `PlatformEvent::OnNewIntent` | `onNewIntent` |
| `PlatformEvent::PictureInPicture` | `PlatformEvent::OnPictureInPictureModeChanged` | `onPictureInPictureModeChanged` |
| `PlatformEvent::MultiWindow` | `PlatformEvent::OnMultiWindowModeChanged` | `onMultiWindowModeChanged` |
| `PlatformEvent::TrimMemory` | `PlatformEvent::OnTrimMemory` | `onTrimMemory` |
| `PlatformEvent::ConfigurationChanged` | `PlatformEvent::OnConfigurationChanged` | `onConfigurationChanged` |
| `PlatformEvent::Back` | `PlatformEvent::OnBackPressed` | `onBackPressed` |
| `PlatformEvent::Resumed` | `PlatformEvent::OnResume` | `onResume` |

## Added constants and helpers

- `RESULT_FIRST_USER`, `PERMISSION_GRANTED`, `PERMISSION_DENIED`.
- `IMPORTANCE_NONE` … `IMPORTANCE_HIGH`, `IMPORTANCE_UNSPECIFIED`; the
  notification spec now takes the platform values instead of the private `-1`
  marker.
- `UI_MODE_NIGHT_NO`, `UI_MODE_NIGHT_YES`, `UI_MODE_NIGHT_MASK`, and
  `night_mode()` returning `NightMode::{No, Yes, Undefined}`.
- `SCREEN_ORIENTATION_PORTRAIT`, `SCREEN_ORIENTATION_LANDSCAPE`,
  `SCREEN_ORIENTATION_UNSPECIFIED`.
- `check_self_permission(name) -> i32` in addition to the tri-state
  `permission_state`.
