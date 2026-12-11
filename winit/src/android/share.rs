//! Share sheet and browser intents.
//!
//! Fire and forget: the platform owns the UI that follows. Any thread may call
//! in, but the lock is released before any JNI call.
//!
//! `startActivity` is a Binder round trip; no UI-thread hop is needed.
#![allow(unsafe_code)]

use std::sync::Mutex;

use jni::objects::{JObject, JValue};
use jni::{JNIEnv, JavaVM};

use winit::platform::android::activity::AndroidApp;

use crate::android::error::PlatformError;
use crate::android::jni::{
    Failure, LOCAL_FRAME_CAPACITY, attach, call_chain, clear_exception,
    describe_failure, new_string,
};

const ACTION_SEND: &str = "android.intent.action.SEND";
const ACTION_VIEW: &str = "android.intent.action.VIEW";
const MIME_TEXT_PLAIN: &str = "text/plain";
const EXTRA_TEXT: &str = "android.intent.extra.TEXT";
const CHOOSER_TITLE: &str = "分享";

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
            log::error!("Android intents: cannot use the Java VM: {error}");
            return;
        }
    };

    match BRIDGE.lock() {
        Ok(mut slot) => {
            *slot = Some(Bridge { vm, app });

            log::info!("Android intents: bridge ready");
        }
        Err(_) => {
            log::error!("Android intents: the bridge lock is poisoned");
        }
    }
}

/// Opens the system share sheet with `text` as `text/plain`.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when no activity handles the send intent.
pub fn share_text(text: &str) -> Result<(), PlatformError> {
    let (vm, app) = handles()?;
    let Some(activity) = activity(&app) else {
        return Err(PlatformError::NotRunning);
    };

    let mut env = attach(&vm)?;

    let result = env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| {
        let intent = new_intent(env)?;

        let action = new_string(env, ACTION_SEND, "the share action")?;
        call_chain(env, &intent, "setAction", "(Ljava/lang/String;)Landroid/content/Intent;", &[JValue::Object(&action)])?;

        let mime = new_string(env, MIME_TEXT_PLAIN, "the share MIME type")?;
        call_chain(env, &intent, "setType", "(Ljava/lang/String;)Landroid/content/Intent;", &[JValue::Object(&mime)])?;

        let key = new_string(env, EXTRA_TEXT, "the shared text key")?;
        let value = new_string(env, text, "the shared text")?;
        call_chain(env, &intent, "putExtra", "(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;", &[JValue::Object(&key), JValue::Object(&value)])?;

        let title = new_string(env, CHOOSER_TITLE, "the chooser title")?;
        let chooser = call_static_object(
            env,
            "android/content/Intent",
            "createChooser",
            "(Landroid/content/Intent;Ljava/lang/CharSequence;)Landroid/content/Intent;",
            &[JValue::Object(&intent), JValue::Object(&title)],
        )?;

        start_activity(env, &activity, &chooser)
    });

    finish(env, result, "share text")
}

/// Opens `url` in the browser.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when no activity handles the URI.
pub fn open_url(url: &str) -> Result<(), PlatformError> {
    let (vm, app) = handles()?;
    let Some(activity) = activity(&app) else {
        return Err(PlatformError::NotRunning);
    };

    let mut env = attach(&vm)?;

    let result = env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| {
        let intent = new_intent(env)?;

        let action = new_string(env, ACTION_VIEW, "the view action")?;
        call_chain(
            env,
            &intent,
            "setAction",
            "(Ljava/lang/String;)Landroid/content/Intent;",
            &[JValue::Object(&action)],
        )?;

        let raw = new_string(env, url, "the link")?;
        let uri = call_static_object(
            env,
            "android/net/Uri",
            "parse",
            "(Ljava/lang/String;)Landroid/net/Uri;",
            &[JValue::Object(&raw)],
        )?;

        call_chain(
            env,
            &intent,
            "setData",
            "(Landroid/net/Uri;)Landroid/content/Intent;",
            &[JValue::Object(&uri)],
        )?;

        start_activity(env, &activity, &intent)
    });

    finish(env, result, "open link")
}

fn finish(
    mut env: jni::AttachGuard<'_>,
    result: Result<(), Failure>,
    operation: &str,
) -> Result<(), PlatformError> {
    match result {
        Ok(()) => {
            log::info!("Android intents: {operation} handed to the platform");
            Ok(())
        }
        Err(failure) => {
            clear_exception(&mut env, "the local reference frame");
            log::warn!("Android intents: cannot {operation}: {failure}");

            Err(PlatformError::Rejected(failure.0))
        }
    }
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

fn new_intent<'local>(
    env: &mut JNIEnv<'local>,
) -> Result<JObject<'local>, Failure> {
    match env.new_object("android/content/Intent", "()V", &[]) {
        Ok(intent) => Ok(intent),
        Err(error) => Err(describe_failure(env, "Intent()", error)),
    }
}

fn call_static_object<'local>(
    env: &mut JNIEnv<'local>,
    class: &str,
    method: &str,
    signature: &str,
    arguments: &[JValue<'_, '_>],
) -> Result<JObject<'local>, Failure> {
    let result =
        match env.call_static_method(class, method, signature, arguments) {
            Ok(result) => result,
            Err(error) => return Err(describe_failure(env, method, error)),
        };

    match result.l() {
        Ok(object) => Ok(object),
        Err(error) => Err(describe_failure(env, method, error)),
    }
}

fn start_activity(
    env: &mut JNIEnv<'_>,
    activity: &JObject<'_>,
    intent: &JObject<'_>,
) -> Result<(), Failure> {
    match env.call_method(
        activity,
        "startActivity",
        "(Landroid/content/Intent;)V",
        &[JValue::Object(intent)],
    ) {
        Ok(_) => Ok(()),
        Err(error) => Err(describe_failure(env, "startActivity", error)),
    }
}
