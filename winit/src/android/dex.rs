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
    // These references are only needed until the GlobalRef is created; keep
    // them in a local frame so re-entering the runtime does not accumulate
    // them on the event-loop thread.
    let result: Result<GlobalRef, jni::errors::Error> = env.with_local_frame(
        crate::android::jni::LOCAL_FRAME_CAPACITY,
        |env| {
            let parent = env
                .call_method(
                    activity,
                    "getClassLoader",
                    "()Ljava/lang/ClassLoader;",
                    &[],
                )?
                .l()?;

            let name = env.new_string(class)?;

            let class = env
                .call_method(
                    &parent,
                    "loadClass",
                    "(Ljava/lang/String;)Ljava/lang/Class;",
                    &[JValue::Object(&name)],
                )?
                .l()?;

            if class.is_null() {
                return Err(jni::errors::Error::NullPtr(
                    "the class loader returned null",
                ));
            }

            let class = JClass::from(class);

            let runnable = env
                .call_static_method(
                    &class,
                    "runnable",
                    "()Ljava/lang/Runnable;",
                    &[],
                )?
                .l()?;

            env.new_global_ref(runnable)
        },
    );

    result.map_err(|error| error.to_string())
}
