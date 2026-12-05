//! Size probe so a panel can adapt its content to the space it actually got
//! (drop details when small, show more when focused).
//!
//! ```ignore
//! struct MyPanel { size: Measured }
//! fn render(..) -> impl IntoElement {
//!     let compact = self.size.is_compact();
//!     div().relative().size_full().child(self.size.probe()).child(/* content */)
//! }
//! ```
//!
//! The size is from the previous layout and starts at zero ("compact") until
//! the first frame; a change of more than 1 px triggers one repaint.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{IntoElement, Pixels, Size, Styled, canvas, px};

#[derive(Clone, Default)]
pub struct Measured(Rc<Cell<Size<Pixels>>>);

impl Measured {
    pub fn get(&self) -> Size<Pixels> {
        self.0.get()
    }

    pub fn w(&self) -> f32 {
        f32::from(self.get().width)
    }

    pub fn h(&self) -> f32 {
        f32::from(self.get().height)
    }

    /// Same threshold as `widgets::is_compact`.
    pub fn is_compact(&self) -> bool {
        let s = self.get();
        crate::widgets::is_compact(s.width, s.height)
    }

    /// An absolutely positioned, invisible probe; put it inside a `relative()` parent.
    pub fn probe(&self) -> impl IntoElement {
        let cell = self.0.clone();
        canvas(
            move |bounds, window, _| {
                let old = cell.get();
                // Ignore sub-pixel jitter so we never re-layout in a loop.
                if (old.width - bounds.size.width).abs() > px(1.)
                    || (old.height - bounds.size.height).abs() > px(1.)
                {
                    cell.set(bounds.size);
                    window.refresh();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}
