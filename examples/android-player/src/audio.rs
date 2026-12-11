//! Playback backed by the platform. Android drives the framework
//! `MediaPlayer` through JNI; other targets only track transport state so the
//! UI can be exercised without a device.
//!
//! Every JNI step fails soft: a missing VM or a rejected call is logged and
//! ignored, because a panic here aborts the whole process.
#![allow(unsafe_code)]

#[cfg(target_os = "android")]
mod platform {
    use std::path::Path;

    use jni::JavaVM;
    use jni::objects::{GlobalRef, JObject, JValue};

    pub struct Audio {
        vm: Option<JavaVM>,
        context: Option<GlobalRef>,
        player: Option<GlobalRef>,
    }

    impl Audio {
        pub fn new() -> Self {
            let raw = ndk_context::android_context();

            let Some(vm) = (unsafe { JavaVM::from_raw(raw.vm().cast()) }).ok()
            else {
                log::error!("Cannot borrow the Java VM");
                return Self::empty();
            };

            let context = (|| {
                let mut env = vm.attach_current_thread().ok()?;
                let instance =
                    unsafe { JObject::from_raw(raw.context().cast()) };

                env.new_global_ref(&instance).ok()
            })();

            if context.is_none() {
                log::error!("Cannot borrow the Android context");
            }

            Self {
                vm: Some(vm),
                context,
                player: None,
            }
        }

        fn empty() -> Self {
            Self {
                vm: None,
                context: None,
                player: None,
            }
        }

        pub fn load(&mut self, path: &Path) -> bool {
            let Some(vm) = self.vm.as_ref() else {
                return false;
            };

            let Some(context) = self.context.as_ref() else {
                return false;
            };

            let source = path.to_string_lossy().into_owned();

            let loaded = (|| -> Result<GlobalRef, jni::errors::Error> {
                let mut env = vm.attach_current_thread()?;

                let string = env.new_string(source.as_str())?;
                let file = env.new_object(
                    "java/io/File",
                    "(Ljava/lang/String;)V",
                    &[(&string).into()],
                )?;

                let uri = env
                    .call_static_method(
                        "android/net/Uri",
                        "fromFile",
                        "(Ljava/io/File;)Landroid/net/Uri;",
                        &[(&file).into()],
                    )?
                    .l()?;

                let player =
                    env.new_object("android/media/MediaPlayer", "()V", &[])?;

                let _ = env.call_method(
                    &player,
                    "setDataSource",
                    "(Landroid/content/Context;Landroid/net/Uri;)V",
                    &[context.as_obj().into(), (&uri).into()],
                )?;

                let _ = env.call_method(&player, "prepare", "()V", &[])?;

                env.new_global_ref(&player)
            })();

            match loaded {
                Ok(player) => {
                    self.player = Some(player);
                    true
                }
                Err(error) => {
                    log::error!(
                        "Cannot prepare `{source}` for playback: {error}"
                    );
                    false
                }
            }
        }

        pub fn play(&self) {
            self.call("start", "()V", &[]);
        }

        pub fn pause(&self) {
            self.call("pause", "()V", &[]);
        }

        pub fn seek_ms(&self, milliseconds: u64) {
            self.call("seekTo", "(I)V", &[(milliseconds as i32).into()]);
        }

        fn call(
            &self,
            name: &str,
            signature: &str,
            arguments: &[JValue<'_, '_>],
        ) {
            let (Some(vm), Some(player)) =
                (self.vm.as_ref(), self.player.as_ref())
            else {
                return;
            };

            let Ok(mut env) = vm.attach_current_thread() else {
                return;
            };

            if let Err(error) =
                env.call_method(player.as_obj(), name, signature, arguments)
            {
                log::error!("`MediaPlayer.{name}` failed: {error}");
            }
        }
    }
}

#[cfg(not(target_os = "android"))]
mod platform {
    use std::path::Path;

    pub struct Audio;

    impl Audio {
        pub fn new() -> Self {
            Self
        }

        pub fn load(&mut self, _path: &Path) -> bool {
            true
        }

        pub fn play(&self) {}

        pub fn pause(&self) {}

        pub fn seek_ms(&self, _milliseconds: u64) {}
    }
}

pub use platform::Audio;
