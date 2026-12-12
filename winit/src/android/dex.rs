//! Loads helper classes through the application class loader.

use jni::JNIEnv;
use jni::objects::{GlobalRef, JClass, JObject, JValue};

/// Loads `class` through the activity's class loader and returns the
/// `java.lang.Runnable` its static `runnable()` method produces.
pub(crate) fn load_runnable(
    env: &mut JNIEnv<'_>,
    activity: &JObject<'_>,
    class: &str,
) -> Result<GlobalRef, String> {
    let parent = env
        .call_method(
            activity,
            "getClassLoader",
            "()Ljava/lang/ClassLoader;",
            &[],
        )
        .map_err(|error| error.to_string())?
        .l()
        .map_err(|error| error.to_string())?;

    let name = env.new_string(class).map_err(|error| error.to_string())?;

    let class = env
        .call_method(
            &parent,
            "loadClass",
            "(Ljava/lang/String;)Ljava/lang/Class;",
            &[JValue::Object(&name)],
        )
        .map_err(|error| error.to_string())?
        .l()
        .map_err(|error| error.to_string())?;

    let class = JClass::from(class);

    let runnable = env
        .call_static_method(&class, "runnable", "()Ljava/lang/Runnable;", &[])
        .map_err(|error| error.to_string())?
        .l()
        .map_err(|error| error.to_string())?;

    env.new_global_ref(runnable)
        .map_err(|error| error.to_string())
}
