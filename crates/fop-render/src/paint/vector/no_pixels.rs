//! Without the feature `raster` nothing can become pixels.

use super::replay::Replay;
use super::{Filtered, Note, Op};
use crate::engine::Conversion;
use crate::paint::{Frame, Matrix};
use fop_resources::ImageId;
use fop_types::Result;

pub(super) const ARE_POSSIBLE: bool = false;

#[derive(Debug, Default)]
pub(super) struct Pixels {
    /// To tell the user about the image that is painted
    pub notes: Vec<Note>,
}

impl Pixels {
    pub fn begin(&mut self) {
        self.notes.clear();
    }

    pub fn of_ops(
        &mut self,
        _: &Conversion,
        _: &[Op],
        request: &Request,
    ) -> Result<Option<ImageId>> {
        let Request {
            number,
            matrix,
            area,
            resolution,
        } = request;
        log::debug!("no pixels for {number}: {area:?} with {matrix:?} at {resolution}");
        Ok(None)
    }

    pub fn note(&mut self, note: Note) {
        if !self.notes.contains(&note) {
            self.notes.push(note);
        }
    }
}

/// What is wanted
#[derive(Debug)]
pub(super) struct Request {
    pub number: u64,
    pub matrix: Matrix,
    pub area: Frame,
    /// For a point
    pub resolution: f64,
}

impl Replay<'_> {
    pub(super) fn filtered(
        &mut self,
        filtered: &Filtered,
        _: (Matrix, Matrix),
        _: f64,
    ) -> Result<Option<(ImageId, Matrix)>> {
        let (number, images) = (filtered.number, filtered.images.len());
        log::debug!("no pixels for the filter {number} with {images} images");
        Ok(None)
    }
}
