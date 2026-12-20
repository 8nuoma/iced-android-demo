use crate::core::Rectangle;

#[derive(Debug, Clone, PartialEq)]
pub enum Primitive {
    /// A path filled with some paint.
    Fill {
        /// The path to fill.
        path: tiny_skia::Path,
        /// The paint to use.
        paint: tiny_skia::Paint<'static>,
        /// The fill rule to follow.
        rule: tiny_skia::FillRule,
        /// The clip bounds of the primitive.
        clip_bounds: Rectangle,
    },
    /// A path stroked with some paint.
    Stroke {
        /// The path to stroke.
        path: tiny_skia::Path,
        /// The paint to use.
        paint: tiny_skia::Paint<'static>,
        /// The stroke settings.
        stroke: tiny_skia::Stroke,
        /// The clip bounds of the primitive.
        clip_bounds: Rectangle,
    },
}

impl Primitive {
    /// Returns the visible bounds of the [`Primitive`].
    pub fn visible_bounds(&self) -> Rectangle {
        let (bounds, clip_bounds) = match self {
            Primitive::Fill {
                path, clip_bounds, ..
            }
            | Primitive::Stroke {
                path, clip_bounds, ..
            } => (path.bounds(), *clip_bounds),
        };

        let bounds = Rectangle {
            x: bounds.x(),
            y: bounds.y(),
            width: bounds.width(),
            height: bounds.height(),
        };

        bounds.intersection(&clip_bounds).unwrap_or_default()
    }

    /// Clips the [`Primitive`] to the given bounds.
    pub fn clip(&mut self, bounds: Rectangle) {
        let clip_bounds =
            self.clip_bounds().intersection(&bounds).unwrap_or_default();

        match self {
            Primitive::Fill {
                clip_bounds: clip, ..
            }
            | Primitive::Stroke {
                clip_bounds: clip, ..
            } => {
                *clip = clip_bounds;
            }
        }
    }

    /// Returns the clip bounds of the [`Primitive`].
    pub fn clip_bounds(&self) -> Rectangle {
        match self {
            Primitive::Fill { clip_bounds, .. }
            | Primitive::Stroke { clip_bounds, .. } => *clip_bounds,
        }
    }
}
