//! File sharing and shared-content intake: a shared file is copied into the
//! provider directory and the chooser gets a transient read grant.
//!
//! Calls run on the event-loop thread; starting an intent is a Binder round
//! trip, and no UI-thread hop is needed.
#![allow(unsafe_code)]

use std::path::Path;
use std::sync::Mutex;

use jni::objects::{JObject, JObjectArray, JString, JValue};
use jni::{JNIEnv, JavaVM};

use winit::platform::android::activity::AndroidApp;

use crate::android::error::PlatformError;
use crate::android::files::{SHARED_DIRECTORY, cache_dir};
use crate::android::jni::{
    Failure, LOCAL_FRAME_CAPACITY, attach, call_chain, clear_exception,
    describe_failure, new_string,
};

/// Must match the `android:authorities` entry injected by
/// `tools/pack-apk.ps1`.
const PROVIDER_AUTHORITY: &str = "rs.iced.android_demo.files";
const ACTION_SEND: &str = "android.intent.action.SEND";
const EXTRA_STREAM: &str = "android.intent.extra.STREAM";
const FLAG_GRANT_READ_URI_PERMISSION: i32 = 0x0000_0001;
const CHOOSER_TITLE: &str = "分享";
const TAKE_SHARED_CONTENT_SIGNATURE: &str =
    "()Lrs/iced/activity/IcedActivity$Event;";

static BRIDGE: Mutex<Option<Bridge>> = Mutex::new(None);

/// Content handed to this app by another application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedContent {
    /// Shared text, when the sender included `EXTRA_TEXT`.
    pub text: Option<String>,
    /// Shared document URI, when the sender included `EXTRA_STREAM`.
    pub uri: Option<String>,
    /// MIME type reported by the sender's intent.
    pub mime: Option<String>,
    /// Every stream URI of an `ACTION_SEND_MULTIPLE` share.
    pub uris: Vec<String>,
}

struct Bridge {
    vm: JavaVM,
    app: AndroidApp,
}

pub(crate) fn init(app: AndroidApp) {
    // SAFETY: the VM pointer is owned by winit and lives for the process.
    let vm = match unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) } {
        Ok(vm) => vm,
        Err(error) => {
            log::error!("Android file share: cannot use the Java VM: {error}");
            return;
        }
    };

    match BRIDGE.lock() {
        Ok(mut slot) => {
            *slot = Some(Bridge { vm, app });

            log::info!("Android file share: bridge ready");
        }
        Err(_) => {
            log::error!("Android file share: the bridge lock is poisoned");
        }
    }
}

/// Copies `path` into the provider directory and offers it through the chooser.
///
/// An existing staging copy of the same name is replaced.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when the file has no shareable name, cannot be
/// staged, or the platform has no provider for it.
pub fn share_file(path: &Path, mime: &str) -> Result<(), PlatformError> {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return Err(PlatformError::Rejected(format!(
            "{} has no file name that can be shared",
            path.display()
        )));
    };

    // Check the bridge first; an early caller gets `NotRunning`.
    let (vm, app) = handles()?;
    let Some(activity) = activity(&app) else {
        return Err(PlatformError::NotRunning);
    };

    let Some(cache) = cache_dir() else {
        return Err(PlatformError::Rejected(String::from(
            "the activity did not report a cache directory",
        )));
    };

    let shared = cache.join(SHARED_DIRECTORY);

    std::fs::create_dir_all(&shared).map_err(|error| {
        PlatformError::Rejected(format!(
            "cannot create {}: {error}",
            shared.display()
        ))
    })?;

    let staged = shared.join(name);

    let staged_bytes = std::fs::copy(path, &staged).map_err(|error| {
        PlatformError::Rejected(format!(
            "cannot copy {} to {}: {error}",
            path.display(),
            staged.display()
        ))
    })?;

    log::debug!(
        "Android file share: staged {staged_bytes} bytes at {}",
        staged.display()
    );

    let uri = format!(
        "content://{PROVIDER_AUTHORITY}/{}",
        encode_path_segment(name)
    );

    let mut env = attach(&vm)?;

    let result = env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| {
        let intent = new_intent(env)?;

        let action = new_string(env, ACTION_SEND, "the share action")?;

        call_chain(
            env,
            &intent,
            "setAction",
            "(Ljava/lang/String;)Landroid/content/Intent;",
            &[JValue::Object(&action)],
        )?;

        let mime_type = new_string(env, mime, "the shared MIME type")?;

        call_chain(
            env,
            &intent,
            "setType",
            "(Ljava/lang/String;)Landroid/content/Intent;",
            &[JValue::Object(&mime_type)],
        )?;

        let raw = new_string(env, &uri, "the shared file URI")?;

        let stream = call_static_object(
            env,
            "android/net/Uri",
            "parse",
            "(Ljava/lang/String;)Landroid/net/Uri;",
            &[JValue::Object(&raw)],
            "Uri.parse",
        )?;

        let key = new_string(env, EXTRA_STREAM, "the stream extra key")?;

        // `EXTRA_STREAM` is read back as a `Uri`, not a `String`.
        call_chain(
            env,
            &intent,
            "putExtra",
            "(Ljava/lang/String;Landroid/os/Parcelable;)Landroid/content/Intent;",
            &[JValue::Object(&key), JValue::Object(&stream)],
        )?;

        // Without this flag the provider refuses the receiver's stream.
        call_chain(
            env,
            &intent,
            "addFlags",
            "(I)Landroid/content/Intent;",
            &[JValue::Int(FLAG_GRANT_READ_URI_PERMISSION)],
        )?;

        let title = new_string(env, CHOOSER_TITLE, "the chooser title")?;

        let chooser = call_static_object(
            env,
            "android/content/Intent",
            "createChooser",
            "(Landroid/content/Intent;Ljava/lang/CharSequence;)Landroid/content/Intent;",
            &[JValue::Object(&intent), JValue::Object(&title)],
            "Intent.createChooser",
        )?;

        start_activity(env, &activity, &chooser)
    });

    finish(env, result, "share the file")
}

/// Returns the cold-start share content at most once.
///
/// A share delivered to a running app arrives as a `NewIntent` event instead.
pub fn take_shared_content() -> Option<SharedContent> {
    let (vm, app) = match handles() {
        Ok(handles) => handles,
        Err(error) => {
            log::warn!(
                "Android file share: cannot take the shared content: {error}"
            );

            return None;
        }
    };
    let activity = activity(&app)?;
    let mut env = match attach(&vm) {
        Ok(env) => env,
        Err(error) => {
            log::warn!(
                "Android file share: cannot take the shared content: {error}"
            );

            return None;
        }
    };

    let result = env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| {
        let value = match env.call_method(
            &activity,
            "takeSharedContent",
            TAKE_SHARED_CONTENT_SIGNATURE,
            &[],
        ) {
            Ok(value) => value,
            Err(error) => {
                return Err(describe_failure(
                    env,
                    "IcedActivity.takeSharedContent",
                    error,
                ));
            }
        };

        let event = value.l().map_err(|error| {
            describe_failure(env, "IcedActivity.takeSharedContent", error)
        })?;

        if event.is_null() {
            return Ok(None);
        }

        let text = field_string(env, &event, "text")?;
        let uri = field_string(env, &event, "data")?;
        let mime = field_string(env, &event, "mime")?;
        let uris = field_strings(env, &event, "uris")?;

        // A share with neither text nor a stream reports as "no content".
        if text.is_none() && uri.is_none() {
            return Ok(None);
        }

        Ok(Some(SharedContent {
            text,
            uri,
            mime,
            uris,
        }))
    });

    match result {
        Ok(content) => content,
        Err(failure) => {
            clear_exception(&mut env, "the local reference frame");
            log::warn!(
                "Android file share: cannot take the shared content: {failure}"
            );

            None
        }
    }
}

/// Percent-encodes a file name to keep `#`, `?` and `%` literal.
fn encode_path_segment(name: &str) -> String {
    let mut encoded = String::with_capacity(name.len());

    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric()
            || matches!(byte, b'-' | b'.' | b'_' | b'~')
        {
            encoded.push(char::from(byte));
        } else {
            encoded.push('%');
            encoded.push_str(&format!("{byte:02X}"));
        }
    }

    encoded
}

fn field_string(
    env: &mut JNIEnv<'_>,
    event: &JObject<'_>,
    field: &str,
) -> Result<Option<String>, Failure> {
    let value = match env.get_field(event, field, "Ljava/lang/String;") {
        Ok(value) => value,
        Err(error) => return Err(describe_failure(env, field, error)),
    };

    let string = value
        .l()
        .map_err(|error| describe_failure(env, field, error))?;

    if string.is_null() {
        return Ok(None);
    }

    match env.get_string(&JString::from(string)) {
        Ok(text) => Ok(Some(String::from(text))),
        Err(error) => Err(describe_failure(env, field, error)),
    }
}

fn field_strings(
    env: &mut JNIEnv<'_>,
    event: &JObject<'_>,
    field: &str,
) -> Result<Vec<String>, Failure> {
    let value = match env.get_field(event, field, "[Ljava/lang/String;") {
        Ok(value) => value,
        Err(error) => return Err(describe_failure(env, field, error)),
    };

    let array = value
        .l()
        .map_err(|error| describe_failure(env, field, error))?;

    if array.is_null() {
        return Ok(Vec::new());
    }

    let array = JObjectArray::from(array);

    let length = env
        .get_array_length(&array)
        .map_err(|error| describe_failure(env, field, error))?;

    let mut values = Vec::with_capacity(length as usize);

    for index in 0..length {
        let element = env
            .get_object_array_element(&array, index)
            .map_err(|error| describe_failure(env, field, error))?;

        if element.is_null() {
            continue;
        }

        let element = JString::from(element);

        let text = env
            .get_string(&element)
            .map_err(|error| describe_failure(env, field, error))?;

        values.push(String::from(text));
    }

    Ok(values)
}

fn finish(
    mut env: jni::AttachGuard<'_>,
    result: Result<(), Failure>,
    operation: &str,
) -> Result<(), PlatformError> {
    match result {
        Ok(()) => {
            log::info!(
                "Android file share: {operation} handed to the platform"
            );

            Ok(())
        }
        Err(failure) => {
            clear_exception(&mut env, "the local reference frame");
            log::warn!("Android file share: cannot {operation}: {failure}");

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
    operation: &str,
) -> Result<JObject<'local>, Failure> {
    let result =
        match env.call_static_method(class, method, signature, arguments) {
            Ok(result) => result,
            Err(error) => return Err(describe_failure(env, operation, error)),
        };

    result
        .l()
        .map_err(|error| describe_failure(env, operation, error))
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
