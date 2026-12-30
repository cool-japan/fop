//! Computed values of the properties of formatting objects
//!
//! Every node of the [`FoTree`](crate::FoTree) has a [`ComputedStyle`]. It is
//! the result of the property refinement of XSL-FO 1.1 section 5: shorthands are
//! expanded, expressions evaluated, inherited values filled in, and relative
//! units replaced. Nothing has to be looked up in an ancestor, and nothing is a
//! string that has to be parsed.
//!
//! What only layout can know stays symbolic: a [`LengthPercent`] holds a
//! percentage together with the [`PercentBase`] it refers to.
//!
//! The properties are held in groups like [`Font`] and [`Border`]. A style
//! shares the groups in which it equals its parent or the initial values, so
//! that a node of the tree costs little more than its content.
//!
//! The engine that evaluates properties is that of the `oxixml-fo` crate. The
//! aural properties are not kept, because no output format here has speech; the
//! parser warns about them.
//!
//! ```
//! use fop_core::style::{LengthPercent, TextAlign};
//! use fop_core::{FoTreeBuilder, Length};
//!
//! let document = r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" font-size="10pt">
//!   <fo:layout-master-set>
//!     <fo:simple-page-master master-name="a"><fo:region-body/></fo:simple-page-master>
//!   </fo:layout-master-set>
//!   <fo:page-sequence master-reference="a" text-align="center">
//!     <fo:flow flow-name="xsl-region-body">
//!       <fo:block font-size="2em" margin-left="1cm + 1em">Hello</fo:block>
//!     </fo:flow>
//!   </fo:page-sequence>
//! </fo:root>"#;
//! let tree = FoTreeBuilder::new().parse_str(document)?;
//! let (_, block) = tree
//!     .iter()
//!     .find(|(_, node)| node.data.element_name() == "block")
//!     .expect("there is a block");
//! assert_eq!(block.style.font.size, Length::from_pt(20.0));
//! assert_eq!(block.style.text.align, TextAlign::Center);
//! assert_eq!(
//!     block.style.stacking.start_indent,
//!     LengthPercent::fixed(Length::from_millipoints(48_346))
//! );
//! # Ok::<(), fop_core::FopError>(())
//! ```

mod convert;
mod gradient;
mod groups;
mod keyword;
mod normalize;
mod resolver;
mod table_grid;
mod value;

pub use groups::*;
pub use keyword::*;
pub use value::*;

pub(crate) use resolver::{corner_radius, Context, Problems, StyleResolver};

use convert::StyleParts;
use std::sync::{Arc, LazyLock};

/// The computed values of all properties of a formatting object
///
/// Properties that do not apply to the object have their initial value, except
/// for the inherited ones.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ComputedStyle {
    /// Font; inherited
    pub font: Arc<Font>,
    /// Text and lines; inherited
    pub text: Arc<Text>,
    /// Language, hyphenation and writing direction; inherited
    pub language: Arc<Language>,
    /// Indents, keeps and stacking of blocks; inherited
    pub stacking: Arc<Stacking>,
    /// Leaders and rules; inherited
    pub leader: Arc<Leader>,
    /// Change bars, indexes and scales; inherited
    pub miscellaneous: Arc<Miscellaneous>,
    /// Borders and padding
    pub border: Arc<Border>,
    /// Background and opacity
    pub background: Arc<Background>,
    /// Spaces and margins
    pub margin: Arc<Margin>,
    /// Size and overflow
    pub dimensions: Arc<Dimensions>,
    /// Positioning and floats
    pub position: Arc<Position>,
    /// Breaks, and keeps with neighbors
    pub breaks: Arc<Breaks>,
    /// Placement within a line
    pub inline: Arc<Inline>,
    /// Tables and their parts
    pub table: Arc<Table>,
    /// Graphics
    pub graphic: Arc<Graphic>,
    /// Pages, regions and page numbers
    pub page: Arc<Page>,
    /// Meaning and links
    pub semantics: Arc<Semantics>,
}

impl ComputedStyle {
    /// The initial value of every property
    #[must_use]
    pub fn initial() -> &'static Arc<Self> {
        static INITIAL: LazyLock<Arc<ComputedStyle>> = LazyLock::new(Arc::default);
        &INITIAL
    }
}

/// Finds equal groups in recent styles
#[derive(Default)]
struct StylePool {
    /// The most recent style first
    recent: std::collections::VecDeque<Arc<ComputedStyle>>,
}

impl StylePool {
    /// How many styles are searched. Documents repeat their styles in short
    /// cycles, such as the cells of a table row.
    const SIZE: usize = 24;

    fn share(
        &mut self,
        parts: StyleParts,
        parent: Option<&Arc<ComputedStyle>>,
    ) -> Arc<ComputedStyle> {
        let initial = ComputedStyle::initial();
        let candidates = || parent.into_iter().chain([initial]).chain(&self.recent);
        macro_rules! shared {
            ($($group:ident),+) => {
                ComputedStyle {
                    $($group: candidates()
                        .find(|style| *style.$group == parts.$group)
                        .map(|style| Arc::clone(&style.$group))
                        .unwrap_or_else(|| Arc::new(parts.$group)),)+
                }
            };
        }
        let style = Arc::new(shared!(
            font,
            text,
            language,
            stacking,
            leader,
            miscellaneous,
            border,
            background,
            margin,
            dimensions,
            position,
            breaks,
            inline,
            table,
            graphic,
            page,
            semantics
        ));
        self.recent.truncate(Self::SIZE - 1);
        self.recent.push_front(Arc::clone(&style));
        style
    }
}

#[cfg(test)]
mod field_tests;

#[cfg(test)]
mod property_table_tests;

#[cfg(test)]
mod shorthand_tests;

#[cfg(test)]
mod tests;
