//! Android system utilities: toasts, settings, battery and network status,
//! device info, haptics, display controls and the HTML clipboard.
//!
//! `SystemBridge` is in the APK root `classes.dex`, unreachable through
//! `JNIEnv::find_class`; resolve it via the activity's class loader. Toast and
//! `View` calls post to the UI thread; the rest run on the calling thread.
#![allow(unsafe_code)]

use std::sync::{Mutex, OnceLock};

use jni::objects::{
    GlobalRef, JClass, JDoubleArray, JIntArray, JObject, JObjectArray, JString,
    JValue,
};
use jni::{JNIEnv, JavaVM};

use winit::platform::android::activity::AndroidApp;

use crate::android::error::PlatformError;
use crate::android::jni::{
    Failure, attach, clear_exception, describe_failure, new_string,
};

const SYSTEM_CLASS: &str = "rs.iced.system.SystemBridge";

const LOCAL_FRAME_CAPACITY: i32 = 24;

const API_NAVIGATION_BAR_CONTRAST: i32 = 29;

// Page codes shared with SystemBridge.openSettings.
const PAGE_WIFI: i32 = 0;
const PAGE_BLUETOOTH: i32 = 1;
const PAGE_LOCATION: i32 = 2;
const PAGE_DISPLAY: i32 = 3;
const PAGE_NOTIFICATION: i32 = 4;
const PAGE_SOUND: i32 = 5;
const PAGE_AIRPLANE: i32 = 6;
const PAGE_DATA_USAGE: i32 = 7;
const PAGE_APP_DETAILS: i32 = 8;

// Kind codes shared with SystemBridge.requestHaptic.
const HAPTIC_LIGHT: i32 = 0;
const HAPTIC_MEDIUM: i32 = 1;
const HAPTIC_HEAVY: i32 = 2;
const HAPTIC_SELECTION: i32 = 3;

// Result codes shared with SystemBridge.
const RESULT_OK: i32 = 0;
const RESULT_SERVICE_UNAVAILABLE: i32 = -2;
const RESULT_UNAVAILABLE_TARGET: i32 = -3;
const RESULT_DENIED: i32 = -4;

// Transport codes shared with SystemBridge.networkStatus.
const NETWORK_KIND_NONE: i32 = 0;
const NETWORK_KIND_WIFI: i32 = 1;
const NETWORK_KIND_CELLULAR: i32 = 2;
const NETWORK_KIND_ETHERNET: i32 = 3;
const NETWORK_KIND_OTHER: i32 = 4;

// WindowManager.LayoutParams.BRIGHTNESS_OVERRIDE_NONE.
const BRIGHTNESS_OVERRIDE_NONE: f32 = -1.0;

static BRIDGE: Mutex<Option<Bridge>> = Mutex::new(None);
static UI_BRIDGE: Mutex<Option<GlobalRef>> = Mutex::new(None);
static SDK_INT: OnceLock<i32> = OnceLock::new();

struct Bridge {
    vm: JavaVM,
    app: AndroidApp,
}

/// System settings pages `open_settings` accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsPage {
    /// Wi-Fi picker.
    Wifi,
    /// Bluetooth picker.
    Bluetooth,
    /// Location source switch.
    Location,
    /// Display settings.
    Display,
    /// This app's notification settings.
    Notification,
    /// Sound and vibration settings.
    Sound,
    /// Airplane mode switch.
    Airplane,
    /// Mobile data usage.
    DataUsage,
    /// This app's system details page.
    AppDetails,
}

impl SettingsPage {
    fn code(self) -> i32 {
        match self {
            Self::Wifi => PAGE_WIFI,
            Self::Bluetooth => PAGE_BLUETOOTH,
            Self::Location => PAGE_LOCATION,
            Self::Display => PAGE_DISPLAY,
            Self::Notification => PAGE_NOTIFICATION,
            Self::Sound => PAGE_SOUND,
            Self::Airplane => PAGE_AIRPLANE,
            Self::DataUsage => PAGE_DATA_USAGE,
            Self::AppDetails => PAGE_APP_DETAILS,
        }
    }
}

/// Haptic feedback strength.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HapticKind {
    /// Lightest tick; hover or focus.
    Light,
    /// Key press.
    Medium,
    /// Long press.
    Heavy,
    /// Selection change.
    Selection,
}

impl HapticKind {
    fn code(self) -> i32 {
        match self {
            Self::Light => HAPTIC_LIGHT,
            Self::Medium => HAPTIC_MEDIUM,
            Self::Heavy => HAPTIC_HEAVY,
            Self::Selection => HAPTIC_SELECTION,
        }
    }
}

/// Battery state from the sticky battery broadcast.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BatteryStatus {
    /// Charge fraction in `0.0..=1.0`.
    pub level: f32,
    /// Charging or full.
    pub charging: bool,
    /// Celsius; `None` when the platform reports `i32::MIN` for unknown.
    pub temperature_c: Option<f32>,
}

/// Transport of the active network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkKind {
    /// No active network.
    None,
    /// Wi-Fi.
    Wifi,
    /// Cellular.
    Cellular,
    /// Ethernet.
    Ethernet,
    /// Unclassified transport, e.g. VPN.
    Other,
}

/// State of the active network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NetworkStatus {
    /// Transport of the active network.
    pub kind: NetworkKind,
    /// Billed as metered.
    pub metered: bool,
    /// Whether an active network exists.
    pub connected: bool,
}

/// Static information about the running device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    /// `Build.MODEL`.
    pub model: String,
    /// `Build.MANUFACTURER`.
    pub manufacturer: String,
    /// `Build.SUPPORTED_ABIS[0]`.
    pub abi: String,
    /// `Build.VERSION.SDK_INT`.
    pub sdk: i32,
}

pub(crate) fn init(app: AndroidApp) {
    // SAFETY: the VM pointer is owned by winit and lives for the process.
    let vm = match unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) } {
        Ok(vm) => vm,
        Err(error) => {
            log::error!("Android system: cannot use the Java VM: {error}");
            return;
        }
    };

    let mut env = match vm.attach_current_thread() {
        Ok(env) => env,
        Err(error) => {
            log::error!(
                "Android system: cannot attach the main thread: {error}"
            );
            return;
        }
    };

    if app.activity_as_ptr().is_null() {
        log::error!("Android system: activity is not available");
        return;
    }

    // SAFETY: the activity handle is borrowed for this call; the app is
    // re-read after a recreation.
    let activity = unsafe { JObject::from_raw(app.activity_as_ptr().cast()) };

    let bridge = match load_bridge(&mut env, &activity) {
        Ok(bridge) => bridge,
        Err(error) => {
            clear_exception(&mut env, "load the system bridge");
            log::error!("Android system: cannot load the bridge: {error}");
            return;
        }
    };

    drop(env);

    match BRIDGE.lock() {
        Ok(mut slot) => {
            *slot = Some(Bridge { vm, app });
        }
        Err(_) => {
            log::error!("Android system: the bridge lock is poisoned");
            return;
        }
    }

    match UI_BRIDGE.lock() {
        Ok(mut slot) => {
            *slot = Some(bridge);
        }
        Err(_) => {
            log::error!("Android system: the bridge object lock is poisoned");
            return;
        }
    }

    log::info!("Android system: bridge ready");
}

/// Queues the toast on the Java main thread; `Toast` needs a `Looper`,
/// which the event-loop thread lacks.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when the activity is gone or the platform cannot
/// post the toast.
pub fn show_toast(text: &str) -> Result<(), PlatformError> {
    post("show a toast", |env, bridge, activity| {
        let text = new_string(env, text, "the toast text")?;

        call_void(
            env,
            bridge.as_obj(),
            "requestToast",
            "(Landroid/app/Activity;Ljava/lang/String;)V",
            &[JValue::Object(activity), JValue::Object(&text)],
        )
    })
}

/// Starts the settings activity with `FLAG_ACTIVITY_NEW_TASK`; it does
/// not belong to the iced task.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when the activity is gone or no settings
/// activity handles the page.
pub fn open_settings(page: SettingsPage) -> Result<(), PlatformError> {
    let code = direct("open a settings page", |env, bridge, activity| {
        call_int(
            env,
            bridge.as_obj(),
            "openSettings",
            "(Landroid/app/Activity;I)I",
            &[JValue::Object(activity), JValue::Int(page.code())],
        )
    })?;

    map_code(code, "open the settings page")
}

/// `0..180` degrees, 0 folded; `None` without a hinge sensor or a reading.
pub fn hinge_angle() -> Option<f32> {
    let angle =
        match direct("read the hinge angle", |env, bridge, _activity| {
            let value = env
                .call_method(bridge.as_obj(), "hingeAngle", "()F", &[])
                .map_err(|error| {
                    describe_failure(env, "SystemBridge.hingeAngle", error)
                })?
                .f()
                .map_err(|error| {
                    describe_failure(env, "SystemBridge.hingeAngle", error)
                })?;

            Ok(value)
        }) {
            Ok(angle) => angle,
            Err(error) => {
                log::warn!(
                    "Android system: cannot read the hinge angle: {error}"
                );

                return None;
            }
        };

    if angle < 0.0 { None } else { Some(angle) }
}

/// `None` when there is no battery intent or the level extras are missing;
/// a non-finite temperature is `None`.
pub fn battery_status() -> Option<BatteryStatus> {
    let values =
        match direct("read the battery status", |env, bridge, activity| {
            let array = call_object(
                env,
                bridge.as_obj(),
                "batteryStatus",
                "(Landroid/app/Activity;)[D",
                &[JValue::Object(activity)],
            )?;

            read_doubles(env, array, "the battery status")
        }) {
            Ok(values) => values,
            Err(error) => {
                log::warn!(
                    "Android system: cannot read the battery status: {error}"
                );

                return None;
            }
        };

    let values = values?;

    let [level, temperature, charging] = values.as_slice() else {
        log::warn!(
            "Android system: the battery status has {} fields instead of 3",
            values.len()
        );

        return None;
    };

    Some(BatteryStatus {
        level: *level as f32,
        charging: *charging != 0.0,
        temperature_c: temperature.is_finite().then_some(*temperature as f32),
    })
}

/// Needs `ACCESS_NETWORK_STATE`; a denied or failed query is `None`.
pub fn network_status() -> Option<NetworkStatus> {
    let values =
        match direct("read the network status", |env, bridge, activity| {
            let array = call_object(
                env,
                bridge.as_obj(),
                "networkStatus",
                "(Landroid/app/Activity;)[I",
                &[JValue::Object(activity)],
            )?;

            read_ints(env, array, "the network status")
        }) {
            Ok(values) => values,
            Err(error) => {
                log::warn!(
                    "Android system: cannot read the network status: {error}"
                );

                return None;
            }
        };

    let values = values?;

    let [kind, metered, connected] = values.as_slice() else {
        log::warn!(
            "Android system: the network status has {} fields instead of 3",
            values.len()
        );

        return None;
    };

    Some(NetworkStatus {
        kind: network_kind(*kind),
        metered: *metered != 0,
        connected: *connected != 0,
    })
}

/// A failed read yields empty strings and the last known API level.
pub fn device_info() -> DeviceInfo {
    match read_device_info() {
        Ok(info) => info,
        Err(error) => {
            log::warn!(
                "Android system: cannot read the device information: {error}"
            );

            DeviceInfo {
                model: String::new(),
                manufacturer: String::new(),
                abi: String::new(),
                sdk: sdk_int().unwrap_or(0),
            }
        }
    }
}

/// Posts through the decor `View`; API 26 has no `VIRTUAL_KEY`.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when the device has no vibrator or the view
/// cannot perform the effect.
pub fn haptic_feedback(kind: HapticKind) -> Result<(), PlatformError> {
    post("perform a haptic feedback", |env, bridge, activity| {
        call_void(
            env,
            bridge.as_obj(),
            "requestHaptic",
            "(Landroid/app/Activity;I)V",
            &[JValue::Object(activity), JValue::Int(kind.code())],
        )
    })
}

/// `Some` sets the window brightness only; `None` restores the system setting.
///
/// # Errors
///
/// [`PlatformError::Rejected`] for a level outside `0.0..=1.0`,
/// `NotRunning` before init.
pub fn set_screen_brightness(level: Option<f32>) -> Result<(), PlatformError> {
    let value = match level {
        None => BRIGHTNESS_OVERRIDE_NONE,
        Some(value) if value.is_finite() && (0.0..=1.0).contains(&value) => {
            value
        }
        Some(_) => {
            return Err(PlatformError::Rejected(String::from(
                "the screen brightness must be within 0.0..=1.0",
            )));
        }
    };

    post("set the screen brightness", |env, bridge, activity| {
        call_void(
            env,
            bridge.as_obj(),
            "requestBrightness",
            "(Landroid/app/Activity;F)V",
            &[JValue::Object(activity), JValue::Float(value)],
        )
    })
}

/// Sets `FLAG_SECURE`, which also hides the window from the recents thumbnail.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when the window is not ready or the platform
/// rejects the flag change.
pub fn set_secure_window(enabled: bool) -> Result<(), PlatformError> {
    post(
        "configure the secure window flag",
        |env, bridge, activity| {
            call_void(
                env,
                bridge.as_obj(),
                "requestSecureWindow",
                "(Landroid/app/Activity;Z)V",
                &[JValue::Object(activity), JValue::Bool(enabled as u8)],
            )
        },
    )
}

/// Navigation bar only; API 26-29 read-modify-writes the legacy flag,
/// keeping the system UI bridge's edge-to-edge bits.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when the window is not ready.
pub fn set_navigation_bar_dark_icons(dark: bool) -> Result<(), PlatformError> {
    post(
        "set the navigation bar icon appearance",
        |env, bridge, activity| {
            call_void(
                env,
                bridge.as_obj(),
                "requestNavigationBarIcons",
                "(Landroid/app/Activity;Z)V",
                &[JValue::Object(activity), JValue::Bool(dark as u8)],
            )
        },
    )
}

/// API 29+; checked before posting, so a caller sees the refusal.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when the window is not ready.
pub fn set_navigation_bar_contrast(
    enforced: bool,
) -> Result<(), PlatformError> {
    let sdk = sdk_int()?;

    if sdk < API_NAVIGATION_BAR_CONTRAST {
        return Err(PlatformError::Rejected(format!(
            "set_navigation_bar_contrast requires API {} or later (running API {sdk})",
            API_NAVIGATION_BAR_CONTRAST
        )));
    }

    post(
        "set the navigation bar contrast enforcement",
        |env, bridge, activity| {
            call_void(
                env,
                bridge.as_obj(),
                "requestNavigationBarContrast",
                "(Landroid/app/Activity;Z)V",
                &[JValue::Object(activity), JValue::Bool(enforced as u8)],
            )
        },
    )
}

/// A hint: the platform picks the closest mode and may ignore it. Re-posts
/// until the decor view is attached, so a call from `update` applies.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when the display refuses the rate.
pub fn set_preferred_refresh_rate(rate: f32) -> Result<(), PlatformError> {
    if !rate.is_finite() || rate <= 0.0 {
        return Err(PlatformError::Rejected(String::from(
            "the preferred refresh rate must be a positive finite number",
        )));
    }

    post(
        "request a preferred refresh rate",
        |env, bridge, activity| {
            call_void(
                env,
                bridge.as_obj(),
                "requestRefreshRate",
                "(Landroid/app/Activity;F)V",
                &[JValue::Object(activity), JValue::Float(rate)],
            )
        },
    )
}

/// Plain-text sibling of `read_clipboard_html`.
pub fn read_clipboard_text() -> Option<String> {
    crate::android::clipboard::read()
}

/// `None` when empty, no HTML, denied or uninitialized; Android 10+ allows
/// a clipboard read only from the focused app, and Java logs denials.
pub fn read_clipboard_html() -> Option<String> {
    match direct("read the clipboard HTML", |env, bridge, activity| {
        let value = call_object(
            env,
            bridge.as_obj(),
            "readClipboardHtml",
            "(Landroid/app/Activity;)Ljava/lang/String;",
            &[JValue::Object(activity)],
        )?;

        string_of(env, value, "the clipboard HTML")
    }) {
        Ok(html) => html,
        Err(error) => {
            log::warn!(
                "Android system: cannot read the clipboard HTML: {error}"
            );

            None
        }
    }
}

/// Carries `html` and `plain`, so a receiver without HTML still pastes text.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when the clipboard is unavailable or the
/// platform denies the write.
pub fn write_clipboard_html(
    html: &str,
    plain: &str,
) -> Result<(), PlatformError> {
    let code = direct("write the clipboard HTML", |env, bridge, activity| {
        let html = new_string(env, html, "the clipboard HTML")?;
        let plain = new_string(env, plain, "the clipboard text")?;

        call_int(
            env,
            bridge.as_obj(),
            "writeClipboardHtml",
            "(Landroid/app/Activity;Ljava/lang/String;Ljava/lang/String;)I",
            &[
                JValue::Object(activity),
                JValue::Object(&html),
                JValue::Object(&plain),
            ],
        )
    })?;

    map_code(code, "write the clipboard HTML")
}

fn post<F>(operation: &str, configure: F) -> Result<(), PlatformError>
where
    F: for<'local, 'object> FnOnce(
        &mut JNIEnv<'local>,
        &GlobalRef,
        &JObject<'object>,
    ) -> Result<(), Failure>,
{
    let (vm, app) = handles()?;
    let Some(activity) = activity(&app) else {
        return Err(PlatformError::NotRunning);
    };
    let bridge = bridge_object()?;
    let mut env = attach(&vm)?;

    let result = env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| {
        configure(env, &bridge, &activity)?;

        match env.call_method(
            &activity,
            "runOnUiThread",
            "(Ljava/lang/Runnable;)V",
            &[JValue::Object(bridge.as_obj())],
        ) {
            Ok(_) => Ok(()),
            Err(error) => {
                Err(describe_failure(env, "Activity.runOnUiThread", error))
            }
        }
    });

    finish(env, result, operation)
}

fn direct<T, F>(operation: &str, call: F) -> Result<T, PlatformError>
where
    F: for<'local, 'object> FnOnce(
        &mut JNIEnv<'local>,
        &GlobalRef,
        &JObject<'object>,
    ) -> Result<T, Failure>,
{
    let (vm, app) = handles()?;
    let Some(activity) = activity(&app) else {
        return Err(PlatformError::NotRunning);
    };
    let bridge = bridge_object()?;
    let mut env = attach(&vm)?;

    let result = env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| {
        call(env, &bridge, &activity)
    });

    finish(env, result, operation)
}

fn handles() -> Result<(JavaVM, AndroidApp), PlatformError> {
    let Ok(slot) = BRIDGE.lock() else {
        return Err(PlatformError::NotRunning);
    };

    let Some(bridge) = slot.as_ref() else {
        return Err(PlatformError::NotRunning);
    };

    // SAFETY: the VM pointer is owned by winit and lives for the process.
    let vm = unsafe { JavaVM::from_raw(bridge.vm.get_java_vm_pointer()) }
        .map_err(|error| {
            PlatformError::Rejected(format!("cannot use the Java VM: {error}"))
        })?;

    Ok((vm, bridge.app.clone()))
}

fn bridge_object() -> Result<GlobalRef, PlatformError> {
    match UI_BRIDGE.lock() {
        Ok(slot) => slot.as_ref().cloned().ok_or(PlatformError::NotRunning),
        Err(_) => Err(PlatformError::NotRunning),
    }
}

fn activity(app: &AndroidApp) -> Option<JObject<'static>> {
    let activity = app.activity_as_ptr();

    if activity.is_null() {
        None
    } else {
        // SAFETY: the activity handle is borrowed for this call; the app is
        // re-read after a recreation.
        Some(unsafe { JObject::from_raw(activity.cast()) })
    }
}

fn load_bridge(
    env: &mut JNIEnv<'_>,
    activity: &JObject<'_>,
) -> Result<GlobalRef, String> {
    let loader = env
        .call_method(
            activity,
            "getClassLoader",
            "()Ljava/lang/ClassLoader;",
            &[],
        )
        .map_err(|error| error.to_string())?
        .l()
        .map_err(|error| error.to_string())?;

    let name = env
        .new_string(SYSTEM_CLASS)
        .map_err(|error| error.to_string())?;

    let class = env
        .call_method(
            &loader,
            "loadClass",
            "(Ljava/lang/String;)Ljava/lang/Class;",
            &[JValue::Object(&name)],
        )
        .map_err(|error| error.to_string())?
        .l()
        .map_err(|error| error.to_string())?;

    if class.is_null() {
        return Err(format!("{SYSTEM_CLASS} is not in the APK classes"));
    }

    let class = JClass::from(class);

    let runnable = env
        .call_static_method(&class, "runnable", "()Ljava/lang/Runnable;", &[])
        .map_err(|error| error.to_string())?
        .l()
        .map_err(|error| error.to_string())?;

    if runnable.is_null() {
        return Err(format!("{SYSTEM_CLASS}.runnable returned null"));
    }

    env.new_global_ref(runnable)
        .map_err(|error| error.to_string())
}

fn sdk_int() -> Result<i32, PlatformError> {
    if let Some(sdk) = SDK_INT.get() {
        return Ok(*sdk);
    }

    let (vm, _app) = handles()?;
    let mut env = attach(&vm)?;

    let result = env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| {
        read_static_int(env, "android/os/Build$VERSION", "SDK_INT")
    });

    let sdk = finish(env, result, "read the API level")?;

    let _ = SDK_INT.set(sdk);

    Ok(sdk)
}

fn read_device_info() -> Result<DeviceInfo, PlatformError> {
    let (vm, _app) = handles()?;
    let mut env = attach(&vm)?;

    let result = env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| {
        let model = read_static_string(env, "android/os/Build", "MODEL")?;
        let manufacturer =
            read_static_string(env, "android/os/Build", "MANUFACTURER")?;
        let abi = read_first_abi(env)?;
        let sdk = read_static_int(env, "android/os/Build$VERSION", "SDK_INT")?;

        Ok(DeviceInfo {
            model,
            manufacturer,
            abi,
            sdk,
        })
    });

    let info = finish(env, result, "read the device information")?;

    let _ = SDK_INT.set(info.sdk);

    Ok(info)
}

/// A `null` field reads as an empty string.
fn read_static_string(
    env: &mut JNIEnv<'_>,
    class: &str,
    field: &str,
) -> Result<String, Failure> {
    let value = match env.get_static_field(class, field, "Ljava/lang/String;") {
        Ok(value) => value,
        Err(error) => return Err(describe_failure(env, field, error)),
    };

    let object = match value.l() {
        Ok(object) => object,
        Err(error) => return Err(describe_failure(env, field, error)),
    };

    string_of(env, object, field).map(Option::unwrap_or_default)
}

fn read_static_int(
    env: &mut JNIEnv<'_>,
    class: &str,
    field: &str,
) -> Result<i32, Failure> {
    let value = match env.get_static_field(class, field, "I") {
        Ok(value) => value,
        Err(error) => return Err(describe_failure(env, field, error)),
    };

    match value.i() {
        Ok(value) => Ok(value),
        Err(error) => Err(describe_failure(env, field, error)),
    }
}

fn read_first_abi(env: &mut JNIEnv<'_>) -> Result<String, Failure> {
    let value = match env.get_static_field(
        "android/os/Build",
        "SUPPORTED_ABIS",
        "[Ljava/lang/String;",
    ) {
        Ok(value) => value,
        Err(error) => {
            return Err(describe_failure(env, "SUPPORTED_ABIS", error));
        }
    };

    let array = match value.l() {
        Ok(array) => array,
        Err(error) => {
            return Err(describe_failure(env, "SUPPORTED_ABIS", error));
        }
    };

    if array.is_null() {
        return Ok(String::new());
    }

    let array = JObjectArray::from(array);

    let length = match env.get_array_length(&array) {
        Ok(length) => length,
        Err(error) => {
            return Err(describe_failure(env, "SUPPORTED_ABIS", error));
        }
    };

    if length < 1 {
        return Ok(String::new());
    }

    let element = match env.get_object_array_element(&array, 0) {
        Ok(element) => element,
        Err(error) => {
            return Err(describe_failure(env, "SUPPORTED_ABIS", error));
        }
    };

    string_of(env, element, "SUPPORTED_ABIS[0]").map(Option::unwrap_or_default)
}

fn string_of(
    env: &mut JNIEnv<'_>,
    value: JObject<'_>,
    description: &str,
) -> Result<Option<String>, Failure> {
    if value.is_null() {
        return Ok(None);
    }

    match env.get_string(&JString::from(value)) {
        Ok(text) => Ok(Some(String::from(text))),
        Err(error) => Err(describe_failure(env, description, error)),
    }
}

fn read_doubles(
    env: &mut JNIEnv<'_>,
    value: JObject<'_>,
    description: &str,
) -> Result<Option<Vec<f64>>, Failure> {
    if value.is_null() {
        return Ok(None);
    }

    let array = JDoubleArray::from(value);

    let length = match env.get_array_length(&array) {
        Ok(length) => length,
        Err(error) => return Err(describe_failure(env, description, error)),
    };

    if length < 1 {
        return Ok(None);
    }

    let mut buffer = vec![0.0f64; length as usize];

    if let Err(error) = env.get_double_array_region(&array, 0, &mut buffer) {
        return Err(describe_failure(env, description, error));
    }

    Ok(Some(buffer))
}

fn read_ints(
    env: &mut JNIEnv<'_>,
    value: JObject<'_>,
    description: &str,
) -> Result<Option<Vec<i32>>, Failure> {
    if value.is_null() {
        return Ok(None);
    }

    let array = JIntArray::from(value);

    let length = match env.get_array_length(&array) {
        Ok(length) => length,
        Err(error) => return Err(describe_failure(env, description, error)),
    };

    if length < 1 {
        return Ok(None);
    }

    let mut buffer = vec![0i32; length as usize];

    if let Err(error) = env.get_int_array_region(&array, 0, &mut buffer) {
        return Err(describe_failure(env, description, error));
    }

    Ok(Some(buffer))
}

fn network_kind(code: i32) -> NetworkKind {
    match code {
        NETWORK_KIND_NONE => NetworkKind::None,
        NETWORK_KIND_WIFI => NetworkKind::Wifi,
        NETWORK_KIND_CELLULAR => NetworkKind::Cellular,
        NETWORK_KIND_ETHERNET => NetworkKind::Ethernet,
        NETWORK_KIND_OTHER => NetworkKind::Other,
        _ => NetworkKind::Other,
    }
}

fn map_code(code: i32, operation: &str) -> Result<(), PlatformError> {
    match code {
        RESULT_OK => Ok(()),
        RESULT_SERVICE_UNAVAILABLE => Err(PlatformError::Rejected(format!(
            "{operation}: the Android system service is not available"
        ))),
        RESULT_UNAVAILABLE_TARGET => Err(PlatformError::Rejected(format!(
            "{operation}: no activity on this device handles the request"
        ))),
        RESULT_DENIED => Err(PlatformError::Rejected(format!(
            "{operation}: the platform denied the request"
        ))),
        code => Err(PlatformError::Rejected(format!(
            "{operation}: the platform returned code {code}"
        ))),
    }
}

fn call_void(
    env: &mut JNIEnv<'_>,
    target: &JObject<'_>,
    method: &str,
    signature: &str,
    arguments: &[JValue<'_, '_>],
) -> Result<(), Failure> {
    match env.call_method(target, method, signature, arguments) {
        Ok(_) => Ok(()),
        Err(error) => Err(describe_failure(env, method, error)),
    }
}

fn call_object<'local>(
    env: &mut JNIEnv<'local>,
    target: &JObject<'_>,
    method: &str,
    signature: &str,
    arguments: &[JValue<'_, '_>],
) -> Result<JObject<'local>, Failure> {
    let value = match env.call_method(target, method, signature, arguments) {
        Ok(value) => value,
        Err(error) => return Err(describe_failure(env, method, error)),
    };

    match value.l() {
        Ok(object) => Ok(object),
        Err(error) => Err(describe_failure(env, method, error)),
    }
}

fn call_int(
    env: &mut JNIEnv<'_>,
    target: &JObject<'_>,
    method: &str,
    signature: &str,
    arguments: &[JValue<'_, '_>],
) -> Result<i32, Failure> {
    let value = match env.call_method(target, method, signature, arguments) {
        Ok(value) => value,
        Err(error) => return Err(describe_failure(env, method, error)),
    };

    match value.i() {
        Ok(value) => Ok(value),
        Err(error) => Err(describe_failure(env, method, error)),
    }
}

fn finish<T>(
    mut env: jni::AttachGuard<'_>,
    result: Result<T, Failure>,
    operation: &str,
) -> Result<T, PlatformError> {
    match result {
        Ok(value) => Ok(value),
        Err(failure) => {
            // `PushLocalFrame` may leave `OutOfMemoryError` pending.
            clear_exception(&mut env, "the local reference frame");

            Err(PlatformError::Rejected(format!(
                "{operation} failed: {failure}"
            )))
        }
    }
}
