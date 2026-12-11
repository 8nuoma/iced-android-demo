//! Android configuration queries: system theme, font scale, locale and window
//! metrics.
//!
//! A change arrives as `PlatformEvent::ConfigurationChanged`, after which the
//! getters are re-read. A failed query logs and returns the documented default.
#![allow(unsafe_code)]

use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, Ordering};

use jni::objects::{JClass, JObject, JString, JValue, JValueOwned};
use jni::{JNIEnv, JavaVM};

use crate::android::jni::{
    Failure, LOCAL_FRAME_CAPACITY, call_object, clear_exception,
    describe_failure, new_string,
};

use winit::platform::android::activity::AndroidApp;

const BRIDGE_CLASS: &str = "rs.iced.system.ConfigurationBridge";
const ACTIVITY_CLASS: &str = "rs.iced.activity.IcedActivity";
const DEFAULT_FONT_SCALE: f32 = 1.0;
const DEFAULT_LOCALE: &str = "en";
const DEFAULT_GENERATION: i32 = 0;

static BRIDGE: Mutex<Option<Bridge>> = Mutex::new(None);

struct Bridge {
    vm: JavaVM,
    app: AndroidApp,
}

/// `Configuration.UI_MODE_NIGHT_NO`.
pub const UI_MODE_NIGHT_NO: i32 = 0x10;
/// `Configuration.UI_MODE_NIGHT_YES`.
pub const UI_MODE_NIGHT_YES: i32 = 0x20;
/// `Configuration.UI_MODE_NIGHT_MASK`; apply with `&` first.
pub const UI_MODE_NIGHT_MASK: i32 = 0x30;

/// Night mode the user chose, as the platform reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NightMode {
    /// Light theme.
    No,
    /// Dark theme.
    Yes,
    /// The configuration carries neither bit.
    Undefined,
}

/// The system theme the user selected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemTheme {
    /// Light, or no preference.
    Light,
    /// Dark (`UI_MODE_NIGHT_YES`).
    Dark,
}

impl SystemTheme {
    fn from_ui_mode(ui_mode: i32) -> Self {
        if ui_mode & UI_MODE_NIGHT_MASK == UI_MODE_NIGHT_YES {
            Self::Dark
        } else {
            Self::Light
        }
    }
}

/// Last reported theme: 0 none, 1 light, 2 dark.
static LAST_THEME: AtomicU8 = AtomicU8::new(0);

/// winit never reports Android's configuration change as
/// `WindowEvent::ThemeChanged`; the loop polls once per tick and replays it.
pub(crate) fn poll_theme_change() -> Option<SystemTheme> {
    let theme = system_theme();

    let encoded = match theme {
        SystemTheme::Light => 1,
        SystemTheme::Dark => 2,
    };

    let previous = LAST_THEME.swap(encoded, Ordering::Relaxed);

    if previous != encoded {
        log::info!("Android configuration: the system theme is {theme:?}");

        Some(theme)
    } else {
        None
    }
}

/// The next poll after window creation becomes the report the app receives.
pub(crate) fn reset_theme_reported() {
    LAST_THEME.store(0, Ordering::Relaxed);
}

/// Window size in dp, plus the density that converts it to physical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowMetrics {
    /// Width in dp; excludes system bars and any multi-window divider.
    pub width_dp: f32,
    /// Height in dp; excludes system bars and any multi-window divider.
    pub height_dp: f32,
    /// Physical pixels per dp, `DisplayMetrics.density`.
    pub density: f32,
}

pub(crate) fn init(app: AndroidApp) {
    // SAFETY: the VM pointer is owned by winit and lives for the process.
    let vm = match unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) } {
        Ok(vm) => vm,
        Err(error) => {
            log::error!(
                "Android configuration: cannot use the Java VM: {error}"
            );
            return;
        }
    };

    match BRIDGE.lock() {
        Ok(mut slot) => {
            *slot = Some(Bridge { vm, app });

            log::info!("Android configuration: bridge ready");
        }
        Err(_) => {
            log::error!("Android configuration: the bridge lock is poisoned");
        }
    }
}

/// `Configuration.uiMode` user choice, not the drawn theme; re-read after a
/// configuration change.
pub fn system_theme() -> SystemTheme {
    query("read the system theme", |env, activity| {
        let class = load_class(env, activity, BRIDGE_CLASS)?;

        let ui_mode = static_int(
            env,
            &class,
            "uiMode",
            activity,
            "ConfigurationBridge.uiMode",
        )?;

        Ok(SystemTheme::from_ui_mode(ui_mode))
    })
    .unwrap_or_else(|error| {
        log::warn!("Android configuration: {error}");

        SystemTheme::Light
    })
}

/// `Configuration.uiMode` night bits, matching [`UI_MODE_NIGHT_*`].
pub fn night_mode() -> NightMode {
    query("read the night mode", |env, activity| {
        let class = load_class(env, activity, BRIDGE_CLASS)?;

        let ui_mode = static_int(
            env,
            &class,
            "uiMode",
            activity,
            "ConfigurationBridge.uiMode",
        )?;

        Ok(match ui_mode & UI_MODE_NIGHT_MASK {
            UI_MODE_NIGHT_NO => NightMode::No,
            UI_MODE_NIGHT_YES => NightMode::Yes,
            _ => NightMode::Undefined,
        })
    })
    .unwrap_or_else(|error| {
        log::warn!("Android configuration: {error}");

        NightMode::Undefined
    })
}

/// Layout direction the system asks for.
///
/// The runtime mirrors the layout when this is [`LayoutDirection::Rtl`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutDirection {
    /// Left-to-right.
    Ltr,
    /// Right-to-left.
    Rtl,
}

/// A failed read is `Ltr`, the layout the runtime falls back to.
pub fn layout_direction() -> LayoutDirection {
    let direction = query("read the layout direction", |env, activity| {
        let class = load_class(env, activity, BRIDGE_CLASS)?;

        static_int(
            env,
            &class,
            "layoutDirection",
            activity,
            "ConfigurationBridge.layoutDirection",
        )
    });

    match direction {
        // `LAYOUT_DIRECTION_RTL` is 1; 2 is "inherit", which stays LTR.
        Ok(1) => LayoutDirection::Rtl,
        Ok(_) => LayoutDirection::Ltr,
        Err(error) => {
            log::warn!("Android configuration: {error}");

            LayoutDirection::Ltr
        }
    }
}

/// `Configuration.fontScale`; `1.0` when missing, not finite or not positive.
/// Android 14's extra non-linear `TextView` scale is not emulated.
pub fn font_scale() -> f32 {
    let scale = query("read the font scale", |env, activity| {
        let class = load_class(env, activity, BRIDGE_CLASS)?;

        static_float(
            env,
            &class,
            "fontScale",
            activity,
            "ConfigurationBridge.fontScale",
        )
    })
    .unwrap_or_else(|error| {
        log::warn!("Android configuration: {error}");

        DEFAULT_FONT_SCALE
    });

    if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        log::warn!(
            "Android configuration: the platform reported font scale {scale}; \
             using {DEFAULT_FONT_SCALE}"
        );

        DEFAULT_FONT_SCALE
    }
}

/// `Locale.toLanguageTag()` of the first locale; `"en"` when absent.
pub fn locale() -> String {
    match query("read the locale", |env, activity| {
        let class = load_class(env, activity, BRIDGE_CLASS)?;

        static_string(
            env,
            &class,
            "locale",
            activity,
            "ConfigurationBridge.locale",
        )
    }) {
        Ok(Some(tag)) if !tag.is_empty() => tag,
        Ok(_) => {
            log::warn!(
                "Android configuration: the platform reported no locale; \
                 using {DEFAULT_LOCALE:?}"
            );

            String::from(DEFAULT_LOCALE)
        }
        Err(error) => {
            log::warn!("Android configuration: {error}");

            String::from(DEFAULT_LOCALE)
        }
    }
}

/// Per-activity counter from 0; resets when Android recreates the activity.
pub fn configuration_generation() -> i32 {
    query("read the configuration generation", |env, activity| {
        let class = load_class(env, activity, ACTIVITY_CLASS)?;

        match env.is_instance_of(activity, &class) {
            Ok(true) => {}
            Ok(false) => {
                return Err(Failure(format!(
                    "the running activity is not {ACTIVITY_CLASS}, which is \
                     the only activity that counts configuration changes"
                )));
            }
            Err(error) => {
                return Err(describe_failure(
                    env,
                    "JNIEnv.isInstanceOf",
                    error,
                ));
            }
        }

        let value = match env.call_method(
            activity,
            "configurationGeneration",
            "()I",
            &[],
        ) {
            Ok(value) => value,
            Err(error) => {
                return Err(describe_failure(
                    env,
                    "IcedActivity.configurationGeneration",
                    error,
                ));
            }
        };

        value.i().map_err(|error| {
            describe_failure(env, "IcedActivity.configurationGeneration", error)
        })
    })
    .unwrap_or_else(|error| {
        log::warn!("Android configuration: {error}");

        DEFAULT_GENERATION
    })
}

/// `None` on failure or while the window has no area. Re-read after `Resized`:
/// a free-form window resizes without a configuration change.
pub fn window_metrics() -> Option<WindowMetrics> {
    query("read the window metrics", |env, activity| {
        let class = load_class(env, activity, BRIDGE_CLASS)?;

        let width_dp = static_int(
            env,
            &class,
            "widthDp",
            activity,
            "ConfigurationBridge.widthDp",
        )?;
        let height_dp = static_int(
            env,
            &class,
            "heightDp",
            activity,
            "ConfigurationBridge.heightDp",
        )?;
        let density = static_float(
            env,
            &class,
            "density",
            activity,
            "ConfigurationBridge.density",
        )?;

        if !density.is_finite() || density <= 0.0 {
            return Err(Failure(format!(
                "the platform reported density {density}, which cannot \
                 convert dp to pixels"
            )));
        }

        if width_dp <= 0 || height_dp <= 0 {
            return Err(Failure(format!(
                "the window has no area yet ({width_dp}x{height_dp} dp)"
            )));
        }

        Ok(WindowMetrics {
            width_dp: width_dp as f32,
            height_dp: height_dp as f32,
            density,
        })
    })
    .map_err(|error| {
        log::warn!("Android configuration: {error}");
    })
    .ok()
}

fn query<T, F>(operation: &str, read: F) -> Result<T, String>
where
    F: FnOnce(&mut JNIEnv<'_>, &JObject<'_>) -> Result<T, Failure>,
{
    let (vm, app) = match handles() {
        Ok(handles) => handles,
        Err(error) => return Err(format!("cannot {operation}: {error}")),
    };

    let Some(activity) = activity(&app) else {
        return Err(format!(
            "cannot {operation}: the Android activity is not available"
        ));
    };

    let mut env = match attach(&vm) {
        Ok(env) => env,
        Err(error) => return Err(format!("cannot {operation}: {error}")),
    };

    let result =
        env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| read(env, &activity));

    match result {
        Ok(value) => Ok(value),
        Err(failure) => {
            clear_exception(&mut env, "the local reference frame");

            Err(format!("cannot {operation}: {failure}"))
        }
    }
}

fn handles() -> Result<(JavaVM, AndroidApp), String> {
    let Ok(slot) = BRIDGE.lock() else {
        return Err(String::from(
            "the Android configuration bridge lock is poisoned",
        ));
    };

    let Some(bridge) = slot.as_ref() else {
        return Err(String::from(
            "the Android runtime has not stored the activity",
        ));
    };

    // SAFETY: the VM pointer is owned by winit and lives for the process.
    let vm = unsafe { JavaVM::from_raw(bridge.vm.get_java_vm_pointer()) }
        .map_err(|error| format!("cannot use the Java VM: {error}"))?;

    Ok((vm, bridge.app.clone()))
}

fn attach(vm: &JavaVM) -> Result<jni::AttachGuard<'_>, String> {
    vm.attach_current_thread().map_err(|error| {
        format!("cannot attach the calling thread to the Java VM: {error}")
    })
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

fn load_class<'local>(
    env: &mut JNIEnv<'local>,
    activity: &JObject<'_>,
    name: &str,
) -> Result<JClass<'local>, Failure> {
    let loader = call_object(
        env,
        activity,
        "getClassLoader",
        "()Ljava/lang/ClassLoader;",
        &[],
        "Context.getClassLoader",
    )?;

    let name = new_string(env, name, "the class name")?;

    let class = call_object(
        env,
        &loader,
        "loadClass",
        "(Ljava/lang/String;)Ljava/lang/Class;",
        &[JValue::Object(&name)],
        "ClassLoader.loadClass",
    )?;

    Ok(JClass::from(class))
}

fn static_int(
    env: &mut JNIEnv<'_>,
    class: &JClass<'_>,
    method: &str,
    activity: &JObject<'_>,
    operation: &str,
) -> Result<i32, Failure> {
    let value = static_call(
        env,
        class,
        method,
        "(Landroid/app/Activity;)I",
        activity,
        operation,
    )?;

    value
        .i()
        .map_err(|error| describe_failure(env, operation, error))
}

fn static_float(
    env: &mut JNIEnv<'_>,
    class: &JClass<'_>,
    method: &str,
    activity: &JObject<'_>,
    operation: &str,
) -> Result<f32, Failure> {
    let value = static_call(
        env,
        class,
        method,
        "(Landroid/app/Activity;)F",
        activity,
        operation,
    )?;

    value
        .f()
        .map_err(|error| describe_failure(env, operation, error))
}

fn static_string(
    env: &mut JNIEnv<'_>,
    class: &JClass<'_>,
    method: &str,
    activity: &JObject<'_>,
    operation: &str,
) -> Result<Option<String>, Failure> {
    let value = static_call(
        env,
        class,
        method,
        "(Landroid/app/Activity;)Ljava/lang/String;",
        activity,
        operation,
    )?;

    let object = value
        .l()
        .map_err(|error| describe_failure(env, operation, error))?;

    if object.is_null() {
        return Ok(None);
    }

    let string = JString::from(object);

    let text = match env.get_string(&string) {
        Ok(text) => text,
        Err(error) => return Err(describe_failure(env, operation, error)),
    };

    Ok(Some(String::from(text)))
}

fn static_call<'local>(
    env: &mut JNIEnv<'local>,
    class: &JClass<'_>,
    method: &str,
    signature: &str,
    activity: &JObject<'_>,
    operation: &str,
) -> Result<JValueOwned<'local>, Failure> {
    match env.call_static_method(
        class,
        method,
        signature,
        &[JValue::Object(activity)],
    ) {
        Ok(value) => Ok(value),
        Err(error) => Err(describe_failure(env, operation, error)),
    }
}
