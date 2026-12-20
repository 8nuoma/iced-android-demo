//! Android foreground audio service bridge.
//!
//! `rs.iced.service.AudioService` (Kotlin) plays a WAV through `MediaPlayer`.
//! `START` carries the absolute path in the `file` extra; class name, actions
//! and extra key are shared with the Kotlin source. No call writes `Window` or
//! `View` state, so none needs `runOnUiThread`.
#![allow(unsafe_code)]

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use jni::objects::{JObject, JString, JValue};
use jni::{JNIEnv, JavaVM};

use winit::platform::android::activity::AndroidApp;

use crate::android::error::PlatformError;
use crate::android::jni::{
    Failure, LOCAL_FRAME_CAPACITY, attach, call_chain, call_object, call_void,
    clear_exception, describe_failure, new_string,
};

const SERVICE_CLASS: &str = "rs.iced.service.AudioService";
const ACTION_START: &str = "rs.iced.action.START";
const ACTION_PAUSE: &str = "rs.iced.action.PAUSE";
const ACTION_RESUME: &str = "rs.iced.action.RESUME";
const ACTION_STOP: &str = "rs.iced.action.STOP";
const EXTRA_FILE: &str = "file";

static BRIDGE: Mutex<Option<Bridge>> = Mutex::new(None);
static AUDIO_RUNNING: AtomicBool = AtomicBool::new(false);

struct Bridge {
    vm: JavaVM,
    app: AndroidApp,
}

/// Call from `android_main` before the runtime starts.
pub fn init(app: AndroidApp) {
    // SAFETY: the VM pointer is owned by winit and lives for the process.
    let vm = match unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) } {
        Ok(vm) => vm,
        Err(error) => {
            log::error!(
                "Android audio service: cannot use the Java VM: {error}"
            );
            return;
        }
    };

    match BRIDGE.lock() {
        Ok(mut slot) => {
            *slot = Some(Bridge { vm, app });

            log::info!("Android audio service: bridge ready");
        }
        Err(_) => {
            log::error!("Android audio service: the bridge lock is poisoned");
        }
    }
}

/// `Context.getFilesDir()`, stable for the installed app; `None` before the
/// runtime starts or on a failed call.
pub fn files_dir() -> Option<PathBuf> {
    let (vm, app) = match handles() {
        Ok(handles) => handles,
        Err(error) => {
            log::warn!(
                "Android audio service: cannot read the files directory: {error}"
            );

            return None;
        }
    };
    let activity = activity(&app)?;
    let mut env = match attach(&vm) {
        Ok(env) => env,
        Err(error) => {
            log::warn!(
                "Android audio service: cannot read the files directory: {error}"
            );

            return None;
        }
    };

    let result = env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| {
        let directory = call_object(
            env,
            &activity,
            "getFilesDir",
            "()Ljava/io/File;",
            &[],
            "Context.getFilesDir",
        )?;

        let path = call_object(
            env,
            &directory,
            "getAbsolutePath",
            "()Ljava/lang/String;",
            &[],
            "File.getAbsolutePath",
        )?;

        let path = JString::from(path);

        let path = match env.get_string(&path) {
            Ok(path) => path,
            Err(error) => {
                return Err(describe_failure(
                    env,
                    "File.getAbsolutePath",
                    error,
                ));
            }
        };

        Ok(PathBuf::from(String::from(path)))
    });

    match result {
        Ok(path) => Some(path),
        Err(failure) => {
            clear_exception(&mut env, "the local reference frame");
            log::warn!(
                "Android audio service: cannot read the files directory: {failure}"
            );

            None
        }
    }
}

/// Absolute, app-readable `path`; the service loops it and posts the playback
/// notification. Decode failures reach logcat only.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when the audio service is not declared or the
/// platform refuses the start.
pub fn start_audio(path: &str) -> Result<(), PlatformError> {
    let (vm, app) = handles()?;
    let Some(activity) = activity(&app) else {
        return Err(PlatformError::NotRunning);
    };

    let mut env = attach(&vm)?;

    let result = env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| {
        let class = service_class(env, &activity)?;

        let intent = match env.new_object(
            "android/content/Intent",
            "(Landroid/content/Context;Ljava/lang/Class;)V",
            &[JValue::Object(&activity), JValue::Object(&class)],
        ) {
            Ok(intent) => intent,
            Err(error) => {
                return Err(describe_failure(env, "Intent(Context, Class)", error));
            }
        };

        // A START intent without an action is a framework restart and stops the
        // service.
        let action = new_string(env, ACTION_START, "the audio start action")?;

        call_chain(
            env,
            &intent,
            "setAction",
            "(Ljava/lang/String;)Landroid/content/Intent;",
            &[JValue::Object(&action)],
        )?;

        let key = new_string(env, EXTRA_FILE, "the audio file key")?;
        let value = new_string(env, path, "the audio file path")?;

        call_chain(
            env,
            &intent,
            "putExtra",
            "(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;",
            &[JValue::Object(&key), JValue::Object(&value)],
        )?;

        let component = call_object(
            env,
            &activity,
            "startForegroundService",
            "(Landroid/content/Intent;)Landroid/content/ComponentName;",
            &[JValue::Object(&intent)],
            "Context.startForegroundService",
        )?;

        if component.is_null() {
            return Err(Failure(format!(
                "the platform did not find {SERVICE_CLASS}; declare the service in the manifest"
            )));
        }

        Ok(())
    });

    let outcome = finish(env, result, "start background audio");

    if outcome.is_ok() {
        AUDIO_RUNNING.store(true, Ordering::Release);
    }

    outcome
}

/// Keeps the player and notification alive; `stop_audio` releases both.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when the audio service is not running or the
/// platform refuses the command.
pub fn pause_audio() -> Result<(), PlatformError> {
    control(ACTION_PAUSE, "pause background audio")
}

/// Resumes a paused track.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when the audio service is not running or the
/// platform refuses the command.
pub fn resume_audio() -> Result<(), PlatformError> {
    control(ACTION_RESUME, "resume background audio")
}

/// `STOP` lets `onDestroy` release the player; `stopService` then makes sure
/// the service is gone.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when the audio service is not running or the
/// platform refuses the command.
pub fn stop_audio() -> Result<(), PlatformError> {
    let (vm, app) = handles()?;
    let Some(activity) = activity(&app) else {
        return Err(PlatformError::NotRunning);
    };

    let mut env = attach(&vm)?;

    let result = env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| {
        let class = service_class(env, &activity)?;
        let intent = intent_with_action(env, &activity, &class, ACTION_STOP)?;

        let component = call_object(
            env,
            &activity,
            "startService",
            "(Landroid/content/Intent;)Landroid/content/ComponentName;",
            &[JValue::Object(&intent)],
            "Context.startService",
        )?;

        if component.is_null() {
            log::info!(
                "Android audio service: the platform has no service instance to stop"
            );
        }

        let stopped = call_boolean(
            env,
            &activity,
            "stopService",
            "(Landroid/content/Intent;)Z",
            &[JValue::Object(&intent)],
            "Context.stopService",
        )?;

        if !stopped {
            log::info!(
                "Android audio service: the platform reports no running service"
            );
        }

        Ok(())
    });

    let outcome = finish(env, result, "stop background audio");

    if outcome.is_ok() {
        AUDIO_RUNNING.store(false, Ordering::Release);
    }

    outcome
}

/// Mirrors this module's last start or stop request, not the platform: `false`
/// after a process restart even if the service survived.
pub fn is_audio_running() -> bool {
    AUDIO_RUNNING.load(Ordering::Acquire)
}

/// The audio service keeps playing in the background.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when the activity is gone or the platform
/// refuses the move.
pub fn move_task_to_back() -> Result<(), PlatformError> {
    let (vm, app) = handles()?;
    let Some(activity) = activity(&app) else {
        return Err(PlatformError::NotRunning);
    };

    let mut env = attach(&vm)?;

    let result = env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| {
        let moved = call_boolean(
            env,
            &activity,
            "moveTaskToBack",
            "(Z)Z",
            &[JValue::Bool(1)],
            "Activity.moveTaskToBack",
        )?;

        if !moved {
            log::warn!(
                "Android audio service: the task is already in the background"
            );
        }

        Ok(())
    });

    finish(env, result, "move the task to the back")
}

/// The service can outlive the activity; stop playback through `stop_audio`.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when the activity is gone.
pub fn finish_activity() -> Result<(), PlatformError> {
    let (vm, app) = handles()?;
    let Some(activity) = activity(&app) else {
        return Err(PlatformError::NotRunning);
    };

    let mut env = attach(&vm)?;

    let result = env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| {
        call_void(env, &activity, "finish", "()V", &[], "Activity.finish")
    });

    finish(env, result, "finish the activity")
}

fn control(action: &str, operation: &str) -> Result<(), PlatformError> {
    let (vm, app) = handles()?;
    let Some(activity) = activity(&app) else {
        return Err(PlatformError::NotRunning);
    };

    let mut env = attach(&vm)?;

    let result = env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| {
        let class = service_class(env, &activity)?;
        let intent = intent_with_action(env, &activity, &class, action)?;

        let component = call_object(
            env,
            &activity,
            "startService",
            "(Landroid/content/Intent;)Landroid/content/ComponentName;",
            &[JValue::Object(&intent)],
            "Context.startService",
        )?;

        if component.is_null() {
            return Err(Failure(format!(
                "the platform did not find {SERVICE_CLASS}; declare the service in the manifest"
            )));
        }

        Ok(())
    });

    finish(env, result, operation)
}

fn service_class<'local>(
    env: &mut JNIEnv<'local>,
    activity: &JObject<'_>,
) -> Result<JObject<'local>, Failure> {
    let loader = call_object(
        env,
        activity,
        "getClassLoader",
        "()Ljava/lang/ClassLoader;",
        &[],
        "Context.getClassLoader",
    )?;

    let name = new_string(env, SERVICE_CLASS, "the service class name")?;

    call_object(
        env,
        &loader,
        "loadClass",
        "(Ljava/lang/String;)Ljava/lang/Class;",
        &[JValue::Object(&name)],
        "ClassLoader.loadClass",
    )
}

fn intent_with_action<'local>(
    env: &mut JNIEnv<'local>,
    activity: &JObject<'_>,
    class: &JObject<'_>,
    action: &str,
) -> Result<JObject<'local>, Failure> {
    let intent = match env.new_object(
        "android/content/Intent",
        "(Landroid/content/Context;Ljava/lang/Class;)V",
        &[JValue::Object(activity), JValue::Object(class)],
    ) {
        Ok(intent) => intent,
        Err(error) => {
            return Err(describe_failure(env, "Intent(Context, Class)", error));
        }
    };

    let action = new_string(env, action, "the audio action")?;

    call_chain(
        env,
        &intent,
        "setAction",
        "(Ljava/lang/String;)Landroid/content/Intent;",
        &[JValue::Object(&action)],
    )?;

    Ok(intent)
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

fn call_boolean(
    env: &mut JNIEnv<'_>,
    target: &JObject<'_>,
    method: &str,
    signature: &str,
    arguments: &[JValue<'_, '_>],
    operation: &str,
) -> Result<bool, Failure> {
    let value = match env.call_method(target, method, signature, arguments) {
        Ok(value) => value,
        Err(error) => return Err(describe_failure(env, operation, error)),
    };

    match value.z() {
        Ok(flag) => Ok(flag),
        Err(error) => Err(describe_failure(env, operation, error)),
    }
}

fn finish<T>(
    mut env: jni::AttachGuard<'_>,
    result: Result<T, Failure>,
    operation: &str,
) -> Result<T, PlatformError> {
    match result {
        Ok(value) => {
            log::info!(
                "Android audio service: {operation} handed to the platform"
            );

            Ok(value)
        }
        Err(failure) => {
            clear_exception(&mut env, "the local reference frame");
            log::warn!("Android audio service: cannot {operation}: {failure}");

            Err(PlatformError::Rejected(failure.0))
        }
    }
}
