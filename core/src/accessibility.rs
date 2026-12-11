//! Describe a user interface to assistive technology.
//!
//! A renderer only sees drawing primitives, so an application that paints
//! everything into a single surface has no native view hierarchy to expose.
//! This module models the missing semantic tree independently of any platform:
//! widgets report [`Node`]s while they are traversed, and a [`Collector`]
//! gathers them in traversal order.
//!
//! # What this slice can and cannot say
//!
//! This is the first, deliberately small slice of the model:
//!
//! - A [`Node`] has a role, an optional label, an optional value, layout
//!   bounds, an optional checked state, an enabled flag and a focused flag. It
//!   has no expanded state yet, so a backend cannot announce "expanded" from
//!   the model alone.
//! - A checked state is only reported by the widgets that own one: a checkbox,
//!   a toggler and a radio button. A button reports whether it is enabled, so a
//!   service does not offer an activation that would do nothing.
//! - A focused state is only reported by a [`Role::TextInput`], the only
//!   built-in widget that both tracks focus and reports a node. The flag tells
//!   a service which field the user is editing, without inferring it from the
//!   role.
//! - A label is only reported by the widget that owns it. A widget whose
//!   visible text lives in child widgets, like a button whose content is a
//!   text widget, reports no label unless the application sets one explicitly,
//!   because merging child text needs the full tree builder that this slice
//!   does not include.
//! - A [`Role::TextInput`] has no label field in iced, so the widget reports
//!   its placeholder as the label when that placeholder is not empty; a
//!   secure field never reports its value.
//! - A [`Role::Scrollable`] reports only its viewport bounds; the scroll
//!   offset and the scroll actions are not part of the model yet.
//! - The [`Role::Container`] and [`Role::Image`] roles exist for future
//!   wiring, but no built-in widget reports them yet.
//! - The collector produces a flat list: parent-child relationships are not
//!   represented yet.
//! - Bounds are logical coordinates in window space, exactly what
//!   [`Layout::bounds`](crate::layout::Layout::bounds) returns. A platform
//!   backend is responsible for converting them to physical pixels and for
//!   offsetting them to screen space.
//! - Nothing here talks to a platform: no events, no actions, no platform
//!   feature detection.
//!
//! # Example
//!
//! ```
//! use iced_core::accessibility::{Collector, Node, Role};
//! use iced_core::widget::Operation;
//! use iced_core::{Point, Rectangle, Size};
//!
//! let mut collector = Collector::new();
//! let node = Node::new(
//!     Role::Button,
//!     Rectangle::new(Point::new(0.0, 0.0), Size::new(120.0, 40.0)),
//! )
//! .label("Save");
//!
//! collector.semantics(&node);
//!
//! assert_eq!(collector.nodes()[0].label.as_deref(), Some("Save"));
//! ```
//!
//! [`Layout::bounds`]: crate::layout::Layout::bounds

use crate::Rectangle;

/// The kind of semantic content a [`Node`] represents.
///
/// The enum is non-exhaustive so that new roles can be added without breaking
/// the platform backends that consume it; a backend must tolerate a role it
/// does not recognize.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// A control that performs an action when activated.
    Button,
    /// Static text.
    Text,
    /// A field that edits text.
    TextInput,
    /// A binary control with a checked state.
    Checkbox,
    /// A container whose content can be scrolled.
    Scrollable,
    /// A grouping container without an action of its own.
    Container,
    /// A picture.
    Image,
    /// A widget whose semantics are not known.
    Unknown,
}

/// A description of one widget for assistive technology.
///
/// Use [`Node::new`] and the optional [`Node::label`] and [`Node::value`]
/// setters; direct field access exists for backends that inspect a collected
/// node.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    /// What kind of control or content this node represents.
    pub role: Role,
    /// The text an assistive technology should read for this node, if any.
    pub label: Option<String>,
    /// The current value of the node, if it has one.
    pub value: Option<String>,
    /// The layout bounds of the node in window coordinates.
    pub bounds: Rectangle,
    /// The checked state of a checkable control, if it has one.
    ///
    /// `None` means the role has no checked state; a platform backend must not
    /// report a toggle for such a node.
    pub checked: Option<bool>,
    /// Whether the control accepts input.
    ///
    /// A disabled button is still announced, but a service must not activate
    /// it; this is why the flag travels with the node instead of being inferred
    /// from the role.
    pub enabled: bool,
    /// Whether the control currently holds input focus.
    ///
    /// A widget that does not track focus leaves this `false`, because claiming
    /// focus for a node the user is not editing would make a service announce
    /// the wrong field.
    pub focused: bool,
}

impl Node {
    /// Creates a node with the given role and bounds, no label or value, no
    /// checked state, not focused and enabled.
    pub fn new(role: Role, bounds: Rectangle) -> Self {
        Self {
            role,
            label: None,
            value: None,
            bounds,
            checked: None,
            enabled: true,
            focused: false,
        }
    }

    /// Sets the label that assistive technology should read for this node.
    #[must_use]
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Sets the current value of this node.
    #[must_use]
    pub fn value(mut self, value: impl Into<String>) -> Self {
        self.value = Some(value.into());
        self
    }

    /// Sets whether a checkable control is checked.
    ///
    /// Only roles with a checked state should call this: a checkbox, a toggler
    /// or a radio button. A backend reports the state through the platform's
    /// checked/selected property, so a service can announce "checked" without
    /// reading the value.
    #[must_use]
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = Some(checked);
        self
    }

    /// Sets whether the control accepts input.
    #[must_use]
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Sets whether the control currently holds input focus.
    ///
    /// Only a widget that tracks focus should call this, which today means a
    /// text input; a backend then announces the focused field and can move the
    /// platform's accessibility focus to it.
    #[must_use]
    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }
}

/// Collects every [`Node`] reported by a widget tree traversal.
///
/// The nodes are recorded in the order the traversal reaches them, which is
/// depth-first: a widget is reported before its children. Containers that lay
/// out in reading order therefore produce a reading-order list; containers
/// that reorder their contents (for example a grid with explicit placement)
/// do not.
#[derive(Debug, Default)]
pub struct Collector {
    nodes: Vec<Node>,
}

impl Collector {
    /// Creates a collector that has not recorded any node yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the recorded nodes in traversal order.
    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }
}

impl crate::widget::Operation for Collector {
    fn semantics(&mut self, node: &Node) {
        self.nodes.push(node.clone());
    }

    fn traverse(
        &mut self,
        operate: &mut dyn FnMut(&mut dyn crate::widget::Operation),
    ) {
        // A collector has nothing to filter, so traversal always continues;
        // skipping it would only record the root widget.
        operate(self);
    }
}

#[cfg(test)]
mod tests {
    use super::{Collector, Node, Role};
    use crate::layout::{self, Layout};
    use crate::mouse;
    use crate::renderer;
    use crate::widget::{Operation, Tree};
    use crate::{Length, Point, Rectangle, Size, Widget};

    #[test]
    fn node_keeps_the_role_label_value_and_bounds_it_was_given() {
        let bounds =
            Rectangle::new(Point::new(1.0, 2.0), Size::new(30.0, 40.0));

        let node = Node::new(Role::Button, bounds).label("Save").value("yes");

        assert_eq!(node.role, Role::Button);
        assert_eq!(node.label.as_deref(), Some("Save"));
        assert_eq!(node.value.as_deref(), Some("yes"));
        assert_eq!(node.bounds, bounds);
    }

    #[test]
    fn new_node_has_no_label_or_value() {
        let node = Node::new(
            Role::Text,
            Rectangle::new(Point::new(0.0, 0.0), Size::new(1.0, 1.0)),
        );

        assert_eq!(node.label, None);
        assert_eq!(node.value, None);
    }

    #[test]
    fn new_node_is_not_focused() {
        let node = Node::new(
            Role::TextInput,
            Rectangle::new(Point::new(0.0, 0.0), Size::new(1.0, 1.0)),
        );

        assert!(!node.focused);
    }

    #[test]
    fn focused_sets_the_focused_flag() {
        let node = Node::new(
            Role::TextInput,
            Rectangle::new(Point::new(0.0, 0.0), Size::new(1.0, 1.0)),
        )
        .focused(true);

        assert!(node.focused);
    }

    #[test]
    fn collector_records_nodes_in_traversal_order() {
        let mut root = TestWidget::group(vec![
            TestWidget::leaf("first"),
            TestWidget::leaf("second"),
        ]);

        let node = root.node();
        let mut tree = Tree {
            tag: root.tag(),
            state: root.state(),
            children: root.children(),
        };

        let mut collector = Collector::new();
        root.operate(&mut tree, Layout::new(&node), &(), &mut collector);

        let labels: Vec<_> = collector
            .nodes()
            .iter()
            .map(|node| node.label.as_deref())
            .collect();

        assert_eq!(labels, [None, Some("first"), Some("second")]);
    }

    struct TestWidget {
        label: Option<&'static str>,
        children: Vec<TestWidget>,
    }

    impl TestWidget {
        fn leaf(label: &'static str) -> Self {
            Self {
                label: Some(label),
                children: Vec::new(),
            }
        }

        fn group(children: Vec<Self>) -> Self {
            Self {
                label: None,
                children,
            }
        }

        fn node(&self) -> layout::Node {
            layout::Node::with_children(
                Size::new(100.0, 20.0),
                self.children.iter().map(Self::node).collect(),
            )
        }
    }

    impl Widget<(), (), ()> for TestWidget {
        fn size(&self) -> Size<Length> {
            Size::new(Length::Shrink, Length::Shrink)
        }

        fn layout(
            &mut self,
            _tree: &mut Tree,
            _renderer: &(),
            _limits: &layout::Limits,
        ) -> layout::Node {
            self.node()
        }

        fn draw(
            &self,
            _tree: &Tree,
            _renderer: &mut (),
            _theme: &(),
            _style: &renderer::Style,
            _layout: Layout<'_>,
            _cursor: mouse::Cursor,
            _viewport: &Rectangle,
        ) {
        }

        fn children(&self) -> Vec<Tree> {
            self.children.iter().map(|_| Tree::empty()).collect()
        }

        fn operate(
            &mut self,
            tree: &mut Tree,
            layout: Layout<'_>,
            _renderer: &(),
            operation: &mut dyn Operation,
        ) {
            let role = if self.label.is_some() {
                Role::Text
            } else {
                Role::Container
            };

            let mut node = Node::new(role, layout.bounds());

            if let Some(label) = self.label {
                node = node.label(label);
            }

            operation.semantics(&node);

            operation.traverse(&mut |operation| {
                for (index, child) in self.children.iter_mut().enumerate() {
                    child.operate(
                        &mut tree.children[index],
                        layout.child(index),
                        &(),
                        operation,
                    );
                }
            });
        }
    }
}
