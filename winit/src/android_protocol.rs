//! Wire protocol of the Android activity event queue.
//!
//! `IcedActivity.java` fills the queue; the JNI reader copies one record into
//! `ActivityEvent` and the runtime maps it to `PlatformEvent`. `type` constants
//! are shared with the Java side; `from_type` returns `None` for an unknown
//! value, which the caller logs and skips.

use crate::core::window::PlatformEvent;

// `IcedActivity.Event.type` values.
pub(crate) const EVENT_ACTIVITY_RESULT: i32 = 1;
pub(crate) const EVENT_PERMISSION_RESULT: i32 = 2;
pub(crate) const EVENT_NEW_INTENT: i32 = 3;
pub(crate) const EVENT_PICTURE_IN_PICTURE: i32 = 4;
pub(crate) const EVENT_CONFIGURATION_CHANGED: i32 = 5;
pub(crate) const EVENT_BACK: i32 = 6;
pub(crate) const EVENT_FAILURE: i32 = 7;
pub(crate) const EVENT_RESUMED: i32 = 8;

pub(crate) const EVENT_MULTI_WINDOW: i32 = 9;

pub(crate) const EVENT_TRIM_MEMORY: i32 = 10;
pub(crate) const EVENT_DRAG_DROP: i32 = 11;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ActivityEventKind {
    ActivityResult,
    PermissionResult,
    NewIntent,
    PictureInPicture,
    MultiWindow,
    TrimMemory,
    DragDrop,
    ConfigurationChanged,
    Back,
    Resumed,
    Failure,
}

impl ActivityEventKind {
    pub(crate) fn from_type(value: i32) -> Option<Self> {
        match value {
            EVENT_ACTIVITY_RESULT => Some(Self::ActivityResult),
            EVENT_PERMISSION_RESULT => Some(Self::PermissionResult),
            EVENT_NEW_INTENT => Some(Self::NewIntent),
            EVENT_PICTURE_IN_PICTURE => Some(Self::PictureInPicture),
            EVENT_MULTI_WINDOW => Some(Self::MultiWindow),
            EVENT_TRIM_MEMORY => Some(Self::TrimMemory),
            EVENT_DRAG_DROP => Some(Self::DragDrop),
            EVENT_CONFIGURATION_CHANGED => Some(Self::ConfigurationChanged),
            EVENT_BACK => Some(Self::Back),
            EVENT_RESUMED => Some(Self::Resumed),
            EVENT_FAILURE => Some(Self::Failure),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ActivityEvent {
    pub(crate) kind: ActivityEventKind,
    pub(crate) request: i32,
    pub(crate) result: i32,
    pub(crate) data: Option<String>,
    pub(crate) text: Option<String>,
    pub(crate) mime: Option<String>,
    pub(crate) flags: i32,
    pub(crate) permissions: Vec<String>,
    pub(crate) granted: Vec<bool>,
    /// Every URI of a multi-select result; empty for a single one.
    pub(crate) uris: Vec<String>,
    pub(crate) in_picture_in_picture: bool,
    /// Only meaningful for `MultiWindowMode`.
    pub(crate) in_multi_window: bool,
    /// Only meaningful for `TrimMemory`.
    pub(crate) level: i32,
    /// Drop x, in physical pixels.
    pub(crate) x: f32,
    /// Drop y, in physical pixels.
    pub(crate) y: f32,
}

impl From<ActivityEvent> for PlatformEvent {
    fn from(event: ActivityEvent) -> Self {
        match event.kind {
            ActivityEventKind::ActivityResult => Self::OnActivityResult {
                request: event.request,
                result: event.result,
                data: event.data,
                text: event.text,
                flags: event.flags,
                uris: event.uris,
            },
            ActivityEventKind::PermissionResult => {
                Self::OnRequestPermissionsResult {
                    request: event.request,
                    permissions: event.permissions,
                    granted: event.granted,
                }
            }
            ActivityEventKind::NewIntent => Self::OnNewIntent {
                data: event.data,
                text: event.text,
                mime: event.mime,
            },
            ActivityEventKind::PictureInPicture => {
                Self::OnPictureInPictureModeChanged(event.in_picture_in_picture)
            }
            ActivityEventKind::MultiWindow => {
                Self::OnMultiWindowModeChanged(event.in_multi_window)
            }
            ActivityEventKind::TrimMemory => Self::OnTrimMemory(event.level),
            ActivityEventKind::DragDrop => Self::ExternalDrop {
                uris: event.uris,
                text: event.text,
                x: event.x,
                y: event.y,
            },
            ActivityEventKind::ConfigurationChanged => {
                Self::OnConfigurationChanged
            }
            ActivityEventKind::Back => Self::OnBackPressed,
            ActivityEventKind::Resumed => Self::OnResume,
            ActivityEventKind::Failure => {
                Self::Failure(event.text.unwrap_or_else(|| {
                    String::from(
                        "the activity reported a failure without a message",
                    )
                }))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(kind: ActivityEventKind) -> ActivityEvent {
        ActivityEvent {
            kind,
            request: 0,
            result: 0,
            data: None,
            text: None,
            mime: None,
            flags: 0,
            permissions: Vec::new(),
            granted: Vec::new(),
            uris: Vec::new(),
            in_picture_in_picture: false,
            in_multi_window: false,
            level: 0,
            x: 0.0,
            y: 0.0,
        }
    }

    #[test]
    fn every_type_constant_maps_to_its_own_kind() {
        assert_eq!(
            ActivityEventKind::from_type(EVENT_ACTIVITY_RESULT),
            Some(ActivityEventKind::ActivityResult)
        );
        assert_eq!(
            ActivityEventKind::from_type(EVENT_PERMISSION_RESULT),
            Some(ActivityEventKind::PermissionResult)
        );
        assert_eq!(
            ActivityEventKind::from_type(EVENT_NEW_INTENT),
            Some(ActivityEventKind::NewIntent)
        );
        assert_eq!(
            ActivityEventKind::from_type(EVENT_PICTURE_IN_PICTURE),
            Some(ActivityEventKind::PictureInPicture)
        );
        assert_eq!(
            ActivityEventKind::from_type(EVENT_CONFIGURATION_CHANGED),
            Some(ActivityEventKind::ConfigurationChanged)
        );
        assert_eq!(
            ActivityEventKind::from_type(EVENT_BACK),
            Some(ActivityEventKind::Back)
        );
        assert_eq!(
            ActivityEventKind::from_type(EVENT_RESUMED),
            Some(ActivityEventKind::Resumed)
        );
        assert_eq!(
            ActivityEventKind::from_type(EVENT_FAILURE),
            Some(ActivityEventKind::Failure)
        );
        assert_eq!(
            ActivityEventKind::from_type(EVENT_MULTI_WINDOW),
            Some(ActivityEventKind::MultiWindow)
        );
        assert_eq!(
            ActivityEventKind::from_type(EVENT_TRIM_MEMORY),
            Some(ActivityEventKind::TrimMemory)
        );
        assert_eq!(
            ActivityEventKind::from_type(EVENT_DRAG_DROP),
            Some(ActivityEventKind::DragDrop)
        );
    }

    #[test]
    fn unknown_type_is_skipped() {
        assert_eq!(ActivityEventKind::from_type(0), None);
        assert_eq!(ActivityEventKind::from_type(-1), None);
        assert_eq!(ActivityEventKind::from_type(12), None);
    }

    #[test]
    fn activity_result_keeps_every_field() {
        let mut record = event(ActivityEventKind::ActivityResult);
        record.request = 1001;
        record.result = -1;
        record.data = Some(String::from("content://doc/1"));
        record.text = Some(String::from("shared"));
        record.flags = 0x43;

        assert_eq!(
            PlatformEvent::from(record),
            PlatformEvent::OnActivityResult {
                request: 1001,
                result: -1,
                data: Some(String::from("content://doc/1")),
                text: Some(String::from("shared")),
                flags: 0x43,
                uris: Vec::new(),
            }
        );
    }

    #[test]
    fn permission_result_keeps_the_grant_order() {
        let mut record = event(ActivityEventKind::PermissionResult);
        record.request = 1005;
        record.permissions =
            vec![String::from("a"), String::from("b"), String::from("c")];
        record.granted = vec![true, false, true];

        assert_eq!(
            PlatformEvent::from(record),
            PlatformEvent::OnRequestPermissionsResult {
                request: 1005,
                permissions: vec![
                    String::from("a"),
                    String::from("b"),
                    String::from("c")
                ],
                granted: vec![true, false, true],
            }
        );
    }

    #[test]
    fn new_intent_carries_the_mime_type() {
        let mut record = event(ActivityEventKind::NewIntent);
        record.data = Some(String::from("content://media/1"));
        record.text = Some(String::from("hello"));
        record.mime = Some(String::from("text/plain"));

        assert_eq!(
            PlatformEvent::from(record),
            PlatformEvent::OnNewIntent {
                data: Some(String::from("content://media/1")),
                text: Some(String::from("hello")),
                mime: Some(String::from("text/plain")),
            }
        );
    }

    #[test]
    fn picture_in_picture_carries_its_flag() {
        let mut record = event(ActivityEventKind::PictureInPicture);
        record.in_picture_in_picture = true;

        assert_eq!(
            PlatformEvent::from(record),
            PlatformEvent::OnPictureInPictureModeChanged(true)
        );

        let mut left = event(ActivityEventKind::PictureInPicture);
        left.in_picture_in_picture = false;

        assert_eq!(
            PlatformEvent::from(left),
            PlatformEvent::OnPictureInPictureModeChanged(false)
        );
    }

    #[test]
    fn trim_memory_carries_its_level() {
        let mut record = event(ActivityEventKind::TrimMemory);
        record.level = 40;

        assert_eq!(
            PlatformEvent::from(record),
            PlatformEvent::OnTrimMemory(40)
        );

        let mut none = event(ActivityEventKind::TrimMemory);
        none.level = 0;

        assert_eq!(PlatformEvent::from(none), PlatformEvent::OnTrimMemory(0));
    }

    #[test]
    fn payload_free_kinds_map_directly() {
        assert_eq!(
            PlatformEvent::from(event(ActivityEventKind::ConfigurationChanged)),
            PlatformEvent::OnConfigurationChanged
        );
        assert_eq!(
            PlatformEvent::from(event(ActivityEventKind::Back)),
            PlatformEvent::OnBackPressed
        );
        assert_eq!(
            PlatformEvent::from(event(ActivityEventKind::Resumed)),
            PlatformEvent::OnResume
        );
    }

    #[test]
    fn failure_uses_the_message_or_a_fallback() {
        let mut with_text = event(ActivityEventKind::Failure);
        with_text.text = Some(String::from("no picker"));

        assert_eq!(
            PlatformEvent::from(with_text),
            PlatformEvent::Failure(String::from("no picker"))
        );

        assert!(matches!(
            PlatformEvent::from(event(ActivityEventKind::Failure)),
            PlatformEvent::Failure(message) if !message.is_empty()
        ));
    }

    #[test]
    fn an_activity_result_without_flags_reports_zero() {
        assert_eq!(
            PlatformEvent::from(event(ActivityEventKind::ActivityResult)),
            PlatformEvent::OnActivityResult {
                request: 0,
                result: 0,
                data: None,
                text: None,
                flags: 0,
                uris: Vec::new(),
            }
        );
    }
}
