//! Publishes the iced semantic tree to Android accessibility services.
//!
//! The app paints into one native surface, so the platform sees no child views;
//! `AccessibilityBridge` serves the collected tree as virtual nodes and ignores
//! updates while no accessibility service is enabled.
#![allow(unsafe_code)]

use std::fmt::Write as _;
use std::sync::Mutex;

use crate::core::accessibility::{Node, Role};
use jni::objects::{GlobalRef, JClass, JObject, JString, JValue};
use jni::{JNIEnv, JavaVM};
use winit::platform::android::activity::AndroidApp;

const BRIDGE_CLASS: &str = "rs.iced.a11y.AccessibilityBridge";

// Wire format matches AccessibilityBridge.snapshot; the constants are shared.
const FIELD: char = '\u{1f}';
const RECORD: char = '\u{1e}';

static BRIDGE: Mutex<Option<Bridge>> = Mutex::new(None);

struct Bridge {
    vm: JavaVM,
    class: GlobalRef,
    /// Last payload sent; skips a second JNI crossing for an unchanged tree.
    published: String,
}

pub(crate) fn init(app: AndroidApp) {
    // SAFETY: the VM pointer is owned by winit and lives for the process.
    let vm = match unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) } {
        Ok(vm) => vm,
        Err(error) => {
            log::error!(
                "Android accessibility: cannot use the Java VM: {error}"
            );
            return;
        }
    };

    let mut env = match vm.attach_current_thread() {
        Ok(env) => env,
        Err(error) => {
            log::error!(
                "Android accessibility: cannot attach the main thread: {error}"
            );
            return;
        }
    };

    if app.activity_as_ptr().is_null() {
        log::error!("Android accessibility: activity is not available");
        return;
    }

    // SAFETY: the activity handle is borrowed for this call; the app is
    // re-read after a recreation.
    let activity = unsafe { JObject::from_raw(app.activity_as_ptr().cast()) };

    let class = match load_bridge_class(&mut env, &activity) {
        Ok(class) => class,
        Err(error) => {
            let _ = env.exception_clear();
            log::error!(
                "Android accessibility: cannot load {BRIDGE_CLASS}: {error}"
            );
            return;
        }
    };

    drop(env);

    match BRIDGE.lock() {
        Ok(mut slot) => {
            *slot = Some(Bridge {
                vm,
                class,
                published: String::new(),
            });

            log::info!("Android accessibility: bridge ready");
        }
        Err(_) => {
            log::error!("Android accessibility: the bridge lock is poisoned");
        }
    }
}

fn load_bridge_class(
    env: &mut JNIEnv<'_>,
    activity: &JObject<'_>,
) -> Result<GlobalRef, String> {
    let result: Result<GlobalRef, jni::errors::Error> = env.with_local_frame(
        crate::android::jni::LOCAL_FRAME_CAPACITY,
        |env| {
            let loader = env
                .call_method(
                    activity,
                    "getClassLoader",
                    "()Ljava/lang/ClassLoader;",
                    &[],
                )?
                .l()?;

            let name = env.new_string(BRIDGE_CLASS)?;

            let class = env
                .call_method(
                    &loader,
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

            env.new_global_ref(class)
        },
    );

    result.map_err(|error| error.to_string())
}

/// Called from the render thread every redraw; the payload is compared before
/// any JNI call.
pub(crate) fn publish(nodes: &[Node]) {
    let Ok(mut slot) = BRIDGE.lock() else {
        log::warn!("Android accessibility: the bridge lock is poisoned");
        return;
    };

    let Some(bridge) = slot.as_mut() else {
        return;
    };

    let payload = serialize(nodes);

    if payload == bridge.published {
        return;
    }

    let mut env = match bridge.vm.attach_current_thread() {
        Ok(env) => env,
        Err(error) => {
            log::warn!(
                "Android accessibility: cannot attach the render thread: {error}"
            );
            return;
        }
    };

    // SAFETY: the bridge owns the global class reference; this handle borrows
    // it for the call.
    let class = unsafe {
        JClass::from(JObject::from_raw(bridge.class.as_obj().as_raw()))
    };

    // The payload string is a local reference; publish runs from every upload
    // frame, so it must live inside a local frame or the thread's reference
    // table fills up and PushLocalFrame starts failing with OutOfMemoryError.
    let result: Result<(), jni::errors::Error> = env.with_local_frame(
        crate::android::jni::LOCAL_FRAME_CAPACITY,
        |env| {
            let text = env.new_string(&payload)?;

            let _ = env.call_static_method(
                &class,
                "setNodes",
                "(Ljava/lang/String;)V",
                &[JValue::Object(&text)],
            )?;

            Ok(())
        },
    );

    match result {
        Ok(()) => bridge.published = payload,
        Err(error) => {
            let _ = env.exception_clear();

            bridge.published = payload;

            log::warn!(
                "Android accessibility: cannot publish {} nodes: {error}",
                nodes.len()
            );
        }
    }
}

/// Centre of the clicked node in window pixels, replayed as press and release.
pub(crate) fn take_activation() -> Option<(f64, f64)> {
    let Ok(mut slot) = BRIDGE.lock() else {
        return None;
    };

    let bridge = slot.as_mut()?;

    let mut env = match bridge.vm.attach_current_thread() {
        Ok(env) => env,
        Err(error) => {
            log::debug!(
                "Android accessibility: cannot attach the event-loop thread: {error}"
            );

            return None;
        }
    };

    // SAFETY: the bridge owns the global class reference; this handle borrows
    // it for the call.
    let class = unsafe {
        JClass::from(JObject::from_raw(bridge.class.as_obj().as_raw()))
    };

    let value = match env.call_static_method(
        &class,
        "takeClick",
        "()Ljava/lang/String;",
        &[],
    ) {
        Ok(value) => value,
        Err(error) => {
            log::debug!(
                "Android accessibility: cannot take the accessibility click: {error}"
            );

            return None;
        }
    };

    let value = match value.l() {
        Ok(value) => value,
        Err(error) => {
            log::debug!(
                "Android accessibility: cannot take the accessibility click: {error}"
            );

            return None;
        }
    };

    if value.is_null() {
        return None;
    }

    let value = JString::from(value);
    let text: Result<String, _> = env.get_string(&value).map(Into::into);
    if let Err(error) = env.delete_local_ref(value) {
        log::debug!(
            "Android accessibility: cannot release the click reference: {error}"
        );
    }
    let text = match text {
        Ok(text) => text,
        Err(error) => {
            log::debug!(
                "Android accessibility: cannot read the accessibility click: {error}"
            );

            return None;
        }
    };

    let (x, y) = text.split_once(',')?;

    let x = match x.trim().parse() {
        Ok(x) => x,
        Err(error) => {
            log::debug!(
                "Android accessibility: cannot parse the click x coordinate `{}`: {error}",
                x.trim()
            );

            return None;
        }
    };

    let y = match y.trim().parse() {
        Ok(y) => y,
        Err(error) => {
            log::debug!(
                "Android accessibility: cannot parse the click y coordinate `{}`: {error}",
                y.trim()
            );

            return None;
        }
    };

    Some((x, y))
}

/// Centre and wheel delta in window pixels, replayed as a wheel event.
pub(crate) fn take_scroll() -> Option<(f64, f64, f64)> {
    let Ok(mut slot) = BRIDGE.lock() else {
        return None;
    };

    let bridge = slot.as_mut()?;

    let mut env = match bridge.vm.attach_current_thread() {
        Ok(env) => env,
        Err(error) => {
            log::debug!(
                "Android accessibility: cannot attach the event-loop thread: {error}"
            );

            return None;
        }
    };

    // SAFETY: the bridge owns the global class reference; this handle borrows
    // it for the call.
    let class = unsafe {
        JClass::from(JObject::from_raw(bridge.class.as_obj().as_raw()))
    };

    let value = match env.call_static_method(
        &class,
        "takeScroll",
        "()Ljava/lang/String;",
        &[],
    ) {
        Ok(value) => value,
        Err(error) => {
            log::debug!(
                "Android accessibility: cannot take the accessibility scroll: {error}"
            );

            return None;
        }
    };

    let value = match value.l() {
        Ok(value) => value,
        Err(error) => {
            log::debug!(
                "Android accessibility: cannot take the accessibility scroll: {error}"
            );

            return None;
        }
    };

    if value.is_null() {
        return None;
    }

    let value = JString::from(value);
    let text: Result<String, _> = env.get_string(&value).map(Into::into);
    if let Err(error) = env.delete_local_ref(value) {
        log::debug!(
            "Android accessibility: cannot release the scroll reference: {error}"
        );
    }
    let text = match text {
        Ok(text) => text,
        Err(error) => {
            log::debug!(
                "Android accessibility: cannot read the accessibility scroll: {error}"
            );

            return None;
        }
    };

    let mut fields = text.split(',');

    let x = fields.next()?.trim();
    let x = match x.parse() {
        Ok(x) => x,
        Err(error) => {
            log::debug!(
                "Android accessibility: cannot parse the scroll x coordinate `{x}`: {error}"
            );

            return None;
        }
    };

    let y = fields.next()?.trim();
    let y = match y.parse() {
        Ok(y) => y,
        Err(error) => {
            log::debug!(
                "Android accessibility: cannot parse the scroll y coordinate `{y}`: {error}"
            );

            return None;
        }
    };

    let dy = fields.next()?.trim();
    let dy = match dy.parse() {
        Ok(dy) => dy,
        Err(error) => {
            log::debug!(
                "Android accessibility: cannot parse the scroll delta `{dy}`: {error}"
            );

            return None;
        }
    };

    Some((x, y, dy))
}

/// Text from the last `ACTION_SET_TEXT`, through the IME path so the widget
/// inserts once instead of per character.
pub(crate) fn take_text() -> Option<String> {
    let Ok(mut slot) = BRIDGE.lock() else {
        return None;
    };

    let bridge = slot.as_mut()?;

    let mut env = match bridge.vm.attach_current_thread() {
        Ok(env) => env,
        Err(error) => {
            log::debug!(
                "Android accessibility: cannot attach the event-loop thread: {error}"
            );

            return None;
        }
    };

    // SAFETY: the bridge owns the global class reference; this handle borrows
    // it for the call.
    let class = unsafe {
        JClass::from(JObject::from_raw(bridge.class.as_obj().as_raw()))
    };

    let value = match env.call_static_method(
        &class,
        "takeText",
        "()Ljava/lang/String;",
        &[],
    ) {
        Ok(value) => value,
        Err(error) => {
            log::debug!(
                "Android accessibility: cannot take the accessibility text: {error}"
            );

            return None;
        }
    };

    let value = match value.l() {
        Ok(value) => value,
        Err(error) => {
            log::debug!(
                "Android accessibility: cannot take the accessibility text: {error}"
            );

            return None;
        }
    };

    if value.is_null() {
        return None;
    }

    let value = JString::from(value);
    let text: Result<String, _> = env.get_string(&value).map(Into::into);
    if let Err(error) = env.delete_local_ref(value) {
        log::debug!(
            "Android accessibility: cannot release the text reference: {error}"
        );
    }
    let text = match text {
        Ok(text) => text,
        Err(error) => {
            log::debug!(
                "Android accessibility: cannot read the accessibility text: {error}"
            );

            return None;
        }
    };

    Some(text)
}

/// Reading order. A label-less node borrows the label of a contained text node
/// and drops it, so a button is not exposed unnamed.
fn serialize(nodes: &[Node]) -> String {
    let mut labels: Vec<Option<String>> =
        nodes.iter().map(|node| node.label.clone()).collect();
    let mut consumed = vec![false; nodes.len()];

    for index in 0..nodes.len() {
        if labels[index].is_some() || matches!(nodes[index].role, Role::Text) {
            continue;
        }

        let outer = nodes[index].bounds;

        for inner in index + 1..nodes.len() {
            if consumed[inner] || !matches!(nodes[inner].role, Role::Text) {
                continue;
            }

            let Some(label) = nodes[inner].label.as_deref() else {
                continue;
            };

            if label.is_empty() || !contains(outer, nodes[inner].bounds) {
                continue;
            }

            labels[index] = Some(label.to_owned());
            consumed[inner] = true;
            break;
        }
    }

    let mut payload = String::with_capacity(nodes.len() * 48);

    for (id, node) in nodes.iter().enumerate() {
        if consumed[id] {
            continue;
        }

        let _ = write!(
            payload,
            "{id}{FIELD}{role}{FIELD}{label}{FIELD}{value}{FIELD}{left}{FIELD}{top}{FIELD}{right}{FIELD}{bottom}{FIELD}{checked}{FIELD}{enabled}{FIELD}{focused}{RECORD}",
            role = role_name(node.role),
            label = clean(labels[id].as_deref()),
            value = clean(node.value.as_deref()),
            left = node.bounds.x.round() as i32,
            top = node.bounds.y.round() as i32,
            right = (node.bounds.x + node.bounds.width).round() as i32,
            bottom = (node.bounds.y + node.bounds.height).round() as i32,
            // -1 means no checked state; the platform must not draw a toggle.
            checked = match node.checked {
                Some(true) => 1,
                Some(false) => 0,
                None => -1,
            },
            enabled = i32::from(node.enabled),
            focused = i32::from(node.focused),
        );
    }

    payload
}

/// Half-pixel tolerance absorbs independent rounding of each rectangle.
fn contains(
    outer: crate::core::Rectangle,
    inner: crate::core::Rectangle,
) -> bool {
    const TOLERANCE: f32 = 0.5;

    inner.x + TOLERANCE >= outer.x
        && inner.y + TOLERANCE >= outer.y
        && inner.x + inner.width <= outer.x + outer.width + TOLERANCE
        && inner.y + inner.height <= outer.y + outer.height + TOLERANCE
}

/// Replaces separators so a label cannot split a record.
fn clean(text: Option<&str>) -> String {
    match text {
        Some(text) => text.replace([FIELD, RECORD], " "),
        None => String::new(),
    }
}

fn role_name(role: Role) -> &'static str {
    match role {
        Role::Button => "button",
        Role::Text => "text",
        Role::TextInput => "text_input",
        Role::Checkbox => "checkbox",
        Role::Scrollable => "scrollable",
        Role::Container => "container",
        Role::Image => "image",
        _ => "unknown",
    }
}
