//! Android input method bridge.
//!
//! winit dispatches no `WindowEvent::Ime` on Android and the native activity
//! exposes no input connection, so a hidden `EditText` is mirrored as IME
//! events. Every view mutation posts to the Java main thread through the
//! helper DEX.
#![allow(unsafe_code)]

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use jni::objects::{GlobalRef, JClass, JObject, JString, JValue};
use jni::{JNIEnv, JavaVM, NativeMethod};

use crate::core::Event;
use crate::core::input_method::Purpose;
use crate::core::window::Id;

use winit::platform::android::activity::AndroidApp;

/// Polling period while an input method is open.
pub(crate) const POLL_INTERVAL: Duration = Duration::from_millis(33);

const TYPE_CLASS_TEXT: i32 = 1;
const TYPE_TEXT_VARIATION_PASSWORD: i32 = 0x80;
const TYPE_TEXT_VARIATION_VISIBLE_PASSWORD: i32 = 0x90;
const TYPE_TEXT_FLAG_NO_SUGGESTIONS: i32 = 0x80000;
const SHOW_IMPLICIT: i32 = 1;
const HIDE_IMPLICIT_ONLY: i32 = 1;

static BRIDGE: Mutex<Option<Bridge>> = Mutex::new(None);
static UI: Mutex<Option<Ui>> = Mutex::new(None);

/// Drops the previous activity's `EditText`; its global reference would keep
/// the dead activity reachable for the process.
pub(crate) fn reset_for_reentry() {
    match UI.lock() {
        Ok(mut slot) => *slot = None,
        Err(_) => log::error!("Android IME: UI lock is poisoned"),
    }
}

pub(crate) fn init(app: AndroidApp) {
    // SAFETY: the VM pointer is owned by winit and lives for the process.
    let vm = match unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) } {
        Ok(vm) => vm,
        Err(error) => {
            log::error!("Android IME: cannot use the Java VM: {error}");
            return;
        }
    };

    let mut env = match vm.attach_current_thread() {
        Ok(env) => env,
        Err(error) => {
            log::error!("Android IME: cannot attach the main thread: {error}");
            return;
        }
    };

    if app.activity_as_ptr().is_null() {
        log::error!("Android IME: activity is not available");
        return;
    }

    // SAFETY: the activity handle is borrowed for this call; the app is
    // re-read after a recreation.
    let activity = unsafe { JObject::from_raw(app.activity_as_ptr().cast()) };

    let runnable = match load_helper(&mut env, &activity) {
        Ok(runnable) => runnable,
        Err(error) => {
            log::error!("Android IME: cannot load the UI helper: {error}");
            return;
        }
    };

    drop(env);

    let view_activity = app.activity_as_ptr() as usize;

    match UI.lock() {
        Ok(mut slot) => {
            *slot = Some(Ui {
                app,
                view_activity,
                edit_text: None,
                input_method: None,
                runnable: Some(runnable),
                actions: VecDeque::new(),
                delayed_show: None,
                ready: false,
                failed: false,
            });
        }
        Err(_) => {
            log::error!("Android IME: UI lock is poisoned");
            return;
        }
    }

    match BRIDGE.lock() {
        Ok(mut slot) => {
            *slot = Some(Bridge {
                vm,
                enabled: false,
                failed: false,
                target: None,
                purpose: Purpose::Normal,
                reshow: false,
                mirror: String::new(),
                preedit: None,
            });
        }
        Err(_) => log::error!("Android IME: bridge lock is poisoned"),
    }

    log::info!("Android IME: bridge ready");
}

pub(crate) fn set_enabled(id: Id, enabled: bool, purpose: Purpose) {
    let Ok(mut slot) = BRIDGE.lock() else {
        return;
    };

    let Some(bridge) = slot.as_mut() else {
        return;
    };

    if let Err(error) = bridge.set_enabled(id, enabled, purpose) {
        log::error!("Android IME: cannot switch the input method: {error}");
    }
}

pub(crate) fn show() {
    let Ok(mut slot) = BRIDGE.lock() else {
        return;
    };

    let Some(bridge) = slot.as_mut() else {
        return;
    };

    if !bridge.enabled || bridge.failed {
        return;
    }

    if let Err(error) = bridge.post(UiAction::Show) {
        log::error!("Android IME: cannot show the keyboard again: {error}");
    }
}

pub(crate) fn on_resumed() {
    let Ok(mut slot) = BRIDGE.lock() else {
        return;
    };

    let Some(bridge) = slot.as_mut() else {
        return;
    };

    if !bridge.enabled {
        return;
    }

    bridge.failed = false;

    let recreated = match UI.lock() {
        Ok(mut slot) => match slot.as_mut() {
            Some(ui) => {
                ui.failed = false;

                let previous = ui.view_activity;
                ui.sync_activity();

                previous != ui.view_activity
            }
            None => return,
        },
        Err(_) => return,
    };

    let action = if recreated {
        bridge.mirror.clear();
        bridge.preedit = None;

        UiAction::Enable(bridge.purpose)
    } else {
        UiAction::Show
    };

    log::info!("Android IME: reopening after resume (recreated={recreated})");

    if let Err(error) = bridge.post(action) {
        log::error!("Android IME: cannot reopen the input method: {error}");
    }
}

pub(crate) fn is_active() -> bool {
    let Ok(slot) = BRIDGE.lock() else {
        return false;
    };

    slot.as_ref()
        .is_some_and(|bridge| bridge.enabled && !bridge.failed)
}

pub(crate) fn poll() -> Vec<(Id, Event)> {
    let Ok(mut slot) = BRIDGE.lock() else {
        return Vec::new();
    };

    let Some(bridge) = slot.as_mut() else {
        return Vec::new();
    };

    if !bridge.enabled || bridge.failed {
        return Vec::new();
    }

    let Some(id) = bridge.target else {
        return Vec::new();
    };

    match bridge.poll() {
        Ok(events) => events.into_iter().map(|event| (id, event)).collect(),
        Err(error) => {
            log::error!("Android IME: cannot read the input state: {error}");
            bridge.failed = true;
            Vec::new()
        }
    }
}

struct Bridge {
    vm: JavaVM,
    enabled: bool,
    failed: bool,
    target: Option<Id>,
    purpose: Purpose,
    reshow: bool,
    mirror: String,
    preedit: Option<String>,
}

impl Bridge {
    fn set_enabled(
        &mut self,
        id: Id,
        enabled: bool,
        purpose: Purpose,
    ) -> Result<(), String> {
        if !enabled {
            if self.enabled {
                self.post(UiAction::Disable)?;
            }

            self.enabled = false;
            self.target = None;
            self.reshow = false;
            self.mirror.clear();
            self.preedit = None;

            return Ok(());
        }

        let recovering = std::mem::take(&mut self.failed);
        let purpose_changed = self.purpose != purpose;

        if purpose_changed {
            // Restarting the input type hides the keyboard; re-ask next poll.
            self.reshow = true;
        }

        if !self.enabled
            || self.target != Some(id)
            || purpose_changed
            || recovering
        {
            self.mirror.clear();
            self.preedit = None;
            self.post(UiAction::Enable(purpose))?;
        }

        self.enabled = true;
        self.target = Some(id);
        self.purpose = purpose;

        Ok(())
    }

    fn poll(&mut self) -> Result<Vec<Event>, jni::errors::Error> {
        if self.reshow {
            self.reshow = false;

            if let Err(error) = self.post(UiAction::Show) {
                log::error!(
                    "Android IME: cannot restore the keyboard: {error}"
                );
            }
        }

        let activity_changed = {
            let Ok(mut slot) = UI.lock() else {
                return Ok(Vec::new());
            };

            let Some(ui) = slot.as_mut() else {
                return Ok(Vec::new());
            };

            let previous = ui.view_activity;
            ui.sync_activity();

            previous != ui.view_activity
        };

        if activity_changed {
            self.failed = false;
            self.mirror.clear();
            self.preedit = None;

            if let Err(error) = self.post(UiAction::Enable(self.purpose)) {
                log::error!(
                    "Android IME: cannot recover after the activity changed: {error}"
                );
            }

            return Ok(Vec::new());
        }

        let edit_text = {
            let Ok(slot) = UI.lock() else {
                return Ok(Vec::new());
            };

            let Some(ui) = slot.as_ref() else {
                return Ok(Vec::new());
            };

            if ui.failed {
                self.failed = true;
                return Ok(Vec::new());
            }

            if !ui.ready {
                return Ok(Vec::new());
            }

            match ui.edit_text.clone() {
                Some(edit_text) => edit_text,
                None => return Ok(Vec::new()),
            }
        };

        // SAFETY: the VM pointer is owned by winit and lives for the process.
        let vm = unsafe { JavaVM::from_raw(self.vm.get_java_vm_pointer()) }?;
        let mut env = vm.attach_current_thread()?;

        // The poll runs every 33 ms; without a local frame the returned
        // Editable and String references accumulate until PushLocalFrame
        // fails with OutOfMemoryError.
        let events = env.with_local_frame(
            crate::android::jni::LOCAL_FRAME_CAPACITY,
            |env| -> Result<Vec<Event>, jni::errors::Error> {
                let editable = env
                    .call_method(
                        edit_text.as_obj(),
                        "getText",
                        "()Landroid/text/Editable;",
                        &[],
                    )?
                    .l()?;

                let text_object = env
                    .call_method(
                        &editable,
                        "toString",
                        "()Ljava/lang/String;",
                        &[],
                    )?
                    .l()?;

                let text: String =
                    env.get_string(&JString::from(text_object))?.into();

                let selection_start = env
                    .call_method(
                        edit_text.as_obj(),
                        "getSelectionStart",
                        "()I",
                        &[],
                    )?
                    .i()?;
                let selection_end = env
                    .call_method(
                        edit_text.as_obj(),
                        "getSelectionEnd",
                        "()I",
                        &[],
                    )?
                    .i()?;

                let composing_start = env
                    .call_static_method(
                        "android/view/inputmethod/BaseInputConnection",
                        "getComposingSpanStart",
                        "(Landroid/text/Spannable;)I",
                        &[JValue::Object(&editable)],
                    )?
                    .i()?;
                let composing_end = env
                    .call_static_method(
                        "android/view/inputmethod/BaseInputConnection",
                        "getComposingSpanEnd",
                        "(Landroid/text/Spannable;)I",
                        &[JValue::Object(&editable)],
                    )?
                    .i()?;

                Ok(self.translate(
                    &text,
                    selection_start,
                    selection_end,
                    composing_start,
                    composing_end,
                ))
            },
        )?;

        Ok(events)
    }

    fn post(&self, action: UiAction) -> Result<(), String> {
        let (activity, runnable) = {
            let mut slot = UI.lock().map_err(|_| "UI lock is poisoned")?;

            let ui = slot.as_mut().ok_or("IME is not initialized")?;

            ui.actions.push_back(action);

            (
                ui.activity().ok_or("activity is missing")?,
                ui.runnable.clone().ok_or("UI helper is missing")?,
            )
        };

        // SAFETY: the VM pointer is owned by winit and lives for the process.
        let vm = unsafe { JavaVM::from_raw(self.vm.get_java_vm_pointer()) }
            .map_err(|error| error.to_string())?;
        let mut env = vm
            .attach_current_thread()
            .map_err(|error| error.to_string())?;

        let _ = env
            .call_method(
                &activity,
                "runOnUiThread",
                "(Ljava/lang/Runnable;)V",
                &[JValue::Object(runnable.as_obj())],
            )
            .map_err(|error| error.to_string())?;

        Ok(())
    }

    fn translate(
        &mut self,
        text: &str,
        selection_start: i32,
        selection_end: i32,
        composing_start: i32,
        composing_end: i32,
    ) -> Vec<Event> {
        crate::ime_text::translate(
            &mut self.mirror,
            &mut self.preedit,
            text,
            selection_start,
            selection_end,
            composing_start,
            composing_end,
        )
    }
}

#[derive(Clone, Copy)]
enum UiAction {
    Enable(Purpose),
    Show,
    Disable,
}

struct Ui {
    app: AndroidApp,
    view_activity: usize,
    edit_text: Option<GlobalRef>,
    input_method: Option<GlobalRef>,
    runnable: Option<GlobalRef>,
    actions: VecDeque<UiAction>,
    delayed_show: Option<Instant>,
    ready: bool,
    failed: bool,
}

impl Ui {
    fn activity(&self) -> Option<JObject<'static>> {
        let activity = self.app.activity_as_ptr();

        if activity.is_null() {
            None
        } else {
            // SAFETY: the activity handle is borrowed for this call; the app is
            // re-read after a recreation.
            Some(unsafe { JObject::from_raw(activity.cast()) })
        }
    }

    fn sync_activity(&mut self) {
        let current = self.app.activity_as_ptr() as usize;

        if current != self.view_activity {
            log::info!("Android IME: activity changed to 0x{current:x}");

            self.view_activity = current;
            self.edit_text = None;
            self.input_method = None;
            self.delayed_show = None;
            self.ready = false;
        }
    }

    fn execute(&mut self, env: &mut JNIEnv<'_>, action: UiAction) {
        self.sync_activity();

        if !matches!(action, UiAction::Disable) {
            self.failed = false;
        }

        let result = match action {
            UiAction::Enable(purpose) => self.enable(env, purpose),
            UiAction::Show => self.show_only(env),
            UiAction::Disable => self.disable(env),
        };

        if let Err(error) = result {
            self.ready = false;
            self.failed = true;
            log::error!("Android IME: UI action failed: {error}");
        }
    }

    fn enable(
        &mut self,
        env: &mut JNIEnv<'_>,
        purpose: Purpose,
    ) -> Result<(), jni::errors::Error> {
        self.delayed_show = None;
        self.ensure_view(env)?;

        if self.edit_text.is_none() {
            return Ok(());
        }

        self.apply_purpose(env, purpose)?;
        self.reset_text(env)?;
        self.show(env)?;
        self.ready = true;

        self.schedule_show(env);

        log::debug!("Android IME: view focused and keyboard shown");

        Ok(())
    }

    fn schedule_show(&mut self, env: &mut JNIEnv<'_>) {
        let Some(edit_text) = self.edit_text.as_ref() else {
            return;
        };

        let Some(runnable) = self.runnable.as_ref() else {
            return;
        };

        // 150 ms: outlast the input-connection restart before showing again.
        let delay = Duration::from_millis(150);
        let scheduled = env
            .call_method(
                edit_text.as_obj(),
                "postDelayed",
                "(Ljava/lang/Runnable;J)Z",
                &[
                    JValue::Object(runnable.as_obj()),
                    JValue::Long(delay.as_millis() as i64),
                ],
            )
            .and_then(jni::objects::JValueGen::z);

        match scheduled {
            Ok(true) => {
                self.delayed_show = Some(Instant::now() + delay);
            }
            Ok(false) => {
                log::warn!(
                    "Android input: postDelayed refused the input restart"
                );
            }
            Err(error) => {
                crate::android::jni::clear_exception(
                    env,
                    "ImeBridge.postDelayed",
                );
                log::warn!(
                    "Android input: cannot schedule the input restart: {error}"
                );
            }
        }
    }

    fn show_only(
        &mut self,
        env: &mut JNIEnv<'_>,
    ) -> Result<(), jni::errors::Error> {
        if !self.ready {
            return Ok(());
        }

        self.show(env)?;
        self.ready = self.edit_text.is_some();

        Ok(())
    }

    fn disable(
        &mut self,
        env: &mut JNIEnv<'_>,
    ) -> Result<(), jni::errors::Error> {
        self.delayed_show = None;
        self.hide(env)?;
        self.reset_text(env)?;
        self.ready = false;

        Ok(())
    }

    fn ensure_view(
        &mut self,
        env: &mut JNIEnv<'_>,
    ) -> Result<(), jni::errors::Error> {
        if self.edit_text.is_some() {
            return Ok(());
        }

        let Some(activity) = self.activity() else {
            return Ok(());
        };

        let edit_text = env.new_object(
            "android/widget/EditText",
            "(Landroid/content/Context;)V",
            &[JValue::Object(&activity)],
        )?;

        // Invisible and 1x1, so it never covers or steals touches.
        let _ = env.call_method(
            &edit_text,
            "setAlpha",
            "(F)V",
            &[JValue::Float(0.0)],
        )?;
        let _ = env.call_method(
            &edit_text,
            "setBackgroundColor",
            "(I)V",
            &[JValue::Int(0)],
        )?;
        let _ = env.call_method(
            &edit_text,
            "setTextColor",
            "(I)V",
            &[JValue::Int(0)],
        )?;
        let _ = env.call_method(
            &edit_text,
            "setCursorVisible",
            "(Z)V",
            &[JValue::Bool(0)],
        )?;
        let _ = env.call_method(
            &edit_text,
            "setInputType",
            "(I)V",
            &[JValue::Int(TYPE_CLASS_TEXT)],
        )?;
        let _ = env.call_method(
            &edit_text,
            "setSingleLine",
            "(Z)V",
            &[JValue::Bool(0)],
        )?;

        let params = env.new_object(
            "android/view/ViewGroup$LayoutParams",
            "(II)V",
            &[JValue::Int(1), JValue::Int(1)],
        )?;

        let _ = env.call_method(
            &activity,
            "addContentView",
            "(Landroid/view/View;Landroid/view/ViewGroup$LayoutParams;)V",
            &[JValue::Object(&edit_text), JValue::Object(&params)],
        )?;

        let service = env.new_string("input_method")?;
        let input_method = env
            .call_method(
                &activity,
                "getSystemService",
                "(Ljava/lang/String;)Ljava/lang/Object;",
                &[JValue::Object(&service)],
            )?
            .l()?;

        self.input_method = Some(env.new_global_ref(&input_method)?);
        self.edit_text = Some(env.new_global_ref(&edit_text)?);

        Ok(())
    }

    fn apply_purpose(
        &self,
        env: &mut JNIEnv<'_>,
        purpose: Purpose,
    ) -> Result<(), jni::errors::Error> {
        let Some(edit_text) = self.edit_text.as_ref() else {
            return Ok(());
        };

        let input_type = match purpose {
            Purpose::Normal => TYPE_CLASS_TEXT,
            Purpose::Secure => TYPE_CLASS_TEXT | TYPE_TEXT_VARIATION_PASSWORD,
            Purpose::Terminal => {
                TYPE_CLASS_TEXT
                    | TYPE_TEXT_VARIATION_VISIBLE_PASSWORD
                    | TYPE_TEXT_FLAG_NO_SUGGESTIONS
            }
        };

        let _ = env.call_method(
            edit_text.as_obj(),
            "setSingleLine",
            "(Z)V",
            &[JValue::Bool(if purpose == Purpose::Secure { 1 } else { 0 })],
        )?;

        let single_line = env
            .call_method(edit_text.as_obj(), "isSingleLine", "()Z", &[])?
            .z()?;

        log::info!(
            "Android IME: input purpose {purpose:?} type=0x{input_type:x} single_line={single_line}"
        );

        let _ = env.call_method(
            edit_text.as_obj(),
            "setInputType",
            "(I)V",
            &[JValue::Int(input_type)],
        )?;

        if let Some(input_method) = &self.input_method {
            let _ = env.call_method(
                input_method.as_obj(),
                "restartInput",
                "(Landroid/view/View;)V",
                &[JValue::Object(edit_text.as_obj())],
            )?;
        }

        Ok(())
    }

    fn show(&mut self, env: &mut JNIEnv<'_>) -> Result<(), jni::errors::Error> {
        let Some(edit_text) = self.edit_text.as_ref() else {
            return Ok(());
        };

        let _ =
            env.call_method(edit_text.as_obj(), "requestFocus", "()Z", &[])?;

        if let Some(input_method) = &self.input_method {
            let shown = env
                .call_method(
                    input_method.as_obj(),
                    "showSoftInput",
                    "(Landroid/view/View;I)Z",
                    &[
                        JValue::Object(edit_text.as_obj()),
                        JValue::Int(SHOW_IMPLICIT),
                    ],
                )?
                .z()?;

            log::info!("Android IME: showSoftInput -> {shown}");
        }

        Ok(())
    }

    fn hide(&mut self, env: &mut JNIEnv<'_>) -> Result<(), jni::errors::Error> {
        let Some(edit_text) = self.edit_text.as_ref() else {
            return Ok(());
        };

        let _ =
            env.call_method(edit_text.as_obj(), "clearFocus", "()V", &[])?;

        if let Some(input_method) = &self.input_method {
            let token = env
                .call_method(
                    edit_text.as_obj(),
                    "getWindowToken",
                    "()Landroid/os/IBinder;",
                    &[],
                )?
                .l()?;

            let _ = env.call_method(
                input_method.as_obj(),
                "hideSoftInputFromWindow",
                "(Landroid/os/IBinder;I)Z",
                &[JValue::Object(&token), JValue::Int(HIDE_IMPLICIT_ONLY)],
            )?;
        }

        Ok(())
    }

    fn reset_text(
        &mut self,
        env: &mut JNIEnv<'_>,
    ) -> Result<(), jni::errors::Error> {
        let Some(edit_text) = self.edit_text.as_ref() else {
            return Ok(());
        };

        let empty = env.new_string("")?;

        let _ = env.call_method(
            edit_text.as_obj(),
            "setText",
            "(Ljava/lang/CharSequence;)V",
            &[JValue::Object(&empty)],
        )?;

        Ok(())
    }
}

// SAFETY: JVM-invoked through the registered `nativeRun` with a valid `JNIEnv`.
unsafe extern "system" fn native_run(mut env: JNIEnv<'_>, _class: JClass<'_>) {
    let actions: Vec<UiAction> = {
        let Ok(mut slot) = UI.lock() else {
            return;
        };

        let Some(ui) = slot.as_mut() else {
            return;
        };

        let mut actions = Vec::new();
        let now = Instant::now();

        if ui.delayed_show.is_some_and(|ready_at| now >= ready_at) {
            ui.delayed_show = None;
            actions.push(UiAction::Show);
        }

        actions.extend(ui.actions.drain(..));

        actions
    };

    for action in actions {
        let Ok(mut slot) = UI.lock() else {
            return;
        };

        let Some(ui) = slot.as_mut() else {
            return;
        };

        ui.execute(&mut env, action);
    }
}

fn load_helper(
    env: &mut JNIEnv<'_>,
    activity: &JObject<'_>,
) -> Result<GlobalRef, String> {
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

            let name = env.new_string("rs.iced.ime.ImeBridge")?;

            let class = env
                .call_method(
                    &parent,
                    "loadClass",
                    "(Ljava/lang/String;)Ljava/lang/Class;",
                    &[JValue::Object(&name)],
                )?
                .l()?;

            let class = JClass::from(class);

            env.register_native_methods(
                &class,
                &[NativeMethod {
                    name: "nativeRun".into(),
                    sig: "()V".into(),
                    fn_ptr: native_run as *const () as *mut std::ffi::c_void,
                }],
            )?;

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
