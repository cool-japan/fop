//! The worked examples of the design, and the breakers against exhaustive
//! search

mod before_floats;
mod blocks;
mod breaks;
mod cells;
mod column_oracle;
mod columns;
mod containers;
#[path = "../../../../../tests/support/cpu_time.rs"]
mod cpu_time;
mod document;
mod first_line;
mod floats;
mod frames;
#[cfg(feature = "hyphenation")]
mod hyphenation;
mod inline;
mod inline_breaks;
mod last;
mod line_reference;
mod lines;
mod list_oracle;
mod lists;
mod masters;
mod memory;
mod notes;
mod notes_on_pages;
mod numbers;
mod oracle;
mod pages;
mod random;
mod references;
mod references_in_cells;
mod rows;
mod support;
mod table_breaks;
mod table_markers;
mod table_oracle;
mod tables;
mod text;
mod whole;
pub(super) mod window;

use super::axes::{Axes, LogicalPoint, LogicalRect, LogicalSize, PhysicalRect};
use super::block::BlockItem;
use super::element::{BreakTo, Elastic, Item, Joint, List, Tally};
use super::frame::Frame;
use super::page::inserts::Inserts;
use fop_core::style::{Break, KeepStrength, WritingMode};
use fop_core::FoTree;

/// Results may be handed to another thread, and threads may share a document.
const _: () = {
    const fn shared<T: Send + Sync>() {}
    shared::<Frame>();
    shared::<List<BlockItem>>();
    shared::<Inserts>();
    shared::<FoTree>();
};

/// 4.8: a weaker keep may fail only for the sake of a stronger one.
#[test]
fn tallies_compare_like_keeps() {
    use KeepStrength::{Always, Auto, Integer};
    let sum = |keeps: &[KeepStrength]| {
        let tallies = keeps.iter().map(|&k| Tally::of(k));
        tallies.fold(Tally::FREE, |a, b| a + b)
    };
    let rising: [&[KeepStrength]; 10] = [
        &[],
        &[Integer(i32::MIN)],
        &[Integer(0)],
        &[Integer(0), Integer(0), Integer(-7)],
        &[Integer(3)],
        &[Integer(3), Integer(1)],
        &[Integer(3), Integer(3)],
        &[Integer(i32::MAX)],
        &[Always],
        &[Always, Integer(5)],
    ];
    for (n, pair) in rising.windows(2).enumerate() {
        assert!(sum(pair[0]) < sum(pair[1]), "{n}");
    }
    assert!(sum(&[Auto, Auto]).is_free());
    // The order of the additions does not matter, and only three are counted.
    let one = sum(&[Integer(1), Integer(9), Integer(4), Integer(6), Integer(9)]);
    let two = sum(&[Integer(9), Integer(9), Integer(6), Integer(4)]);
    assert_eq!(one, two);
}

#[test]
fn breaks_for_different_parity_do_not_mix() {
    assert_eq!(BreakTo::EvenPage.or(BreakTo::OddPage), BreakTo::EvenPage);
    assert_eq!(BreakTo::OddPage.or(BreakTo::EvenPage), BreakTo::OddPage);
    assert_eq!(BreakTo::Column.or(BreakTo::Page), BreakTo::Page);
    assert_eq!(BreakTo::Page.or(BreakTo::None), BreakTo::Page);
    assert_eq!(BreakTo::Page.or(BreakTo::OddPage), BreakTo::OddPage);
    assert_eq!(BreakTo::from(Break::Auto), BreakTo::None);
    assert_eq!(BreakTo::from(Break::OddPage), BreakTo::OddPage);
}

fn item(len: i64, inserts: std::ops::Range<u32>) -> Item<()> {
    Item {
        len: Elastic::rigid(len),
        notes: inserts,
        floats: 0..0,
        payload: (),
    }
}

/// `extent(a, b)` is `after` of `a`, the boxes and the joints between them, and
/// `before` of `b`.
#[test]
fn extents_add_up_and_survive_dropping() {
    let joint = |none, before, after| Joint {
        none: Elastic {
            min: none - 1,
            opt: none,
            max: none + 2,
        },
        before: Elastic::rigid(before),
        after: Elastic::rigid(after),
        ..Joint::default()
    };
    let mut list = List::new();
    list.push(joint(900, 900, 5), item(100, 0..2));
    list.push(joint(10, 3, 4), item(200, 0..0));
    list.push(joint(20, 6, 7), item(300, 2..3));
    assert!(!list.is_closed());
    list.close(joint(900, 8, 900));
    assert!(list.is_closed());
    let expected = Elastic {
        min: 5 + 100 + 9 + 200 + 19 + 300 + 8,
        opt: 5 + 100 + 10 + 200 + 20 + 300 + 8,
        max: 5 + 100 + 12 + 200 + 22 + 300 + 8,
    };
    assert_eq!(list.extent(0, 3), expected);
    assert_eq!(list.extent(1, 2), Elastic::rigid(4 + 200 + 6));
    assert_eq!(list.extent(1, 1), Elastic::ZERO);
    // A box without citations counts those before it.
    assert_eq!([0, 1, 2, 3].map(|j| list.cited(j)), [0, 2, 2, 3]);

    let rest = list.extent(2, 3);
    list.drop_before(2);
    assert_eq!((list.len(), list.extent(2, 3)), (3, rest));
    assert!(list.get(0).is_none() && list.joint(0).is_none());
    assert!(list.get(1).is_some(), "the box in front of the joint stays");

    list.truncate(2);
    assert_eq!((list.len(), list.is_closed()), (2, false));
    list.push(joint(1, 0, 0), item(50, 3..3));
    assert_eq!(list.inner(1, 3).opt, 200 + 1 + 50);
}

/// 100 x 60 at (10, 5) in an area of 400 x 300 in the inline- and
/// block-progression-direction
#[test]
fn logical_rectangles_become_physical() {
    let rect = LogicalRect {
        at: LogicalPoint { i: 10, b: 5 },
        size: LogicalSize { i: 100, b: 60 },
    };
    let area = LogicalSize { i: 400, b: 300 };
    for (mode, x, y, width, height) in [
        (WritingMode::LrTb, 10, 5, 100, 60),
        (WritingMode::RlTb, 400 - 10 - 100, 5, 100, 60),
        (WritingMode::TbRl, 300 - 5 - 60, 10, 60, 100),
        (WritingMode::TbLr, 5, 10, 60, 100),
    ] {
        let expected = PhysicalRect {
            x,
            y,
            width,
            height,
        };
        assert_eq!(Axes { mode, turns: 0 }.physical(rect, area), expected);
    }
}
