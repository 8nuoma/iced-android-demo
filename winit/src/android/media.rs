//! Android media session bridge: transport events, metadata and playback state.
//!
//! `AudioService` (Kotlin) owns the `MediaSession`; a static queue and a
//! `[playing, offset_ms]` snapshot are the only hand-off. Event types: 1 play,
//! 2 pause, 3 stop, 4 next, 5 previous, 6 seek; the queue keeps 32, oldest out.
//! Commands go by `startService`, refused in the background from API 26.
#![allow(unsafe_code)]

use std::sync::Mutex;

use jni::objects::{JClass, JLongArray, JObject, JValue};
use jni::{JNIEnv, JavaVM};

use winit::platform::android::activity::AndroidApp;

use crate::android::error::PlatformError;
use crate::android::jni::{
    Failure, LOCAL_FRAME_CAPACITY, attach, call_chain, call_object,
    clear_exception, describe_failure, new_string,
};

const SERVICE_CLASS: &str = "rs.iced.service.AudioService";
// Actions and extras shared with AudioService.kt.
const ACTION_SEEK: &str = "rs.iced.action.SEEK";
const ACTION_METADATA: &str = "rs.iced.action.METADATA";
const EXTRA_TITLE: &str = "title";
const EXTRA_ARTIST: &str = "artist";
const EXTRA_DURATION: &str = "duration";
const EXTRA_POSITION: &str = "position";
const EVENT_PLAY: i32 = 1;
const EVENT_PAUSE: i32 = 2;
const EVENT_STOP: i32 = 3;
const EVENT_NEXT: i32 = 4;
const EVENT_PREVIOUS: i32 = 5;
const EVENT_SEEK: i32 = 6;
const SNAPSHOT_LENGTH: i32 = 2;

static BRIDGE: Mutex<Option<Bridge>> = Mutex::new(None);

struct Bridge {
    vm: JavaVM,
    app: AndroidApp,
}

/// A transport request the platform sent to the media session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaEvent {
    /// Play key from the lock screen, notification or a headset.
    Play,
    /// Pause request.
    Pause,
    /// Stop request.
    Stop,
    /// Next track; the service plays one file, so only the app can honour it.
    Next,
    /// Previous track; see `Next`.
    Previous,
    /// Position in milliseconds.
    Seek(u64),
}

pub(crate) fn init(app: AndroidApp) {
    // SAFETY: the VM pointer is owned by winit and lives for the process.
    let vm = match unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) } {
        Ok(vm) => vm,
        Err(error) => {
            log::error!("Android media: cannot use the Java VM: {error}");
            return;
        }
    };

    match BRIDGE.lock() {
        Ok(mut slot) => {
            *slot = Some(Bridge { vm, app });

            log::info!("Android media: media session bridge ready");
        }
        Err(_) => {
            log::error!("Android media: the bridge lock is poisoned");
        }
    }
}

/// Pops the oldest queued request; `None` when empty or on a failed read,
/// which leaves the records queued for the next call.
pub fn take_media_event() -> Option<MediaEvent> {
    let (vm, app) = match handles() {
        Ok(handles) => handles,
        Err(error) => {
            log::warn!(
                "Android media: cannot take the transport event: {error}"
            );

            return None;
        }
    };
    let activity = activity(&app)?;
    let mut env = match attach(&vm) {
        Ok(env) => env,
        Err(error) => {
            log::warn!(
                "Android media: cannot take the transport event: {error}"
            );

            return None;
        }
    };

    let result = env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| {
        let class = JClass::from(service_class(env, &activity)?);

        poll_event(env, &class)
    });

    match result {
        Ok(event) => event,
        Err(failure) => {
            clear_exception(&mut env, "the local reference frame");

            log::warn!(
                "Android media: cannot read the transport event: {failure}"
            );

            None
        }
    }
}

/// Polled every frame; a failed call reports `false` without logging.
pub(crate) fn has_pending_events() -> bool {
    let Ok((vm, app)) = handles() else {
        return false;
    };

    let Some(activity) = activity(&app) else {
        return false;
    };

    let Ok(mut env) = attach(&vm) else {
        return false;
    };

    let result = env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| {
        let class = JClass::from(service_class(env, &activity)?);

        call_static_boolean(
            env,
            &class,
            "hasPendingEvents",
            "()Z",
            &[],
            "AudioService.hasPendingEvents",
        )
    });

    match result {
        Ok(pending) => pending,
        Err(failure) => {
            clear_exception(&mut env, "the local reference frame");

            log::warn!(
                "Android media: cannot inspect the transport queue: {failure}"
            );

            false
        }
    }
}

/// Clamps to the track start and the `int` range the Java player accepts.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when `AudioService` is undeclared or
/// the platform refuses; `NotRunning` before the activity exists.
pub fn seek_to(position_ms: u64) -> Result<(), PlatformError> {
    dispatch("seek the background audio", ACTION_SEEK, |env, intent| {
        let key = new_string(env, EXTRA_POSITION, "the seek position key")?;

        call_chain(
            env,
            intent,
            "putExtra",
            "(Ljava/lang/String;J)Landroid/content/Intent;",
            &[
                JValue::Object(&key),
                JValue::Long(i64::try_from(position_ms).unwrap_or(i64::MAX)),
            ],
        )
    })
}

/// Empty `artist` and zero `duration` are not published. Call during playback,
/// or the intent starts the service without a player and it stops.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when the activity is gone or the session refuses
/// the metadata.
pub fn set_metadata(
    title: &str,
    artist: &str,
    duration_ms: u64,
) -> Result<(), PlatformError> {
    dispatch(
        "publish the media metadata",
        ACTION_METADATA,
        |env, intent| {
            let title_key =
                new_string(env, EXTRA_TITLE, "the metadata title key")?;
            let title_value = new_string(env, title, "the metadata title")?;

            call_chain(
                env,
                intent,
                "putExtra",
                "(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;",
                &[JValue::Object(&title_key), JValue::Object(&title_value)],
            )?;

            let artist_key =
                new_string(env, EXTRA_ARTIST, "the metadata artist key")?;
            let artist_value = new_string(env, artist, "the metadata artist")?;

            call_chain(
                env,
                intent,
                "putExtra",
                "(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;",
                &[JValue::Object(&artist_key), JValue::Object(&artist_value)],
            )?;

            let duration_key =
                new_string(env, EXTRA_DURATION, "the metadata duration key")?;

            call_chain(
                env,
                intent,
                "putExtra",
                "(Ljava/lang/String;J)Landroid/content/Intent;",
                &[
                    JValue::Object(&duration_key),
                    JValue::Long(
                        i64::try_from(duration_ms).unwrap_or(i64::MAX),
                    ),
                ],
            )
        },
    )
}

/// One monitor read, so both values belong to the same state; the offset
/// moves in half-second steps while playing. `Some((false, 0))` before a start.
pub fn playback_state() -> Option<(bool, u64)> {
    let (vm, app) = match handles() {
        Ok(handles) => handles,
        Err(error) => {
            log::warn!(
                "Android media: cannot read the playback state: {error}"
            );

            return None;
        }
    };
    let activity = activity(&app)?;
    let mut env = match attach(&vm) {
        Ok(env) => env,
        Err(error) => {
            log::warn!(
                "Android media: cannot read the playback state: {error}"
            );

            return None;
        }
    };

    let result = env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| {
        read_snapshot(env, &activity)
    });

    match result {
        Ok(state) => Some(state),
        Err(failure) => {
            clear_exception(&mut env, "the local reference frame");

            log::warn!(
                "Android media: cannot read the playback state: {failure}"
            );

            None
        }
    }
}

/// Android 5+ rejects implicit service intents; the component is explicit.
fn dispatch<F>(
    operation: &str,
    action: &str,
    configure: F,
) -> Result<(), PlatformError>
where
    F: FnOnce(&mut JNIEnv<'_>, &JObject<'_>) -> Result<(), Failure>,
{
    let (vm, app) = handles()?;
    let Some(activity) = activity(&app) else {
        return Err(PlatformError::NotRunning);
    };

    let mut env = attach(&vm)?;

    let result = env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| {
        let class = service_class(env, &activity)?;
        let intent = intent_with_action(env, &activity, &class, action)?;

        configure(env, &intent)?;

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

/// An unknown type is logged and skipped; `None` also means empty.
fn poll_event(
    env: &mut JNIEnv<'_>,
    class: &JClass<'_>,
) -> Result<Option<MediaEvent>, Failure> {
    let value = match env.call_static_method(
        class,
        "pollEvent",
        "()Lrs/iced/service/AudioService$Event;",
        &[],
    ) {
        Ok(value) => value,
        Err(error) => {
            return Err(describe_failure(env, "AudioService.pollEvent", error));
        }
    };

    let record = match value.l() {
        Ok(record) => record,
        Err(error) => {
            return Err(describe_failure(env, "AudioService.pollEvent", error));
        }
    };

    if record.is_null() {
        return Ok(None);
    }

    let kind = int_field(env, &record, "type")?;
    let position = long_field(env, &record, "positionMs")?;

    match map_event(kind, position) {
        Some(event) => Ok(Some(event)),
        None => {
            log::warn!(
                "Android media: ignoring an unknown transport event ({kind}); \
                 the Java and Rust sides disagree on the protocol"
            );

            Ok(None)
        }
    }
}

fn read_snapshot(
    env: &mut JNIEnv<'_>,
    activity: &JObject<'_>,
) -> Result<(bool, u64), Failure> {
    let class = JClass::from(service_class(env, activity)?);

    let value =
        match env.call_static_method(&class, "readSnapshot", "()[J", &[]) {
            Ok(value) => value,
            Err(error) => {
                return Err(describe_failure(
                    env,
                    "AudioService.readSnapshot",
                    error,
                ));
            }
        };

    let array = match value.l() {
        Ok(array) => array,
        Err(error) => {
            return Err(describe_failure(
                env,
                "AudioService.readSnapshot",
                error,
            ));
        }
    };

    if array.is_null() {
        return Err(Failure(String::from(
            "AudioService.readSnapshot returned no snapshot",
        )));
    }

    let array = JLongArray::from(array);

    let length = match env.get_array_length(&array) {
        Ok(length) => length,
        Err(error) => {
            return Err(describe_failure(
                env,
                "AudioService.readSnapshot",
                error,
            ));
        }
    };

    if length != SNAPSHOT_LENGTH {
        return Err(Failure(format!(
            "AudioService.readSnapshot returned {length} fields instead of {SNAPSHOT_LENGTH}"
        )));
    }

    let mut values = [0_i64; SNAPSHOT_LENGTH as usize];

    if let Err(error) = env.get_long_array_region(&array, 0, &mut values) {
        return Err(describe_failure(env, "AudioService.readSnapshot", error));
    }

    Ok((values[0] != 0, values[1].max(0) as u64))
}

fn map_event(kind: i32, position_ms: i64) -> Option<MediaEvent> {
    match kind {
        EVENT_PLAY => Some(MediaEvent::Play),
        EVENT_PAUSE => Some(MediaEvent::Pause),
        EVENT_STOP => Some(MediaEvent::Stop),
        EVENT_NEXT => Some(MediaEvent::Next),
        EVENT_PREVIOUS => Some(MediaEvent::Previous),
        EVENT_SEEK => Some(MediaEvent::Seek(position_ms.max(0) as u64)),
        _ => None,
    }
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

    let action = new_string(env, action, "the media action")?;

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

fn call_static_boolean(
    env: &mut JNIEnv<'_>,
    class: &JClass<'_>,
    method: &str,
    signature: &str,
    arguments: &[JValue<'_, '_>],
    operation: &str,
) -> Result<bool, Failure> {
    let value =
        match env.call_static_method(class, method, signature, arguments) {
            Ok(value) => value,
            Err(error) => return Err(describe_failure(env, operation, error)),
        };

    match value.z() {
        Ok(flag) => Ok(flag),
        Err(error) => Err(describe_failure(env, operation, error)),
    }
}

fn int_field(
    env: &mut JNIEnv<'_>,
    record: &JObject<'_>,
    name: &str,
) -> Result<i32, Failure> {
    let value = match env.get_field(record, name, "I") {
        Ok(value) => value,
        Err(error) => return Err(describe_failure(env, name, error)),
    };

    match value.i() {
        Ok(value) => Ok(value),
        Err(error) => Err(describe_failure(env, name, error)),
    }
}

fn long_field(
    env: &mut JNIEnv<'_>,
    record: &JObject<'_>,
    name: &str,
) -> Result<i64, Failure> {
    let value = match env.get_field(record, name, "J") {
        Ok(value) => value,
        Err(error) => return Err(describe_failure(env, name, error)),
    };

    match value.j() {
        Ok(value) => Ok(value),
        Err(error) => Err(describe_failure(env, name, error)),
    }
}

fn finish<T>(
    mut env: jni::AttachGuard<'_>,
    result: Result<T, Failure>,
    operation: &str,
) -> Result<T, PlatformError> {
    match result {
        Ok(value) => {
            log::info!("Android media: {operation} handed to the platform");

            Ok(value)
        }
        Err(failure) => {
            clear_exception(&mut env, "the local reference frame");

            log::warn!("Android media: cannot {operation}: {failure}");

            Err(PlatformError::Rejected(failure.0))
        }
    }
}
