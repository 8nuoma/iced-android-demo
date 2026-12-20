//! Document access through the Storage Access Framework.
//!
//! Streams stay on the Java side; every crossing is a URI string, a path
//! string, a byte array and a number. Helper classes load through
//! `activity.getClassLoader()`, not `findClass`; calls run on the event-loop
//! thread.
#![allow(unsafe_code)]

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use jni::objects::{JClass, JObject, JString, JValue, JValueOwned};
use jni::{JNIEnv, JavaVM};

use winit::platform::android::activity::AndroidApp;

use crate::android::error::PlatformError;
use crate::android::jni::{
    Failure, LOCAL_FRAME_CAPACITY, attach, clear_exception, describe_failure,
    new_string,
};

const URI_ACCESS_CLASS: &str = "rs.iced.files.UriAccess";
const PHOTO_CAPTURE_CLASS: &str = "rs.iced.files.PhotoCapture";
pub(crate) const SHARED_DIRECTORY: &str = "shared";
const RESULT_IO_ERROR: i64 = -1;
const RESULT_NO_ACCESS: i64 = -2;
const RESULT_OK: i32 = 0;
const RESULT_NO_RESOLVER: i32 = -1;
const RESULT_NOT_PERSISTABLE: i32 = -2;
const FLAG_GRANT_READ_URI_PERMISSION: i32 = 0x0000_0001;
const FLAG_GRANT_WRITE_URI_PERMISSION: i32 = 0x0000_0002;
const READ_TO_FILE: &str =
    "(Landroid/app/Activity;Ljava/lang/String;Ljava/lang/String;)J";
const WRITE_BYTES: &str = "(Landroid/app/Activity;Ljava/lang/String;[B)J";
const DISPLAY_NAME: &str =
    "(Landroid/app/Activity;Ljava/lang/String;)Ljava/lang/String;";
const SIZE: &str = "(Landroid/app/Activity;Ljava/lang/String;)J";
const PREPARE_CAPTURE: &str =
    "(Landroid/app/Activity;Ljava/lang/String;I)Ljava/lang/String;";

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
            log::error!("Android files: cannot use the Java VM: {error}");
            return;
        }
    };

    match BRIDGE.lock() {
        Ok(mut slot) => {
            *slot = Some(Bridge { vm, app });

            log::info!("Android files: bridge ready");
        }
        Err(_) => {
            log::error!("Android files: the bridge lock is poisoned");
        }
    }
}

/// Copies the document at `uri` into `target`.
///
/// The read grant ends with the activity; copy in the result handler.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when `target` cannot be converted to a path, the
/// provider refuses the read, or the copy fails.
pub fn read_uri_to_file(
    uri: &str,
    target: &Path,
) -> Result<u64, PlatformError> {
    let target = path_text(target)?;
    let (vm, app) = handles()?;
    let Some(activity) = activity(&app) else {
        return Err(PlatformError::NotRunning);
    };

    let mut env = attach(&vm)?;

    let result = env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| {
        let class = load_class(env, &activity, URI_ACCESS_CLASS)?;

        let uri_text = new_string(env, uri, "the document URI")?;
        let target_text = new_string(env, &target, "the target path")?;

        let value = call_static(
            env,
            &class,
            "readToFile",
            READ_TO_FILE,
            &[
                JValue::Object(&activity),
                JValue::Object(&uri_text),
                JValue::Object(&target_text),
            ],
            "UriAccess.readToFile",
        )?;

        let written = long_value(env, value, "UriAccess.readToFile")?;

        count_from_code(written, "UriAccess.readToFile", uri)
    });

    finish(env, result, "read the document")
}

/// Writes `bytes` into the document at `uri`, replacing its contents.
///
/// The write grant ends with the activity; write in the result handler.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when the provider refuses the write.
pub fn write_bytes_to_uri(
    uri: &str,
    bytes: &[u8],
) -> Result<(), PlatformError> {
    let (vm, app) = handles()?;
    let Some(activity) = activity(&app) else {
        return Err(PlatformError::NotRunning);
    };

    let mut env = attach(&vm)?;

    let result = env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| {
        let class = load_class(env, &activity, URI_ACCESS_CLASS)?;

        let uri_text = new_string(env, uri, "the document URI")?;
        let payload = byte_array(env, bytes)?;

        let value = call_static(
            env,
            &class,
            "writeBytes",
            WRITE_BYTES,
            &[
                JValue::Object(&activity),
                JValue::Object(&uri_text),
                JValue::Object(&payload),
            ],
            "UriAccess.writeBytes",
        )?;

        let written = long_value(env, value, "UriAccess.writeBytes")?;

        // The Java side's only failure signal is a negative count.
        count_from_code(written, "UriAccess.writeBytes", uri).map(|_| ())
    });

    finish(env, result, "write the document")
}

/// Makes the URI grant survive a process restart; one mode is required.
///
/// `read` and `write` must match the modes the result flags announced.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when neither mode is requested or the grant is
/// not persistable.
pub fn persist_uri_permission(
    uri: &str,
    read: bool,
    write: bool,
) -> Result<(), PlatformError> {
    if !read && !write {
        return Err(PlatformError::Rejected(String::from(
            "a durable grant needs at least one of read or write",
        )));
    }

    let (vm, app) = handles()?;
    let Some(activity) = activity(&app) else {
        return Err(PlatformError::NotRunning);
    };

    let mut env = attach(&vm)?;

    let result = env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| {
        let uri_text = new_string(env, uri, "the document URI")?;

        let mut mode = 0;

        if read {
            mode |= FLAG_GRANT_READ_URI_PERMISSION;
        }

        if write {
            mode |= FLAG_GRANT_WRITE_URI_PERMISSION;
        }

        let value = match env.call_method(
            &activity,
            "persistUriPermission",
            "(Ljava/lang/String;I)I",
            &[JValue::Object(&uri_text), JValue::Int(mode)],
        ) {
            Ok(value) => value,
            Err(error) => {
                return Err(describe_failure(
                    env,
                    "IcedActivity.persistUriPermission",
                    error,
                ));
            }
        };

        let code = match value.i() {
            Ok(code) => code,
            Err(error) => {
                return Err(describe_failure(
                    env,
                    "IcedActivity.persistUriPermission",
                    error,
                ));
            }
        };

        match code {
            RESULT_OK => Ok(()),
            RESULT_NO_RESOLVER => Err(Failure(format!(
                "the platform has no content resolver to persist {uri}"
            ))),
            RESULT_NOT_PERSISTABLE => Err(Failure(format!(
                "{uri} carries no persistable grant for the requested modes"
            ))),
            other => Err(Failure(format!(
                "persisting {uri} failed with an unknown code ({other})"
            ))),
        }
    });

    finish(env, result, "persist the document grant")
}

/// Returns the provider's display name for `uri`.
///
/// A UI label: sanitize it before joining it to a directory.
pub fn display_name(uri: &str) -> Option<String> {
    let (vm, app) = match handles() {
        Ok(handles) => handles,
        Err(error) => {
            log::warn!("Android files: cannot read the display name: {error}");

            return None;
        }
    };
    let activity = activity(&app)?;
    let mut env = match attach(&vm) {
        Ok(env) => env,
        Err(error) => {
            log::warn!("Android files: cannot read the display name: {error}");

            return None;
        }
    };

    let result = env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| {
        let class = load_class(env, &activity, URI_ACCESS_CLASS)?;
        let uri_text = new_string(env, uri, "the document URI")?;

        let value = call_static(
            env,
            &class,
            "displayName",
            DISPLAY_NAME,
            &[JValue::Object(&activity), JValue::Object(&uri_text)],
            "UriAccess.displayName",
        )?;

        let name = object_value(env, value, "UriAccess.displayName")?;

        if name.is_null() {
            return Ok(None);
        }

        string_value(env, &name, "the display name").map(Some)
    });

    match result {
        Ok(name) => name,
        Err(failure) => {
            clear_exception(&mut env, "the local reference frame");
            log::warn!(
                "Android files: cannot read the display name: {failure}"
            );

            None
        }
    }
}

/// Returns the provider's size for `uri`; a snapshot, not a live value.
pub fn uri_size(uri: &str) -> Option<u64> {
    let (vm, app) = match handles() {
        Ok(handles) => handles,
        Err(error) => {
            log::warn!("Android files: cannot read the document size: {error}");

            return None;
        }
    };
    let activity = activity(&app)?;
    let mut env = match attach(&vm) {
        Ok(env) => env,
        Err(error) => {
            log::warn!("Android files: cannot read the document size: {error}");

            return None;
        }
    };

    let result: Result<Option<u64>, Failure> =
        env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| {
            let class = load_class(env, &activity, URI_ACCESS_CLASS)?;
            let uri_text = new_string(env, uri, "the document URI")?;

            let value = call_static(
                env,
                &class,
                "size",
                SIZE,
                &[JValue::Object(&activity), JValue::Object(&uri_text)],
                "UriAccess.size",
            )?;

            let reported = long_value(env, value, "UriAccess.size")?;

            Ok(if reported >= 0 {
                Some(reported as u64)
            } else {
                None
            })
        });

    match result {
        Ok(size) => size,
        Err(failure) => {
            clear_exception(&mut env, "the local reference frame");
            log::warn!(
                "Android files: cannot read the document size: {failure}"
            );

            None
        }
    }
}

/// Returns the private cache directory the share and capture flows use.
pub fn cache_dir() -> Option<PathBuf> {
    let (vm, app) = match handles() {
        Ok(handles) => handles,
        Err(error) => {
            log::warn!(
                "Android files: cannot read the cache directory: {error}"
            );

            return None;
        }
    };
    let activity = activity(&app)?;
    let mut env = match attach(&vm) {
        Ok(env) => env,
        Err(error) => {
            log::warn!(
                "Android files: cannot read the cache directory: {error}"
            );

            return None;
        }
    };

    cache_directory(&mut env, &activity)
}

/// Starts the camera writing into `target`.
///
/// `target` must be a direct child of `cache_dir()/shared`.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when no camera application exists or the
/// provider cannot create `target`.
pub fn take_picture(target: &Path, request: i32) -> Result<(), PlatformError> {
    let target_text = path_text(target)?;

    let (vm, app) = handles()?;
    let Some(activity) = activity(&app) else {
        return Err(PlatformError::NotRunning);
    };

    let mut env = attach(&vm)?;

    let Some(cache) = cache_directory(&mut env, &activity) else {
        return Err(PlatformError::Rejected(String::from(
            "the activity did not report a cache directory",
        )));
    };

    let shared = cache.join(SHARED_DIRECTORY);

    if target.file_name().is_none() || target.parent() != Some(shared.as_path())
    {
        return Err(PlatformError::Rejected(format!(
            "{} is not a direct child of {}; the file provider only serves files in that directory",
            target.display(),
            shared.display()
        )));
    }

    let result = env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| {
        let class = load_class(env, &activity, PHOTO_CAPTURE_CLASS)?;

        let path = new_string(env, &target_text, "the capture target")?;
        let value = call_static(
            env,
            &class,
            "prepare",
            PREPARE_CAPTURE,
            &[
                JValue::Object(&activity),
                JValue::Object(&path),
                JValue::Int(request),
            ],
            "PhotoCapture.prepare",
        )?;

        let uri = object_value(env, value, "PhotoCapture.prepare")?;

        if uri.is_null() {
            return Err(Failure(String::from(
                "PhotoCapture.prepare could not prepare the capture target; see logcat for the reason",
            )));
        }

        let uri = string_value(env, &uri, "the capture URI")?;

        log::info!("Android files: camera target prepared at {uri}");

        Ok(())
    });

    finish(env, result, "start the camera")
}

fn path_text(path: &Path) -> Result<String, PlatformError> {
    path.to_str().map(String::from).ok_or_else(|| {
        PlatformError::Rejected(format!(
            "the path {} is not valid UTF-8",
            path.display()
        ))
    })
}

fn cache_directory(
    env: &mut JNIEnv<'_>,
    activity: &JObject<'_>,
) -> Option<PathBuf> {
    let directory = match call_object(
        env,
        activity,
        "getCacheDir",
        "()Ljava/io/File;",
        &[],
        "Context.getCacheDir",
    ) {
        Ok(directory) => directory,
        Err(failure) => {
            log::warn!(
                "Android files: cannot read Context.getCacheDir: {failure}"
            );

            return None;
        }
    };

    let path = match call_object(
        env,
        &directory,
        "getAbsolutePath",
        "()Ljava/lang/String;",
        &[],
        "File.getAbsolutePath",
    ) {
        Ok(path) => path,
        Err(failure) => {
            log::warn!(
                "Android files: cannot read File.getAbsolutePath: {failure}"
            );

            return None;
        }
    };

    match string_value(env, &path, "the cache directory") {
        Ok(path) => Some(PathBuf::from(path)),
        Err(failure) => {
            log::warn!(
                "Android files: cannot read the cache directory: {failure}"
            );

            None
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

fn load_class<'local>(
    env: &mut JNIEnv<'local>,
    activity: &JObject<'_>,
    name: &str,
) -> Result<JClass<'local>, Failure> {
    let loader = call_object(
        env,
        activity,
        "getClassLoader",
        "()Ljava/lang/ClassLoader;",
        &[],
        "Context.getClassLoader",
    )?;

    let class_name = new_string(env, name, "the helper class name")?;

    let loaded = call_object(
        env,
        &loader,
        "loadClass",
        "(Ljava/lang/String;)Ljava/lang/Class;",
        &[JValue::Object(&class_name)],
        "ClassLoader.loadClass",
    )?;

    Ok(JClass::from(loaded))
}

fn call_static<'local>(
    env: &mut JNIEnv<'local>,
    class: &JClass<'local>,
    method: &str,
    signature: &str,
    arguments: &[JValue<'_, '_>],
    operation: &str,
) -> Result<JValueOwned<'local>, Failure> {
    match env.call_static_method(class, method, signature, arguments) {
        Ok(value) => Ok(value),
        Err(error) => Err(describe_failure(env, operation, error)),
    }
}

fn call_object<'local>(
    env: &mut JNIEnv<'local>,
    target: &JObject<'_>,
    method: &str,
    signature: &str,
    arguments: &[JValue<'_, '_>],
    operation: &str,
) -> Result<JObject<'local>, Failure> {
    let value = match env.call_method(target, method, signature, arguments) {
        Ok(value) => value,
        Err(error) => return Err(describe_failure(env, operation, error)),
    };

    value
        .l()
        .map_err(|error| describe_failure(env, operation, error))
}

fn long_value(
    env: &mut JNIEnv<'_>,
    value: JValueOwned<'_>,
    operation: &str,
) -> Result<i64, Failure> {
    value
        .j()
        .map_err(|error| describe_failure(env, operation, error))
}

fn object_value<'local>(
    env: &mut JNIEnv<'_>,
    value: JValueOwned<'local>,
    operation: &str,
) -> Result<JObject<'local>, Failure> {
    value
        .l()
        .map_err(|error| describe_failure(env, operation, error))
}

fn string_value(
    env: &mut JNIEnv<'_>,
    value: &JObject<'_>,
    description: &str,
) -> Result<String, Failure> {
    let string: &JString<'_> = value.into();

    match env.get_string(string) {
        Ok(text) => Ok(String::from(text)),
        Err(error) => Err(describe_failure(env, description, error)),
    }
}

fn byte_array<'local>(
    env: &mut JNIEnv<'local>,
    bytes: &[u8],
) -> Result<jni::objects::JByteArray<'local>, Failure> {
    if i32::try_from(bytes.len()).is_err() {
        return Err(Failure(format!(
            "the {} byte payload does not fit a JNI array length",
            bytes.len()
        )));
    }

    match env.byte_array_from_slice(bytes) {
        Ok(array) => Ok(array),
        Err(error) => Err(describe_failure(env, "the document payload", error)),
    }
}

/// Maps a Java result code; unknown negative codes are reported, not guessed.
fn count_from_code(
    reported: i64,
    operation: &str,
    uri: &str,
) -> Result<u64, Failure> {
    if reported >= 0 {
        return Ok(reported as u64);
    }

    if reported == RESULT_IO_ERROR {
        return Err(Failure(format!(
            "{operation} failed for {uri}: the document stream reported an I/O error"
        )));
    }

    if reported == RESULT_NO_ACCESS {
        return Err(Failure(format!(
            "{operation} failed for {uri}: the app has no access to the document"
        )));
    }

    Err(Failure(format!(
        "{operation} returned the undocumented code {reported} for {uri}"
    )))
}

fn finish<T>(
    mut env: jni::AttachGuard<'_>,
    result: Result<T, Failure>,
    operation: &str,
) -> Result<T, PlatformError> {
    match result {
        Ok(value) => {
            log::info!("Android files: {operation}");

            Ok(value)
        }
        Err(failure) => {
            clear_exception(&mut env, "the local reference frame");
            log::warn!("Android files: cannot {operation}: {failure}");

            Err(PlatformError::Rejected(failure.0))
        }
    }
}
