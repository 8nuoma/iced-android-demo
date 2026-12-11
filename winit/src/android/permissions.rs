//! Runtime-permission state and the settings page.
//!
//! Android exposes only the grant and rationale flags; "never asked" and
//! "refused for good" look identical.
//!
//! Calls run on the event-loop thread; the Java side hops to the main thread.
#![allow(unsafe_code)]

use std::collections::HashSet;
use std::sync::Mutex;

use jni::objects::{JObject, JValue};
use jni::{JNIEnv, JavaVM};

use winit::platform::android::activity::AndroidApp;

use crate::android::error::PlatformError;
use crate::android::jni::{
    Failure, LOCAL_FRAME_CAPACITY, attach, call_void, clear_exception,
    describe_failure, new_string,
};

static BRIDGE: Mutex<Option<Bridge>> = Mutex::new(None);

/// Requests already made; lost on process death, which reports `Denied`.
static REQUESTED: Mutex<Option<HashSet<String>>> = Mutex::new(None);

struct Bridge {
    vm: JavaVM,
    app: AndroidApp,
}

/// `PackageManager.PERMISSION_GRANTED`.
pub const PERMISSION_GRANTED: i32 = 0;
/// `PackageManager.PERMISSION_DENIED`.
pub const PERMISSION_DENIED: i32 = -1;

/// The observable states of a runtime permission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionState {
    /// The permission is currently granted.
    Granted,
    /// The platform would show the dialog again.
    Denied,
    /// The dialog will not appear again; only the settings page helps.
    PermanentlyDenied,
}

pub(crate) fn init(app: AndroidApp) {
    // SAFETY: the VM pointer is owned by winit and lives for the process.
    let vm = match unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) } {
        Ok(vm) => vm,
        Err(error) => {
            log::error!("Android permissions: cannot use the Java VM: {error}");

            return;
        }
    };

    match BRIDGE.lock() {
        Ok(mut slot) => {
            *slot = Some(Bridge { vm, app });

            log::info!("Android permissions: bridge ready");
        }
        Err(_) => {
            log::error!("Android permissions: the bridge lock is poisoned");
        }
    }
}

/// Reports the state of `permission`, named as in the manifest.
///
/// A permission never requested reports [`PermissionState::PermanentlyDenied`],
/// the same as "don't ask again".
///
/// A failed query reports `Denied` and logs.
pub fn permission_state(permission: &str) -> PermissionState {
    match query_state(permission) {
        Ok(state) => state,
        Err(error) => {
            log::warn!(
                "Android permissions: cannot read the state of {permission}: \
                 {error}; reporting Denied"
            );

            PermissionState::Denied
        }
    }
}

/// Reports whether the platform would show the permission dialog again.
pub fn should_show_request_permission_rationale(permission: &str) -> bool {
    match permission_flag(
        "shouldShowRequestPermissionRationale",
        permission,
        "Activity.shouldShowRequestPermissionRationale",
    ) {
        Ok(rationale) => rationale,
        Err(error) => {
            log::warn!(
                "Android permissions: cannot read the rationale state of \
                 {permission}: {error}; reporting false"
            );

            false
        }
    }
}

/// `Context.checkSelfPermission`: [`PERMISSION_GRANTED`] or
/// [`PERMISSION_DENIED`].
///
/// The tri-state [`permission_state`] separates "denied once" from "denied
/// permanently"; this binary view matches the framework call.
pub fn check_self_permission(permission: &str) -> i32 {
    match permission_state(permission) {
        PermissionState::Granted => PERMISSION_GRANTED,
        _ => PERMISSION_DENIED,
    }
}

/// Opens this app's settings page, the exit from
/// [`PermissionState::PermanentlyDenied`].
///
/// # Errors
///
/// [`PlatformError::Rejected`] when the activity is gone or no settings
/// activity handles the intent.
pub fn open_app_settings() -> Result<(), PlatformError> {
    with_activity(|env, activity| {
        call_void(
            env,
            activity,
            "openAppSettings",
            "()V",
            &[],
            "IcedActivity.openAppSettings",
        )
    })
}

pub(crate) fn note_requested(permissions: &[&str]) {
    let Ok(mut slot) = REQUESTED.lock() else {
        return;
    };

    let requested = slot.get_or_insert_with(HashSet::new);

    for permission in permissions {
        let _ = requested.insert((*permission).to_string());
    }
}

fn was_requested(permission: &str) -> bool {
    let Ok(requested) = REQUESTED.lock() else {
        return false;
    };

    requested
        .as_ref()
        .is_some_and(|set| set.contains(permission))
}

fn query_state(permission: &str) -> Result<PermissionState, PlatformError> {
    let granted = permission_granted(permission)?;

    if granted {
        return Ok(PermissionState::Granted);
    }

    let rationale = permission_flag(
        "shouldShowRequestPermissionRationale",
        permission,
        "Activity.shouldShowRequestPermissionRationale",
    )?;

    // `rationale` covers "denied once"; the request log separates the rest.
    Ok(if rationale || !was_requested(permission) {
        PermissionState::Denied
    } else {
        PermissionState::PermanentlyDenied
    })
}

fn permission_granted(permission: &str) -> Result<bool, PlatformError> {
    with_activity(|env, activity| {
        let name = new_string(env, permission, "the permission name")?;

        let value = match env.call_method(
            activity,
            "checkSelfPermission",
            "(Ljava/lang/String;)I",
            &[JValue::Object(&name)],
        ) {
            Ok(value) => value,
            Err(error) => {
                return Err(describe_failure(
                    env,
                    "Activity.checkSelfPermission",
                    error,
                ));
            }
        };

        match value.i() {
            // Comparison stays correct if the platform adds result codes.
            Ok(code) => Ok(code == PERMISSION_GRANTED),
            Err(error) => Err(describe_failure(
                env,
                "Activity.checkSelfPermission",
                error,
            )),
        }
    })
}

fn permission_flag(
    method: &str,
    permission: &str,
    operation: &str,
) -> Result<bool, PlatformError> {
    with_activity(|env, activity| {
        let name = new_string(env, permission, "the permission name")?;

        let value = match env.call_method(
            activity,
            method,
            "(Ljava/lang/String;)Z",
            &[JValue::Object(&name)],
        ) {
            Ok(value) => value,
            Err(error) => {
                return Err(describe_failure(env, operation, error));
            }
        };

        match value.z() {
            Ok(flag) => Ok(flag),
            Err(error) => Err(describe_failure(env, operation, error)),
        }
    })
}

fn with_activity<T, F>(call: F) -> Result<T, PlatformError>
where
    F: for<'local, 'object> FnOnce(
        &mut JNIEnv<'local>,
        &JObject<'object>,
    ) -> Result<T, Failure>,
{
    let (vm, app) = handles()?;
    let Some(activity) = activity(&app) else {
        return Err(PlatformError::NotRunning);
    };

    let mut env = attach(&vm)?;

    let result =
        env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| call(env, &activity));

    finish(env, result)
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
) -> Result<T, PlatformError> {
    match result {
        Ok(value) => Ok(value),
        Err(failure) => {
            clear_exception(&mut env, "the local reference frame");

            Err(PlatformError::Rejected(failure.0))
        }
    }
}
