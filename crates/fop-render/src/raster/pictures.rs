//! The pictures of a document as pixels for the page.

use super::canvas::Canvas;
use crate::engine::Conversion;
use crate::image_pixels::{shown, turn, DocumentImages, LoadedImage, Pixels};
use crate::paint::{Frame, Tiles};
use fop_context::Context;
use fop_resources::{ImageId, Orientation, Raster};
use fop_types::{FopError, Result};
use std::collections::HashMap;
use std::sync::Arc;
use tiny_skia::{IntSize, Pixmap, Transform};

/// Pictures stay for the next page as long as they need no more bytes than this
/// together. The one in use does not count.
const CACHE_BYTES: usize = 64 << 20;

/// Where a picture comes from
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum File<'a> {
    /// The file in the area tree
    Bytes(&'a [u8]),
    /// One that layout has loaded
    Id(ImageId),
}

/// The pictures that were painted lately. Equal ones are decoded once.
#[derive(Debug)]
pub(super) struct Pictures<'a> {
    context: Context,
    /// Those of the conversion
    loaded: Option<DocumentImages>,
    /// Its number for each file. `None` if it cannot be shown, which is reported.
    known: HashMap<File<'a>, Option<Picture>>,
    ready: HashMap<(usize, Reduction), Ready>,
    bytes: usize,
    /// Most bytes of `ready`
    maximum: usize,
    /// Counts the uses
    clock: u64,
}

/// What stays known of a picture
#[derive(Debug, Clone, Copy)]
struct Picture {
    number: usize,
    size: (u32, u32),
    orientation: Orientation,
}

/// How many pixels across and down become one
type Reduction = (u32, u32);

#[derive(Debug)]
struct Ready {
    pixmap: Arc<Pixmap>,
    last_use: u64,
}

/// A picture, the way from the unit square to the page, and the pixels for it
type Prepared = (Picture, Transform, Reduction, Arc<Pixmap>);

impl<'a> Pictures<'a> {
    /// Problems become events of this context, whose limits hold for the files.
    pub fn new(context: Context) -> Self {
        Self {
            context,
            loaded: None,
            known: HashMap::new(),
            ready: HashMap::new(),
            bytes: 0,
            maximum: CACHE_BYTES,
            clock: 0,
        }
    }

    /// For [`File::Id`]
    pub fn of(conversion: &Conversion) -> Self {
        Self {
            loaded: Some(DocumentImages::of(conversion)),
            ..Self::new(conversion.context().clone())
        }
    }

    /// Paints a picture, stretched to the frame. One that cannot be decoded is reported
    /// and left out.
    ///
    /// # Errors
    ///
    /// Whatever has to end the job
    pub fn paint(&mut self, file: File<'a>, frame: Frame, canvas: &mut Canvas) -> Result<()> {
        if let Some((picture, onto, reduction, pixmap)) = self.prepare(file, frame, canvas)? {
            paint_reduced(&pixmap, (picture.size, reduction), onto, canvas);
        }
        Ok(())
    }

    /// Paints a picture side by side.
    ///
    /// # Errors
    ///
    /// Those of [`Self::paint`]
    pub fn paint_tiles(
        &mut self,
        file: File<'a>,
        tiles: &Tiles,
        canvas: &mut Canvas,
    ) -> Result<()> {
        if let Some((.., onto, _, pixmap)) = self.prepare(file, tiles.first, canvas)? {
            // The last pixels of a reduced picture may stand for fewer than the others. They
            // get the same room, because the next picture has to follow at once.
            let (columns, rows) = (pixmap.width() as f32, pixmap.height() as f32);
            let place = onto.pre_scale(1.0 / columns, 1.0 / rows);
            canvas.tiles(pixmap.as_ref().as_ref(), tiles.area, place);
        }
        Ok(())
    }

    /// What has to be known to paint a picture in this frame
    fn prepare(
        &mut self,
        file: File<'a>,
        frame: Frame,
        canvas: &Canvas,
    ) -> Result<Option<Prepared>> {
        let picture = match self.known.get(&file) {
            Some(picture) => *picture,
            None => {
                let number = self.known.len();
                let picture = shown(self.open(file))?;
                let picture = picture.map(|(size, orientation)| Picture {
                    number,
                    size,
                    orientation,
                });
                self.known.insert(file, picture);
                picture
            }
        };
        let Some(picture) = picture else {
            return Ok(None);
        };
        let onto = canvas
            .placed((frame.x, frame.y), (frame.width, frame.height))
            .pre_concat(turned(picture.orientation));
        let reduction = reduction(picture.size, onto);
        let pixmap = self.pixmap(file, picture, reduction)?;
        Ok(pixmap.map(|pixmap| (picture, onto, reduction, pixmap)))
    }

    /// Calls `with` for the images that have this one.
    fn load<T>(
        &self,
        file: File<'_>,
        with: impl FnOnce(&DocumentImages, &LoadedImage) -> Result<T>,
    ) -> Result<T> {
        match (file, &self.loaded) {
            (File::Bytes(file), _) => {
                // The store ends here, because it would keep a copy of the file.
                let images = DocumentImages::new(self.context.clone());
                with(&images, &images.load(file)?)
            }
            (File::Id(id), Some(images)) => with(images, &images.get(id)?),
            (File::Id(id), None) => Err(FopError::Image(format!(
                "there is no store with the image {id:?}"
            ))),
        }
    }

    /// Size and orientation of the stored picture
    fn open(&self, file: File<'_>) -> Result<((u32, u32), Orientation)> {
        self.load(file, |_, image| {
            let info = &image.info;
            Ok(((info.width, info.height), info.orientation))
        })
    }

    fn pixmap(
        &mut self,
        file: File<'a>,
        picture: Picture,
        reduction: Reduction,
    ) -> Result<Option<Arc<Pixmap>>> {
        self.clock += 1;
        let key = (picture.number, reduction);
        if let Some(ready) = self.ready.get_mut(&key) {
            ready.last_use = self.clock;
            return Ok(Some(Arc::clone(&ready.pixmap)));
        }
        let Some(raster) = shown(self.load(file, |images, image| images.decode(image)))? else {
            self.known.insert(file, None);
            return Ok(None);
        };
        let pixmap = Arc::new(reduced(pixmap(&raster)?, reduction)?);
        while self.bytes > self.maximum.saturating_sub(pixmap.data().len()) {
            let oldest = self.ready.iter().min_by_key(|(_, ready)| ready.last_use);
            let Some(key) = oldest.map(|(key, _)| *key) else {
                break;
            };
            if let Some(ready) = self.ready.remove(&key) {
                self.bytes -= ready.pixmap.data().len();
            }
        }
        if pixmap.data().len() <= self.maximum {
            self.bytes += pixmap.data().len();
            let ready = Ready {
                pixmap: Arc::clone(&pixmap),
                last_use: self.clock,
            };
            self.ready.insert(key, ready);
        }
        Ok(Some(pixmap))
    }
}

/// Paints a picture onto what `onto` makes of the unit square.
pub(super) fn paint(pixmap: Pixmap, onto: Transform, canvas: &mut Canvas) -> Result<()> {
    let size = (pixmap.width(), pixmap.height());
    let reduction = reduction(size, onto);
    paint_reduced(
        &reduced(pixmap, reduction)?,
        (size, reduction),
        onto,
        canvas,
    );
    Ok(())
}

fn paint_reduced(
    pixmap: &Pixmap,
    ((width, height), (across, down)): ((u32, u32), Reduction),
    onto: Transform,
    canvas: &mut Canvas,
) {
    // A pixel of the reduced picture stands for some of the stored one, whose width need
    // not be a multiple of them.
    let (columns, rows) = (width as f32 / across as f32, height as f32 / down as f32);
    let place = onto.pre_scale(1.0 / columns, 1.0 / rows);
    canvas.picture(pixmap.as_ref(), (columns, rows), place);
}

fn turned(orientation: Orientation) -> Transform {
    let [a, b, c, d, e, f] = turn(orientation).map(|value| value as f32);
    Transform::from_row(a, b, c, d, e, f)
}

/// How many pixels of a picture come on one of the page, if that is two or more. The
/// filters of the painter look at 4 x 4 pixels only, so fine lines would come and go.
///
/// `onto` maps the unit square to the page.
fn reduction((width, height): (u32, u32), onto: Transform) -> Reduction {
    let factor = |stored: u32, shown: f32| {
        let factor = stored as f32 / shown;
        if factor >= 2.0 {
            // Up to all of them
            factor.min(stored as f32) as u32
        } else {
            1
        }
    };
    // The picture can be turned by 90 degrees.
    let across = onto.sx.hypot(onto.ky);
    let down = onto.kx.hypot(onto.sy);
    (factor(width, across), factor(height, down))
}

/// Means of blocks of pixels. The last block of a row or column can be smaller.
fn reduced(pixmap: Pixmap, (across, down): Reduction) -> Result<Pixmap> {
    if (across, down) == (1, 1) {
        return Ok(pixmap);
    }
    let (width, height) = (pixmap.width(), pixmap.height());
    let (columns, rows) = (width.div_ceil(across), height.div_ceil(down));
    let mut samples = Vec::with_capacity(columns as usize * rows as usize * 4);
    let row_bytes = width as usize * 4;
    let mut sums = vec![[0_u64; 4]; columns as usize];
    for block in pixmap.data().chunks(row_bytes * down as usize) {
        sums.fill([0; 4]);
        for row in block.chunks_exact(row_bytes) {
            for (sum, pixels) in sums.iter_mut().zip(row.chunks(across as usize * 4)) {
                for pixel in pixels.chunks_exact(4) {
                    for (sum, &sample) in sum.iter_mut().zip(pixel) {
                        *sum += u64::from(sample);
                    }
                }
            }
        }
        let lines = (block.len() / row_bytes) as u64;
        for (column, sum) in (0..columns).zip(&sums) {
            let pixels = u64::from(across.min(width - column * across)) * lines;
            // The mean of premultiplied colours is not above that of alpha.
            samples.extend(sum.map(|sum| ((sum + pixels / 2) / pixels) as u8));
        }
    }
    from_samples(samples, (columns, rows))
}

fn from_samples(samples: Vec<u8>, (width, height): (u32, u32)) -> Result<Pixmap> {
    let size = IntSize::from_wh(width, height);
    size.and_then(|size| Pixmap::from_vec(samples, size))
        .ok_or_else(|| FopError::Generic("an image has the wrong number of samples".to_string()))
}

/// The picture with its colours multiplied by alpha, as the painter needs it
pub(super) fn pixmap(raster: &Raster) -> Result<Pixmap> {
    let pixels = Pixels::colors(raster)?.without_inks();
    let mut samples = Vec::with_capacity(raster.width as usize * raster.height as usize * 4);
    match pixels.channels {
        1 => samples.extend(
            pixels
                .samples
                .iter()
                .flat_map(|&light| [light, light, light, 255]),
        ),
        _ => {
            let pixels = pixels.samples.chunks_exact(3);
            samples.extend(pixels.flat_map(|p| [p[0], p[1], p[2], 255]));
        }
    }
    if let Some(alpha) = &raster.alpha {
        for (pixel, &alpha) in samples.chunks_exact_mut(4).zip(alpha) {
            for sample in pixel.iter_mut() {
                *sample = ((u32::from(*sample) * u32::from(alpha) + 127) / 255) as u8;
            }
        }
    }
    from_samples(samples, (raster.width, raster.height))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image_pixels::tests::png_file;
    use fop_context::CollectSink;
    use oxiarc_png::{BitDepth, ColorType};
    use std::sync::Arc;

    /// A gray picture
    fn file((width, height): (u32, u32), samples: &[u8]) -> Vec<u8> {
        let (color, depth) = (ColorType::Grayscale, BitDepth::Eight);
        png_file((width, height), color, depth, None, samples)
    }

    fn canvas() -> Canvas {
        Canvas::new((20, 20), (20.0, 20.0)).expect("test: canvas")
    }

    const FRAME: Frame = Frame {
        x: 0.0,
        y: 0.0,
        width: 20.0,
        height: 20.0,
    };

    #[test]
    fn pictures_are_reduced_by_whole_numbers() {
        let onto = |across, down| Transform::from_scale(across, down);
        assert_eq!(reduction((100, 100), onto(100.0, 51.0)), (1, 1));
        assert_eq!(reduction((100, 90), onto(50.0, 30.0)), (2, 3));
        // On its side: the 100 columns go down.
        let turned = onto(10.0, 50.0).pre_concat(turned(Orientation::Rotate90));
        assert_eq!(reduction((100, 90), turned), (2, 9));
        assert_eq!(reduction((100, 90), onto(0.0, 0.001)), (100, 90));
        assert_eq!(reduction((100, 90), onto(f32::NAN, 1e30)), (1, 1));
    }

    /// Five columns in pairs: (0 + 10) / 2, (20 + 30) / 2 and 40 alone
    #[test]
    fn a_reduced_pixel_is_the_mean_of_its_block() {
        let gray = |value: u8| [value, value, value, 255];
        let rows = [[0, 10, 20, 30, 40], [2, 12, 22, 32, 42], [7, 7, 9, 9, 1]];
        let samples = rows.concat().into_iter().flat_map(gray).collect();
        let pixmap = from_samples(samples, (5, 3)).expect("test: picture");
        let reduced = reduced(pixmap, (2, 2)).expect("test: picture");
        assert_eq!((reduced.width(), reduced.height()), (3, 2));
        let expected = [6, 26, 41, 7, 9, 1].map(gray).concat();
        assert_eq!(reduced.data(), expected);
    }

    /// Lines of one pixel in black and white are gray when four of them become one.
    #[test]
    fn fine_lines_do_not_get_lost() {
        let samples: Vec<u8> = (0..80 * 80).map(|at| (at % 2) as u8 * 255).collect();
        let file = file((80, 80), &samples);
        let mut canvas = canvas();
        let mut pictures = Pictures::new(Context::default());
        pictures
            .paint(File::Bytes(&file), FRAME, &mut canvas)
            .expect("test");
        let page = canvas.finish().expect("test: page");
        for pixel in page.pixels() {
            assert_eq!((pixel.red(), pixel.alpha()), (128, 255));
        }
    }

    #[test]
    fn only_the_latest_pictures_stay() {
        let files: Vec<Vec<u8>> = (0..5).map(|gray| file((10, 10), &[gray; 100])).collect();
        let mut pictures = Pictures::new(Context::default());
        // Two of 10 x 10 pixels with 4 bytes each
        pictures.maximum = 900;
        let mut canvas = canvas();
        let numbers = |pictures: &Pictures<'_>| {
            let keys = pictures.ready.keys();
            let mut numbers: Vec<usize> = keys.map(|(number, _)| *number).collect();
            numbers.sort_unstable();
            numbers
        };
        for (at, expected) in [
            (0, vec![0]),
            (1, vec![0, 1]),
            (0, vec![0, 1]),
            (2, vec![0, 2]),
            (3, vec![2, 3]),
            (4, vec![3, 4]),
        ] {
            let result = pictures.paint(File::Bytes(&files[at]), FRAME, &mut canvas);
            result.expect("test: painted");
            assert_eq!(numbers(&pictures), expected);
            assert_eq!(pictures.bytes, 400 * expected.len());
        }
        // One that is too large to stay is painted all the same.
        pictures.maximum = 399;
        let last = file((10, 10), &[200; 100]);
        let mut pictures = Pictures {
            context: Context::default(),
            known: HashMap::new(),
            ready: HashMap::new(),
            ..pictures
        };
        pictures.bytes = 0;
        pictures
            .paint(File::Bytes(&last), FRAME, &mut canvas)
            .expect("test");
        assert_eq!((pictures.ready.len(), pictures.bytes), (0, 0));
        let page = canvas.finish().expect("test: page");
        assert_eq!(page.pixel(10, 10).map(|pixel| pixel.red()), Some(200));
    }

    /// The limit holds, the problem is reported once, and the page goes on.
    #[test]
    fn pictures_beyond_the_limit_are_left_out() {
        let sink = Arc::new(CollectSink::default());
        let mut limits = Context::default().limits().clone();
        limits.max_image_pixels = Some(99);
        let context = Context::builder().limits(limits);
        let context = context.sink(Arc::clone(&sink) as _).build();
        let mut pictures = Pictures::new(context.expect("test: context"));
        let large = file((10, 10), &[0; 100]);
        let small = file((11, 9), &[7; 99]);
        let mut canvas = canvas();
        for file in [&large, &large, &small] {
            pictures
                .paint(File::Bytes(file), FRAME, &mut canvas)
                .expect("test");
        }
        let page = canvas.finish().expect("test: page");
        assert_eq!(page.pixel(10, 10).map(|pixel| pixel.red()), Some(7));
        assert_eq!(sink.take().len(), 1);
    }
}
