//! Minimal iced demo that also runs on Android.
use iced::keyboard;
use iced::keyboard::key;
use iced::widget::{
    button, checkbox, column, container, radio, row, scrollable, text,
    text_input, toggler,
};
use iced::window;
use iced::{Center, Element, Fill, Padding, Subscription, Task};
use std::time::{Duration, Instant};

#[cfg(target_os = "android")]
use std::path::PathBuf;
#[cfg(target_os = "android")]
use std::sync::atomic::{AtomicU32, Ordering};

/// Runs the demo application.
pub fn run() -> iced::Result {
    let application =
        iced::application(Counter::default, Counter::update, Counter::view)
            .title("iced on Android")
            .theme(Counter::theme)
            .subscription(Counter::subscription);

    // cosmic-text has no font config on Android; load a system CJK collection or CJK renders blank.
    #[cfg(target_os = "android")]
    let (application, default_family) = {
        let font = [
            "/system/fonts/NotoSansCJK-Regular.ttc",
            "/system/fonts/NotoSansCJKsc-Regular.otf",
            "/system/fonts/DroidSansFallback.ttf",
        ]
        .into_iter()
        .find_map(|path| {
            let font = std::fs::read(path).ok()?;
            let family = font_family(&font)?;

            log::info!(
                "Loading system CJK font {path} ({} bytes) as {family}",
                font.len()
            );

            Some((font, family))
        });

        match font {
            Some((font, family)) => (application.font(font), family),
            None => (application, "Fira Sans"),
        }
    };

    #[cfg(not(target_os = "android"))]
    let (application, default_family) = (application, "Fira Sans");

    application
        .default_font(iced::Font {
            family: iced::font::Family::Name(default_family),
            ..iced::Font::DEFAULT
        })
        .run()
}

#[cfg(target_os = "android")]
fn font_family(font: &[u8]) -> Option<&'static str> {
    let mut database = fontdb::Database::new();
    database.load_font_data(font.to_vec());

    let mut families: Vec<String> = database
        .faces()
        .flat_map(|face| face.families.iter().map(|(name, _)| name.clone()))
        .collect();

    families.sort();
    families.dedup();

    let family = families
        .iter()
        .find(|name| name.contains("SC") || name.contains("Hans"))
        .or_else(|| families.first())?
        .clone();

    Some(Box::leak(family.into_boxed_str()))
}

/// Entry point called by the Android activity; runs once per activity instance.
#[cfg(target_os = "android")]
#[allow(unsafe_code, improper_ctypes_definitions)]
#[unsafe(no_mangle)]
pub extern "C" fn android_main(
    app: winit::platform::android::activity::AndroidApp,
) {
    static ENTRY: AtomicU32 = AtomicU32::new(0);

    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info),
    );

    let entry = ENTRY.fetch_add(1, Ordering::Relaxed) + 1;

    log::info!(
        "android_main entered (entry {entry}, activity generation {})",
        app.activity_generation()
    );

    iced::android::set_app(app);

    // Draw under the system bars; the request is queued until the runtime stores the activity.
    if let Err(error) = iced::android::set_edge_to_edge(true) {
        eprintln!("iced failed to enable edge-to-edge: {error}");
    }

    let result = run();

    if let Err(error) = result {
        eprintln!("iced failed to start: {error}");
    }

    // Returning keeps the process cached; exiting here raced ART's teardown and aborted.
    log::info!(
        "android_main returned (entry {entry}); the process stays resident"
    );
}

#[derive(Debug, Default, PartialEq, Eq)]
enum ClipboardRead {
    #[default]
    NotRead,
    Empty,
    Unavailable,
    Text(String),
}

/// Characters the UI previews; measuring a huge string every frame would stutter.
const TEXT_PREVIEW_CHARS: usize = 40;

/// Window in which a duplicate back press is dropped; some builds deliver one twice.
const BACK_DEDUP_WINDOW: Duration = Duration::from_millis(250);

/// `Activity.RESULT_OK`.
#[cfg(not(target_os = "android"))]
const RESULT_OK: i32 = -1;

/// `Activity.RESULT_CANCELED`; see [`RESULT_OK`].
#[cfg(not(target_os = "android"))]
const RESULT_CANCELED: i32 = 0;

#[cfg(target_os = "android")]
const RESULT_OK: i32 = iced::android::RESULT_OK;

#[cfg(target_os = "android")]
const RESULT_CANCELED: i32 = iced::android::RESULT_CANCELED;

/// `Intent.FLAG_GRANT_READ_URI_PERMISSION`; the event carries only the raw flags.
#[cfg(target_os = "android")]
const FLAG_GRANT_READ_URI_PERMISSION: i32 = 0x0000_0001;

/// `Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION`; required for a durable grant.
#[cfg(target_os = "android")]
const FLAG_GRANT_PERSISTABLE_URI_PERMISSION: i32 = 0x0000_0040;

#[cfg(target_os = "android")]
const NOTIFICATION_PERMISSION: &str = "android.permission.POST_NOTIFICATIONS";

/// PiP action id; far from notification ids so one handler tells the sources apart.
#[cfg(target_os = "android")]
const PIP_EXIT_ACTION_ID: i32 = 9001;

/// Id of the demo notification; posting it again replaces the previous one.
#[cfg(target_os = "android")]
const NOTIFICATION_ID: i32 = 42;

#[cfg(target_os = "android")]
const NOTIFICATION_CHANNEL_ID: &str = "rs.iced.demo";

#[cfg(target_os = "android")]
const NOTIFICATION_CHANNEL_NAME: &str = "iced demo";

/// `NotificationManager.IMPORTANCE_DEFAULT`; the bridge maps `-1` onto it.
#[cfg(target_os = "android")]
const NOTIFICATION_IMPORTANCE_DEFAULT: i32 = iced::android::IMPORTANCE_DEFAULT;

#[cfg(target_os = "android")]
const NOTIFICATION_TITLE: &str = "iced";

#[cfg(target_os = "android")]
const NOTIFICATION_BODY: &str = "点击或选择动作";

#[cfg(target_os = "android")]
const NOTIFICATION_DEEP_LINK: &str = "iceddemo://from-notification";

#[cfg(target_os = "android")]
const NOTIFICATION_ACTION_A: i32 = 1;

#[cfg(target_os = "android")]
const NOTIFICATION_ACTION_B: i32 = 2;

#[cfg(target_os = "android")]
const SAVE_TEXT: &[u8] = b"hello from iced\n";

/// Directory the file provider serves; `take_picture` rejects targets outside it.
#[cfg(target_os = "android")]
const SHARED_DIRECTORY: &str = "shared";

#[cfg(target_os = "android")]
const CAPTURE_FILE_PREFIX: &str = "photo-";

#[cfg(target_os = "android")]
const CAPTURE_FILE_SUFFIX: &str = ".jpg";

#[cfg(target_os = "android")]
const PICKED_FILE_PREFIX: &str = "picked-";

#[cfg(target_os = "android")]
const PICKED_FILE_SUFFIX: &str = ".bin";

/// Example file; stays outside `cache/shared`, where `share_file` stages its copy.
#[cfg(target_os = "android")]
const SHARE_FILE_NAME: &str = "iced-share.txt";

#[cfg(target_os = "android")]
const SHARE_SAMPLE_TEXT: &str = "hello from iced\n";

#[cfg(target_os = "android")]
const MEDIA_TITLE: &str = "iced demo";

#[cfg(target_os = "android")]
const MEDIA_ARTIST: &str = "nerva";

#[cfg(target_os = "android")]
const MEDIA_DURATION_MS: u64 = 180_000;

/// Seek step; large enough to be visible on the lock-screen timeline.
#[cfg(target_os = "android")]
const SEEK_STEP_MS: u64 = 10_000;

#[cfg(target_os = "android")]
const PIP_ASPECT_WIDTH: i32 = 16;

#[cfg(target_os = "android")]
const PIP_ASPECT_HEIGHT: i32 = 9;

#[cfg(target_os = "android")]
const BRIGHTNESS_DEMO: f32 = 0.5;

#[cfg(target_os = "android")]
const REFRESH_RATE_HZ: f32 = 120.0;

/// Persisted-state header; bump [`STATE_VERSION`] on field-order changes.
#[cfg(any(target_os = "android", test))]
const STATE_MAGIC: &[u8; 4] = b"ICD1";

/// Version 2 drops the plaintext password field, so v1 blobs are ignored.
#[cfg(any(target_os = "android", test))]
const STATE_VERSION: u8 = 2;

/// Fixed little-endian layout; the password is deliberately absent.
#[cfg(any(target_os = "android", test))]
fn encode_state(value: i64, input: &str) -> Vec<u8> {
    let mut blob =
        Vec::with_capacity(STATE_MAGIC.len() + 1 + 8 + 4 + input.len());

    blob.extend_from_slice(STATE_MAGIC);
    blob.push(STATE_VERSION);
    blob.extend_from_slice(&value.to_le_bytes());

    let length = u32::try_from(input.len()).unwrap_or(u32::MAX);

    blob.extend_from_slice(&length.to_le_bytes());
    blob.extend_from_slice(input.as_bytes());

    blob
}

#[cfg(any(target_os = "android", test))]
fn decode_state(blob: &[u8]) -> Option<(i64, String)> {
    let mut cursor = 0;

    let magic = blob.get(cursor..cursor + STATE_MAGIC.len())?;

    if magic != STATE_MAGIC {
        return None;
    }

    cursor += STATE_MAGIC.len();

    if *blob.get(cursor)? != STATE_VERSION {
        return None;
    }

    cursor += 1;

    let value =
        i64::from_le_bytes(blob.get(cursor..cursor + 8)?.try_into().ok()?);
    cursor += 8;

    let length =
        u32::from_le_bytes(blob.get(cursor..cursor + 4)?.try_into().ok()?);
    cursor += 4;

    let start = cursor;
    cursor = start.checked_add(length as usize)?;

    let input = String::from_utf8(blob.get(start..cursor)?.to_vec()).ok()?;

    Some((value, input))
}

struct Counter {
    value: i64,
    input: String,
    password: String,
    last_clipboard_read: ClipboardRead,
    accessibility_checked: bool,
    accessibility_toggled: bool,
    accessibility_radio: u8,
    layout_rtl: bool,
    gamepad_status: String,
    insets: window::Insets,
    #[cfg(target_os = "android")]
    bars_visible: bool,
    #[cfg(target_os = "android")]
    dark_icons: bool,
    #[cfg(target_os = "android")]
    edge_to_edge: bool,
    #[cfg(target_os = "android")]
    notice: Option<String>,
    #[cfg(target_os = "android")]
    keep_screen_on: bool,
    #[cfg(target_os = "android")]
    platform_status: String,
    #[cfg(target_os = "android")]
    launch_url: Option<String>,
    #[cfg(target_os = "android")]
    tone_path: Option<PathBuf>,
    #[cfg(target_os = "android")]
    audio_status: String,
    /// Compiled on every target: the formatter must stay exhaustive.
    activity_status: String,
    #[cfg(target_os = "android")]
    file_status: String,
    #[cfg(target_os = "android")]
    capture_path: Option<PathBuf>,
    #[cfg(target_os = "android")]
    photo_sequence: u32,
    #[cfg(target_os = "android")]
    share_status: String,
    #[cfg(target_os = "android")]
    notify_status: String,
    #[cfg(target_os = "android")]
    poll_status: String,
    #[cfg(target_os = "android")]
    media_status: String,
    #[cfg(target_os = "android")]
    permission_status: String,
    #[cfg(target_os = "android")]
    config_status: String,
    #[cfg(target_os = "android")]
    pip_status: String,
    #[cfg(target_os = "android")]
    pip_active: bool,
    #[cfg(target_os = "android")]
    secure_window: bool,
    #[cfg(target_os = "android")]
    system_status: String,
    font_scale: f32,
    /// Most recent back press; duplicates arrive from two platform channels.
    last_back: Option<Instant>,
}

impl Default for Counter {
    fn default() -> Self {
        #[cfg(target_os = "android")]
        let (tone_path, audio_status) = initialize_audio();

        // A stale or foreign blob falls back to defaults instead of failing to boot.
        #[cfg(target_os = "android")]
        let restored =
            iced::android::load_state().and_then(|blob| decode_state(&blob));
        #[cfg(not(target_os = "android"))]
        let restored: Option<(i64, String)> = None;

        let (value, input) = match restored {
            Some((value, input)) => (value, input),
            None => (0, String::new()),
        };

        // The launch share is consumed once at boot; the platform keeps no copy.
        #[cfg(target_os = "android")]
        let share_status = match iced::android::take_shared_content() {
            Some(content) => {
                format!("冷启动分享: {}", describe_shared_content(&content))
            }
            None => String::from("分享: 尚未收到内容"),
        };

        #[cfg(target_os = "android")]
        let config_status = describe_configuration();

        #[cfg(target_os = "android")]
        let permission_status = describe_notification_permission();

        #[cfg(target_os = "android")]
        let pip_active = iced::android::is_in_picture_in_picture();

        #[cfg(target_os = "android")]
        let pip_status = if pip_active {
            String::from("画中画: 已在小窗")
        } else {
            String::from("画中画: 未进入")
        };

        Self {
            value,
            input,
            password: String::new(),
            last_clipboard_read: ClipboardRead::default(),
            accessibility_checked: false,
            accessibility_toggled: false,
            accessibility_radio: 0,
            layout_rtl: false,
            gamepad_status: String::from("手柄: 未收到"),
            insets: window::Insets::ZERO,
            #[cfg(target_os = "android")]
            bars_visible: true,
            #[cfg(target_os = "android")]
            dark_icons: false,
            #[cfg(target_os = "android")]
            edge_to_edge: true,
            #[cfg(target_os = "android")]
            notice: None,
            #[cfg(target_os = "android")]
            keep_screen_on: false,
            #[cfg(target_os = "android")]
            platform_status: String::new(),
            #[cfg(target_os = "android")]
            launch_url: iced::android::launch_url(),
            #[cfg(target_os = "android")]
            tone_path,
            #[cfg(target_os = "android")]
            audio_status,
            activity_status: String::from("尚未收到活动结果"),
            #[cfg(target_os = "android")]
            file_status: String::from("文件: 尚未选择"),
            #[cfg(target_os = "android")]
            capture_path: None,
            #[cfg(target_os = "android")]
            photo_sequence: 0,
            #[cfg(target_os = "android")]
            share_status,
            #[cfg(target_os = "android")]
            notify_status: String::from("通知: 尚未发送"),
            #[cfg(target_os = "android")]
            poll_status: String::from("轮询: 尚未调用"),
            #[cfg(target_os = "android")]
            media_status: String::from("媒体: 尚未读取会话"),
            #[cfg(target_os = "android")]
            permission_status,
            #[cfg(target_os = "android")]
            config_status,
            #[cfg(target_os = "android")]
            pip_status,
            #[cfg(target_os = "android")]
            pip_active,
            #[cfg(target_os = "android")]
            secure_window: false,
            #[cfg(target_os = "android")]
            system_status: String::from("系统: 尚未调用"),
            #[cfg(target_os = "android")]
            font_scale: iced::android::font_scale(),
            #[cfg(not(target_os = "android"))]
            font_scale: 1.0,
            last_back: None,
        }
    }
}

#[cfg(target_os = "android")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SystemRequest {
    Toast,
    WifiSettings,
    AppSettings,
    Battery,
    Network,
    Device,
    Haptic,
    HapticSelection,
    Brightness,
    RestoreBrightness,
    SecureWindow,
    NavigationDarkIcons,
    NavigationContrast,
    RefreshRate,
    ReadHtml,
    WriteHtml,
}

#[derive(Debug, Clone)]
enum Message {
    Increment,
    ToggleAccessibilityCheckbox(bool),
    ToggleAccessibilityToggler(bool),
    SelectAccessibilityRadio(u8),
    ToggleLayoutDirection,
    Gamepad(String),
    Decrement,
    Input(String),
    Password(String),
    Copy,
    Paste,
    Pasted(Option<String>),
    #[cfg(target_os = "android")]
    Share,
    #[cfg(target_os = "android")]
    ShareFile,
    #[cfg(target_os = "android")]
    OpenLink,
    #[cfg(target_os = "android")]
    ToggleSystemBars,
    #[cfg(target_os = "android")]
    ToggleStatusIcons,
    #[cfg(target_os = "android")]
    ToggleEdgeToEdge,
    Insets(window::Insets),
    #[cfg(target_os = "android")]
    SetOrientation(iced::android::Orientation),
    #[cfg(target_os = "android")]
    ToggleKeepScreenOn,
    #[cfg(target_os = "android")]
    Vibrate,
    #[cfg(target_os = "android")]
    RequestNotificationPermission,
    #[cfg(target_os = "android")]
    OpenAppSettings,
    #[cfg(target_os = "android")]
    StartAudio,
    #[cfg(target_os = "android")]
    PauseAudio,
    #[cfg(target_os = "android")]
    ResumeAudio,
    #[cfg(target_os = "android")]
    StopAudio,
    #[cfg(target_os = "android")]
    CloseUi,
    #[cfg(target_os = "android")]
    PickFile,
    #[cfg(target_os = "android")]
    SaveFile,
    #[cfg(target_os = "android")]
    PickDirectory,
    #[cfg(target_os = "android")]
    PickImage,
    #[cfg(target_os = "android")]
    CapturePhoto,
    #[cfg(target_os = "android")]
    NotifyWithActions,
    #[cfg(target_os = "android")]
    CancelNotifications,
    #[cfg(target_os = "android")]
    CancelOneNotification,
    #[cfg(target_os = "android")]
    PollActivityResult,
    #[cfg(target_os = "android")]
    PollPermissionResult,
    #[cfg(target_os = "android")]
    PollMediaEvent,
    #[cfg(target_os = "android")]
    PollNotificationAction,
    #[cfg(target_os = "android")]
    CheckPermission,
    #[cfg(target_os = "android")]
    QueryPermissionRationale,
    #[cfg(target_os = "android")]
    ClearPersistedState,
    #[cfg(target_os = "android")]
    MediaSeek,
    #[cfg(target_os = "android")]
    MediaMetadata,
    #[cfg(target_os = "android")]
    MediaState,
    #[cfg(target_os = "android")]
    EnterPip,
    #[cfg(target_os = "android")]
    ExitPip,
    #[cfg(target_os = "android")]
    System(SystemRequest),
    Platform(window::PlatformEvent),
    Back,
}

impl Counter {
    /// Writes on every change; Android may kill a backgrounded process without a
    /// callback, so a real application should debounce this.
    #[cfg(target_os = "android")]
    fn persist(&self) {
        let blob = encode_state(self.value, &self.input);

        if let Err(error) = iced::android::save_state(&blob) {
            log::warn!("Cannot persist the demo state: {error}");
        }
    }

    /// iced sizes text in logical pixels; applying the platform font scale is the
    /// application's job.
    fn scaled(&self, size: f32) -> f32 {
        size * self.font_scale
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Increment => {
                self.value += 1;
                #[cfg(target_os = "android")]
                self.persist();
            }
            Message::ToggleAccessibilityCheckbox(checked) => {
                self.accessibility_checked = checked;
            }
            Message::ToggleAccessibilityToggler(toggled) => {
                self.accessibility_toggled = toggled;
            }
            Message::SelectAccessibilityRadio(value) => {
                self.accessibility_radio = value;
            }
            Message::Gamepad(button) => {
                self.gamepad_status = format!("手柄: {button}");
            }
            Message::ToggleLayoutDirection => {
                self.layout_rtl = !self.layout_rtl;

                iced::layout::set_direction(if self.layout_rtl {
                    iced::layout::Direction::Rtl
                } else {
                    iced::layout::Direction::Ltr
                });
            }
            Message::Decrement => {
                self.value -= 1;
                #[cfg(target_os = "android")]
                self.persist();
            }
            Message::Input(input) => {
                self.input = input;
                #[cfg(target_os = "android")]
                self.persist();
            }
            // Kept in memory only; the plaintext state file never carries it.
            Message::Password(password) => {
                self.password = password;
            }
            Message::Copy => {
                return iced::clipboard::write(self.input.clone());
            }
            Message::Paste => {
                return iced::clipboard::read().map(Message::Pasted);
            }
            Message::Pasted(contents) => {
                self.last_clipboard_read = match contents {
                    // A successful read always replaces the input, even when empty;
                    // `None` means no clip/text or a denied read and leaves it alone.
                    Some(text) if text.is_empty() => {
                        self.input.clear();
                        ClipboardRead::Empty
                    }
                    Some(text) => {
                        self.input.clone_from(&text);
                        ClipboardRead::Text(text)
                    }
                    None => ClipboardRead::Unavailable,
                };

                #[cfg(target_os = "android")]
                self.persist();
            }
            // Android maps the system back gesture to this key.
            Message::Back => {
                // Some builds deliver one gesture through two channels; drop the
                // duplicate, but keep a deliberate second press.
                if self
                    .last_back
                    .is_some_and(|last| last.elapsed() < BACK_DEDUP_WINDOW)
                {
                    return Task::none();
                }

                self.last_back = Some(Instant::now());

                // Backgrounding keeps the runtime alive; finishing the activity
                // wedges the destroy handshake (pause timeout, no native window).
                #[cfg(target_os = "android")]
                {
                    return match iced::android::move_task_to_back() {
                        Ok(()) => Task::none(),
                        Err(error) => {
                            self.audio_status = format!("切后台失败: {error}");

                            Task::none()
                        }
                    };
                }

                #[cfg(not(target_os = "android"))]
                return iced::exit();
            }
            #[cfg(target_os = "android")]
            Message::Share => {
                let payload = if self.input.is_empty() {
                    "iced on Android"
                } else {
                    self.input.as_str()
                };

                self.notice = iced::android::share_text(payload)
                    .err()
                    .map(|error| format!("分享失败: {error}"));
            }
            #[cfg(target_os = "android")]
            Message::OpenLink => {
                self.notice = iced::android::open_url("https://iced.rs")
                    .err()
                    .map(|error| format!("打开链接失败: {error}"));
            }
            #[cfg(target_os = "android")]
            Message::ToggleSystemBars => {
                self.bars_visible = !self.bars_visible;

                self.notice =
                    iced::android::set_system_bars_visible(self.bars_visible)
                        .err()
                        .map(|error| format!("系统栏切换失败: {error}"));
            }
            #[cfg(target_os = "android")]
            Message::ToggleStatusIcons => {
                self.dark_icons = !self.dark_icons;

                self.notice =
                    iced::android::set_status_bar_dark_icons(self.dark_icons)
                        .err()
                        .map(|error| format!("状态栏图标切换失败: {error}"));
            }
            #[cfg(target_os = "android")]
            Message::ToggleEdgeToEdge => {
                self.edge_to_edge = !self.edge_to_edge;

                self.platform_status =
                    match iced::android::set_edge_to_edge(self.edge_to_edge) {
                        Ok(()) if self.edge_to_edge => {
                            String::from("贴边: 已开启")
                        }
                        Ok(()) => String::from("贴边: 已关闭"),
                        Err(error) => format!("贴边切换失败: {error}"),
                    };
            }
            Message::Insets(insets) => {
                #[cfg(target_os = "android")]
                {
                    log::info!("Insets changed: {insets:?}");
                }

                self.insets = insets;
            }
            #[cfg(target_os = "android")]
            Message::SetOrientation(orientation) => {
                let label = match orientation {
                    iced::android::Orientation::Portrait => "竖屏",
                    iced::android::Orientation::Landscape => "横屏",
                    iced::android::Orientation::Unspecified => "自动",
                };

                self.platform_status =
                    match iced::android::set_requested_orientation(orientation)
                    {
                        Ok(()) => format!("方向: {label}"),
                        Err(error) => format!("方向切换失败: {error}"),
                    };
            }
            #[cfg(target_os = "android")]
            Message::ToggleKeepScreenOn => {
                self.keep_screen_on = !self.keep_screen_on;

                self.platform_status = match iced::android::set_keep_screen_on(
                    self.keep_screen_on,
                ) {
                    Ok(()) if self.keep_screen_on => {
                        String::from("屏幕保持常亮")
                    }
                    Ok(()) => String::from("屏幕常亮已关闭"),
                    Err(error) => format!("常亮切换失败: {error}"),
                };
            }
            #[cfg(target_os = "android")]
            Message::Vibrate => {
                self.platform_status = match iced::android::vibrate(120) {
                    Ok(()) => String::from("已触发震动"),
                    Err(error) => format!("震动失败: {error}"),
                };
            }
            #[cfg(target_os = "android")]
            Message::NotifyWithActions => {
                let actions = [
                    iced::android::NotificationAction {
                        id: NOTIFICATION_ACTION_A,
                        label: String::from("选项 A"),
                    },
                    iced::android::NotificationAction {
                        id: NOTIFICATION_ACTION_B,
                        label: String::from("选项 B"),
                    },
                ];
                let spec = iced::android::NotificationSpec {
                    channel_id: NOTIFICATION_CHANNEL_ID,
                    channel_name: NOTIFICATION_CHANNEL_NAME,
                    importance: NOTIFICATION_IMPORTANCE_DEFAULT,
                    title: NOTIFICATION_TITLE,
                    body: NOTIFICATION_BODY,
                    deep_link: Some(NOTIFICATION_DEEP_LINK),
                    group: None,
                    actions: &actions,
                    reply: Some(iced::android::NotificationReply {
                        id: 6,
                        label: "回复",
                        placeholder: "输入回复",
                    }),
                };

                self.notify_status =
                    match iced::android::notify(NOTIFICATION_ID, &spec) {
                        Ok(()) => String::from("通知: 已发送，点动作可回传 id"),
                        Err(error) => format!("通知发送失败: {error}"),
                    };
            }
            #[cfg(target_os = "android")]
            Message::CancelNotifications => {
                self.notify_status = match iced::android::cancel_all() {
                    Ok(()) => String::from("通知: 已取消全部"),
                    Err(error) => format!("取消通知失败: {error}"),
                };
            }
            #[cfg(target_os = "android")]
            Message::CancelOneNotification => {
                self.poll_status = match iced::android::cancel(NOTIFICATION_ID)
                {
                    Ok(()) => {
                        format!("取消单条: id={NOTIFICATION_ID} 已请求")
                    }
                    Err(error) => format!("取消单条失败: {error}"),
                };
            }
            #[cfg(target_os = "android")]
            Message::PollActivityResult => {
                self.poll_status = match iced::android::take_activity_result() {
                    Some(result) => format!(
                        "取活动结果: request={}, result={}, URI={}",
                        result.request,
                        result.result,
                        result.data.as_deref().unwrap_or("无")
                    ),
                    None => String::from("取活动结果: 没有待取的结果"),
                };
            }
            #[cfg(target_os = "android")]
            Message::PollPermissionResult => {
                self.poll_status = match iced::android::take_permission_result()
                {
                    Some(result) => format!(
                        "取权限结果: request={}, {} 项",
                        result.request,
                        result.permissions.len()
                    ),
                    None => String::from("取权限结果: 没有待取的答案"),
                };
            }
            #[cfg(target_os = "android")]
            Message::PollMediaEvent => {
                self.poll_status = match iced::android::take_media_event() {
                    Some(event) => {
                        format!("取媒体事件: {event:?}")
                    }
                    None => String::from("取媒体事件: 没有待取的事件"),
                };
            }
            #[cfg(target_os = "android")]
            Message::PollNotificationAction => {
                self.poll_status =
                    match iced::android::take_notification_action() {
                        Some(action) => format!(
                            "取通知动作: id={}, 来源={}",
                            action.id,
                            action.data.as_deref().unwrap_or("未带深链")
                        ),
                        None => String::from("取通知动作: 没有待取的动作"),
                    };
            }
            #[cfg(target_os = "android")]
            Message::CheckPermission => {
                self.poll_status = format!(
                    "查权限: {} → {}",
                    NOTIFICATION_PERMISSION,
                    if iced::android::has_permission(NOTIFICATION_PERMISSION) {
                        "已授予"
                    } else {
                        "未授予"
                    }
                );
            }
            #[cfg(target_os = "android")]
            Message::QueryPermissionRationale => {
                self.poll_status = format!(
                    "问弹窗: {} → {}",
                    NOTIFICATION_PERMISSION,
                    if iced::android::should_show_request_permission_rationale(
                        NOTIFICATION_PERMISSION
                    ) {
                        "系统还会弹窗"
                    } else {
                        "系统不会再弹窗"
                    }
                );
            }
            #[cfg(target_os = "android")]
            Message::ClearPersistedState => {
                self.poll_status = match iced::android::clear_state() {
                    Ok(()) => String::from("清持久化: 已删除"),
                    Err(error) => format!("清持久化失败: {error}"),
                };
            }
            #[cfg(target_os = "android")]
            Message::RequestNotificationPermission => {
                self.permission_status =
                    match iced::android::request_permissions(
                        &[NOTIFICATION_PERMISSION],
                        iced::android::REQUEST_PERMISSIONS,
                    ) {
                        Ok(()) => {
                            String::from("已请求通知权限，请在系统对话框中确认")
                        }
                        Err(error) => format!("权限请求失败: {error}"),
                    };
            }
            #[cfg(target_os = "android")]
            Message::OpenAppSettings => {
                self.permission_status =
                    match iced::android::open_app_settings() {
                        Ok(()) => String::from("已打开本应用设置"),
                        Err(error) => format!("打开设置失败: {error}"),
                    };
            }
            #[cfg(target_os = "android")]
            Message::StartAudio => {
                let Some(path) = self.tone_path.as_ref() else {
                    self.audio_status =
                        String::from("后台播放失败: 音频文件不可用");

                    return Task::none();
                };

                let path = path.to_string_lossy().into_owned();

                self.audio_status = match iced::android::start_audio(&path) {
                    Ok(()) => String::from("后台播放已开始"),
                    Err(error) => format!("后台播放失败: {error}"),
                };
            }
            #[cfg(target_os = "android")]
            Message::PauseAudio => {
                self.audio_status = match iced::android::pause_audio() {
                    Ok(()) => String::from("已暂停"),
                    Err(error) => format!("暂停失败: {error}"),
                };
            }
            #[cfg(target_os = "android")]
            Message::ResumeAudio => {
                self.audio_status = match iced::android::resume_audio() {
                    Ok(()) => String::from("已继续播放"),
                    Err(error) => format!("继续播放失败: {error}"),
                };
            }
            #[cfg(target_os = "android")]
            Message::StopAudio => {
                self.audio_status = match iced::android::stop_audio() {
                    Ok(()) => String::from("播放已停止"),
                    Err(error) => format!("停止失败: {error}"),
                };
            }
            // The service outlives the screen; playback is stopped via `StopAudio`.
            #[cfg(target_os = "android")]
            Message::CloseUi => {
                self.audio_status = match iced::android::finish_activity() {
                    Ok(()) => String::from("界面已关闭"),
                    Err(error) => format!("关闭界面失败: {error}"),
                };
            }
            #[cfg(target_os = "android")]
            Message::PickDirectory => {
                self.file_status = match iced::android::open_directory(
                    iced::android::REQUEST_OPEN_DIRECTORY,
                ) {
                    Ok(()) => String::from("选择文件夹: 已打开选择器"),
                    Err(error) => format!("文件夹选择器打开失败: {error}"),
                };
            }
            #[cfg(target_os = "android")]
            Message::PickFile => {
                self.file_status = match iced::android::open_document(
                    &["application/pdf", "image/*"],
                    iced::android::REQUEST_OPEN_DOCUMENT,
                    false,
                ) {
                    Ok(()) => String::from("选择文件: 已打开选择器"),
                    Err(error) => format!("文件选择器打开失败: {error}"),
                };
            }
            #[cfg(target_os = "android")]
            Message::SaveFile => {
                self.file_status = match iced::android::create_document(
                    "iced-demo.txt",
                    "text/plain",
                    iced::android::REQUEST_SAVE_DOCUMENT,
                ) {
                    Ok(()) => String::from("保存文件: 已打开保存对话框"),
                    Err(error) => format!("保存对话框打开失败: {error}"),
                };
            }
            #[cfg(target_os = "android")]
            Message::PickImage => {
                self.file_status = match iced::android::pick_image(
                    iced::android::REQUEST_PICK_IMAGE,
                ) {
                    Ok(()) => String::from("选图片: 已打开图片选择器"),
                    Err(error) => format!("图片选择器打开失败: {error}"),
                };
            }
            #[cfg(target_os = "android")]
            Message::CapturePhoto => self.start_capture(),
            // `share_file` only accepts an existing file, so write the example first.
            #[cfg(target_os = "android")]
            Message::ShareFile => {
                self.share_status = match iced::android::cache_dir() {
                    Some(cache) => {
                        let path = cache.join(SHARE_FILE_NAME);

                        match std::fs::write(&path, SHARE_SAMPLE_TEXT) {
                            Ok(()) => {
                                match iced::android::share_file(
                                    &path,
                                    "text/plain",
                                ) {
                                    Ok(()) => format!(
                                        "分享文件: 已打开分享面板 ({})",
                                        path.display()
                                    ),
                                    Err(error) => {
                                        format!("分享文件失败: {error}")
                                    }
                                }
                            }
                            Err(error) => format!(
                                "分享文件: 无法写入 {}: {error}",
                                path.display()
                            ),
                        }
                    }
                    None => String::from("分享文件: 缓存目录不可用"),
                };
            }
            #[cfg(target_os = "android")]
            Message::MediaSeek => {
                let position = iced::android::playback_state()
                    .map_or(0, |(_, position)| position);
                let target = position.saturating_add(SEEK_STEP_MS);

                self.media_status = match iced::android::seek_to(target) {
                    Ok(()) => format!("媒体: 已跳转到 {target} ms"),
                    Err(error) => format!("媒体跳转失败: {error}"),
                };
            }
            #[cfg(target_os = "android")]
            Message::MediaMetadata => {
                self.media_status = match iced::android::set_metadata(
                    MEDIA_TITLE,
                    MEDIA_ARTIST,
                    MEDIA_DURATION_MS,
                ) {
                    Ok(()) => format!(
                        "媒体: 元数据 {MEDIA_TITLE} / {MEDIA_ARTIST} / {MEDIA_DURATION_MS} ms"
                    ),
                    Err(error) => format!("设置媒体元数据失败: {error}"),
                };
            }
            #[cfg(target_os = "android")]
            Message::MediaState => {
                self.media_status = format!("媒体: {}", playback_description());
            }
            #[cfg(target_os = "android")]
            Message::EnterPip => {
                self.pip_status =
                    match iced::android::enter_picture_in_picture_mode(
                        PIP_ASPECT_WIDTH,
                        PIP_ASPECT_HEIGHT,
                    ) {
                        Ok(()) => String::from("画中画: 已请求进入"),
                        Err(error) => format!("进入画中画失败: {error}"),
                    };
            }
            #[cfg(target_os = "android")]
            Message::ExitPip => {
                self.pip_status = match iced::android::exit_picture_in_picture()
                {
                    Ok(()) => String::from("画中画: 已请求退出"),
                    Err(error) => format!("退出画中画失败: {error}"),
                };
            }
            #[cfg(target_os = "android")]
            Message::System(request) => self.handle_system_request(request),
            Message::Platform(event) => self.handle_platform_event(event),
        }

        Task::none()
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            keyboard::listen().filter_map(|event| match event {
                keyboard::Event::KeyPressed {
                    key: keyboard::Key::Named(key::Named::BrowserBack),
                    ..
                } => Some(Message::Back),
                // Controller buttons arrive as named keys, so this path is testable
                // without hardware.
                keyboard::Event::KeyPressed {
                    key: keyboard::Key::Named(named),
                    ..
                } => gamepad_name(named).map(Message::Gamepad),
                _ => None,
            }),
            window::events().filter_map(|(_id, event)| match event {
                window::Event::InsetsChanged(insets) => {
                    Some(Message::Insets(insets))
                }
                window::Event::Resized(size) => {
                    #[cfg(target_os = "android")]
                    {
                        log::info!("Window resized: {size:?}");
                    }

                    #[cfg(not(target_os = "android"))]
                    let _ = size;

                    None
                }
                // Both back channels end in the same arm; one dedup covers both.
                window::Event::Platform(
                    window::PlatformEvent::OnBackPressed,
                ) => Some(Message::Back),
                window::Event::Platform(event) => {
                    Some(Message::Platform(event))
                }
                _ => None,
            }),
        ])
    }

    fn view(&self) -> Element<'_, Message> {
        let mut content =
            column![text("iced on Android").size(self.scaled(26.0))];

        // A PiP window is a thumbnail; only the state line is laid out.
        if !self.pip_active() {
            content = content.push(self.controls());
        }

        #[cfg(target_os = "android")]
        {
            if self.pip_active {
                content = content
                    .push(
                        text(self.pip_status.as_str()).size(self.scaled(14.0)),
                    )
                    .push(
                        row![button("退出画中画").on_press(Message::ExitPip)]
                            .spacing(12),
                    );
            }
        }

        // The keyboard can shrink the safe area; the demo scrolls instead of clipping.
        container(scrollable(content.spacing(16).align_x(Center).width(Fill)))
            .padding(Padding {
                top: self.insets.top + 24.0,
                right: 24.0,
                bottom: self.insets.bottom + 24.0,
                left: 24.0,
            })
            .width(Fill)
            .height(Fill)
            .into()
    }

    fn controls(&self) -> Element<'_, Message> {
        let mut content = column![
            text_input("在这里输入文字", &self.input)
                .on_input(Message::Input)
                .padding(12),
            text(format!("输入内容: {}", preview_text(&self.input)))
                .size(self.scaled(16.0)),
            text_input("密码", &self.password)
                .secure(true)
                .on_input(Message::Password)
                .padding(12),
            button_grid(vec![
                ("复制", Message::Copy),
                ("粘贴", Message::Paste),
            ]),
            text(clipboard_status(&self.last_clipboard_read))
                .size(self.scaled(16.0)),
            text(format!("活动: {}", self.activity_status)),
            text(self.gamepad_status.as_str()).size(self.scaled(14.0)),
            // These expose checked, disabled and layout-direction state to a11y.
            row![
                checkbox(self.accessibility_checked)
                    .label("复选框")
                    .on_toggle(Message::ToggleAccessibilityCheckbox),
                button("禁用按钮"),
                button(if self.layout_rtl {
                    "LTR 布局"
                } else {
                    "RTL 布局"
                })
                .on_press(Message::ToggleLayoutDirection),
            ]
            .spacing(12)
            .align_y(Center),
            row![
                toggler(self.accessibility_toggled)
                    .label("开关")
                    .on_toggle(Message::ToggleAccessibilityToggler),
                radio(
                    "单选 A",
                    0u8,
                    Some(self.accessibility_radio),
                    Message::SelectAccessibilityRadio,
                ),
                radio(
                    "单选 B",
                    1u8,
                    Some(self.accessibility_radio),
                    Message::SelectAccessibilityRadio,
                ),
            ]
            .spacing(12)
            .align_y(Center),
        ];

        if let Some(actions) = self.platform_actions() {
            content = content.push(actions);

            if let Some(notice) = self.notice_text() {
                content = content.push(notice);
            }
        }

        content
            .push(
                scrollable(
                    column(
                        (0..40).map(|index| {
                            text(format!("列表行 {index}")).into()
                        }),
                    )
                    .spacing(8),
                )
                .height(140),
            )
            .push(button_grid(vec![
                ("Increment", Message::Increment),
                ("Decrement", Message::Decrement),
            ]))
            .push(text(self.value).size(self.scaled(48.0)))
            .spacing(16)
            .align_x(Center)
            .width(Fill)
            .into()
    }

    fn pip_active(&self) -> bool {
        #[cfg(target_os = "android")]
        {
            self.pip_active
        }

        #[cfg(not(target_os = "android"))]
        {
            false
        }
    }

    fn platform_actions(&self) -> Option<Element<'_, Message>> {
        #[cfg(target_os = "android")]
        {
            let mut actions = column![
                button_grid(vec![
                    ("分享文本", Message::Share),
                    ("分享文件", Message::ShareFile),
                    ("打开链接", Message::OpenLink),
                ]),
                text(self.share_status.as_str()).size(self.scaled(14.0)),
                button_grid(vec![
                    (
                        if self.bars_visible {
                            "隐藏系统栏"
                        } else {
                            "显示系统栏"
                        },
                        Message::ToggleSystemBars,
                    ),
                    (
                        if self.dark_icons {
                            "状态栏浅色图标"
                        } else {
                            "状态栏深色图标"
                        },
                        Message::ToggleStatusIcons,
                    ),
                    (
                        if self.edge_to_edge {
                            "关闭贴边"
                        } else {
                            "开启贴边"
                        },
                        Message::ToggleEdgeToEdge,
                    ),
                ]),
                button_grid(vec![
                    (
                        "竖屏",
                        Message::SetOrientation(
                            iced::android::Orientation::Portrait
                        )
                    ),
                    (
                        "横屏",
                        Message::SetOrientation(
                            iced::android::Orientation::Landscape
                        )
                    ),
                    (
                        "自动",
                        Message::SetOrientation(
                            iced::android::Orientation::Unspecified
                        )
                    ),
                ]),
                button_grid(vec![
                    (
                        if self.keep_screen_on {
                            "关闭常亮"
                        } else {
                            "保持常亮"
                        },
                        Message::ToggleKeepScreenOn,
                    ),
                    ("震动", Message::Vibrate),
                ]),
                button_grid(vec![
                    ("选择文件", Message::PickFile),
                    ("保存文件", Message::SaveFile),
                    ("选图片", Message::PickImage),
                    ("选择文件夹", Message::PickDirectory),
                    ("拍照", Message::CapturePhoto),
                ]),
                text(self.file_status.as_str()).size(self.scaled(14.0)),
                button_grid(vec![
                    ("通知（含动作）", Message::NotifyWithActions),
                    ("取消全部通知", Message::CancelNotifications),
                ]),
                text(self.notify_status.as_str()).size(self.scaled(14.0)),
                button_grid(vec![
                    ("取消单条", Message::CancelOneNotification),
                    ("取活动结果", Message::PollActivityResult),
                    ("取权限结果", Message::PollPermissionResult),
                ]),
                button_grid(vec![
                    ("取媒体事件", Message::PollMediaEvent),
                    ("取通知动作", Message::PollNotificationAction),
                    ("查权限", Message::CheckPermission),
                ]),
                button_grid(vec![
                    ("问弹窗", Message::QueryPermissionRationale),
                    ("清持久化", Message::ClearPersistedState),
                ]),
                text(self.poll_status.as_str()).size(self.scaled(14.0)),
                button_grid(vec![
                    ("跳 +10 秒", Message::MediaSeek),
                    ("设置元数据", Message::MediaMetadata),
                    ("播放状态", Message::MediaState),
                ]),
                text(self.media_status.as_str()).size(self.scaled(14.0)),
                button_grid(vec![
                    ("后台播放", Message::StartAudio),
                    ("暂停", Message::PauseAudio),
                    ("继续", Message::ResumeAudio),
                    ("停止", Message::StopAudio),
                ]),
                text(format!("音频: {}", self.audio_status))
                    .size(self.scaled(14.0)),
                text(format!(
                    "后台服务: {}",
                    if iced::android::is_audio_running() {
                        "运行中"
                    } else {
                        "未运行"
                    }
                ))
                .size(self.scaled(14.0)),
                row![button("关闭界面").on_press(Message::CloseUi)].spacing(12),
                text(format!(
                    "安全区: 上 {:.0} 下 {:.0}",
                    self.insets.top, self.insets.bottom
                ))
                .size(self.scaled(14.0)),
                text(format!("平台: {}", self.platform_status))
                    .size(self.scaled(14.0)),
            ]
            .spacing(8)
            .align_x(Center);

            // The only exit from a permission the platform will not ask for again.
            let mut permission_row = row![
                button("请求通知权限")
                    .on_press(Message::RequestNotificationPermission)
            ]
            .spacing(12);

            if notification_permission_state()
                == iced::android::PermissionState::PermanentlyDenied
            {
                permission_row = permission_row
                    .push(button("去设置").on_press(Message::OpenAppSettings));
            }

            actions = actions
                .push(permission_row)
                .push(
                    text(self.permission_status.as_str())
                        .size(self.scaled(14.0)),
                )
                .push(
                    text(format!("配置: {}", self.config_status))
                        .size(self.scaled(14.0)),
                )
                .push(button_grid(vec![
                    ("进入画中画", Message::EnterPip),
                    ("退出画中画", Message::ExitPip),
                ]))
                .push(text(self.pip_status.as_str()).size(self.scaled(14.0)))
                .push(
                    // Three per row; wider rows clip labels at the largest font scale.
                    column![
                        button_grid(vec![
                            ("吐司", Message::System(SystemRequest::Toast)),
                            (
                                "WiFi 设置",
                                Message::System(SystemRequest::WifiSettings),
                            ),
                            (
                                "本应用设置",
                                Message::System(SystemRequest::AppSettings),
                            ),
                        ]),
                        button_grid(vec![
                            ("电池", Message::System(SystemRequest::Battery)),
                            ("网络", Message::System(SystemRequest::Network)),
                            ("设备", Message::System(SystemRequest::Device)),
                        ]),
                        button_grid(vec![
                            ("触感", Message::System(SystemRequest::Haptic)),
                            (
                                "选择触感",
                                Message::System(SystemRequest::HapticSelection)
                            ),
                            (
                                "亮度 50%",
                                Message::System(SystemRequest::Brightness)
                            ),
                            (
                                "恢复亮度",
                                Message::System(
                                    SystemRequest::RestoreBrightness
                                )
                            ),
                        ]),
                        button_grid(vec![
                            (
                                "防截屏",
                                Message::System(SystemRequest::SecureWindow)
                            ),
                            (
                                "120Hz",
                                Message::System(SystemRequest::RefreshRate)
                            ),
                            (
                                "导航深色图标",
                                Message::System(
                                    SystemRequest::NavigationDarkIcons
                                )
                            ),
                        ]),
                        button_grid(vec![
                            (
                                "导航对比",
                                Message::System(
                                    SystemRequest::NavigationContrast
                                )
                            ),
                            (
                                "读 HTML",
                                Message::System(SystemRequest::ReadHtml)
                            ),
                            (
                                "写 HTML",
                                Message::System(SystemRequest::WriteHtml)
                            ),
                        ]),
                    ]
                    .spacing(12),
                )
                .push(
                    text(self.system_status.as_str()).size(self.scaled(14.0)),
                );

            if let Some(url) = &self.launch_url {
                actions = actions.push(
                    text(format!("启动链接: {url}")).size(self.scaled(14.0)),
                );
            }

            Some(actions.into())
        }

        #[cfg(not(target_os = "android"))]
        {
            None
        }
    }

    fn notice_text(&self) -> Option<Element<'_, Message>> {
        #[cfg(target_os = "android")]
        {
            self.notice.as_ref().map(|notice| {
                text(notice.clone()).size(self.scaled(14.0)).into()
            })
        }

        #[cfg(not(target_os = "android"))]
        {
            None
        }
    }

    // Read live: a configuration change does not recreate the activity.
    fn theme(&self) -> iced::Theme {
        #[cfg(target_os = "android")]
        let theme = match iced::android::system_theme() {
            iced::android::SystemTheme::Dark => iced::Theme::Dark,
            iced::android::SystemTheme::Light => iced::Theme::Light,
        };

        #[cfg(not(target_os = "android"))]
        let theme = iced::Theme::Light;

        theme
    }

    fn handle_platform_event(&mut self, event: window::PlatformEvent) {
        self.activity_status = describe_platform_event(&event);

        #[cfg(target_os = "android")]
        self.handle_android_event(&event);
    }

    #[cfg(target_os = "android")]
    fn handle_android_event(&mut self, event: &window::PlatformEvent) {
        match event {
            window::PlatformEvent::OnActivityResult {
                request,
                result,
                data,
                flags,
                ..
            } => {
                self.handle_activity_result(
                    *request,
                    *result,
                    data.as_deref(),
                    *flags,
                );
            }
            window::PlatformEvent::ExternalDrop { uris, text, .. } => {
                self.share_status = format!(
                    "拖放: {} 个 URI, text={}",
                    uris.len(),
                    text.as_deref().unwrap_or("无")
                );
            }
            // Re-read the three-state query instead of trusting the boolean list.
            window::PlatformEvent::OnRequestPermissionsResult { .. } => {
                self.permission_status = format!(
                    "{}；{}",
                    describe_notification_permission(),
                    self.activity_status
                );
            }
            // A running application receives a hot share through a new intent.
            window::PlatformEvent::OnNewIntent { text, mime, .. } => {
                if let Some(content) = iced::android::take_shared_content() {
                    self.share_status = format!(
                        "新分享: {}",
                        describe_shared_content(&content)
                    );
                } else if text.is_some() || mime.is_some() {
                    // A consumed hot share still carries text and mime; a plain
                    // relaunch carries neither.
                    self.share_status = format!(
                        "热分享: text={} mime={}",
                        text.as_deref().unwrap_or("无"),
                        mime.as_deref().unwrap_or("无")
                    );
                }
            }
            window::PlatformEvent::NotificationAction { id, data } => {
                self.notify_status = match data {
                    Some(data) => {
                        format!("通知动作 id={id} 来源={}", preview_text(data))
                    }
                    None => format!("通知动作 id={id}"),
                };

                // The PiP menu shares this channel; branch on the reserved id.
                if *id == PIP_EXIT_ACTION_ID {
                    self.pip_status =
                        match iced::android::exit_picture_in_picture() {
                            Ok(()) => String::from("画中画: 已请求退出"),
                            Err(error) => format!("退出画中画失败: {error}"),
                        };
                }
            }
            window::PlatformEvent::Media(control) => {
                let mut status =
                    format!("媒体: {}", describe_media_control(*control));

                if matches!(
                    control,
                    window::MediaControl::Pause | window::MediaControl::Stop
                ) {
                    status.push_str(&format!("；{}", playback_description()));
                }

                self.media_status = status;
            }
            window::PlatformEvent::OnMultiWindowModeChanged(_) => {}
            window::PlatformEvent::OnTrimMemory(_) => {}
            window::PlatformEvent::OnPictureInPictureModeChanged(
                in_picture,
            ) => {
                self.pip_active = *in_picture;
                self.pip_status = format!(
                    "画中画: {}",
                    if *in_picture {
                        "已进入"
                    } else {
                        "已退出"
                    }
                );

                // The system owns touches inside the pinned window; publish its menu
                // action on entry and clear it on exit.
                let actions: &[(i32, &str)] = if *in_picture {
                    &[(PIP_EXIT_ACTION_ID, "退出小窗")]
                } else {
                    &[]
                };

                if let Err(error) =
                    iced::android::set_picture_in_picture_actions(actions)
                {
                    log::warn!(
                        "Cannot publish the picture-in-picture actions: {error}"
                    );
                }
            }
            // No payload; re-read the platform values so `theme` sees the change.
            window::PlatformEvent::OnConfigurationChanged => {
                self.config_status = describe_configuration();
                self.font_scale = iced::android::font_scale();
            }
            // A frozen process read these before the pause; re-read them on resume.
            window::PlatformEvent::OnResume => {
                self.config_status = describe_configuration();
                self.font_scale = iced::android::font_scale();
                self.permission_status = format!(
                    "{}；{}",
                    describe_notification_permission(),
                    self.activity_status
                );

                if iced::android::is_audio_running() {
                    self.media_status =
                        format!("媒体: {}", playback_description());
                }

                self.platform_status = String::from("已恢复，状态已重同步");
            }
            window::PlatformEvent::OnBackPressed
            | window::PlatformEvent::Failure(_) => {}
        }
    }

    #[cfg(target_os = "android")]
    fn handle_activity_result(
        &mut self,
        request: i32,
        result: i32,
        uri: Option<&str>,
        flags: i32,
    ) {
        match request {
            iced::android::REQUEST_OPEN_DOCUMENT => {
                self.handle_open_document(request, result, uri, flags);
            }
            iced::android::REQUEST_SAVE_DOCUMENT => {
                self.handle_save_document(result, uri);
            }
            iced::android::REQUEST_PICK_IMAGE => {
                self.handle_pick_image(result, uri);
            }
            iced::android::REQUEST_CAPTURE_PHOTO => {
                self.handle_capture_result(result);
            }
            _ => {}
        }
    }

    #[cfg(target_os = "android")]
    fn handle_open_document(
        &mut self,
        request: i32,
        result: i32,
        uri: Option<&str>,
        flags: i32,
    ) {
        if result == RESULT_CANCELED {
            self.file_status = String::from("选择文件: 已取消");

            return;
        }

        if result != RESULT_OK {
            self.file_status = format!("选择文件: 结果码 {result}");

            return;
        }

        let Some(uri) = uri else {
            self.file_status = String::from("选择文件: 平台没有返回 URI");

            return;
        };

        let mut status = format!("选择文件: {}", describe_document(uri));

        // The read grant is transient; copy while the result is handled.
        match iced::android::cache_dir() {
            Some(cache) => {
                let target = cache.join(format!(
                    "{PICKED_FILE_PREFIX}{request}{PICKED_FILE_SUFFIX}"
                ));

                match iced::android::read_uri_to_file(uri, &target) {
                    Ok(written) => status.push_str(&format!(
                        "，已复制 {written} 字节到 {}",
                        target.display()
                    )),
                    Err(error) => {
                        status.push_str(&format!("，复制失败: {error}"));
                    }
                }
            }
            None => status.push_str("，缓存目录不可用，跳过复制"),
        }

        // The copy proves only the current grant; a durable handle needs a
        // persistable read grant in the result.
        if flags & FLAG_GRANT_PERSISTABLE_URI_PERMISSION != 0
            && flags & FLAG_GRANT_READ_URI_PERMISSION != 0
        {
            match iced::android::persist_uri_permission(uri, true, false) {
                Ok(()) => status.push_str("，已持久化读授权"),
                Err(error) => {
                    status.push_str(&format!("，持久化授权失败: {error}"));
                }
            }
        }

        self.file_status = status;
    }

    #[cfg(target_os = "android")]
    fn handle_save_document(&mut self, result: i32, uri: Option<&str>) {
        if result == RESULT_CANCELED {
            self.file_status = String::from("保存文件: 已取消");

            return;
        }

        if result != RESULT_OK {
            self.file_status = format!("保存文件: 结果码 {result}");

            return;
        }

        let Some(uri) = uri else {
            self.file_status = String::from("保存文件: 平台没有返回 URI");

            return;
        };

        self.file_status =
            match iced::android::write_bytes_to_uri(uri, SAVE_TEXT) {
                Ok(()) => {
                    format!("保存文件: 已写入 {} 字节", SAVE_TEXT.len())
                }
                Err(error) => format!("保存文件失败: {error}"),
            };
    }

    #[cfg(target_os = "android")]
    fn handle_pick_image(&mut self, result: i32, uri: Option<&str>) {
        if result == RESULT_CANCELED {
            self.file_status = String::from("选图片: 已取消");

            return;
        }

        if result != RESULT_OK {
            self.file_status = format!("选图片: 结果码 {result}");

            return;
        }

        let Some(uri) = uri else {
            self.file_status = String::from("选图片: 平台没有返回 URI");

            return;
        };

        self.file_status = format!("选图片: {}", describe_document(uri));
    }

    #[cfg(target_os = "android")]
    fn handle_capture_result(&mut self, result: i32) {
        if result == RESULT_CANCELED {
            self.file_status = String::from("拍照: 已取消");

            return;
        }

        if result != RESULT_OK {
            self.file_status = format!("拍照: 结果码 {result}");

            return;
        }

        let Some(path) = self.capture_path.take() else {
            self.file_status = String::from("拍照: 没有待确认的目标路径");

            return;
        };

        self.file_status = match std::fs::metadata(&path) {
            Ok(metadata) if metadata.len() > 0 => {
                format!("拍照: {} ({} 字节)", path.display(), metadata.len())
            }
            Ok(_) => {
                format!("拍照: {} 为空，相机没有写入任何内容", path.display())
            }
            Err(error) => {
                format!("拍照: 读取 {} 失败: {error}", path.display())
            }
        };
    }

    #[cfg(target_os = "android")]
    fn start_capture(&mut self) {
        let Some(cache) = iced::android::cache_dir() else {
            self.file_status = String::from("拍照: 缓存目录不可用");

            return;
        };

        let shared = cache.join(SHARED_DIRECTORY);

        // `take_picture` accepts only a direct child of the provider root; create it first.
        if let Err(error) = std::fs::create_dir_all(&shared) {
            self.file_status =
                format!("拍照: 无法创建 {}: {error}", shared.display());

            return;
        }

        self.photo_sequence = self.photo_sequence.wrapping_add(1);

        let path = shared.join(format!(
            "{CAPTURE_FILE_PREFIX}{}{CAPTURE_FILE_SUFFIX}",
            self.photo_sequence
        ));

        self.file_status = match iced::android::take_picture(
            &path,
            iced::android::REQUEST_CAPTURE_PHOTO,
        ) {
            Ok(()) => {
                self.capture_path = Some(path.clone());

                format!("拍照: 已启动相机，目标 {}", path.display())
            }
            Err(error) => format!("拍照启动失败: {error}"),
        };
    }

    #[cfg(target_os = "android")]
    fn handle_system_request(&mut self, request: SystemRequest) {
        use iced::android;

        self.system_status = match request {
            SystemRequest::Toast => match android::show_toast("来自 iced 示例")
            {
                Ok(()) => String::from("吐司: 已显示"),
                Err(error) => format!("吐司失败: {error}"),
            },
            SystemRequest::WifiSettings => {
                match android::open_settings(android::SettingsPage::Wifi) {
                    Ok(()) => String::from("设置: 已打开 WiFi"),
                    Err(error) => format!("打开 WiFi 设置失败: {error}"),
                }
            }
            SystemRequest::AppSettings => {
                match android::open_settings(android::SettingsPage::AppDetails)
                {
                    Ok(()) => String::from("设置: 已打开本应用详情"),
                    Err(error) => format!("打开本应用设置失败: {error}"),
                }
            }
            SystemRequest::Battery => match android::battery_status() {
                Some(status) => format!(
                    "电池: 电量 {:.0}%, {}, {}",
                    status.level * 100.0,
                    if status.charging {
                        "充电中"
                    } else {
                        "未充电"
                    },
                    match status.temperature_c {
                        Some(temperature) => format!("{temperature:.1}°C"),
                        None => String::from("温度未知"),
                    }
                ),
                None => String::from("电池: 平台未报告"),
            },
            SystemRequest::Network => match android::network_status() {
                Some(status) => format!(
                    "网络: {}, {}, {}",
                    network_kind_label(status.kind),
                    if status.metered {
                        "计量"
                    } else {
                        "不计计量"
                    },
                    if status.connected {
                        "已连接"
                    } else {
                        "未连接"
                    }
                ),
                None => String::from("网络: 平台未报告"),
            },
            SystemRequest::Device => {
                let info = android::device_info();

                // Only the ABI and API level are shown; the model and vendor stay out.
                format!("设备: {} / API {}", info.abi, info.sdk)
            }
            SystemRequest::Haptic => {
                match android::haptic_feedback(android::HapticKind::Medium) {
                    Ok(()) => String::from("触感: 已触发"),
                    Err(error) => format!("触感失败: {error}"),
                }
            }
            SystemRequest::HapticSelection => {
                match android::haptic_feedback(android::HapticKind::Selection) {
                    Ok(()) => String::from("选择触感: 已触发"),
                    Err(error) => format!("选择触感失败: {error}"),
                }
            }
            SystemRequest::Brightness => {
                match android::set_screen_brightness(Some(BRIGHTNESS_DEMO)) {
                    Ok(()) => {
                        format!("亮度: 已设为 {:.0}%", BRIGHTNESS_DEMO * 100.0)
                    }
                    Err(error) => format!("设置亮度失败: {error}"),
                }
            }
            SystemRequest::RestoreBrightness => {
                match android::set_screen_brightness(None) {
                    Ok(()) => String::from("亮度: 已恢复系统"),
                    Err(error) => format!("恢复亮度失败: {error}"),
                }
            }
            // Toggled: permanent protection hides the window from captures.
            SystemRequest::SecureWindow => {
                let enabled = !self.secure_window;

                match android::set_secure_window(enabled) {
                    Ok(()) => {
                        self.secure_window = enabled;

                        if enabled {
                            String::from("窗口: 已开启防截屏")
                        } else {
                            String::from("窗口: 已关闭防截屏")
                        }
                    }
                    Err(error) => format!("防截屏切换失败: {error}"),
                }
            }
            SystemRequest::NavigationDarkIcons => {
                match android::set_navigation_bar_dark_icons(true) {
                    Ok(()) => String::from("导航栏: 已请求深色图标"),
                    Err(error) => format!("设置导航栏图标失败: {error}"),
                }
            }
            SystemRequest::NavigationContrast => {
                match android::set_navigation_bar_contrast(true) {
                    Ok(()) => String::from("导航栏: 已开启对比"),
                    Err(error) => format!("设置导航栏对比失败: {error}"),
                }
            }
            SystemRequest::RefreshRate => {
                match android::set_preferred_refresh_rate(REFRESH_RATE_HZ) {
                    Ok(()) => {
                        format!("刷新率: 已请求 {REFRESH_RATE_HZ:.0}Hz")
                    }
                    Err(error) => format!("设置刷新率失败: {error}"),
                }
            }
            SystemRequest::ReadHtml => match android::read_clipboard_html() {
                Some(html) => {
                    format!("剪贴板 HTML: {}", preview_text(&html))
                }
                // Fall back to plain text: the other app may have written no HTML.
                None => match android::read_clipboard_text() {
                    Some(text) => format!(
                        "剪贴板: 无 HTML，回落纯文本 {}",
                        preview_text(&text)
                    ),
                    None => String::from("剪贴板: 没有内容"),
                },
            },
            SystemRequest::WriteHtml => {
                match android::write_clipboard_html("<b>iced</b>", "iced") {
                    Ok(()) => String::from("剪贴板: 已写入 HTML"),
                    Err(error) => format!("写剪贴板失败: {error}"),
                }
            }
        };
    }
}

fn clipboard_status(read: &ClipboardRead) -> String {
    match read {
        ClipboardRead::NotRead => String::from("剪贴板: 尚未读取"),
        ClipboardRead::Empty => String::from("剪贴板内容为空字符串"),
        ClipboardRead::Unavailable => {
            String::from("剪贴板中没有文本或无法读取")
        }
        ClipboardRead::Text(text) => {
            format!("剪贴板内容: {}", preview_text(text))
        }
    }
}

fn preview_text(text: &str) -> String {
    let mut preview: String = text.chars().take(TEXT_PREVIEW_CHARS).collect();

    if text.chars().nth(TEXT_PREVIEW_CHARS).is_some() {
        preview.push('…');
    }

    preview
}

/// Lays out buttons so labels stay readable at any window width.
fn button_grid<'a>(items: Vec<(&'a str, Message)>) -> Element<'a, Message> {
    iced::widget::responsive(move |size| {
        // A button needs about 96dp before its label wraps; pick 1-4 per row.
        let per_row = ((size.width / 96.0) as usize).clamp(1, 4);

        // `Fill` centres the rows; without it the column hugs the left edge.
        let mut column = column![].spacing(12).align_x(Center).width(Fill);

        for chunk in items.chunks(per_row) {
            let mut line = row![].spacing(12).align_y(Center);

            for (label, message) in chunk {
                line = line.push(button(*label).on_press(message.clone()));
            }

            column = column.push(line);
        }

        column.into()
    })
    .into()
}

/// Renders a platform event for the demo's status line.
fn describe_platform_event(event: &window::PlatformEvent) -> String {
    use window::PlatformEvent;

    match event {
        PlatformEvent::ExternalDrop { uris, text, x, y } => {
            format!(
                "拖放: {} 个 URI, text={}, 位置=({x:.1}, {y:.1})",
                uris.len(),
                text.as_deref().unwrap_or("无")
            )
        }
        PlatformEvent::OnActivityResult {
            request,
            result,
            data,
            text,
            flags,
            uris,
        } => {
            let outcome = if *result == RESULT_CANCELED {
                String::from("已取消")
            } else if *result == RESULT_OK {
                String::from("完成")
            } else {
                format!("结果码 {result}")
            };

            let mut status = format!("活动结果: request={request}, {outcome}");

            if let Some(uri) = data {
                status.push_str(&format!(", URI={}", preview_text(uri)));
            }

            if let Some(text) = text {
                status.push_str(&format!(", 文本={}", preview_text(text)));
            }

            if *flags != 0 {
                status.push_str(&format!(", flags={flags:#x}"));
            }

            if !uris.is_empty() {
                status.push_str(&format!(", 共 {} 个文件", uris.len()));
            }

            status
        }
        PlatformEvent::OnRequestPermissionsResult {
            request,
            permissions,
            granted,
        } => {
            let mut outcomes = Vec::with_capacity(permissions.len());

            for (index, permission) in permissions.iter().enumerate() {
                let outcome = match granted.get(index) {
                    Some(true) => "已授予",
                    Some(false) => "已拒绝",
                    None => "结果缺失",
                };

                outcomes.push(format!(
                    "{}: {outcome}",
                    short_permission(permission)
                ));
            }

            format!("权限结果: request={request}, {}", outcomes.join("; "))
        }
        PlatformEvent::OnNewIntent { data, text, mime } => {
            let mut status = String::from("新意图");

            if let Some(uri) = data {
                status.push_str(&format!(", URI={}", preview_text(uri)));
            }

            if let Some(text) = text {
                status.push_str(&format!(", 文本={}", preview_text(text)));
            }

            if let Some(mime) = mime {
                status.push_str(&format!(", 类型={mime}"));
            }

            status
        }
        PlatformEvent::NotificationAction { id, data } => match data {
            Some(data) => {
                format!("通知动作: id={id}, 来源={}", preview_text(data))
            }
            None => format!("通知动作: id={id}"),
        },
        PlatformEvent::Media(control) => {
            format!("媒体: {}", describe_media_control(*control))
        }
        PlatformEvent::OnPictureInPictureModeChanged(in_picture) => {
            format!("画中画: {}", if *in_picture { "进入" } else { "退出" })
        }
        PlatformEvent::OnMultiWindowModeChanged(active) => {
            format!("多窗口: {}", if *active { "进入" } else { "退出" })
        }
        PlatformEvent::OnTrimMemory(level) => {
            format!("内存回收: level={level}")
        }
        PlatformEvent::OnBackPressed => String::from("系统返回"),
        PlatformEvent::OnResume => String::from("已恢复"),
        PlatformEvent::OnConfigurationChanged => String::from("配置变化"),
        PlatformEvent::Failure(message) => {
            format!("活动失败: {message}")
        }
    }
}

fn describe_media_control(control: window::MediaControl) -> String {
    match control {
        window::MediaControl::Play => String::from("播放"),
        window::MediaControl::Pause => String::from("暂停"),
        window::MediaControl::Stop => String::from("停止"),
        window::MediaControl::Next => String::from("下一首"),
        window::MediaControl::Previous => String::from("上一首"),
        window::MediaControl::Seek(position) => {
            format!("跳转 {position}ms")
        }
    }
}

fn short_permission(permission: &str) -> &str {
    permission.rsplit('.').next().unwrap_or(permission)
}

#[cfg(target_os = "android")]
fn notification_permission_state() -> iced::android::PermissionState {
    static SDK: std::sync::OnceLock<i32> = std::sync::OnceLock::new();

    // POST_NOTIFICATIONS is a runtime permission only from Android 13.
    let sdk = *SDK.get_or_init(|| iced::android::device_info().sdk);
    if (26..33).contains(&sdk) {
        return iced::android::PermissionState::Granted;
    }

    iced::android::permission_state(NOTIFICATION_PERMISSION)
}

#[cfg(target_os = "android")]
fn describe_notification_permission() -> String {
    match notification_permission_state() {
        iced::android::PermissionState::Granted => {
            String::from("通知权限: 已授予")
        }
        iced::android::PermissionState::Denied => {
            // Covers refused-once and never-asked; the platform reports both alike.
            String::from("通知权限: 未授予（可请求）")
        }
        iced::android::PermissionState::PermanentlyDenied => {
            String::from("通知权限: 永久拒绝，需去设置")
        }
    }
}

#[cfg(target_os = "android")]
fn describe_configuration() -> String {
    let theme = match iced::android::system_theme() {
        iced::android::SystemTheme::Light => "浅色",
        iced::android::SystemTheme::Dark => "深色",
    };
    let metrics = match iced::android::window_metrics() {
        Some(metrics) => format!(
            "{:.0}x{:.0}dp @{:.2}",
            metrics.width_dp, metrics.height_dp, metrics.density
        ),
        None => String::from("窗口不可用"),
    };

    format!(
        "主题={theme}, 字号={:.2}, 语言={}, 方向={}, {metrics}, 配置代={}",
        iced::android::font_scale(),
        iced::android::locale(),
        describe_layout_direction(),
        iced::android::configuration_generation()
    )
}

#[cfg(target_os = "android")]
fn describe_layout_direction() -> &'static str {
    match iced::android::layout_direction() {
        iced::android::LayoutDirection::Ltr => "LTR",
        iced::android::LayoutDirection::Rtl => "RTL",
    }
}

fn gamepad_name(named: key::Named) -> Option<String> {
    let label = match named {
        key::Named::GamepadA => "A",
        key::Named::GamepadB => "B",
        key::Named::GamepadX => "X",
        key::Named::GamepadY => "Y",
        key::Named::GamepadLeftBumper => "左肩键",
        key::Named::GamepadRightBumper => "右肩键",
        key::Named::GamepadLeftTrigger => "左扳机",
        key::Named::GamepadRightTrigger => "右扳机",
        key::Named::GamepadLeftThumbstick => "左摇杆按下",
        key::Named::GamepadRightThumbstick => "右摇杆按下",
        key::Named::GamepadStart => "Start",
        key::Named::GamepadSelect => "Select",
        key::Named::GamepadMode => "Mode",
        _ => return None,
    };

    Some(String::from(label))
}

#[cfg(target_os = "android")]
fn describe_shared_content(content: &iced::android::SharedContent) -> String {
    let text = content
        .text
        .as_deref()
        .map(preview_text)
        .unwrap_or_else(|| String::from("无"));
    let uri = content
        .uri
        .as_deref()
        .map(preview_text)
        .unwrap_or_else(|| String::from("无"));
    let mime = content.mime.as_deref().unwrap_or("未知");

    // A multi-file share reports every URI; show the count, not only the first.
    let files = if content.uris.len() > 1 {
        format!(", files={}", content.uris.len())
    } else {
        String::new()
    };

    format!("text={text}, uri={uri}, mime={mime}{files}")
}

#[cfg(target_os = "android")]
fn describe_document(uri: &str) -> String {
    let name = iced::android::display_name(uri)
        .unwrap_or_else(|| String::from("未知文件名"));
    let size = iced::android::uri_size(uri).map_or_else(
        || String::from("大小未知"),
        |size| format!("{size} 字节"),
    );

    format!("{name} ({size})")
}

#[cfg(target_os = "android")]
fn playback_description() -> String {
    match iced::android::playback_state() {
        Some((true, position)) => format!("播放中，位置 {position} ms"),
        Some((false, position)) => format!("已暂停，位置 {position} ms"),
        None => String::from("媒体会话不可用"),
    }
}

#[cfg(target_os = "android")]
fn network_kind_label(kind: iced::android::NetworkKind) -> &'static str {
    match kind {
        iced::android::NetworkKind::None => "无网络",
        iced::android::NetworkKind::Wifi => "WiFi",
        iced::android::NetworkKind::Cellular => "移动网络",
        iced::android::NetworkKind::Ethernet => "以太网",
        iced::android::NetworkKind::Other => "其他",
    }
}

/// Prepares the tone; a platform failure becomes a status line, not an abort.
#[cfg(target_os = "android")]
fn initialize_audio() -> (Option<PathBuf>, String) {
    match tone::ensure() {
        Ok(path) => {
            // The service can outlive the activity; a relaunch reports the running state.
            let status = if iced::android::is_audio_running() {
                String::from("后台播放中")
            } else {
                format!("音频文件: {}", path.display())
            };

            (Some(path), status)
        }
        Err(error) => (None, format!("音频文件不可用: {error}")),
    }
}

/// Generates the demo clip; `MediaPlayer` decodes plain PCM WAV without a media dependency.
#[cfg(target_os = "android")]
mod tone {
    use std::fs::File;
    use std::io::{self, BufWriter, Write};
    use std::path::{Path, PathBuf};

    const FILE_NAME: &str = "iced-tone.wav";
    /// Clip length; long enough to leave the app and return while it plays.
    const SECONDS: u32 = 8;
    const FREQUENCY_HZ: f32 = 440.0;
    /// Sample rate of the clip; the platform decoder handles 44.1 kHz PCM.
    const SAMPLE_RATE: u32 = 44_100;
    const CHANNELS: u16 = 1;
    /// 16-bit PCM is what `MediaPlayer` accepts without conversion.
    const BITS_PER_SAMPLE: u16 = 16;
    const AMPLITUDE: f32 = 0.25;
    const HEADER_BYTES: u32 = 44;
    /// The RIFF size field counts everything after the first eight bytes.
    const RIFF_SIZE_OFFSET: u32 = 8;
    /// PCM format code in the `fmt ` chunk (1 = uncompressed samples).
    const PCM_FORMAT: u16 = 1;
    /// The WAV format fixes the `fmt ` chunk payload at 16 bytes.
    const FORMAT_CHUNK_BYTES: u32 = 16;

    /// Returns the clip path, writing the file when it is missing.
    pub(super) fn ensure() -> Result<PathBuf, String> {
        let directory = iced::android::files_dir().ok_or_else(|| {
            String::from("the app files directory is unavailable")
        })?;
        let path = directory.join(FILE_NAME);

        if !path.exists() {
            write(&path).map_err(|error| {
                format!("cannot write {}: {error}", path.display())
            })?;
        }

        Ok(path)
    }

    fn write(path: &Path) -> io::Result<()> {
        let sample_count = SAMPLE_RATE * SECONDS;
        let frame_bytes = u32::from(CHANNELS) * u32::from(BITS_PER_SAMPLE / 8);
        let data_bytes = sample_count * frame_bytes;
        let mut file = BufWriter::new(File::create(path)?);

        // RIFF header: chunk id and size, format, then the PCM `fmt ` chunk.
        file.write_all(b"RIFF")?;
        file.write_all(
            &(HEADER_BYTES + data_bytes - RIFF_SIZE_OFFSET).to_le_bytes(),
        )?;
        file.write_all(b"WAVE")?;
        file.write_all(b"fmt ")?;
        file.write_all(&FORMAT_CHUNK_BYTES.to_le_bytes())?;
        file.write_all(&PCM_FORMAT.to_le_bytes())?;
        file.write_all(&CHANNELS.to_le_bytes())?;
        file.write_all(&SAMPLE_RATE.to_le_bytes())?;
        file.write_all(&(SAMPLE_RATE * frame_bytes).to_le_bytes())?;
        file.write_all(&(frame_bytes as u16).to_le_bytes())?;
        file.write_all(&BITS_PER_SAMPLE.to_le_bytes())?;
        file.write_all(b"data")?;
        file.write_all(&data_bytes.to_le_bytes())?;

        for index in 0..sample_count {
            let phase = std::f32::consts::TAU * FREQUENCY_HZ * index as f32
                / SAMPLE_RATE as f32;
            let sample = (phase.sin() * AMPLITUDE * f32::from(i16::MAX)) as i16;

            file.write_all(&sample.to_le_bytes())?;
        }

        file.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counter_with_input(input: &str) -> Counter {
        let mut counter = Counter::default();
        let _ = counter.update(Message::Input(String::from(input)));

        counter
    }

    #[test]
    fn preview_text_keeps_text_shorter_than_limit() {
        assert_eq!(preview_text("iced 剪贴板"), "iced 剪贴板");
    }

    #[test]
    fn preview_text_keeps_text_of_exact_limit() {
        let text = "a".repeat(TEXT_PREVIEW_CHARS);

        assert_eq!(preview_text(&text), text);
    }

    #[test]
    fn preview_text_marks_text_past_limit() {
        let text = "a".repeat(TEXT_PREVIEW_CHARS + 1);

        assert_eq!(
            preview_text(&text),
            format!("{}…", "a".repeat(TEXT_PREVIEW_CHARS))
        );
    }

    #[test]
    fn preview_text_cuts_cjk_on_char_boundaries() {
        let text = "春".repeat(TEXT_PREVIEW_CHARS + 1);

        assert_eq!(
            preview_text(&text),
            format!("{}…", "春".repeat(TEXT_PREVIEW_CHARS))
        );
    }

    #[test]
    fn preview_text_cuts_emoji_on_char_boundaries() {
        let text = "😀".repeat(TEXT_PREVIEW_CHARS + 1);

        assert_eq!(
            preview_text(&text),
            format!("{}…", "😀".repeat(TEXT_PREVIEW_CHARS))
        );
    }

    #[test]
    fn status_reports_not_read() {
        assert_eq!(
            clipboard_status(&ClipboardRead::NotRead),
            "剪贴板: 尚未读取"
        );
    }

    #[test]
    fn status_reports_empty_string() {
        assert_eq!(
            clipboard_status(&ClipboardRead::Empty),
            "剪贴板内容为空字符串"
        );
    }

    #[test]
    fn status_reports_unavailable_clipboard() {
        assert_eq!(
            clipboard_status(&ClipboardRead::Unavailable),
            "剪贴板中没有文本或无法读取"
        );
    }

    #[test]
    fn status_reports_text() {
        assert_eq!(
            clipboard_status(&ClipboardRead::Text(String::from("abc"))),
            "剪贴板内容: abc"
        );
    }

    #[test]
    fn pasted_text_replaces_input_and_records_text() {
        let mut counter = counter_with_input("旧内容");

        let _ = counter.update(Message::Pasted(Some(String::from("abc"))));

        assert_eq!(counter.input, "abc");
        assert_eq!(
            counter.last_clipboard_read,
            ClipboardRead::Text(String::from("abc"))
        );
    }

    #[test]
    fn pasted_empty_clears_input_and_records_empty() {
        let mut counter = counter_with_input("旧内容");

        let _ = counter.update(Message::Pasted(Some(String::new())));

        assert!(counter.input.is_empty());
        assert_eq!(counter.last_clipboard_read, ClipboardRead::Empty);
    }

    #[test]
    fn pasted_none_keeps_input_and_records_unavailable() {
        let mut counter = counter_with_input("旧内容");

        let _ = counter.update(Message::Pasted(None));

        assert_eq!(counter.input, "旧内容");
        assert_eq!(counter.last_clipboard_read, ClipboardRead::Unavailable);
    }

    #[test]
    fn persisted_state_round_trips_the_counter_fields() {
        let blob = encode_state(42, "文本");

        assert_eq!(decode_state(&blob), Some((42, String::from("文本"))));
    }

    #[test]
    fn persisted_state_rejects_truncated_blobs() {
        let blob = encode_state(1, "abc");

        for length in 0..blob.len() {
            assert_eq!(decode_state(&blob[..length]), None);
        }
    }

    #[test]
    fn persisted_state_rejects_a_foreign_header() {
        let mut blob = encode_state(1, "abc");
        blob[0] = b'X';

        assert_eq!(decode_state(&blob), None);
    }

    #[test]
    fn persisted_state_rejects_a_newer_version() {
        let mut blob = encode_state(1, "abc");
        blob[STATE_MAGIC.len()] = STATE_VERSION.wrapping_add(1);

        assert_eq!(decode_state(&blob), None);
    }

    #[test]
    fn persisted_state_rejects_the_old_password_format() {
        // Version 1 wrote the password after the input; the bump must reject it.
        let mut blob = Vec::new();
        blob.extend_from_slice(STATE_MAGIC);
        blob.push(1);
        blob.extend_from_slice(&1i64.to_le_bytes());

        for field in ["abc", "secret"] {
            let length = u32::try_from(field.len()).unwrap();

            blob.extend_from_slice(&length.to_le_bytes());
            blob.extend_from_slice(field.as_bytes());
        }

        assert_eq!(decode_state(&blob), None);
    }

    #[test]
    fn platform_event_names_notification_action() {
        assert_eq!(
            describe_platform_event(
                &window::PlatformEvent::NotificationAction {
                    id: 7,
                    data: None
                }
            ),
            "通知动作: id=7"
        );
    }

    #[test]
    fn platform_event_names_the_notification_that_owns_the_action() {
        // Two notifications can share an action id; the owner must reach the text.
        assert_eq!(
            describe_platform_event(
                &window::PlatformEvent::NotificationAction {
                    id: 7,
                    data: Some(String::from("iceddemo://from-notification"))
                }
            ),
            "通知动作: id=7, 来源=iceddemo://from-notification"
        );
    }

    #[test]
    fn platform_event_names_media_transports() {
        assert_eq!(
            describe_platform_event(&window::PlatformEvent::Media(
                window::MediaControl::Pause
            )),
            "媒体: 暂停"
        );
        assert_eq!(
            describe_platform_event(&window::PlatformEvent::Media(
                window::MediaControl::Seek(1_500)
            )),
            "媒体: 跳转 1500ms"
        );
    }

    #[test]
    fn canceled_activity_result_reads_as_canceled() {
        let event = window::PlatformEvent::OnActivityResult {
            request: 1001,
            result: RESULT_CANCELED,
            data: None,
            text: None,
            flags: 0,
            uris: Vec::new(),
        };

        assert_eq!(
            describe_platform_event(&event),
            "活动结果: request=1001, 已取消"
        );
    }

    #[test]
    fn duplicate_back_press_does_not_refresh_the_window() {
        let mut counter = Counter::default();

        let _ = counter.update(Message::Back);
        let first = counter.last_back;

        let _ = counter.update(Message::Back);

        assert_eq!(counter.last_back, first);
    }
}
