//! Platform actions: orientation, keep-screen-on, vibration, notifications,
//! runtime permissions and the launch intent.
//!
//! Orientation, keep-screen-on and permission requests hop to the Java main
//! thread; service calls run on the calling thread.
#![allow(unsafe_code)]

use std::sync::Mutex;

use jni::objects::{GlobalRef, JObject, JString, JValue};
use jni::{JNIEnv, JavaVM};

use winit::platform::android::activity::AndroidApp;

use crate::android::error::PlatformError;
use crate::android::jni::{
    Failure, LOCAL_FRAME_CAPACITY, attach, clear_exception, describe_failure,
    new_string,
};

static BRIDGE: Mutex<Option<Bridge>> = Mutex::new(None);
static UI_BRIDGE: Mutex<Option<GlobalRef>> = Mutex::new(None);

const RESULT_NOTIFICATIONS_DISABLED: i32 = -7;

struct Bridge {
    vm: JavaVM,
    app: AndroidApp,
}

/// The orientation the window asks the platform to keep.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orientation {
    /// Lock the activity to portrait.
    Portrait,
    /// Lock the activity to landscape.
    Landscape,
    /// Follow the device sensors again.
    Unspecified,
}

/// `ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE`.
pub const SCREEN_ORIENTATION_LANDSCAPE: i32 = 0;
/// `ActivityInfo.SCREEN_ORIENTATION_PORTRAIT`.
pub const SCREEN_ORIENTATION_PORTRAIT: i32 = 1;
/// `ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED`.
pub const SCREEN_ORIENTATION_UNSPECIFIED: i32 = -1;

impl Orientation {
    fn value(self) -> i32 {
        match self {
            Self::Portrait => SCREEN_ORIENTATION_PORTRAIT,
            Self::Landscape => SCREEN_ORIENTATION_LANDSCAPE,
            Self::Unspecified => SCREEN_ORIENTATION_UNSPECIFIED,
        }
    }
}

pub(crate) fn init(app: AndroidApp) {
    // SAFETY: the VM pointer is owned by winit and lives for the process.
    let vm = match unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) } {
        Ok(vm) => vm,
        Err(error) => {
            log::error!("Android platform: cannot use the Java VM: {error}");
            return;
        }
    };

    let mut env = match vm.attach_current_thread() {
        Ok(env) => env,
        Err(error) => {
            log::error!(
                "Android platform: cannot attach the main thread: {error}"
            );
            return;
        }
    };

    if app.activity_as_ptr().is_null() {
        log::error!("Android platform: activity is not available");
        return;
    }

    // SAFETY: the activity handle is borrowed for this call; the app is
    // re-read after a recreation.
    let activity = unsafe { JObject::from_raw(app.activity_as_ptr().cast()) };

    let runnable = match crate::android::dex::load_runnable(
        &mut env,
        &activity,
        "rs.iced.ime.PlatformBridge",
    ) {
        Ok(runnable) => runnable,
        Err(error) => {
            clear_exception(&mut env, "load the platform bridge");
            log::error!("Android platform: cannot load the bridge: {error}");

            return;
        }
    };

    if let Err(error) = env.call_method(
        runnable.as_obj(),
        "attach",
        "(Landroid/app/Activity;)V",
        &[JValue::Object(&activity)],
    ) {
        clear_exception(&mut env, "attach the platform bridge");
        log::error!("Android platform: cannot attach the bridge: {error}");

        return;
    }

    drop(env);

    match BRIDGE.lock() {
        Ok(mut slot) => {
            *slot = Some(Bridge { vm, app });
        }
        Err(_) => {
            log::error!("Android platform: the bridge lock is poisoned");
            return;
        }
    }

    match UI_BRIDGE.lock() {
        Ok(mut slot) => {
            *slot = Some(runnable);
        }
        Err(_) => {
            log::error!("Android platform: the UI bridge lock is poisoned");
            return;
        }
    }

    log::info!("Android platform: bridge ready");
}

/// Locks the activity to `orientation`, or releases the lock.
///
/// The platform keeps it across recreation; re-apply after a config change.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when the activity is gone or the platform
/// refuses the request.
pub fn set_requested_orientation(
    orientation: Orientation,
) -> Result<(), PlatformError> {
    post("set the orientation", |env, runnable, _activity| match env
        .call_method(
            runnable.as_obj(),
            "setOrientation",
            "(I)V",
            &[JValue::Int(orientation.value())],
        ) {
        Ok(_) => Ok(()),
        Err(error) => Err(describe_failure(
            env,
            "PlatformBridge.setOrientation",
            error,
        )),
    })
}

/// Keeps the screen on while the window is visible.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when the window is not ready or the platform
/// refuses the flag.
pub fn set_keep_screen_on(enabled: bool) -> Result<(), PlatformError> {
    post(
        "configure keep-screen-on",
        |env, runnable, _activity| match env.call_method(
            runnable.as_obj(),
            "configureKeepScreenOn",
            "(Z)V",
            &[JValue::Bool(enabled as u8)],
        ) {
            Ok(_) => Ok(()),
            Err(error) => Err(describe_failure(
                env,
                "PlatformBridge.configureKeepScreenOn",
                error,
            )),
        },
    )
}

/// Reports whether the platform currently grants `permission`.
pub fn has_permission(permission: &str) -> bool {
    direct("check a permission", |env, runnable| {
        let name = new_string(env, permission, "the permission name")?;

        let value = match env.call_method(
            runnable.as_obj(),
            "hasPermission",
            "(Ljava/lang/String;)Z",
            &[JValue::Object(&name)],
        ) {
            Ok(value) => value,
            Err(error) => {
                return Err(describe_failure(
                    env,
                    "PlatformBridge.hasPermission",
                    error,
                ));
            }
        };

        match value.z() {
            Ok(granted) => Ok(granted),
            Err(error) => Err(describe_failure(
                env,
                "PlatformBridge.hasPermission",
                error,
            )),
        }
    })
    .unwrap_or_else(|error| {
        log::warn!("Android platform: {error}");

        false
    })
}

/// Starts a one-shot vibration.
///
/// Requires `android.permission.VIBRATE` in the manifest.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when the activity is gone or the device has no
/// vibrator.
pub fn vibrate(milliseconds: u32) -> Result<(), PlatformError> {
    let code = direct("vibrate", |env, runnable| {
        let value = match env.call_method(
            runnable.as_obj(),
            "vibrate",
            "(J)I",
            &[JValue::Long(i64::from(milliseconds))],
        ) {
            Ok(value) => value,
            Err(error) => {
                return Err(describe_failure(
                    env,
                    "PlatformBridge.vibrate",
                    error,
                ));
            }
        };

        match value.i() {
            Ok(code) => Ok(code),
            Err(error) => {
                Err(describe_failure(env, "PlatformBridge.vibrate", error))
            }
        }
    })?;

    if code == 0 {
        Ok(())
    } else {
        Err(PlatformError::Rejected(format!(
            "the platform could not vibrate (code {code})"
        )))
    }
}

/// Posts a notification; Android 13+ requires `POST_NOTIFICATIONS`. When the
/// application cannot show notifications, the call is rejected.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when the activity is gone, notifications are
/// disabled, or the notification service refuses the call.
pub fn notify_simple(
    id: i32,
    title: &str,
    body: &str,
) -> Result<(), PlatformError> {
    let code = direct("post a notification", |env, runnable| {
        let title = new_string(env, title, "the notification title")?;
        let body = new_string(env, body, "the notification body")?;

        let value = match env.call_method(
            runnable.as_obj(),
            "notify",
            "(ILjava/lang/String;Ljava/lang/String;)I",
            &[
                JValue::Int(id),
                JValue::Object(&title),
                JValue::Object(&body),
            ],
        ) {
            Ok(value) => value,
            Err(error) => {
                return Err(describe_failure(
                    env,
                    "PlatformBridge.notify",
                    error,
                ));
            }
        };

        match value.i() {
            Ok(code) => Ok(code),
            Err(error) => {
                Err(describe_failure(env, "PlatformBridge.notify", error))
            }
        }
    })?;

    if code == 0 {
        Ok(())
    } else if code == RESULT_NOTIFICATIONS_DISABLED {
        Err(PlatformError::Rejected(String::from(
            "notifications are disabled for this application",
        )))
    } else {
        Err(PlatformError::Rejected(format!(
            "the platform could not post the notification (code {code})"
        )))
    }
}

/// Removes the notification with `id`.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when the activity is gone or the notification
/// service refuses the call.
pub fn cancel(id: i32) -> Result<(), PlatformError> {
    direct("cancel a notification", |env, runnable| {
        match env.call_method(
            runnable.as_obj(),
            "cancel",
            "(I)V",
            &[JValue::Int(id)],
        ) {
            Ok(_) => Ok(()),
            Err(error) => {
                Err(describe_failure(env, "PlatformBridge.cancel", error))
            }
        }
    })
}

/// Returns the current intent's URI, or its action when it has no data.
///
/// `onNewIntent` replaces the activity's intent, so a link or share that
/// arrives while the app runs is visible here.
pub fn launch_url() -> Option<String> {
    direct("read the launch intent", |env, runnable| {
        let value = match env.call_method(
            runnable.as_obj(),
            "launchIntentData",
            "()Ljava/lang/String;",
            &[],
        ) {
            Ok(value) => value,
            Err(error) => {
                return Err(describe_failure(
                    env,
                    "PlatformBridge.launchIntentData",
                    error,
                ));
            }
        };

        let object = match value.l() {
            Ok(object) => object,
            Err(error) => {
                return Err(describe_failure(
                    env,
                    "PlatformBridge.launchIntentData",
                    error,
                ));
            }
        };

        if object.is_null() {
            return Ok(None);
        }

        match env.get_string(&JString::from(object)) {
            Ok(text) => Ok(Some(String::from(text))),
            Err(error) => Err(describe_failure(
                env,
                "PlatformBridge.launchIntentData",
                error,
            )),
        }
    })
    .unwrap_or_else(|error| {
        log::warn!("Android platform: {error}");

        None
    })
}

fn post<F>(operation: &str, configure: F) -> Result<(), PlatformError>
where
    F: for<'local, 'object> FnOnce(
        &mut JNIEnv<'local>,
        &GlobalRef,
        &JObject<'object>,
    ) -> Result<(), Failure>,
{
    let (vm, app, runnable) = handles()?;
    let Some(activity) = activity(&app) else {
        return Err(PlatformError::NotRunning);
    };
    let mut env = attach(&vm)?;

    let result = env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| {
        configure(env, &runnable, &activity)?;

        match env.call_method(
            &activity,
            "runOnUiThread",
            "(Ljava/lang/Runnable;)V",
            &[JValue::Object(runnable.as_obj())],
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
    F: for<'local> FnOnce(
        &mut JNIEnv<'local>,
        &GlobalRef,
    ) -> Result<T, Failure>,
{
    let (vm, _app, runnable) = handles()?;
    let mut env = attach(&vm)?;

    let result =
        env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| call(env, &runnable));

    finish(env, result, operation)
}

fn handles() -> Result<(JavaVM, AndroidApp, GlobalRef), PlatformError> {
    let (vm, app) = {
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

        (vm, bridge.app.clone())
    };

    let runnable = match UI_BRIDGE.lock() {
        Ok(slot) => slot.as_ref().cloned().ok_or(PlatformError::NotRunning)?,
        Err(_) => return Err(PlatformError::NotRunning),
    };

    Ok((vm, app, runnable))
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

fn finish<T>(
    mut env: jni::AttachGuard<'_>,
    result: Result<T, Failure>,
    operation: &str,
) -> Result<T, PlatformError> {
    match result {
        Ok(value) => Ok(value),
        Err(failure) => {
            clear_exception(&mut env, "the local reference frame");

            Err(PlatformError::Rejected(format!(
                "{operation} failed: {failure}"
            )))
        }
    }
}
