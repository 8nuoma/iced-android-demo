//! Loader for the committed helper DEX, embedded in the binary: a build needs
//! neither a JDK nor `d8`.

use jni::JNIEnv;
use jni::objects::{GlobalRef, JClass, JObject, JValue};

/// `InMemoryDexClassLoader` exists since API 26, the app's minSdk. `class` must
/// expose a static `runnable()` returning `java.lang.Runnable`.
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

    let dex = include_bytes!("ime.dex");

    let bytes = env
        .byte_array_from_slice(dex)
        .map_err(|error| error.to_string())?;

    let buffer = env
        .call_static_method(
            "java/nio/ByteBuffer",
            "wrap",
            "([B)Ljava/nio/ByteBuffer;",
            &[JValue::Object(&bytes)],
        )
        .map_err(|error| error.to_string())?
        .l()
        .map_err(|error| error.to_string())?;

    let loader = env
        .new_object(
            "dalvik/system/InMemoryDexClassLoader",
            "(Ljava/nio/ByteBuffer;Ljava/lang/ClassLoader;)V",
            &[JValue::Object(&buffer), JValue::Object(&parent)],
        )
        .map_err(|error| error.to_string())?;

    let name = env.new_string(class).map_err(|error| error.to_string())?;

    let class = env
        .call_method(
            &loader,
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
