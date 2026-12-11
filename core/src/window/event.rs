use crate::time::Instant;
use crate::{Point, Size};

use super::Insets;

use std::path::PathBuf;

/// A window-related event.
#[derive(PartialEq, Clone, Debug)]
pub enum Event {
    /// A window was opened.
    Opened {
        /// The position of the opened window. This is relative to the top-left corner of the desktop
        /// the window is on, including virtual desktops. Refers to window's "outer" position,
        /// or the window area, in logical pixels.
        ///
        /// **Note**: Not available in Wayland.
        position: Option<Point>,
        /// The size of the created window. This is its "inner" size, or the size of the
        /// client area, in logical pixels.
        size: Size,
    },

    /// A window was closed.
    Closed,

    /// A window was moved.
    Moved(Point),

    /// A window was resized.
    Resized(Size),

    /// A window changed its scale factor.
    Rescaled(f32),

    /// The space reserved by platform UI overlaid on the window changed.
    ///
    /// Insets cover status bars, navigation bars, display cutouts and the
    /// software keyboard. Every edge is zero where the platform reports none.
    InsetsChanged(Insets),

    /// The platform runtime reported an event outside the window system.
    ///
    /// See [`PlatformEvent`]. Platforms without a platform-event source never
    /// emit this variant.
    Platform(PlatformEvent),

    /// A window redraw was requested.
    ///
    /// The [`Instant`] contains the current time.
    RedrawRequested(Instant),

    /// The user has requested for the window to close.
    CloseRequested,

    /// A window was focused.
    Focused,

    /// A window was unfocused.
    Unfocused,

    /// A file is being hovered over the window.
    ///
    /// When the user hovers multiple files at once, this event will be emitted
    /// for each file separately.
    ///
    /// ## Platform-specific
    ///
    /// - **Wayland:** Not implemented.
    FileHovered(PathBuf),

    /// A file has been dropped into the window.
    ///
    /// When the user drops multiple files at once, this event will be emitted
    /// for each file separately.
    ///
    /// ## Platform-specific
    ///
    /// - **Wayland:** Not implemented.
    FileDropped(PathBuf),

    /// A file was hovered, but has exited the window.
    ///
    /// There will be a single `FilesHoveredLeft` event triggered even if
    /// multiple files were hovered.
    ///
    /// ## Platform-specific
    ///
    /// - **Wayland:** Not implemented.
    FilesHoveredLeft,
}

/// An event produced by the platform runtime instead of the window system.
///
/// A runtime (an Android activity, for example) produces these on its own
/// schedule: when a started activity returns, a permission dialog is answered,
/// a new intent reaches the activity, picture-in-picture or the configuration
/// changes, or the system dispatches a back gesture. The runtime polls the
/// platform and forwards each event as [`Event::Platform`].
///
/// Cancellation is a normal outcome, not a failure: dismissing a document or
/// image picker delivers one [`PlatformEvent::OnActivityResult`] with the
/// platform's canceled code, and refusing a permission delivers a
/// [`PlatformEvent::OnRequestPermissionsResult`] with `false` entries. A caller that
/// treats any other result as an error misreports the cancel path.
#[derive(PartialEq, Clone, Debug)]
pub enum PlatformEvent {
    /// A started activity returned a result.
    OnActivityResult {
        /// Code the application passed when it started the activity.
        request: i32,
        /// Result code reported by the platform: the platform's "ok" value for
        /// success and its "canceled" value when the user dismissed the screen.
        result: i32,
        /// URI the activity returned, if any.
        data: Option<String>,
        /// Text extra the activity returned, if any.
        text: Option<String>,
        /// Intent flags carried by the result, `0` when it had none.
        ///
        /// The flags report which URI grant came with `data`; persist only the
        /// modes received, never one the platform did not grant.
        flags: i32,
        /// Every URI of a multi-select result; empty when the picker returned
        /// a single document.
        uris: Vec<String>,
    },

    /// A permission request was answered.
    OnRequestPermissionsResult {
        /// Code the application passed with the request.
        request: i32,
        /// Permissions that were requested, in the platform's order.
        permissions: Vec<String>,
        /// Whether each requested permission is granted, in the same order and
        /// of the same length as `permissions`.
        granted: Vec<bool>,
    },

    /// A drag-and-drop payload was dropped on the window.
    ///
    /// Android reports an external drag payload as content URIs and plain text;
    /// `x` and `y` are physical pixels inside the window. A drop carrying
    /// several files lists all of them.
    ExternalDrop {
        /// Content URIs carried by the drop; may be empty when only text was
        /// dragged.
        uris: Vec<String>,
        /// Plain text carried by the drop, if any.
        text: Option<String>,
        /// Horizontal position of the drop in physical pixels.
        x: f32,
        /// Vertical position of the drop in physical pixels.
        y: f32,
    },

    /// A new intent reached the running activity.
    OnNewIntent {
        /// URI carried by the intent, if any.
        data: Option<String>,
        /// Text carried by the intent, if any.
        text: Option<String>,
        /// Mime type the intent announced, if any.
        ///
        /// A shared image arrives as a stream URI whose type only appears here;
        /// without it the application must guess from the file name.
        mime: Option<String>,
    },

    /// The user tapped an action button of a notification the application
    /// posted.
    ///
    /// The identifier is the one the application gave the action when it posted
    /// the notification; the notification stays in the shade until the
    /// application cancels it.
    NotificationAction {
        /// Id the action was posted with.
        id: i32,
        /// Deep link of the notification that owns the action, if it had one.
        ///
        /// An action id is unique only within one notification; with several
        /// notifications posted, the owner tells identical buttons apart.
        data: Option<String>,
    },

    /// The active media session reports a transport request.
    ///
    /// The request comes from platform surfaces the application does not draw:
    /// the notification's media style, the lock screen, headset buttons and
    /// audio focus changes.
    Media(MediaControl),

    /// Picture-in-picture mode was entered (`true`) or left (`false`).
    OnPictureInPictureModeChanged(bool),

    /// The activity entered or left a multi-window mode.
    ///
    /// A resize alone cannot tell a split screen from a freeform window; this
    /// event is the only way an application learns which one it is in.
    OnMultiWindowModeChanged(bool),

    /// The process was asked to release memory.
    ///
    /// The value is the platform's trim level; only the application knows which
    /// caches are rebuildable, so dropping is its decision.
    OnTrimMemory(i32),

    /// The system dispatched a back gesture to the activity.
    ///
    /// The runtime only forwards the gesture; whether it leaves the screen or
    /// is ignored is the application's decision.
    OnBackPressed,

    /// The platform configuration changed.
    ///
    /// The event carries no payload because the new values are read from the
    /// platform when the application needs them, not from the event.
    OnConfigurationChanged,

    /// The activity resumed after being paused, stopped or frozen.
    ///
    /// A frozen process returns with stale state: theme, font scale, permission
    /// state and playback position may have changed while no application code
    /// ran. Re-read them through the getters already in use; the event carries
    /// no payload.
    OnResume,

    /// The platform bridge failed.
    ///
    /// The message names the failed operation and is forwarded verbatim; it
    /// belongs in logs and status lines, not in control flow.
    Failure(String),
}

/// A transport request reported by the platform media session.
///
/// The variants mirror the platform buttons one to one; an application forwards
/// them to its player without translating a state machine.
#[derive(PartialEq, Clone, Copy, Debug)]
pub enum MediaControl {
    /// Start or continue playback.
    Play,
    /// Pause playback at the current position.
    Pause,
    /// Stop playback and release the session.
    Stop,
    /// Move to the next item.
    Next,
    /// Move to the previous item.
    Previous,
    /// Jump to `position` in milliseconds.
    Seek(u64),
}
