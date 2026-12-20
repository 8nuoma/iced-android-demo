//! Build touch events.
use crate::Point;

/// A touch interaction.
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(missing_docs)]
pub enum Event {
    /// A touch interaction was started.
    FingerPressed {
        id: Finger,
        position: Point,
        /// Pressure the device reported, when it reports one.
        ///
        /// The value is normalized to `0.0..=1.0`; it is `None` for devices
        /// without a pressure sensor and for platforms that only report a
        /// device-specific calibration.
        force: Option<f32>,
    },

    /// An on-going touch interaction was moved.
    FingerMoved {
        id: Finger,
        position: Point,
        /// Pressure the device reported, when it reports one.
        force: Option<f32>,
    },

    /// A touch interaction was ended.
    FingerLifted {
        id: Finger,
        position: Point,
        /// Pressure the device reported, when it reports one.
        force: Option<f32>,
    },

    /// A touch interaction was canceled.
    FingerLost {
        id: Finger,
        position: Point,
        /// Pressure the device reported, when it reports one.
        force: Option<f32>,
    },
}

/// A unique identifier representing a finger on a touch interaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Finger(pub u64);
