//! Picture-in-picture: enter, leave, actions and the synchronous state read.
//!
//! A manifest without `android:supportsPictureInPicture="true"` makes the
//! platform ignore the request; read the state back.
//!
//! Calls run on the calling thread; the Java helper hops to the main thread.
#![allow(unsafe_code)]

use std::sync::Mutex;

use jni::objects::{JObject, JValue};
use jni::{JNIEnv, JavaVM};

use winit::platform::android::activity::AndroidApp;

use crate::android::error::PlatformError;
use crate::android::jni::{
    Failure, LOCAL_FRAME_CAPACITY, attach, call_void, clear_exception,
    describe_failure, new_string_array,
};

static BRIDGE: Mutex<Option<Bridge>> = Mutex::new(None);

struct Bridge {
    vm: JavaVM,
    app: AndroidApp,
}

pub(crate) fn init(app: AndroidApp) {
    // SAFETY: the VM pointer is owned by winit and lives for the process.
    let vm = match unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) } {
        Ok(vm) => vm,
        Err(error) => {
            log::error!(
                "Android picture-in-picture: cannot use the Java VM: {error}"
            );

            return;
        }
    };

    match BRIDGE.lock() {
        Ok(mut slot) => {
            *slot = Some(Bridge { vm, app });

            log::info!("Android picture-in-picture: bridge ready");
        }
        Err(_) => {
            log::error!(
                "Android picture-in-picture: the bridge lock is poisoned"
            );
        }
    }
}

/// Enters picture-in-picture with the given width / height.
///
/// Ratios outside 1:2.39 through 2.39:1 are rejected by the platform.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when a ratio is not positive, falls outside that
/// range, or the activity refuses picture-in-picture.
pub fn enter_picture_in_picture_mode(
    aspect_numerator: i32,
    aspect_denominator: i32,
) -> Result<(), PlatformError> {
    if aspect_numerator <= 0 || aspect_denominator <= 0 {
        return Err(PlatformError::Rejected(format!(
            "the picture-in-picture aspect ratio must be positive \
             (got {aspect_numerator}:{aspect_denominator})"
        )));
    }

    with_activity(|env, activity| {
        call_void(
            env,
            activity,
            "enterPictureInPicture",
            "(II)V",
            &[
                JValue::Int(aspect_numerator),
                JValue::Int(aspect_denominator),
            ],
            "IcedActivity.enterPictureInPicture",
        )
    })
}

/// Publishes the window's action menu; an empty slice removes it.
///
/// `ids` and `labels` must have the same length.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when the activity is gone or the platform
/// rejects the action list.
pub fn set_picture_in_picture_actions(
    actions: &[(i32, &str)],
) -> Result<(), PlatformError> {
    let ids: Vec<i32> = actions.iter().map(|(id, _label)| *id).collect();
    let labels: Vec<&str> = actions.iter().map(|(_id, label)| *label).collect();

    with_activity(|env, activity| {
        let ids =
            new_int_array(env, &ids, "the picture-in-picture action ids")?;
        let labels = new_string_array(
            env,
            &labels,
            "the picture-in-picture action labels",
        )?;

        call_void(
            env,
            activity,
            "setPictureInPictureActions",
            "([I[Ljava/lang/String;)V",
            &[JValue::Object(&ids), JValue::Object(&labels)],
            "IcedActivity.setPictureInPictureActions",
        )
    })
}

fn new_int_array<'local>(
    env: &mut JNIEnv<'local>,
    values: &[i32],
    description: &str,
) -> Result<JObject<'local>, Failure> {
    match env.new_int_array(values.len() as i32) {
        Ok(array) => match env.set_int_array_region(&array, 0, values) {
            Ok(()) => Ok(array.into()),
            Err(error) => Err(describe_failure(env, description, error)),
        },
        Err(error) => Err(describe_failure(env, description, error)),
    }
}

/// Reads the activity's state; an ignored request still reports.
pub fn is_in_picture_in_picture() -> bool {
    with_activity(|env, activity| {
        let value =
            match env.call_method(activity, "isInPictureInPicture", "()Z", &[])
            {
                Ok(value) => value,
                Err(error) => {
                    return Err(describe_failure(
                        env,
                        "IcedActivity.isInPictureInPicture",
                        error,
                    ));
                }
            };

        match value.z() {
            Ok(in_picture_in_picture) => Ok(in_picture_in_picture),
            Err(error) => Err(describe_failure(
                env,
                "IcedActivity.isInPictureInPicture",
                error,
            )),
        }
    })
    .unwrap_or_else(|error| {
        log::warn!("Android picture-in-picture: {error}");

        false
    })
}

/// Leaves picture-in-picture; the platform also exits on pause.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when the activity is gone or is not in
/// picture-in-picture.
pub fn exit_picture_in_picture() -> Result<(), PlatformError> {
    with_activity(|env, activity| {
        call_void(
            env,
            activity,
            "exitPictureInPicture",
            "()V",
            &[],
            "IcedActivity.exitPictureInPicture",
        )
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
