//! Android activity bridge: results, permissions, new intents,
//! picture-in-picture, configuration changes and back gestures.
//!
//! `IcedActivity` queues one record per callback; this module drains the queue
//! and maps each record to a platform event. The class name and event
//! constants are shared with the Kotlin source.
#![allow(unsafe_code)]

use std::sync::Mutex;
use std::time::{Duration, Instant};

use jni::objects::{JBooleanArray, JObject, JObjectArray, JString, JValue};
use jni::{JNIEnv, JavaVM};

use winit::platform::android::activity::AndroidApp;

use crate::android::error::PlatformError;
use crate::android::jni::{
    Failure, LOCAL_FRAME_CAPACITY, attach, call_object, call_void,
    clear_exception, describe_failure, new_string, new_string_array,
};
use crate::android_protocol::{ActivityEvent, ActivityEventKind};

/// The Kotlin class that owns the queue; renaming it breaks the JNI side.
const ACTIVITY_CLASS: &str = "rs.iced.activity.IcedActivity";

/// Wake interval while a request is outstanding; a dialog does not pause the
/// activity, and no lifecycle event wakes the loop.
pub(crate) const POLL_INTERVAL: Duration = Duration::from_millis(250);

/// Stop polling after this long; a build that drops the callback would otherwise
/// keep the loop awake for the life of the process.
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// `Activity.RESULT_OK`: the started activity succeeded.
pub const RESULT_OK: i32 = -1;

/// `Activity.RESULT_CANCELED`: a dismissal, not a failure.
pub const RESULT_CANCELED: i32 = 0;

/// `Activity.RESULT_FIRST_USER`: the first code an application may define.
pub const RESULT_FIRST_USER: i32 = 1;

/// Request code for [`open_document`].
pub const REQUEST_OPEN_DOCUMENT: i32 = 1001;

/// Request code for [`create_document`].
pub const REQUEST_SAVE_DOCUMENT: i32 = 1002;

/// Request code for [`pick_image`].
pub const REQUEST_PICK_IMAGE: i32 = 1003;

/// Request code reserved for a camera capture result.
pub const REQUEST_CAPTURE_PHOTO: i32 = 1004;

/// Request code for [`request_permissions`].
pub const REQUEST_PERMISSIONS: i32 = 1005;

/// Request code for [`open_directory`].
pub const REQUEST_OPEN_DIRECTORY: i32 = 1006;

static BRIDGE: Mutex<Option<Bridge>> = Mutex::new(None);
static PENDING: Mutex<Option<Pending>> = Mutex::new(None);
/// Bounded: a caller that never polls cannot grow it for the process.
static ACTIVITY_RESULTS: Mutex<Vec<ActivityResult>> = Mutex::new(Vec::new());
static PERMISSION_RESULTS: Mutex<Vec<PermissionResult>> =
    Mutex::new(Vec::new());

struct Bridge {
    vm: JavaVM,
    app: AndroidApp,
}

struct Pending {
    outstanding: u32,
    /// Timeout runs from the first dispatch; reopening cannot extend it.
    started: Instant,
}

/// A result returned by a started activity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivityResult {
    /// Request code the app passed when it started the activity.
    pub request: i32,
    /// [`RESULT_OK`], [`RESULT_CANCELED`] or a custom code.
    pub result: i32,
    /// URI the activity returned, if any.
    pub data: Option<String>,
    /// URIs returned by a multi-item picker, in the platform's order.
    pub uris: Vec<String>,
    /// Text extra the activity returned, if any.
    pub text: Option<String>,
    /// Intent flags carried by the result, `0` if it had none.
    pub flags: i32,
}

/// The outcome of a permission dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionResult {
    /// Request code the app passed with the request.
    pub request: i32,
    /// Permissions that were requested, in the platform's order.
    pub permissions: Vec<String>,
    /// Whether each permission is granted, in the same order.
    pub granted: Vec<bool>,
}

/// Drops requests and results that belong to the previous activity.
pub(crate) fn reset_for_reentry() {
    match PENDING.lock() {
        Ok(mut slot) => *slot = None,
        Err(_) => log::error!("Android activity: the pending lock is poisoned"),
    }

    match ACTIVITY_RESULTS.lock() {
        Ok(mut queue) => queue.clear(),
        Err(_) => {
            log::error!("Android activity: the result queue lock is poisoned");
        }
    }

    match PERMISSION_RESULTS.lock() {
        Ok(mut queue) => queue.clear(),
        Err(_) => {
            log::error!(
                "Android activity: the permission result queue lock is poisoned"
            );
        }
    }
}

/// Call before the runtime; a failure logs and leaves the bridge uninitialized.
pub(crate) fn init(app: AndroidApp) {
    // SAFETY: winit hands over the process-wide Java VM pointer; iced never
    // destroys the VM, and the wrapper neither owns nor frees it.
    let vm = match unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) } {
        Ok(vm) => vm,
        Err(error) => {
            log::error!("Android activity: cannot use the Java VM: {error}");
            return;
        }
    };

    let mut env = match vm.attach_current_thread() {
        Ok(env) => env,
        Err(error) => {
            log::error!(
                "Android activity: cannot attach the main thread: {error}"
            );
            return;
        }
    };

    if app.activity_as_ptr().is_null() {
        log::error!("Android activity: activity is not available");
        return;
    }

    // SAFETY: the activity handle is borrowed for this call; the app is
    // re-read after a recreation.
    let activity = unsafe { JObject::from_raw(app.activity_as_ptr().cast()) };

    warn_on_system_activity(&mut env, &activity);

    drop(env);

    match BRIDGE.lock() {
        Ok(mut slot) => {
            *slot = Some(Bridge { vm, app });
        }
        Err(_) => {
            log::error!("Android activity: the bridge lock is poisoned");
            return;
        }
    }

    log::info!("Android activity: bridge ready");
}

/// One startup warning when the manifest starts the system `NativeActivity`;
/// activity and permission results then never reach iced.
fn warn_on_system_activity(env: &mut JNIEnv<'_>, activity: &JObject<'_>) {
    let result = env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| {
        let class = call_object(
            env,
            activity,
            "getClass",
            "()Ljava/lang/Class;",
            &[],
            "Object.getClass",
        )?;

        let name = call_object(
            env,
            &class,
            "getName",
            "()Ljava/lang/String;",
            &[],
            "Class.getName",
        )?;

        match env.get_string(&JString::from(name)) {
            Ok(name) => Ok(String::from(name)),
            Err(error) => Err(describe_failure(env, "Class.getName", error)),
        }
    });

    match result {
        Ok(name) if name == ACTIVITY_CLASS => {}
        Ok(name) => log::warn!(
            "Android activity: the manifest starts `{name}` instead of \
             `{ACTIVITY_CLASS}`; activity and permission results will not \
             reach iced"
        ),
        Err(failure) => {
            clear_exception(env, "the activity class lookup");

            log::warn!(
                "Android activity: cannot inspect the activity class: {failure}"
            );
        }
    }
}

/// Drains queued events; a missing bridge yields no events and logs nothing.
///
/// The queue is written on the Java main thread; `ConcurrentLinkedQueue`
/// provides the hand-off; no JNI lock spans both sides.
pub(crate) fn drain() -> Vec<ActivityEvent> {
    let Ok((vm, app)) = handles() else {
        return Vec::new();
    };

    let Some(activity) = activity(&app) else {
        return Vec::new();
    };

    let Ok(mut env) = attach(&vm) else {
        log::warn!("Android activity: cannot attach the event-loop thread");

        return Vec::new();
    };

    let result = env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| {
        let mut events = Vec::new();

        loop {
            let event = env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| {
                poll_one(env, &activity)
            })?;

            match event {
                Some(event) => events.push(event),
                None => break,
            }
        }

        Ok(events)
    });

    match finish(env, result, "drain the activity events") {
        Ok(events) => {
            for event in &events {
                record(event);
            }

            events
        }
        Err(error) => {
            log::warn!("Android activity: {error}");

            Vec::new()
        }
    }
}

fn poll_one(
    env: &mut JNIEnv<'_>,
    activity: &JObject<'_>,
) -> Result<Option<ActivityEvent>, Failure> {
    let value = match env.call_method(
        activity,
        "pollEvent",
        "()Lrs/iced/activity/IcedActivity$Event;",
        &[],
    ) {
        Ok(value) => value,
        Err(error) => {
            return Err(describe_failure(env, "IcedActivity.pollEvent", error));
        }
    };

    let record = match value.l() {
        Ok(record) => record,
        Err(error) => {
            return Err(describe_failure(env, "IcedActivity.pollEvent", error));
        }
    };

    if record.is_null() {
        return Ok(None);
    }

    read_event(env, &record)
}

fn read_event(
    env: &mut JNIEnv<'_>,
    record: &JObject<'_>,
) -> Result<Option<ActivityEvent>, Failure> {
    let kind = int_field(env, record, "type")?;

    let Some(kind) = ActivityEventKind::from_type(kind) else {
        log::warn!(
            "Android activity: ignoring an unknown event type ({kind}); \
             the Java and Rust sides disagree on the protocol"
        );

        return Ok(None);
    };

    Ok(Some(ActivityEvent {
        kind,
        request: int_field(env, record, "requestCode")?,
        result: int_field(env, record, "resultCode")?,
        data: string_field(env, record, "data")?,
        text: string_field(env, record, "text")?,
        mime: string_field(env, record, "mime")?,
        flags: int_field(env, record, "flags")?,
        permissions: string_array_field(env, record, "permissions")?,
        uris: string_array_field(env, record, "uris")?,
        granted: boolean_array_field(env, record, "granted")?,
        in_picture_in_picture: boolean_field(env, record, "flag")?,
        // `flag` carries the picture-in-picture and multi-window state.
        in_multi_window: boolean_field(env, record, "flag")?,
        level: int_field(env, record, "level")?,
        x: float_field(env, record, "x")?,
        y: float_field(env, record, "y")?,
    }))
}

/// Shows the document picker; the answer arrives as [`ActivityResult`].
///
/// # Errors
///
/// [`PlatformError::NotRunning`] before the runtime stores the activity,
/// [`PlatformError::Rejected`] when the platform rejects the request.
pub fn open_document(
    mime_types: &[&str],
    request: i32,
    allow_multiple: bool,
) -> Result<(), PlatformError> {
    let outcome = dispatch("open the document picker", |env, activity| {
        let mime_types =
            new_string_array(env, mime_types, "the document MIME types")?;

        call_void(
            env,
            activity,
            "openDocument",
            "([Ljava/lang/String;IZ)V",
            &[
                JValue::Object(&mime_types),
                JValue::Int(request),
                JValue::Bool(u8::from(allow_multiple)),
            ],
            "IcedActivity.openDocument",
        )
    });

    if outcome.is_ok() {
        mark_pending();
    }

    outcome
}

/// Shows the directory picker; the tree URI arrives as [`ActivityResult`].
///
/// # Errors
///
/// [`PlatformError::Rejected`] when no application handles the intent.
pub fn open_directory(request: i32) -> Result<(), PlatformError> {
    let outcome = dispatch("open the directory picker", |env, activity| {
        call_void(
            env,
            activity,
            "openDirectory",
            "(I)V",
            &[JValue::Int(request)],
            "IcedActivity.openDirectory",
        )
    });

    if outcome.is_ok() {
        mark_pending();
    }

    outcome
}

/// Shows the document creator pre-filled with `title` and `mime`.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when no application handles the intent.
pub fn create_document(
    title: &str,
    mime: &str,
    request: i32,
) -> Result<(), PlatformError> {
    let outcome = dispatch("open the document creator", |env, activity| {
        let title = new_string(env, title, "the document title")?;
        let mime = new_string(env, mime, "the document MIME type")?;

        call_void(
            env,
            activity,
            "createDocument",
            "(Ljava/lang/String;Ljava/lang/String;I)V",
            &[
                JValue::Object(&title),
                JValue::Object(&mime),
                JValue::Int(request),
            ],
            "IcedActivity.createDocument",
        )
    });

    if outcome.is_ok() {
        mark_pending();
    }

    outcome
}

/// Shows the image picker; the URI arrives as [`ActivityResult`].
///
/// # Errors
///
/// [`PlatformError::Rejected`] when no application handles the intent.
pub fn pick_image(request: i32) -> Result<(), PlatformError> {
    let outcome = dispatch("open the image picker", |env, activity| {
        call_void(
            env,
            activity,
            "pickImage",
            "(I)V",
            &[JValue::Int(request)],
            "IcedActivity.pickImage",
        )
    });

    if outcome.is_ok() {
        mark_pending();
    }

    outcome
}

/// Like `platform::request_permissions`, but reports the outcome as an event.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when the activity is gone; the answer arrives
/// later as [`PlatformEvent::PermissionResult`].
pub fn request_permissions(
    permissions: &[&str],
    request: i32,
) -> Result<(), PlatformError> {
    let outcome = dispatch("request permissions", |env, activity| {
        let permissions =
            new_string_array(env, permissions, "the permission names")?;

        call_void(
            env,
            activity,
            "requestPermissionsWithResult",
            "([Ljava/lang/String;I)V",
            &[JValue::Object(&permissions), JValue::Int(request)],
            "IcedActivity.requestPermissionsWithResult",
        )
    });

    if outcome.is_ok() {
        mark_pending();
        // "Never asked" and "refused for good" look identical.
        crate::android::permissions::note_requested(permissions);
    }

    outcome
}

/// Takes the oldest untaken activity result; the queue drops the oldest.
pub fn take_activity_result() -> Option<ActivityResult> {
    match ACTIVITY_RESULTS.lock() {
        Ok(queue) if queue.is_empty() => None,
        Ok(mut queue) => Some(queue.remove(0)),
        Err(_) => {
            log::warn!("Android activity: the result lock is poisoned");

            None
        }
    }
}

/// Takes the oldest untaken permission result.
pub fn take_permission_result() -> Option<PermissionResult> {
    match PERMISSION_RESULTS.lock() {
        Ok(queue) if queue.is_empty() => None,
        Ok(mut queue) => Some(queue.remove(0)),
        Err(_) => {
            log::warn!("Android activity: the result lock is poisoned");

            None
        }
    }
}

pub(crate) fn is_pending() -> bool {
    pending_deadline(Instant::now()).is_some()
}

/// Next wake time for a pending answer; `None` means keep sleeping.
pub(crate) fn poll_deadline(now: Instant) -> Option<Instant> {
    pending_deadline(now)
}

fn pending_deadline(now: Instant) -> Option<Instant> {
    let Ok(mut slot) = PENDING.lock() else {
        log::warn!("Android activity: the pending lock is poisoned");

        return None;
    };

    let pending = slot.as_mut()?;

    if pending.outstanding == 0 {
        *slot = None;

        return None;
    }

    if now.saturating_duration_since(pending.started) >= RESPONSE_TIMEOUT {
        log::warn!(
            "Android activity: no result after {} seconds; the event loop \
             stops polling",
            RESPONSE_TIMEOUT.as_secs()
        );

        *slot = None;

        return None;
    }

    Some(now + POLL_INTERVAL)
}

fn mark_pending() {
    let Ok(mut slot) = PENDING.lock() else {
        log::warn!("Android activity: the pending lock is poisoned");

        return;
    };

    match slot.as_mut() {
        Some(pending) => {
            pending.outstanding = pending.outstanding.saturating_add(1);
        }
        None => {
            *slot = Some(Pending {
                outstanding: 1,
                started: Instant::now(),
            });
        }
    }
}

fn resolve_pending() {
    let Ok(mut slot) = PENDING.lock() else {
        log::warn!("Android activity: the pending lock is poisoned");

        return;
    };

    let Some(pending) = slot.as_mut() else {
        return;
    };

    pending.outstanding = pending.outstanding.saturating_sub(1);

    if pending.outstanding == 0 {
        *slot = None;
    }
}

const RESULT_QUEUE_CAPACITY: usize = 8;

fn push_result<T>(queue: &Mutex<Vec<T>>, result: T) {
    match queue.lock() {
        Ok(mut queue) => {
            queue.push(result);

            if queue.len() > RESULT_QUEUE_CAPACITY {
                let _ = queue.remove(0);
            }
        }
        Err(_) => {
            log::warn!("Android activity: a result queue lock is poisoned");
        }
    }
}

fn record(event: &ActivityEvent) {
    match event.kind {
        ActivityEventKind::ActivityResult => {
            let result = ActivityResult {
                request: event.request,
                result: event.result,
                data: event.data.clone(),
                uris: event.uris.clone(),
                text: event.text.clone(),
                flags: event.flags,
            };

            push_result(&ACTIVITY_RESULTS, result);

            resolve_pending();
        }
        ActivityEventKind::PermissionResult => {
            let result = PermissionResult {
                request: event.request,
                permissions: event.permissions.clone(),
                granted: event.granted.clone(),
            };

            push_result(&PERMISSION_RESULTS, result);

            resolve_pending();
        }
        ActivityEventKind::NewIntent
        | ActivityEventKind::PictureInPicture
        | ActivityEventKind::MultiWindow
        | ActivityEventKind::ConfigurationChanged
        | ActivityEventKind::Back
        | ActivityEventKind::Resumed
        | ActivityEventKind::DragDrop => {}
        ActivityEventKind::Failure => {
            // A Java-side failure is the response to a pending request.
            // Releasing it here stops the 250 ms poll before the timeout.
            resolve_pending();
        }
        ActivityEventKind::TrimMemory => {
            // The level is this event's only content.
            log::info!("Android activity: memory trim level {}", event.level);
        }
    }
}

fn dispatch<F>(operation: &str, configure: F) -> Result<(), PlatformError>
where
    F: FnOnce(&mut JNIEnv<'_>, &JObject<'_>) -> Result<(), Failure>,
{
    let (vm, app) = handles()?;
    let Some(activity) = activity(&app) else {
        return Err(PlatformError::NotRunning);
    };

    let mut env = attach(&vm)?;

    let result = env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| {
        configure(env, &activity)
    });

    finish(env, result, operation)
}

/// Copies the process-wide JNI handles out of the registry.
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

/// Re-read every call: Android recreates the activity after background.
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

/// A missing coordinate reports `0.0`.
fn float_field(
    env: &mut JNIEnv<'_>,
    event: &JObject<'_>,
    field: &str,
) -> Result<f32, Failure> {
    let value = match env.get_field(event, field, "F") {
        Ok(value) => value,
        Err(error) => return Err(describe_failure(env, field, error)),
    };

    match value.f() {
        Ok(value) => Ok(value),
        Err(error) => Err(describe_failure(env, field, error)),
    }
}

fn boolean_field(
    env: &mut JNIEnv<'_>,
    record: &JObject<'_>,
    name: &str,
) -> Result<bool, Failure> {
    let value = match env.get_field(record, name, "Z") {
        Ok(value) => value,
        Err(error) => return Err(describe_failure(env, name, error)),
    };

    match value.z() {
        Ok(value) => Ok(value),
        Err(error) => Err(describe_failure(env, name, error)),
    }
}

fn string_field(
    env: &mut JNIEnv<'_>,
    record: &JObject<'_>,
    name: &str,
) -> Result<Option<String>, Failure> {
    let value = match env.get_field(record, name, "Ljava/lang/String;") {
        Ok(value) => value,
        Err(error) => return Err(describe_failure(env, name, error)),
    };

    let value = match value.l() {
        Ok(value) => value,
        Err(error) => return Err(describe_failure(env, name, error)),
    };

    if value.is_null() {
        return Ok(None);
    }

    match env.get_string(&JString::from(value)) {
        Ok(value) => Ok(Some(String::from(value))),
        Err(error) => Err(describe_failure(env, name, error)),
    }
}

fn string_array_field(
    env: &mut JNIEnv<'_>,
    record: &JObject<'_>,
    name: &str,
) -> Result<Vec<String>, Failure> {
    let value = match env.get_field(record, name, "[Ljava/lang/String;") {
        Ok(value) => value,
        Err(error) => return Err(describe_failure(env, name, error)),
    };

    let value = match value.l() {
        Ok(value) => value,
        Err(error) => return Err(describe_failure(env, name, error)),
    };

    if value.is_null() {
        return Ok(Vec::new());
    }

    let array = JObjectArray::from(value);

    let length = match env.get_array_length(&array) {
        Ok(length) => length,
        Err(error) => return Err(describe_failure(env, name, error)),
    };

    let mut values = Vec::with_capacity(length as usize);

    for index in 0..length {
        let element = match env.get_object_array_element(&array, index) {
            Ok(element) => element,
            Err(error) => return Err(describe_failure(env, name, error)),
        };

        if element.is_null() {
            values.push(String::new());

            continue;
        }

        match env.get_string(&JString::from(element)) {
            Ok(value) => values.push(String::from(value)),
            Err(error) => return Err(describe_failure(env, name, error)),
        }
    }

    Ok(values)
}

fn boolean_array_field(
    env: &mut JNIEnv<'_>,
    record: &JObject<'_>,
    name: &str,
) -> Result<Vec<bool>, Failure> {
    let value = match env.get_field(record, name, "[Z") {
        Ok(value) => value,
        Err(error) => return Err(describe_failure(env, name, error)),
    };

    let value = match value.l() {
        Ok(value) => value,
        Err(error) => return Err(describe_failure(env, name, error)),
    };

    if value.is_null() {
        return Ok(Vec::new());
    }

    let array = JBooleanArray::from(value);

    let length = match env.get_array_length(&array) {
        Ok(length) => length,
        Err(error) => return Err(describe_failure(env, name, error)),
    };

    let mut buffer = vec![0u8; length as usize];

    if let Err(error) = env.get_boolean_array_region(&array, 0, &mut buffer) {
        return Err(describe_failure(env, name, error));
    }

    Ok(buffer.into_iter().map(|value| value != 0).collect())
}

fn finish<T>(
    mut env: jni::AttachGuard<'_>,
    result: Result<T, Failure>,
    operation: &str,
) -> Result<T, PlatformError> {
    match result {
        Ok(value) => Ok(value),
        Err(failure) => {
            // `PushLocalFrame` can leave `OutOfMemoryError` pending; a pending
            // exception fails every later JNI call on the thread.
            clear_exception(&mut env, "the local reference frame");

            Err(PlatformError::Rejected(format!(
                "{operation} failed: {failure}"
            )))
        }
    }
}
