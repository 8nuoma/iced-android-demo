//! Window insets.
use crate::Size;

/// Space reserved by platform UI that overlays a window.
///
/// Insets are expressed in logical pixels, the same unit as layout, so they
/// can be added to a padding directly. Platforms that do not report insets
/// leave every edge at zero.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Insets {
    /// Space along the top edge, for example a status bar or a notch.
    pub top: f32,
    /// Space along the right edge.
    pub right: f32,
    /// Space along the bottom edge, for example a navigation bar or the
    /// software keyboard.
    pub bottom: f32,
    /// Space along the left edge.
    pub left: f32,
}

impl Insets {
    /// No space reserved on any edge.
    pub const ZERO: Self = Self {
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        left: 0.0,
    };

    /// Returns the space the insets reserve on both axes.
    pub fn size(&self) -> Size {
        Size::new(self.horizontal(), self.vertical())
    }

    /// Returns the space reserved along the horizontal axis.
    pub fn horizontal(&self) -> f32 {
        self.left + self.right
    }

    /// Returns the space reserved along the vertical axis.
    pub fn vertical(&self) -> f32 {
        self.top + self.bottom
    }

    /// Returns whether every edge reserves no space.
    pub fn is_zero(&self) -> bool {
        self == &Self::ZERO
    }
}

#[cfg(test)]
mod tests {
    use super::Insets;

    #[test]
    fn zero_has_no_space() {
        assert!(Insets::ZERO.is_zero());
        assert_eq!(Insets::ZERO.size(), crate::Size::new(0.0, 0.0));
    }

    #[test]
    fn axes_add_both_edges() {
        let insets = Insets {
            top: 1.0,
            right: 2.0,
            bottom: 3.0,
            left: 4.0,
        };

        assert_eq!(insets.horizontal(), 6.0);
        assert_eq!(insets.vertical(), 4.0);
        assert_eq!(insets.size(), crate::Size::new(6.0, 4.0));
        assert!(!insets.is_zero());
    }
}
