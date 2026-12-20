//! Android notification bridge: channels, deep links, action buttons, grouping.
//!
//! `NotificationBridge` and `ActionReceiver` live in the root `classes.dex`. No
//! call touches `Window` or `View`, so none needs `runOnUiThread`. Codes: 0 ok,
//! -1 no context, -2 no service, -3 bad argument, -4 importance, -5 no deep
//! link, -6 refused; -1 maps to `NotRunning` and the rest to `Rejected`.
#![allow(unsafe_code)]

use std::collections::BTreeSet;
use std::sync::Mutex;

use jni::objects::{GlobalRef, JClass, JObject, JString, JValue};
use jni::{JNIEnv, JavaVM};

use winit::platform::android::activity::AndroidApp;

use crate::android::error::PlatformError;
use crate::android::jni::{
    Failure, attach, call_object, clear_exception, describe_failure, new_string,
};

const NOTIFICATION_CLASS: &str = "rs.iced.notify.NotificationBridge";
const RECEIVER_CLASS: &str = "rs.iced.notify.ActionReceiver";
const RESULT_OK: i32 = 0;
const RESULT_NO_CONTEXT: i32 = -1;
const RESULT_NOTIFICATIONS_DISABLED: i32 = -7;
const POST_SIGNATURE: &str = "(ILjava/lang/String;Ljava/lang/String;ILjava/lang/String;\
                              Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;\
                              [Ljava/lang/String;[IILjava/lang/String;Ljava/lang/String;)I";
const LOCAL_FRAME_CAPACITY: i32 = 32;

static BRIDGE: Mutex<Option<Bridge>> = Mutex::new(None);
static ACTION_NOTIFICATIONS: Mutex<BTreeSet<i32>> = Mutex::new(BTreeSet::new());

struct Bridge {
    vm: JavaVM,
    notification: GlobalRef,
    receiver: GlobalRef,
}

/// `NotificationManager.IMPORTANCE_NONE`.
pub const IMPORTANCE_NONE: i32 = 0;
/// `NotificationManager.IMPORTANCE_MIN`.
pub const IMPORTANCE_MIN: i32 = 1;
/// `NotificationManager.IMPORTANCE_LOW`.
pub const IMPORTANCE_LOW: i32 = 2;
/// `NotificationManager.IMPORTANCE_DEFAULT`.
pub const IMPORTANCE_DEFAULT: i32 = 3;
/// `NotificationManager.IMPORTANCE_HIGH`.
pub const IMPORTANCE_HIGH: i32 = 4;
/// `NotificationManager.IMPORTANCE_UNSPECIFIED`: let the bridge pick.
pub const IMPORTANCE_UNSPECIFIED: i32 = -1000;

/// One button attached to a notification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationAction {
    /// Value `take_notification_action` returns when this button is tapped.
    pub id: i32,
    /// Button text.
    pub label: String,
}

/// Inline reply offered by a notification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationReply<'a> {
    /// Value `take_notification_action` returns when the reply arrives.
    pub id: i32,
    /// Reply button text, usually "Reply".
    pub label: &'a str,
    /// Hint inside the empty field; may be empty.
    pub placeholder: &'a str,
}

/// The content of one notification, posted by `notify`.
#[derive(Debug)]
pub struct NotificationSpec<'a> {
    /// Must not be empty; reposting keeps the existing channel's importance.
    pub channel_id: &'a str,
    /// Shown in the system channel settings; used only on first creation.
    pub channel_name: &'a str,
    /// `IMPORTANCE_*`; [`IMPORTANCE_UNSPECIFIED`] lets the bridge pick the
    /// default. Ignored for an existing channel.
    pub importance: i32,
    /// Notification title.
    pub title: &'a str,
    /// Notification body.
    pub body: &'a str,
    /// `ACTION_VIEW` data; `None` opens the launch activity.
    pub deep_link: Option<&'a str>,
    /// Group key; `None` for an ungrouped notification.
    pub group: Option<&'a str>,
    /// Buttons in display order; ids return through `take_notification_action`.
    pub actions: &'a [NotificationAction],
    /// Inline reply field, or `None`.
    pub reply: Option<NotificationReply<'a>>,
}

pub(crate) fn init(app: AndroidApp) {
    // SAFETY: the VM pointer is owned by winit and lives for the process.
    let vm = match unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) } {
        Ok(vm) => vm,
        Err(error) => {
            log::error!("Android notify: cannot use the Java VM: {error}");
            return;
        }
    };

    let mut env = match vm.attach_current_thread() {
        Ok(env) => env,
        Err(error) => {
            log::error!(
                "Android notify: cannot attach the main thread: {error}"
            );
            return;
        }
    };

    if app.activity_as_ptr().is_null() {
        log::error!("Android notify: activity is not available");
        return;
    }

    // SAFETY: the activity handle is borrowed for this call; the app is
    // re-read after a recreation.
    let activity = unsafe { JObject::from_raw(app.activity_as_ptr().cast()) };

    let loaded = env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| {
        let notification = load_class(env, &activity, NOTIFICATION_CLASS)?;
        let receiver = load_class(env, &activity, RECEIVER_CLASS)?;

        let class: &JClass<'_> = notification.as_obj().into();

        match env.call_static_method(
            class,
            "attach",
            "(Landroid/content/Context;)V",
            &[JValue::Object(&activity)],
        ) {
            Ok(_) => Ok((notification, receiver)),
            Err(error) => {
                Err(describe_failure(env, "NotificationBridge.attach", error))
            }
        }
    });

    let (notification, receiver) = match loaded {
        Ok(loaded) => loaded,
        Err(failure) => {
            clear_exception(&mut env, "the local reference frame");
            log::error!("Android notify: cannot load the bridge: {failure}");

            return;
        }
    };

    drop(env);

    match BRIDGE.lock() {
        Ok(mut slot) => {
            *slot = Some(Bridge {
                vm,
                notification,
                receiver,
            });

            log::info!("Android notify: bridge ready");
        }
        Err(_) => {
            log::error!("Android notify: the bridge lock is poisoned");
        }
    }
}

/// Reposting `id` replaces the notification and updates its intents. When the
/// application cannot show notifications (for example a denied
/// `POST_NOTIFICATIONS`), the call is rejected instead of silently dropped.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when the channel id or name is empty, the
/// importance is unsupported, the deep link has no handler, notifications are
/// disabled, or the platform refuses the notification.
pub fn notify(
    id: i32,
    spec: &NotificationSpec<'_>,
) -> Result<(), PlatformError> {
    let action_count = i32::try_from(spec.actions.len()).map_err(|_| {
        PlatformError::Rejected(String::from(
            "the notification carries more actions than the JNI array can address",
        ))
    })?;

    let code =
        direct("post a notification", |env, notification, _receiver| {
            let channel_id =
                new_string(env, spec.channel_id, "the channel id")?;
            let channel_name =
                new_string(env, spec.channel_name, "the channel name")?;
            let title = new_string(env, spec.title, "the notification title")?;
            let body = new_string(env, spec.body, "the notification body")?;
            let deep_link =
                optional_string(env, spec.deep_link, "the deep link")?;
            let group = optional_string(env, spec.group, "the group key")?;

            // Reply id 0 means no reply field, on both sides.
            let reply_id = spec.reply.as_ref().map_or(0, |reply| reply.id);
            let (reply_label, reply_placeholder) = match &spec.reply {
                Some(reply) => (
                    JObject::from(new_string(
                        env,
                        reply.label,
                        "the reply label",
                    )?),
                    JObject::from(new_string(
                        env,
                        reply.placeholder,
                        "the reply placeholder",
                    )?),
                ),
                None => (JObject::null(), JObject::null()),
            };

            let labels = match env.new_object_array(
                action_count,
                "java/lang/String",
                JObject::null(),
            ) {
                Ok(labels) => labels,
                Err(error) => {
                    return Err(describe_failure(env, "String[]", error));
                }
            };

            for (index, action) in spec.actions.iter().enumerate() {
                let label = new_string(env, &action.label, "an action label")?;

                if let Err(error) =
                    env.set_object_array_element(&labels, index as i32, &label)
                {
                    return Err(describe_failure(env, "String[]", error));
                }
            }

            let ids = match env.new_int_array(action_count) {
                Ok(ids) => ids,
                Err(error) => {
                    return Err(describe_failure(env, "int[]", error));
                }
            };

            let values = spec
                .actions
                .iter()
                .map(|action| action.id)
                .collect::<Vec<_>>();

            if let Err(error) = env.set_int_array_region(&ids, 0, &values) {
                return Err(describe_failure(env, "int[]", error));
            }

            let class: &JClass<'_> = notification.as_obj().into();

            let value = match env.call_static_method(
                class,
                "post",
                POST_SIGNATURE,
                &[
                    JValue::Int(id),
                    JValue::Object(&channel_id),
                    JValue::Object(&channel_name),
                    JValue::Int(spec.importance),
                    JValue::Object(&title),
                    JValue::Object(&body),
                    JValue::Object(&deep_link),
                    JValue::Object(&group),
                    JValue::Object(&labels),
                    JValue::Object(&ids),
                    JValue::Int(reply_id),
                    JValue::Object(&reply_label),
                    JValue::Object(&reply_placeholder),
                ],
            ) {
                Ok(value) => value,
                Err(error) => {
                    return Err(describe_failure(
                        env,
                        "NotificationBridge.post",
                        error,
                    ));
                }
            };

            match value.i() {
                Ok(code) => Ok(code),
                Err(error) => {
                    Err(describe_failure(env, "NotificationBridge.post", error))
                }
            }
        })?;

    match code {
        RESULT_OK => {
            track_action_notification(id, !spec.actions.is_empty());

            Ok(())
        }
        RESULT_NO_CONTEXT => Err(PlatformError::NotRunning),
        RESULT_NOTIFICATIONS_DISABLED => Err(PlatformError::Rejected(
            String::from("notifications are disabled for this application"),
        )),
        code => Err(PlatformError::Rejected(format!(
            "the platform could not post the notification (code {code})"
        ))),
    }
}

/// One action the user tapped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TappedNotificationAction {
    /// Id the action was posted with.
    pub id: i32,
    /// Deep link of the owning notification; an action id is unique only
    /// within one notification.
    pub data: Option<String>,
}

/// `None` when nothing is queued or the call fails. A tap does not wake the
/// event loop, so the runtime polls or self-wakes while `needs_action_poll`.
pub fn take_notification_action() -> Option<TappedNotificationAction> {
    let action = direct(
        "poll a notification action",
        |env, _notification, receiver| {
            let class: &JClass<'_> = receiver.as_obj().into();

            let value = match env.call_static_method(
                class,
                "poll",
                "()Lrs/iced/notify/ActionReceiver$Action;",
                &[],
            ) {
                Ok(value) => value,
                Err(error) => {
                    return Err(describe_failure(
                        env,
                        "ActionReceiver.poll",
                        error,
                    ));
                }
            };

            let value = match value.l() {
                Ok(value) => value,
                Err(error) => {
                    return Err(describe_failure(
                        env,
                        "ActionReceiver.poll",
                        error,
                    ));
                }
            };

            if value.is_null() {
                return Ok(None);
            }

            let id = match env.get_field(&value, "id", "I") {
                Ok(id) => id,
                Err(error) => {
                    return Err(describe_failure(
                        env,
                        "ActionReceiver$Action.id",
                        error,
                    ));
                }
            };

            let id = match id.i() {
                Ok(id) => id,
                Err(error) => {
                    return Err(describe_failure(
                        env,
                        "ActionReceiver$Action.id",
                        error,
                    ));
                }
            };

            let data = match env.get_field(&value, "data", "Ljava/lang/String;")
            {
                Ok(data) => data,
                Err(error) => {
                    return Err(describe_failure(
                        env,
                        "ActionReceiver$Action.data",
                        error,
                    ));
                }
            };

            let data = match data.l() {
                Ok(data) if data.is_null() => None,
                Ok(data) => {
                    let text: &JString<'_> = (&data).into();

                    match env.get_string(text) {
                        Ok(text) => Some(String::from(text)),
                        Err(error) => {
                            return Err(describe_failure(
                                env,
                                "ActionReceiver$Action.data",
                                error,
                            ));
                        }
                    }
                }
                Err(error) => {
                    return Err(describe_failure(
                        env,
                        "ActionReceiver$Action.data",
                        error,
                    ));
                }
            };

            Ok(Some(TappedNotificationAction { id, data }))
        },
    );
    match action {
        Ok(action) => action,
        Err(PlatformError::NotRunning) => None,
        Err(error) => {
            log::warn!("Android notify: {error}");

            None
        }
    }
}

/// True while a posted action notification may still deliver a tap.
pub(crate) fn needs_action_poll() -> bool {
    let Ok(ids) = ACTION_NOTIFICATIONS.lock() else {
        return false;
    };

    !ids.is_empty()
}

/// Process-wide: `cancelAll` also drops the audio service's playback
/// notification without stopping it.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when the activity is gone or the notification
/// service refuses the call.
pub fn cancel_all() -> Result<(), PlatformError> {
    let code = direct(
        "cancel every notification",
        |env, notification, _receiver| {
            let class: &JClass<'_> = notification.as_obj().into();

            let value =
                match env.call_static_method(class, "cancelAll", "()I", &[]) {
                    Ok(value) => value,
                    Err(error) => {
                        return Err(describe_failure(
                            env,
                            "NotificationBridge.cancelAll",
                            error,
                        ));
                    }
                };

            match value.i() {
                Ok(code) => Ok(code),
                Err(error) => Err(describe_failure(
                    env,
                    "NotificationBridge.cancelAll",
                    error,
                )),
            }
        },
    )?;

    match code {
        RESULT_OK => {
            forget_action_notifications();

            Ok(())
        }
        RESULT_NO_CONTEXT => Err(PlatformError::NotRunning),
        code => Err(PlatformError::Rejected(format!(
            "the platform could not cancel the notifications (code {code})"
        ))),
    }
}

fn track_action_notification(id: i32, has_actions: bool) {
    match ACTION_NOTIFICATIONS.lock() {
        Ok(mut ids) => {
            if has_actions {
                let _ = ids.insert(id);
            } else {
                let _ = ids.remove(&id);
            }
        }
        Err(_) => {
            log::warn!(
                "Android notify: the action-notification lock is poisoned"
            );
        }
    }
}

fn forget_action_notifications() {
    match ACTION_NOTIFICATIONS.lock() {
        Ok(mut ids) => ids.clear(),
        Err(_) => {
            log::warn!(
                "Android notify: the action-notification lock is poisoned"
            );
        }
    }
}

fn direct<T, F>(operation: &str, call: F) -> Result<T, PlatformError>
where
    F: for<'local, 'notification, 'receiver> FnOnce(
        &mut JNIEnv<'local>,
        &'notification GlobalRef,
        &'receiver GlobalRef,
    ) -> Result<T, Failure>,
{
    let (vm, notification, receiver) = handles()?;
    let mut env = attach(&vm)?;

    let result = env.with_local_frame(LOCAL_FRAME_CAPACITY, |env| {
        call(env, &notification, &receiver)
    });

    finish(env, result, operation)
}

fn handles() -> Result<(JavaVM, GlobalRef, GlobalRef), PlatformError> {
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

    Ok((vm, bridge.notification.clone(), bridge.receiver.clone()))
}

fn load_class(
    env: &mut JNIEnv<'_>,
    activity: &JObject<'_>,
    name: &str,
) -> Result<GlobalRef, Failure> {
    let loader = call_object(
        env,
        activity,
        "getClassLoader",
        "()Ljava/lang/ClassLoader;",
        &[],
        "Context.getClassLoader",
    )?;

    let class_name = new_string(env, name, "the bridge class name")?;

    let class = call_object(
        env,
        &loader,
        "loadClass",
        "(Ljava/lang/String;)Ljava/lang/Class;",
        &[JValue::Object(&class_name)],
        "ClassLoader.loadClass",
    )?;

    env.new_global_ref(class).map_err(|error| {
        describe_failure(env, "a global class reference", error)
    })
}

fn optional_string<'local>(
    env: &mut JNIEnv<'local>,
    value: Option<&str>,
    description: &str,
) -> Result<JObject<'local>, Failure> {
    match value {
        Some(value) => Ok(JObject::from(new_string(env, value, description)?)),
        None => Ok(JObject::null()),
    }
}

fn finish<T>(
    mut env: jni::AttachGuard<'_>,
    result: Result<T, Failure>,
    operation: &str,
) -> Result<T, PlatformError> {
    match result {
        Ok(value) => Ok(value),
        Err(failure) => {
            clear_exception(&mut env, "the local reference frame");

            Err(PlatformError::Rejected(format!(
                "{operation} failed: {failure}"
            )))
        }
    }
}
