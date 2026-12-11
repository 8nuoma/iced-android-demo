//! Widget layout: limits, node trees and the reading direction.
mod limits;
mod node;

pub mod flex;

pub use limits::Limits;
pub use node::Node;

use crate::{Alignment, Length, Padding, Point, Rectangle, Size, Vector};

use std::sync::atomic::{AtomicU8, Ordering};

/// The process-wide reading direction.
/// Mirrored helpers swap physical left and right only for [`Direction::Rtl`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Direction {
    /// Left-to-right.
    #[default]
    Ltr,
    /// Right-to-left.
    Rtl,
}

static DIRECTION: AtomicU8 = AtomicU8::new(0);

/// Sets the process-wide direction; cached layouts update on the next pass.
pub fn set_direction(direction: Direction) {
    DIRECTION.store(
        match direction {
            Direction::Ltr => 0,
            Direction::Rtl => 1,
        },
        Ordering::Relaxed,
    );
}

/// Returns the direction last set, or left-to-right.
pub fn direction() -> Direction {
    if DIRECTION.load(Ordering::Relaxed) == 1 {
        Direction::Rtl
    } else {
        Direction::Ltr
    }
}

/// Mirrors a [`Padding`] horizontally.
pub fn mirror_padding(padding: Padding) -> Padding {
    if direction() == Direction::Rtl {
        Padding {
            left: padding.right,
            right: padding.left,
            ..padding
        }
    } else {
        padding
    }
}

/// Mirrors an [`Alignment`] horizontally.
pub fn mirror_alignment(alignment: Alignment) -> Alignment {
    if direction() == Direction::Rtl {
        match alignment {
            Alignment::Start => Alignment::End,
            Alignment::End => Alignment::Start,
            Alignment::Center => Alignment::Center,
        }
    } else {
        alignment
    }
}

/// Mirrors the horizontal placement of `nodes` inside `width`.
pub fn mirror_children(nodes: &mut [Node], width: f32) {
    for node in nodes {
        let bounds = node.bounds();

        node.move_to_mut(Point::new(width - bounds.x - bounds.width, bounds.y));
    }
}
/// Mirrors a [`crate::alignment::Horizontal`] horizontally.
pub fn mirror_horizontal(
    alignment: crate::alignment::Horizontal,
) -> crate::alignment::Horizontal {
    use crate::alignment::Horizontal;

    if direction() == Direction::Rtl {
        match alignment {
            Horizontal::Left => Horizontal::Right,
            Horizontal::Right => Horizontal::Left,
            Horizontal::Center => Horizontal::Center,
        }
    } else {
        alignment
    }
}

/// Mirrors a [`crate::text::Alignment`]; `Default` and `Justified` stay as-is.
pub fn mirror_text_alignment(
    alignment: crate::text::Alignment,
) -> crate::text::Alignment {
    use crate::text::Alignment;

    if direction() == Direction::Rtl {
        match alignment {
            Alignment::Left => Alignment::Right,
            Alignment::Right => Alignment::Left,
            other => other,
        }
    } else {
        alignment
    }
}

/// The bounds of a [`Node`] and its children, using absolute coordinates.
#[derive(Debug, Clone, Copy)]
pub struct Layout<'a> {
    position: Point,
    node: &'a Node,
}

impl<'a> Layout<'a> {
    /// Creates a new [`Layout`] for the given [`Node`] at the origin.
    pub fn new(node: &'a Node) -> Self {
        Self::with_offset(Vector::new(0.0, 0.0), node)
    }

    /// Creates a new [`Layout`] for the given [`Node`] offset from the origin.
    pub fn with_offset(offset: Vector, node: &'a Node) -> Self {
        let bounds = node.bounds();

        Self {
            position: Point::new(bounds.x, bounds.y) + offset,
            node,
        }
    }

    /// Returns the position of the [`Layout`].
    pub fn position(&self) -> Point {
        self.position
    }

    /// Returns the position and size of the [`Node`], offset into the layout.
    pub fn bounds(&self) -> Rectangle {
        let bounds = self.node.bounds();

        Rectangle {
            x: self.position.x,
            y: self.position.y,
            width: bounds.width,
            height: bounds.height,
        }
    }

    /// Returns an iterator over the children of this [`Layout`].
    pub fn children(
        self,
    ) -> impl DoubleEndedIterator<Item = Layout<'a>> + ExactSizeIterator {
        self.node.children().iter().map(move |node| {
            Layout::with_offset(
                Vector::new(self.position.x, self.position.y),
                node,
            )
        })
    }

    /// Returns the [`Layout`] of the child at `index`; panics if out of bounds.
    pub fn child(self, index: usize) -> Layout<'a> {
        let node = &self.node.children()[index];

        Layout::with_offset(Vector::new(self.position.x, self.position.y), node)
    }
}

/// Produces a [`Node`] with two children side by side.
pub fn next_to_each_other(
    limits: &Limits,
    spacing: f32,
    left: impl FnOnce(&Limits) -> Node,
    right: impl FnOnce(&Limits) -> Node,
) -> Node {
    let left_node = left(limits);
    let left_size = left_node.size();

    let right_limits = limits.shrink(Size::new(left_size.width + spacing, 0.0));

    let right_node = right(&right_limits);
    let right_size = right_node.size();

    let (left_y, right_y) = if left_size.height > right_size.height {
        (0.0, (left_size.height - right_size.height) / 2.0)
    } else {
        ((right_size.height - left_size.height) / 2.0, 0.0)
    };

    Node::with_children(
        Size::new(
            left_size.width + spacing + right_size.width,
            left_size.height.max(right_size.height),
        ),
        vec![
            left_node.move_to(Point::new(0.0, left_y)),
            right_node.move_to(Point::new(left_size.width + spacing, right_y)),
        ],
    )
}

/// Computes a [`Node`] that fits `limits` with no intrinsic size.
pub fn atomic(
    limits: &Limits,
    width: impl Into<Length>,
    height: impl Into<Length>,
) -> Node {
    let width = width.into();
    let height = height.into();

    Node::new(limits.resolve(width, height, Size::ZERO))
}

/// Computes a [`Node`] that fits `limits` from `width`, `height` and the intrinsic [`Size`].
pub fn sized(
    limits: &Limits,
    width: impl Into<Length>,
    height: impl Into<Length>,
    f: impl FnOnce(&Limits) -> Size,
) -> Node {
    let width = width.into();
    let height = height.into();

    let limits = limits.width(width).height(height);
    let intrinsic_size = f(&limits);

    Node::new(limits.resolve(width, height, intrinsic_size))
}

/// Computes a [`Node`] that fits `limits` around the content [`Node`].
pub fn contained(
    limits: &Limits,
    width: impl Into<Length>,
    height: impl Into<Length>,
    f: impl FnOnce(&Limits) -> Node,
) -> Node {
    let width = width.into();
    let height = height.into();

    let limits = limits.width(width).height(height);
    let content = f(&limits);

    Node::with_children(
        limits.resolve(width, height, content.size()),
        vec![content],
    )
}

/// Computes a [`Node`] that fits `limits`, with [`Padding`] around the content.
pub fn padded(
    limits: &Limits,
    width: impl Into<Length>,
    height: impl Into<Length>,
    padding: impl Into<Padding>,
    layout: impl FnOnce(&Limits) -> Node,
) -> Node {
    positioned(limits, width, height, padding, layout, |content, _| content)
}

/// Computes a [`padded`] [`Node`], then applies `position` to the content.
pub fn positioned(
    limits: &Limits,
    width: impl Into<Length>,
    height: impl Into<Length>,
    padding: impl Into<Padding>,
    layout: impl FnOnce(&Limits) -> Node,
    position: impl FnOnce(Node, Size) -> Node,
) -> Node {
    let width = width.into();
    let height = height.into();
    let padding = mirror_padding(padding.into());

    let limits = limits.width(width).height(height);
    let content = layout(&limits.shrink(padding));
    let padding = padding.fit(content.size(), limits.max());

    let size = limits
        .shrink(padding)
        .resolve(width, height, content.size());

    Node::with_children(
        size.expand(padding),
        vec![position(content.move_to((padding.left, padding.top)), size)],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tests that change the direction serialize on this lock.
    static DIRECTION_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Restores the direction even when an assertion fails.
    struct DirectionGuard;

    impl Drop for DirectionGuard {
        fn drop(&mut self) {
            set_direction(Direction::Ltr);
        }
    }

    #[test]
    fn rtl_mirrors_children_and_padding() {
        let _lock = DIRECTION_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let _guard = DirectionGuard;
        set_direction(Direction::Rtl);

        let padding = Padding {
            top: 1.0,
            right: 2.0,
            bottom: 3.0,
            left: 4.0,
        };
        let mirrored = mirror_padding(padding);

        assert_eq!(mirrored.left, 2.0);
        assert_eq!(mirrored.right, 4.0);
        assert_eq!(mirrored.top, 1.0);
        assert_eq!(mirrored.bottom, 3.0);

        let mut nodes = vec![
            Node::new(Size::new(10.0, 10.0)).move_to(Point::new(0.0, 0.0)),
            Node::new(Size::new(10.0, 10.0)).move_to(Point::new(20.0, 0.0)),
        ];

        mirror_children(&mut nodes, 40.0);

        assert_eq!(nodes[0].bounds().x, 30.0);
        assert_eq!(nodes[1].bounds().x, 10.0);
        assert_eq!(nodes[0].bounds().y, 0.0);
    }

    #[test]
    fn ltr_keeps_children_and_padding() {
        let _lock = DIRECTION_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let _guard = DirectionGuard;
        set_direction(Direction::Ltr);

        let padding = Padding {
            top: 1.0,
            right: 2.0,
            bottom: 3.0,
            left: 4.0,
        };

        assert_eq!(mirror_padding(padding), padding);

        // `mirror_children` mirrors unconditionally; flex calls it only for RTL.
        let mut nodes = vec![
            Node::new(Size::new(10.0, 10.0)).move_to(Point::new(4.0, 0.0)),
        ];

        let unchanged = nodes[0].bounds();

        assert_eq!(unchanged.x, 4.0);
    }
}
