//! Shared JNI plumbing for the Android bridges.
//!
//! [`Failure`] carries the operation that failed and the JNI error kind;
//! [`describe_failure`] clears the pending exception exactly once, so a failed
//! call never leaves a throwable on the thread. [`clear_exception`] describes
//! before clearing, because the clear discards the only throwable message.

use std::fmt;

use jni::objects::{JObject, JString, JValue};
use jni::{JNIEnv, JavaVM};

use crate::android::error::PlatformError;

/// Local-reference capacity for the bridges' `with_local_frame` calls.
pub(crate) const LOCAL_FRAME_CAPACITY: i32 = 16;

/// A failed JNI operation, reported to the caller as a bridge error.
pub(crate) struct Failure(pub(crate) String);

impl From<jni::errors::Error> for Failure {
    fn from(error: jni::errors::Error) -> Self {
        Self(error.to_string())
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// Converts a JNI error into a [`Failure`] after clearing the exception.
pub(crate) fn describe_failure(
    env: &mut JNIEnv<'_>,
    operation: &str,
    error: jni::errors::Error,
) -> Failure {
    clear_exception(env, operation);

    Failure(format!("{operation} failed: {error}"))
}

/// Describes and clears the pending exception; the clear drops its message.
///
/// A pending exception makes every later JNI call on the thread fail.
pub(crate) fn clear_exception(env: &mut JNIEnv<'_>, operation: &str) {
    match env.exception_check() {
        Ok(true) => {
            if let Err(error) = env.exception_describe() {
                log::warn!(
                    "Android JNI: cannot describe the exception thrown by \
                     {operation}: {error}"
                );
            }

            if let Err(error) = env.exception_clear() {
                log::warn!(
                    "Android JNI: cannot clear the exception thrown by \
                     {operation}: {error}"
                );
            }
        }
        Ok(false) => {}
        Err(error) => log::warn!(
            "Android JNI: cannot inspect the exception state after \
             {operation}: {error}"
        ),
    }
}

/// Attaches the calling thread to the Java VM.
pub(crate) fn attach(
    vm: &JavaVM,
) -> Result<jni::AttachGuard<'_>, PlatformError> {
    vm.attach_current_thread().map_err(|error| {
        PlatformError::Rejected(format!(
            "cannot attach the current thread to the Java VM: {error}"
        ))
    })
}

/// Calls `method`, reporting a failure against `operation`.
pub(crate) fn call_void(
    env: &mut JNIEnv<'_>,
    target: &JObject<'_>,
    method: &str,
    signature: &str,
    arguments: &[JValue<'_, '_>],
    operation: &str,
) -> Result<(), Failure> {
    match env.call_method(target, method, signature, arguments) {
        Ok(_) => Ok(()),
        Err(error) => Err(describe_failure(env, operation, error)),
    }
}

/// Calls `method` and returns the object it produces.
pub(crate) fn call_object<'local>(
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

    match value.l() {
        Ok(object) => Ok(object),
        Err(error) => Err(describe_failure(env, operation, error)),
    }
}

/// Calls a void `method`, reporting a failure against `method` itself.
pub(crate) fn call_chain<'local>(
    env: &mut JNIEnv<'local>,
    target: &JObject<'_>,
    method: &str,
    signature: &str,
    arguments: &[JValue<'_, '_>],
) -> Result<(), Failure> {
    match env.call_method(target, method, signature, arguments) {
        Ok(_) => Ok(()),
        Err(error) => Err(describe_failure(env, method, error)),
    }
}

/// Creates a Java string, reporting failures against `description`.
pub(crate) fn new_string<'local>(
    env: &mut JNIEnv<'local>,
    value: &str,
    description: &str,
) -> Result<JString<'local>, Failure> {
    match env.new_string(value) {
        Ok(string) => Ok(string),
        Err(error) => Err(describe_failure(env, description, error)),
    }
}

/// Creates a Java `String[]`, reporting failures against `description`.
pub(crate) fn new_string_array<'local>(
    env: &mut JNIEnv<'local>,
    values: &[&str],
    description: &str,
) -> Result<JObject<'local>, Failure> {
    let array = match env.new_object_array(
        values.len() as i32,
        "java/lang/String",
        JObject::null(),
    ) {
        Ok(array) => array,
        Err(error) => return Err(describe_failure(env, description, error)),
    };

    for (index, value) in values.iter().enumerate() {
        let string = new_string(env, value, description)?;

        if let Err(error) =
            env.set_object_array_element(&array, index as i32, &string)
        {
            return Err(describe_failure(env, description, error));
        }
    }

    Ok(array.into())
}
