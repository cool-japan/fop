//! The values of properties in the form that layout works with

mod measure;
mod traits;
pub mod types;

pub use measure::{area_line, measure_text_width, text_style};
pub(crate) use measure::{
    measure_text_metrics, painted_line, shape_dots, shape_words, EngineServices,
};
pub(crate) use traits::{
    baseline_shift, box_traits, fixed, is_left_to_right, keep_constraint, line_height, space,
    text_align, traits,
};
pub use types::{BreakValue, Keep, KeepConstraint, OverflowBehavior};
