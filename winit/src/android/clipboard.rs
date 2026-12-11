//! Clipboard bridge: the system `ClipboardManager`.
//!
//! winit never connects its window clipboard on Android; this module calls the
//! platform directly. Any thread may call in; the lock is released before any
//! JNI call.
#![allow(unsafe_code)]

use std::sync::Mutex;

use jni::objects::{JObject, JString, JValue};
use jni::{JNIEnv, JavaVM};

use crate::android::jni::{
    Failure, LOCAL_FRAME_CAPACITY, clear_exception, describe_failure,
    new_string,
};

use winit::platform::android::activity::AndroidApp;

const CLIPBOARD_SERVICE: &str = "clipboard";

/// Label shown by the Android 13 clipboard preview.
const CLIP_LABEL: &str = "iced";

/// `None` until `init`; a poisoned lock reads as uninitialized.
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
            log::error!("Android clipboard: cannot use the Java VM: {error}");
            return;
        }
    };

    match BRIDGE.lock() {
        Ok(mut slot) => {
            *slot = Some(Bridge { vm, app });

            log::info!("Android clipboard: bridge ready");
        }
        Err(_) => {
            log::error!("Android clipboard: the bridge lock is poisoned");
        }
    }
}

/// Returns `None` when there is no text to paste; an empty clip is `Some("")`.
///
/// Android 10+ reports a denied background read as a null clip.
pub(crate) fn read() -> Option<String> {
    let (vm, app) = match bridge() {
        Ok(handles) => handles,
        Err(error) => {
            log::warn!("Android clipboard: cannot read the clipboard: {error}");
            return None;
        }
    };

    let Some(activity) = activity(&app) else {
        log::warn!("Android clipboard: the activity is not available");
        return None;
    };

    let mut env = match vm.attach_current_thread() {
        Ok(env) => env,
        Err(error) => {
            log::warn!(
                "Android clipboard: cannot attach the current thread: {error}"
            );
            return None;
        }
    };

    match env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| {
        read_clipboard(env, &activity)
    }) {
        Ok(contents) => contents,
        Err(error) => {
            clear_exception(&mut env, "the local reference frame");

            log::warn!("Android clipboard: cannot read the clipboard: {error}");
            None
        }
    }
}

/// Replaces the clipboard; returns the failed operation and cause.
pub(crate) fn write(contents: &str) -> Result<(), String> {
    let (vm, app) = bridge()?;

    let Some(activity) = activity(&app) else {
        return Err("the Android activity is not available".to_owned());
    };

    let mut env = vm.attach_current_thread().map_err(|error| {
        format!("cannot attach the current thread to the Java VM: {error}")
    })?;

    match env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| {
        write_clipboard(env, &activity, contents)
    }) {
        Ok(()) => Ok(()),
        Err(failure) => {
            clear_exception(&mut env, "the local reference frame");

            Err(failure.0)
        }
    }
}

fn bridge() -> Result<(JavaVM, AndroidApp), String> {
    let Ok(slot) = BRIDGE.lock() else {
        return Err("the Android clipboard bridge lock is poisoned".to_owned());
    };

    let Some(bridge) = slot.as_ref() else {
        return Err(
            "the Android clipboard bridge is not initialized".to_owned()
        );
    };

    // SAFETY: the VM pointer is owned by winit and lives for the process.
    let vm = unsafe { JavaVM::from_raw(bridge.vm.get_java_vm_pointer()) }
        .map_err(|error| format!("cannot use the Java VM: {error}"))?;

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

fn read_clipboard(
    env: &mut JNIEnv<'_>,
    activity: &JObject<'_>,
) -> Result<Option<String>, Failure> {
    let Some(manager) = clipboard_manager(env, activity)? else {
        return Ok(None);
    };

    let clip = call_object(
        env,
        &manager,
        "getPrimaryClip",
        "()Landroid/content/ClipData;",
        &[],
    )?;

    if clip.as_raw().is_null() {
        return Ok(None);
    }

    let item_count = call_int(env, &clip, "getItemCount", "()I", &[])?;

    if item_count <= 0 {
        return Ok(None);
    }

    let item = call_object(
        env,
        &clip,
        "getItemAt",
        "(I)Landroid/content/ClipData$Item;",
        &[JValue::Int(0)],
    )?;

    if item.as_raw().is_null() {
        return Ok(None);
    }

    let text =
        call_object(env, &item, "getText", "()Ljava/lang/CharSequence;", &[])?;

    // Items may hold a URI or intent; `coerceToText` is the fallback.
    let text = if text.as_raw().is_null() {
        call_object(
            env,
            &item,
            "coerceToText",
            "(Landroid/content/Context;)Ljava/lang/CharSequence;",
            &[JValue::Object(activity)],
        )?
    } else {
        text
    };

    if text.as_raw().is_null() {
        return Ok(None);
    }

    let string =
        call_object(env, &text, "toString", "()Ljava/lang/String;", &[])?;

    if string.as_raw().is_null() {
        return Ok(None);
    }

    let contents = match env.get_string(&JString::from(string)) {
        Ok(contents) => String::from(contents),
        Err(error) => {
            return Err(describe_failure(env, "CharSequence.toString", error));
        }
    };

    Ok(Some(contents))
}

fn write_clipboard(
    env: &mut JNIEnv<'_>,
    activity: &JObject<'_>,
    contents: &str,
) -> Result<(), Failure> {
    let Some(manager) = clipboard_manager(env, activity)? else {
        return Err(Failure(
            "the Android clipboard service is not available".to_owned(),
        ));
    };

    let label = new_string(env, CLIP_LABEL, "the clip label")?;
    let text = new_string(env, contents, "the clip text")?;

    let clip = call_static_object(
        env,
        "android/content/ClipData",
        "newPlainText",
        "(Ljava/lang/CharSequence;Ljava/lang/CharSequence;)Landroid/content/ClipData;",
        &[JValue::Object(&label), JValue::Object(&text)],
    )?;

    match env.call_method(
        &manager,
        "setPrimaryClip",
        "(Landroid/content/ClipData;)V",
        &[JValue::Object(&clip)],
    ) {
        Ok(_) => Ok(()),
        Err(error) => Err(describe_failure(
            env,
            "ClipboardManager.setPrimaryClip",
            error,
        )),
    }
}

fn clipboard_manager<'local>(
    env: &mut JNIEnv<'local>,
    activity: &JObject<'_>,
) -> Result<Option<JObject<'local>>, Failure> {
    let service = new_string(env, CLIPBOARD_SERVICE, "the service name")?;

    let manager = call_object(
        env,
        activity,
        "getSystemService",
        "(Ljava/lang/String;)Ljava/lang/Object;",
        &[JValue::Object(&service)],
    )?;

    if manager.as_raw().is_null() {
        Ok(None)
    } else {
        Ok(Some(manager))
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

fn call_static_object<'local>(
    env: &mut JNIEnv<'local>,
    class: &str,
    method: &str,
    signature: &str,
    arguments: &[JValue<'_, '_>],
) -> Result<JObject<'local>, Failure> {
    let value =
        match env.call_static_method(class, method, signature, arguments) {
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
