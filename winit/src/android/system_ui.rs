//! Android edge-to-edge layout, window insets and system bar control.
//!
//! The framework insets the native surface around the bars until the app
//! opts in; insets are physical pixels and `poll` divides by the window
//! scale. Window mutations post to the Java main thread through
//! `SystemUiBridge` in the helper DEX; `getRootWindowInsets` is a plain read.
#![allow(unsafe_code)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use jni::objects::{GlobalRef, JObject, JValue};
use jni::{JNIEnv, JavaVM};

use winit::platform::android::activity::AndroidApp;

use crate::android::error::PlatformError;
use crate::android::jni::{Failure, attach, clear_exception, describe_failure};
use crate::core::window::Insets;

const LOCAL_FRAME_CAPACITY: i32 = 24;
const POLL_INTERVAL: Duration = Duration::from_millis(100);

static BRIDGE: Mutex<Option<Bridge>> = Mutex::new(None);
static UI_BRIDGE: Mutex<Option<GlobalRef>> = Mutex::new(None);
static EDGE_TO_EDGE: AtomicBool = AtomicBool::new(false);
static BARS_VISIBLE: AtomicBool = AtomicBool::new(true);
static DARK_ICONS: AtomicBool = AtomicBool::new(false);
static MASKS: OnceLock<Masks> = OnceLock::new();
static SDK_INT: OnceLock<i32> = OnceLock::new();
static LAST_INSETS: Mutex<Option<Insets>> = Mutex::new(None);
static LAST_POLL: Mutex<Option<Instant>> = Mutex::new(None);
static WARNED: AtomicBool = AtomicBool::new(false);

struct Bridge {
    vm: JavaVM,
    app: AndroidApp,
}

#[derive(Clone, Copy)]
struct Masks {
    system_bars: i32,
    display_cutout: i32,
    ime: i32,
}

struct PhysicalInsets {
    top: i32,
    right: i32,
    bottom: i32,
    left: i32,
}

pub(crate) fn init(app: AndroidApp) {
    // SAFETY: the VM pointer is owned by winit and lives for the process.
    let vm = match unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) } {
        Ok(vm) => vm,
        Err(error) => {
            log::error!("Android system UI: cannot use the Java VM: {error}");
            return;
        }
    };

    let mut env = match vm.attach_current_thread() {
        Ok(env) => env,
        Err(error) => {
            log::error!(
                "Android system UI: cannot attach the main thread: {error}"
            );
            return;
        }
    };

    if app.activity_as_ptr().is_null() {
        log::error!("Android system UI: activity is not available");
        return;
    }

    // SAFETY: the activity handle is borrowed for this call; the app is
    // re-read after a recreation.
    let activity = unsafe { JObject::from_raw(app.activity_as_ptr().cast()) };

    let runnable = match crate::android::dex::load_runnable(
        &mut env,
        &activity,
        "rs.iced.ime.SystemUiBridge",
    ) {
        Ok(runnable) => runnable,
        Err(error) => {
            clear_exception(&mut env, "load the system UI bridge");
            log::error!(
                "Android system UI: cannot load the UI bridge: {error}"
            );

            return;
        }
    };

    // Cache the API level here, where the JNI environment already exists:
    // `is_edge_to_edge` needs it on the event-loop thread, and Android 15
    // forces edge-to-edge for apps targeting it.
    if let Err(error) = sdk_version(&mut env) {
        log::warn!("Android system UI: cannot read the API level: {error}");
    }

    drop(env);

    match BRIDGE.lock() {
        Ok(mut slot) => {
            *slot = Some(Bridge { vm, app });
        }
        Err(_) => {
            log::error!("Android system UI: the bridge lock is poisoned");
            return;
        }
    }

    match UI_BRIDGE.lock() {
        Ok(mut slot) => {
            *slot = Some(runnable);
        }
        Err(_) => {
            log::error!("Android system UI: the UI bridge lock is poisoned");
            return;
        }
    }

    log::info!("Android system UI: bridge ready");
}

/// Reports `InsetsChanged` and routes the keyboard through the bottom inset
/// while enabled; safe before `run`, applied with the first window.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when the window is not ready; the setting is
/// remembered and applied when it is.
pub fn set_edge_to_edge(enabled: bool) -> Result<(), PlatformError> {
    EDGE_TO_EDGE.store(enabled, Ordering::Relaxed);

    if !enabled {
        BARS_VISIBLE.store(true, Ordering::Relaxed);
        DARK_ICONS.store(false, Ordering::Relaxed);
    }

    reset_insets();
    defer(apply())
}

/// Hidden bars return on an edge swipe; call again after the transient
/// reveal to keep them hidden.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when the window is not ready; the setting is
/// remembered.
pub fn set_system_bars_visible(visible: bool) -> Result<(), PlatformError> {
    BARS_VISIBLE.store(visible, Ordering::Relaxed);
    reset_insets();
    defer(apply())
}

/// Status bar only; the navigation bar keeps its own setting.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when the window is not ready; the setting is
/// remembered.
pub fn set_status_bar_dark_icons(dark: bool) -> Result<(), PlatformError> {
    DARK_ICONS.store(dark, Ordering::Relaxed);
    defer(apply())
}

/// Re-applied on window creation and resume: Android resets window flags.
pub(crate) fn apply() -> Result<(), PlatformError> {
    let (vm, app) = bridge()?;
    let Some(activity) = activity(&app) else {
        return Err(PlatformError::NotRunning);
    };
    let mut env = attach(&vm)?;

    let runnable = match UI_BRIDGE.lock() {
        Ok(slot) => slot.as_ref().cloned().ok_or(PlatformError::NotRunning)?,
        Err(_) => return Err(PlatformError::NotRunning),
    };

    let edge_to_edge = EDGE_TO_EDGE.load(Ordering::Relaxed);
    let bars_visible = BARS_VISIBLE.load(Ordering::Relaxed);
    let dark_icons = DARK_ICONS.load(Ordering::Relaxed);

    let result = env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| {
        match env.call_method(
            &runnable,
            "configure",
            "(Landroid/app/Activity;ZZZ)V",
            &[
                JValue::Object(&activity),
                JValue::Bool(edge_to_edge as u8),
                JValue::Bool(bars_visible as u8),
                JValue::Bool(dark_icons as u8),
            ],
        ) {
            Ok(_) => {}
            Err(error) => {
                return Err(describe_failure(
                    env,
                    "SystemUiBridge.configure",
                    error,
                ));
            }
        }

        match env.call_method(
            &activity,
            "runOnUiThread",
            "(Ljava/lang/Runnable;)V",
            &[JValue::Object(&runnable)],
        ) {
            Ok(_) => Ok(()),
            Err(error) => {
                Err(describe_failure(env, "Activity.runOnUiThread", error))
            }
        }
    });

    finish(env, result, "queue the system UI state")
}

pub(crate) fn is_edge_to_edge() -> bool {
    // Android 15 (API 35) enforces edge-to-edge for apps targeting it and
    // ignores `setDecorFitsSystemWindows`, so the window is edge-to-edge even
    // when the application never asked; insets must be reported regardless.
    EDGE_TO_EDGE.load(Ordering::Relaxed)
        || SDK_INT.get().is_some_and(|sdk| *sdk >= 35)
}

/// Reports the keyboard inset in both modes; the system bars only count when
/// the window draws behind them.
pub(crate) fn poll(scale_factor: f32) -> Option<Insets> {
    if scale_factor <= 0.0 {
        return None;
    }

    // The event loop calls this on every iteration; reading the insets is a
    // JNI round trip, so it is throttled instead of running per frame.
    if let Ok(mut last_poll) = LAST_POLL.lock() {
        let now = Instant::now();

        if last_poll
            .is_some_and(|last| now.duration_since(last) < POLL_INTERVAL)
        {
            return None;
        }

        *last_poll = Some(now);
    }

    let (vm, app) = match bridge() {
        Ok(bridge) => bridge,
        Err(error) => {
            log::debug!(
                "Android system UI: cannot read the window insets: {error}"
            );

            return None;
        }
    };
    let activity = activity(&app)?;
    let mut env = match attach(&vm) {
        Ok(env) => env,
        Err(error) => {
            log::debug!(
                "Android system UI: cannot read the window insets: {error}"
            );

            return None;
        }
    };

    let result = env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| {
        read_insets(env, &activity, is_edge_to_edge())
    });

    let physical = match result {
        Ok(Some(physical)) => physical,
        Ok(None) => return None,
        Err(failure) => {
            clear_exception(&mut env, "read the window insets");
            warn_once(&format!("cannot read the window insets: {failure}"));

            return None;
        }
    };

    let insets = Insets {
        top: physical.top as f32 / scale_factor,
        right: physical.right as f32 / scale_factor,
        bottom: physical.bottom as f32 / scale_factor,
        left: physical.left as f32 / scale_factor,
    };

    let mut last = match LAST_INSETS.lock() {
        Ok(last) => last,
        Err(error) => {
            log::debug!(
                "Android system UI: cannot read the window insets: {error}"
            );

            return None;
        }
    };

    if last.as_ref() == Some(&insets) {
        None
    } else {
        *last = Some(insets);
        Some(insets)
    }
}

fn bridge() -> Result<(JavaVM, AndroidApp), PlatformError> {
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

/// Borrows the activity; re-read every call, because Android recreates it
/// after the app returns from the background.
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

fn read_insets(
    env: &mut JNIEnv<'_>,
    activity: &JObject<'_>,
    edge_to_edge: bool,
) -> Result<Option<PhysicalInsets>, Failure> {
    let window = call_object(
        env,
        activity,
        "getWindow",
        "()Landroid/view/Window;",
        &[],
    )?;
    let decor = call_object(
        env,
        &window,
        "getDecorView",
        "()Landroid/view/View;",
        &[],
    )?;
    let insets = call_object(
        env,
        &decor,
        "getRootWindowInsets",
        "()Landroid/view/WindowInsets;",
        &[],
    )?;

    // Null before the first layout pass; the next frame polls again.
    if insets.is_null() {
        return Ok(None);
    }

    let sdk = sdk_version(env)?;

    if sdk >= 30 {
        let masks = masks(env)?;
        let requested = if edge_to_edge {
            masks.system_bars | masks.display_cutout | masks.ime
        } else {
            masks.ime
        };

        let value = call_object(
            env,
            &insets,
            "getInsets",
            "(I)Landroid/graphics/Insets;",
            &[JValue::Int(requested)],
        )?;

        Ok(Some(PhysicalInsets {
            top: field_int(env, &value, "top")?,
            right: field_int(env, &value, "right")?,
            bottom: field_int(env, &value, "bottom")?,
            left: field_int(env, &value, "left")?,
        }))
    } else if !edge_to_edge {
        // API 26-29 cannot mask the IME apart from the system bars. The window
        // already fits the other bars, so report only the keyboard: the
        // system-window bottom minus the stable (navigation bar) bottom.
        let bottom =
            call_int(env, &insets, "getSystemWindowInsetBottom", "()I")?;
        let stable_bottom =
            call_int(env, &insets, "getStableInsetBottom", "()I")?;

        Ok(Some(PhysicalInsets {
            top: 0,
            right: 0,
            bottom: (bottom - stable_bottom).max(0),
            left: 0,
        }))
    } else {
        Ok(Some(PhysicalInsets {
            top: call_int(env, &insets, "getSystemWindowInsetTop", "()I")?,
            right: call_int(env, &insets, "getSystemWindowInsetRight", "()I")?,
            bottom: call_int(
                env,
                &insets,
                "getSystemWindowInsetBottom",
                "()I",
            )?,
            left: call_int(env, &insets, "getSystemWindowInsetLeft", "()I")?,
        }))
    }
}

/// Mask values are not public constants and change between releases.
fn masks(env: &mut JNIEnv<'_>) -> Result<Masks, Failure> {
    if let Some(masks) = MASKS.get() {
        return Ok(*masks);
    }

    let system_bars = call_static_int(env, "systemBars")?;
    let display_cutout = call_static_int(env, "displayCutout")?;
    let ime = call_static_int(env, "ime")?;

    let masks = Masks {
        system_bars,
        display_cutout,
        ime,
    };

    let _ = MASKS.set(masks);

    Ok(masks)
}

fn call_static_int(env: &mut JNIEnv<'_>, method: &str) -> Result<i32, Failure> {
    let value = match env.call_static_method(
        "android/view/WindowInsets$Type",
        method,
        "()I",
        &[],
    ) {
        Ok(value) => value,
        Err(error) => {
            return Err(describe_failure(env, "WindowInsets.Type", error));
        }
    };

    match value.i() {
        Ok(value) => Ok(value),
        Err(error) => Err(describe_failure(env, "WindowInsets.Type", error)),
    }
}

fn sdk_version(env: &mut JNIEnv<'_>) -> Result<i32, Failure> {
    if let Some(sdk) = SDK_INT.get() {
        return Ok(*sdk);
    }

    let value = match env.get_static_field(
        "android/os/Build$VERSION",
        "SDK_INT",
        "I",
    ) {
        Ok(value) => value,
        Err(error) => {
            return Err(describe_failure(env, "Build.VERSION.SDK_INT", error));
        }
    };

    let sdk = match value.i() {
        Ok(sdk) => sdk,
        Err(error) => {
            return Err(describe_failure(env, "Build.VERSION.SDK_INT", error));
        }
    };

    let _ = SDK_INT.set(sdk);

    Ok(sdk)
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
) -> Result<i32, Failure> {
    let value = match env.call_method(target, method, signature, &[]) {
        Ok(value) => value,
        Err(error) => return Err(describe_failure(env, method, error)),
    };

    match value.i() {
        Ok(value) => Ok(value),
        Err(error) => Err(describe_failure(env, method, error)),
    }
}

fn field_int(
    env: &mut JNIEnv<'_>,
    target: &JObject<'_>,
    name: &str,
) -> Result<i32, Failure> {
    let value = match env.get_field(target, name, "I") {
        Ok(value) => value,
        Err(error) => return Err(describe_failure(env, name, error)),
    };

    match value.i() {
        Ok(value) => Ok(value),
        Err(error) => Err(describe_failure(env, name, error)),
    }
}

fn finish(
    mut env: jni::AttachGuard<'_>,
    result: Result<(), Failure>,
    operation: &str,
) -> Result<(), PlatformError> {
    match result {
        Ok(()) => Ok(()),
        Err(failure) => {
            clear_exception(&mut env, "the local reference frame");

            Err(PlatformError::Rejected(format!(
                "{operation} failed: {failure}"
            )))
        }
    }
}

/// A setter may run before the activity exists; `NotRunning` counts as applied.
fn defer(result: Result<(), PlatformError>) -> Result<(), PlatformError> {
    match result {
        Err(PlatformError::NotRunning) => Ok(()),
        other => other,
    }
}

fn reset_insets() {
    if let Ok(mut last) = LAST_INSETS.lock() {
        *last = None;
    }
}

/// Drops cached insets; keeps the requested flags, which are per window.
pub(crate) fn reset_for_reentry() {
    reset_insets();

    let _ = defer(apply());
}

/// Releasing the handles turns a call from the next `android_main` into
/// `NotRunning`.
pub(crate) fn shutdown() {
    match BRIDGE.lock() {
        Ok(mut slot) => *slot = None,
        Err(_) => {
            log::error!("Android system UI: the bridge lock is poisoned");
        }
    }

    match UI_BRIDGE.lock() {
        Ok(mut slot) => *slot = None,
        Err(_) => {
            log::error!("Android system UI: the UI bridge lock is poisoned");
        }
    }

    reset_insets();
}

fn warn_once(message: &str) {
    if !WARNED.swap(true, Ordering::Relaxed) {
        log::warn!("Android system UI: {message}");
    }
}
