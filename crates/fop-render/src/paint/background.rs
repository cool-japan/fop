//! Where the images of a background are

use super::{intersection, Frame};
use fop_core::style::{Background, BackgroundRepeat};
use fop_types::Length;

/// An image that fills an area in rows and columns
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Tiles {
    /// The part of the background that the images fill. Nothing is painted outside of it.
    pub area: Frame,
    /// The first image at the top left, which can begin outside of the area
    pub first: Frame,
    pub columns: u32,
    pub rows: u32,
}

impl Tiles {
    /// The images of a background with this padding rectangle. `size` is that of the
    /// image. `None` if none of them can be seen.
    pub fn of(background: &Background, area: Frame, size: (Length, Length)) -> Option<Self> {
        let (across, down) = match background.repeat {
            BackgroundRepeat::Repeat => (true, true),
            BackgroundRepeat::RepeatX => (true, false),
            BackgroundRepeat::RepeatY => (false, true),
            BackgroundRepeat::NoRepeat => (false, false),
        };
        let (width, height) = (size.0.to_pt(), size.1.to_pt());
        // XSL-FO 1.1, 7.8.3 and CSS 2, 14.2.1: 30% means that the point at 30% of the image
        // is at 30% of the area.
        let left = background.position_horizontal;
        let left = left.resolve(Length::from_pt(area.width - width)).to_pt();
        let top = background.position_vertical;
        let top = top.resolve(Length::from_pt(area.height - height)).to_pt();
        let (left, columns) = row(left, width, area.width, across)?;
        let (top, rows) = row(top, height, area.height, down)?;
        let first = Frame::new(area.x + left, area.y + top, width, height);
        let all = Frame::new(
            first.x,
            first.y,
            width * f64::from(columns),
            height * f64::from(rows),
        );
        Some(Self {
            area: intersection(area, all)?,
            first,
            columns,
            rows,
        })
    }

    /// Whether the only image is inside of the area
    pub fn is_inside(&self) -> bool {
        let (area, image) = (self.area, self.first);
        (self.columns, self.rows) == (1, 1)
            && image.x >= area.x
            && image.y >= area.y
            && image.x + image.width <= area.x + area.width
            && image.y + image.height <= area.y + area.height
    }
}

/// The start of the first image and the number of them in one direction. `start` is where
/// one of them begins.
fn row(start: f64, length: f64, room: f64, repeats: bool) -> Option<(f64, u32)> {
    if !(length > 0.0 && room > 0.0 && start.is_finite()) {
        return None;
    }
    // What is seen by an error of rounding only is not seen.
    let little = 1e-6 * length;
    if !repeats {
        return (start < room - little && start + length > little).then_some((start, 1));
    }
    let start = start - (start / length - 1e-6).ceil() * length;
    let count = ((room - start) / length - 1e-6).ceil().max(1.0);
    // More than there are millipoints on a page is not possible.
    Some((start, count.min(f64::from(u32::MAX)) as u32))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fop_core::style::{LengthPercent, PercentBase};

    const AREA: Frame = Frame {
        x: 100.0,
        y: 50.0,
        width: 70.0,
        height: 40.0,
    };

    fn percent(percent: f32) -> LengthPercent {
        LengthPercent::new(Length::ZERO, percent, PercentBase::PaddingRectangle)
    }

    fn tiles(repeat: BackgroundRepeat, x: LengthPercent, y: LengthPercent) -> Option<Tiles> {
        let background = Background {
            repeat,
            position_horizontal: x,
            position_vertical: y,
            ..Background::default()
        };
        let size = (Length::from_pt(20.0), Length::from_pt(10.0));
        Tiles::of(&background, AREA, size)
    }

    /// 50% of 70 - 20 and 100% of 40 - 10
    #[test]
    fn a_percentage_is_of_the_room_that_is_left() {
        let found = tiles(BackgroundRepeat::NoRepeat, percent(50.0), percent(100.0));
        let expected = Tiles {
            area: Frame::new(125.0, 80.0, 20.0, 10.0),
            first: Frame::new(125.0, 80.0, 20.0, 10.0),
            columns: 1,
            rows: 1,
        };
        assert_eq!(found, Some(expected));
        assert!(expected.is_inside());
    }

    /// One image is at 25pt. Before it are those at 5 and -15; the last one begins at 65.
    #[test]
    fn repeated_images_begin_before_the_area() {
        let found = tiles(
            BackgroundRepeat::RepeatX,
            percent(50.0),
            LengthPercent::ZERO,
        );
        let expected = Tiles {
            // One row
            area: Frame::new(100.0, 50.0, 70.0, 10.0),
            first: Frame::new(85.0, 50.0, 20.0, 10.0),
            columns: 5,
            rows: 1,
        };
        assert_eq!(found, Some(expected));
        let found = tiles(
            BackgroundRepeat::Repeat,
            LengthPercent::ZERO,
            LengthPercent::fixed(Length::from_pt(-3.0)),
        );
        let found = found.map(|tiles| (tiles.first.x, tiles.first.y, tiles.columns, tiles.rows));
        // Down from -3 to 37 are four images, and there is one more until 40.
        assert_eq!(found, Some((100.0, 47.0, 4, 5)));
        let found = tiles(BackgroundRepeat::RepeatY, percent(0.0), percent(0.0));
        assert_eq!(
            found.map(|t| (t.first.y, t.columns, t.rows)),
            Some((50.0, 1, 4))
        );
    }

    #[test]
    fn an_image_outside_of_the_area_is_none() {
        for (x, y) in [(70.0, 0.0), (-20.0, 0.0), (0.0, 40.0), (0.0, -10.0)] {
            let [x, y] = [x, y].map(|at| LengthPercent::fixed(Length::from_pt(at)));
            assert_eq!(tiles(BackgroundRepeat::NoRepeat, x, y), None);
        }
        let partly = LengthPercent::fixed(Length::from_pt(-19.0));
        let found = tiles(BackgroundRepeat::NoRepeat, partly, LengthPercent::ZERO);
        assert!(!found.expect("test: an image").is_inside());
    }
}
