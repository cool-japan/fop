//! The images of a job, loaded once and decoded on demand

use super::{decode, svg, ColorModel, ImageError, ImageFormat, ImageInfo, Raster};
use crate::resolver::{ResourceError, ResourceKind, ResourceRequest, ResourceResolver};
use crate::uri::{uri_specification, Uri};
use fop_context::{Context, Event, Location, Resource, Severity, StopReason};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Names an image in the [`ImageStore`] that has returned it
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ImageId(u32);

/// Settings of an [`ImageStore`]
///
/// The limits for one image are in the [`Limits`](fop_context::Limits) of the job.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ImageStoreOptions {
    /// Bytes of decoded images to keep for the next use: 128 MiB at first. An
    /// image that is larger alone is decoded every time.
    pub cache_bytes: usize,
    /// The resolution of images that do not have one, in dots per inch: 72 at first.
    /// It is the `source-resolution` of the configuration.
    pub default_dpi: f64,
}

impl Default for ImageStoreOptions {
    fn default() -> Self {
        Self {
            cache_bytes: 128 * 1024 * 1024,
            default_dpi: 72.0,
        }
    }
}

impl ImageStoreOptions {
    /// Sets [`Self::cache_bytes`]
    #[must_use]
    pub fn with_cache_bytes(mut self, bytes: usize) -> Self {
        self.cache_bytes = bytes;
        self
    }

    /// Sets [`Self::default_dpi`]
    #[must_use]
    pub fn with_default_dpi(mut self, dpi: f64) -> Self {
        self.default_dpi = dpi;
        self
    }
}

/// A JPEG image that a PDF can contain as it is, with the filter `DCTDecode`
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct JpegStream {
    /// The whole file
    pub data: Arc<[u8]>,
    /// The colours of the decoded picture: grey, RGB or CMYK
    pub color: ColorModel,
    /// Whether the values are stored inverted, as Adobe does for CMYK. The PDF
    /// then needs `/Decode [1 0 1 0 1 0 1 0]`. This is about the file only: the
    /// samples of a [`Raster`] are never inverted.
    pub inverted: bool,
    /// The value for `/ColorTransform` in the parameters of the filter, where a
    /// reader of the PDF would otherwise convert the colours wrongly
    pub color_transform: Option<u8>,
    /// The ICC profile, if it is one for these colours
    pub icc: Option<Arc<[u8]>>,
}

/// The images of a job
///
/// Loading an image reads only what layout needs. Its pixels are decoded when they
/// are asked for, and kept for the next time as long as there is room. The same
/// URI and the same content give the same [`ImageId`], so that an output can
/// contain a picture once.
///
/// A problem with an image is reported as one event, however often the image is
/// used, and every use gets the error. All methods can be called from several
/// threads at once.
///
/// A store is for one job: it keeps the content of all its images, and does not
/// ask again for one that could not be loaded.
///
/// ```
/// use fop_context::Context;
/// use fop_resources::{AccessPolicy, ImageStore, ImageStoreOptions, PolicyResolver};
/// use std::sync::Arc;
///
/// let resolver = PolicyResolver::new(&AccessPolicy::deny_all(), [])?;
/// let images = ImageStore::new(Arc::new(resolver), ImageStoreOptions::default());
/// let context = Context::default();
///
/// // Two white pixels
/// let src = "url('data:image/gif;base64,R0lGODlhAgABAIAAAP///wAAACwAAAAAAgABAAACAoRRADs=')";
/// let id = images.load(&context, None, src)?;
/// let info = images.info(id).ok_or("no image")?;
/// assert_eq!((info.width, info.height), (2, 1));
/// # #[cfg(feature = "gif")]
/// assert_eq!(images.decode(&context, id)?.alpha, None);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub struct ImageStore {
    resolver: Arc<dyn ResourceResolver>,
    /// The results of loading, by the hash of the URI
    loaded: Mutex<HashMap<Hash, Arc<Slot>>>,
    images: Mutex<Images>,
    rasters: Mutex<RasterCache>,
    default_dpi: f64,
}

type Hash = [u8; 32];

/// The result for one URI, once there is one. It stays locked while the image is
/// loaded, so that other threads wait instead of loading it too.
type Slot = Mutex<Option<Result<ImageId, ImageError>>>;

#[derive(Default)]
struct Images {
    entries: Vec<Arc<Entry>>,
    by_content: HashMap<Hash, ImageId>,
}

struct Entry {
    info: Arc<ImageInfo>,
    source: Arc<[u8]>,
    /// What the references in an SVG image are relative to
    base: Option<Uri>,
    subject: Subject,
    /// Where the document uses it first
    place: Option<Location>,
    /// Why the image cannot be decoded, once that is known. It stays locked while
    /// the image is decoded.
    failure: Mutex<Option<ImageError>>,
}

impl Entry {
    /// Reports a problem that is found after loading, with the place where the document uses
    /// the image first.
    fn report<T>(&self, ctx: &Context, error: ImageError) -> Result<T, ImageError> {
        match self.place {
            Some(place) => report(&ctx.at(place), &self.subject, error),
            None => report(ctx, &self.subject, error),
        }
    }
}

impl ImageStore {
    /// A store without images, which loads them with `resolver`
    ///
    /// The resolver has to apply the access policy, see
    /// [`PolicyResolver`](crate::PolicyResolver).
    #[must_use]
    pub fn new(resolver: Arc<dyn ResourceResolver>, options: ImageStoreOptions) -> Self {
        Self {
            resolver,
            loaded: Mutex::default(),
            images: Mutex::default(),
            rasters: Mutex::new(RasterCache::new(options.cache_bytes)),
            default_dpi: options.default_dpi,
        }
    }

    /// The resolution for [`ImageInfo::intrinsic_size`]
    #[must_use]
    pub fn default_dpi(&self) -> f64 {
        self.default_dpi
    }

    /// Loads an image and reads its header
    ///
    /// `src` is a URI with or without `url(...)`. If it is relative, `base` is what
    /// it is relative to, see [`Uri::base_for`].
    ///
    /// # Errors
    ///
    /// If the image cannot be loaded or recognised. The first time, this is
    /// reported as an event with the severity `Error`. [`ImageError::Stopped`]
    /// means that the whole job has to stop.
    pub fn load(
        &self,
        ctx: &Context,
        base: Option<&Uri>,
        src: &str,
    ) -> Result<ImageId, ImageError> {
        let src = uri_specification(src);
        let uri = Uri::resolve(base, src).map(|uri| uri.without_fragment());
        let key = hash(match &uri {
            Ok(uri) => uri.as_str().as_bytes(),
            // An absolute URI is never equal to a reference that has no base.
            Err(_) => src.as_bytes(),
        });
        let slot = Arc::clone(lock(&self.loaded).entry(key).or_default());
        let mut result = lock(&slot);
        if let Some(result) = &*result {
            return result.clone();
        }

        let subject = Subject::of(uri.as_ref().ok(), src);
        let loaded = uri
            .map_err(|error| ResourceError::from(error).into())
            .and_then(|uri| {
                let bytes = self.fetch(ctx, &uri)?;
                // Nothing is relative to a data URI.
                let base = Some(&uri).filter(|uri| uri.scheme() != "data");
                self.add(ctx, bytes, base, &subject)
            });
        if let Err(ImageError::Stopped(_)) = loaded {
            return loaded;
        }
        *result = Some(loaded.clone());
        drop(result);
        loaded.or_else(|error| report(ctx, &subject, error))
    }

    /// Adds an image whose content the caller has
    ///
    /// # Errors
    ///
    /// Like [`Self::load`]. This also reports an event.
    pub fn insert(&self, ctx: &Context, bytes: Arc<[u8]>) -> Result<ImageId, ImageError> {
        self.insert_at(ctx, bytes, None)
    }

    /// Adds an image like [`Self::insert`], for example of `fo:instream-foreign-object`.
    /// The references in an SVG image are relative to `base`.
    ///
    /// # Errors
    ///
    /// Those of [`Self::insert`]
    pub fn insert_at(
        &self,
        ctx: &Context,
        bytes: Arc<[u8]>,
        base: Option<&Uri>,
    ) -> Result<ImageId, ImageError> {
        let subject = Subject {
            parameter: "image",
            value: format!("{} bytes, sha256 {}", bytes.len(), short(&hash(&bytes))),
            source: None,
            name: "from the caller".into(),
        };
        check_bytes(ctx, &bytes)
            .and_then(|()| self.add(ctx, bytes, base, &subject))
            .or_else(|error| report(ctx, &subject, error))
    }

    fn fetch(&self, ctx: &Context, uri: &Uri) -> Result<Arc<[u8]>, ImageError> {
        // The size is not known yet. This only asks whether to go on.
        ctx.charge(Resource::ResourceBytes, 0)?;
        let data = self.resolver.resolve(&ResourceRequest {
            uri,
            kind: ResourceKind::Image,
            max_bytes: ctx.limits().max_resource_bytes.unwrap_or(u64::MAX),
        })?;
        // A resolver of the caller may not care about the limit.
        check_bytes(ctx, &data.bytes)?;
        Ok(data.bytes)
    }

    /// Reads the header, unless the store has the same content already.
    fn add(
        &self,
        ctx: &Context,
        source: Arc<[u8]>,
        base: Option<&Uri>,
        subject: &Subject,
    ) -> Result<ImageId, ImageError> {
        let maximum = ctx.limits().max_resource_bytes.unwrap_or(u64::MAX);
        let source = svg::normalize(source, maximum)?;
        // Equal SVG images in two places can have other pictures in them.
        let is_svg = ImageFormat::detect(&source) == ImageFormat::Svg;
        let base = base.filter(|_| is_svg);
        let content = match base {
            Some(base) => hash(&[&hash(&source), base.as_str().as_bytes()].concat()),
            None => hash(&source),
        };
        if let Some(&id) = lock(&self.images).by_content.get(&content) {
            return Ok(id);
        }
        let entry = Entry {
            info: Arc::new(decode::probe(&source)?),
            source,
            base: base.cloned(),
            subject: subject.clone(),
            place: ctx.place(),
            failure: Mutex::default(),
        };
        let mut images = lock(&self.images);
        // Another thread may have been faster.
        if let Some(&id) = images.by_content.get(&content) {
            return Ok(id);
        }
        // More images than this do not fit into any memory.
        let id = ImageId(u32::try_from(images.entries.len()).unwrap_or(u32::MAX));
        images.entries.push(Arc::new(entry));
        images.by_content.insert(content, id);
        Ok(id)
    }

    fn entry(&self, id: ImageId) -> Option<Arc<Entry>> {
        lock(&self.images).entries.get(id.0 as usize).cloned()
    }

    /// What is known about an image, or `None` if the id is from another store
    #[must_use]
    pub fn info(&self, id: ImageId) -> Option<Arc<ImageInfo>> {
        Some(Arc::clone(&self.entry(id)?.info))
    }

    /// The file as it was loaded. An SVG image is unpacked and in UTF-8.
    #[must_use]
    pub fn source(&self, id: ImageId) -> Option<Arc<[u8]>> {
        Some(Arc::clone(&self.entry(id)?.source))
    }

    /// What the references in an SVG image are relative to, if that is known
    #[must_use]
    pub fn base(&self, id: ImageId) -> Option<Uri> {
        self.entry(id)?.base.clone()
    }

    /// Where the document uses the image first, if that is known: the place of the
    /// context that it was loaded with, see [`Context::at`]
    #[must_use]
    pub fn place(&self, id: ImageId) -> Option<Location> {
        self.entry(id)?.place
    }

    /// Reports that an image cannot be shown for a reason that its renderer has found,
    /// and returns the error. All problems of one image look alike so.
    ///
    /// # Errors
    ///
    /// Always; [`ImageError::Stopped`] means that the whole job has to stop.
    pub fn refuse<T>(
        &self,
        ctx: &Context,
        id: ImageId,
        error: ImageError,
    ) -> Result<T, ImageError> {
        let entry = self.entry(id).ok_or(ImageError::UnknownId)?;
        entry.report(ctx, error)
    }

    /// The image as a PDF can contain it without decoding
    ///
    /// `None` for all formats except JPEG, and for JPEG images that a reader of the
    /// PDF may not be able to decode: arithmetic coding, lossless coding, more than
    /// 8 bits, or a file without its end. They have to be decoded.
    ///
    /// # Errors
    ///
    /// If the image has too many pixels, as with [`Self::decode`]: nothing is decoded here,
    /// but by the program that shows the document.
    pub fn jpeg_stream(
        &self,
        ctx: &Context,
        id: ImageId,
    ) -> Result<Option<JpegStream>, ImageError> {
        let entry = self.entry(id).ok_or(ImageError::UnknownId)?;
        if entry.info.jpeg.is_none() {
            return Ok(None);
        }
        match check_pixels(ctx, &entry.info) {
            Ok(()) => Ok(decode::jpeg_stream(&entry.source)),
            // This refuses it as well, and reports it once.
            Err(ImageError::TooLarge { .. }) => self.decode(ctx, id).map(|_| None),
            Err(error) => Err(error),
        }
    }

    /// Whether an image can be shown as far as its header tells: it must not have more pixels
    /// than the limit. SVG images have none.
    ///
    /// # Errors
    ///
    /// Those of [`Self::decode`] about the size, which are reported once
    pub fn admit(&self, ctx: &Context, id: ImageId) -> Result<(), ImageError> {
        let entry = self.entry(id).ok_or(ImageError::UnknownId)?;
        if entry.info.format == ImageFormat::Svg {
            return Ok(());
        }
        let mut failure = lock(&entry.failure);
        if let Some(error) = &*failure {
            return Err(error.clone());
        }
        match check_pixels(ctx, &entry.info) {
            Ok(()) => Ok(()),
            Err(error @ ImageError::Stopped(_)) => Err(error),
            Err(error) => {
                *failure = Some(error.clone());
                drop(failure);
                entry.report(ctx, error)
            }
        }
    }

    /// Decodes the pixels, or returns those of an earlier call
    ///
    /// # Errors
    ///
    /// If the image is damaged or has too many pixels. The first time, this is
    /// reported as an event. [`ImageError::Stopped`] means that the whole job has
    /// to stop.
    pub fn decode(&self, ctx: &Context, id: ImageId) -> Result<Arc<Raster>, ImageError> {
        let entry = self.entry(id).ok_or(ImageError::UnknownId)?;
        let mut failure = lock(&entry.failure);
        if let Some(error) = &*failure {
            return Err(error.clone());
        }
        if let Some(raster) = lock(&self.rasters).get(id) {
            return Ok(raster);
        }
        let decoded = check_pixels(ctx, &entry.info)
            .and_then(|()| decode::decode(entry.info.format, &entry.source));
        match decoded {
            Ok(raster) => {
                let raster = Arc::new(raster);
                lock(&self.rasters).insert(id, &raster);
                Ok(raster)
            }
            Err(error @ ImageError::Stopped(_)) => Err(error),
            Err(error) => {
                *failure = Some(error.clone());
                drop(failure);
                entry.report(ctx, error)
            }
        }
    }
}

impl fmt::Debug for ImageStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImageStore")
            .field("images", &lock(&self.images).entries.len())
            .field("decoded_bytes", &lock(&self.rasters).bytes)
            .finish_non_exhaustive()
    }
}

/// What is protected here is complete at every moment, also after a panic of
/// another thread.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn hash(bytes: &[u8]) -> Hash {
    Sha256::digest(bytes).into()
}

/// Enough of a hash to tell the images of a document apart
fn short(hash: &Hash) -> String {
    hash[..6].iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The limits for one object fail alone, so they are an error of this image.
fn check_bytes(ctx: &Context, bytes: &[u8]) -> Result<(), ImageError> {
    match ctx.charge(Resource::ResourceBytes, bytes.len() as u64) {
        Err(StopReason::LimitExceeded {
            resource: Resource::ResourceBytes,
            maximum,
        }) => Err(ResourceError::TooLarge { maximum }.into()),
        result => Ok(result?),
    }
}

fn check_pixels(ctx: &Context, info: &ImageInfo) -> Result<(), ImageError> {
    let too_large = |maximum| {
        Err(ImageError::TooLarge {
            width: info.width,
            height: info.height,
            maximum,
        })
    };
    match ctx.charge(Resource::ImagePixels, info.pixels()) {
        Err(StopReason::LimitExceeded {
            resource: Resource::ImagePixels,
            maximum,
        }) => too_large(maximum),
        Ok(()) if info.pixels() > decode::MAX_PIXELS => too_large(decode::MAX_PIXELS),
        result => Ok(result?),
    }
}

/// What an event is about
#[derive(Clone)]
struct Subject {
    /// The first parameter of the event, which tells the images apart
    parameter: &'static str,
    value: String,
    /// The value of `src`, if the first parameter is not equal to it
    source: Option<String>,
    /// For the message, without a path
    name: String,
}

impl Subject {
    /// The longest text for a parameter, in characters
    const MAX_LENGTH: usize = 512;

    /// `uri` is `None` if `src` cannot be made into a URI.
    fn of(uri: Option<&Uri>, src: &str) -> Self {
        let resolved = uri.map_or(src, Uri::as_str);
        if uri.is_some_and(|uri| uri.scheme() == "data") {
            let media_type = resolved.split([',', ';']).next().unwrap_or_default();
            let media_type: String = media_type.chars().take(64).collect();
            let value = format!(
                "{media_type}, {} characters, sha256 {}",
                resolved.len(),
                short(&hash(resolved.as_bytes()))
            );
            return Self {
                parameter: "uri",
                name: value.clone(),
                value,
                source: None,
            };
        }
        let file = uri.filter(|uri| uri.scheme() == "file");
        let is_path = file.is_some() || uri.is_none() && src.starts_with(['/', '\\']);
        if !is_path {
            let value = Self::shorten(resolved);
            return Self {
                parameter: "uri",
                name: value.clone(),
                source: (value != src).then(|| Self::shorten(src)),
                value,
            };
        }
        let path = file
            .and_then(|uri| uri.to_file_path().ok())
            .map_or_else(|| src.to_string(), |path| path.display().to_string());
        let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
        Self {
            parameter: "path",
            name: Self::shorten(name),
            value: Self::shorten(&path),
            source: None,
        }
    }

    /// Long texts keep their beginning, and a hash that tells them apart.
    fn shorten(text: &str) -> String {
        match text.char_indices().nth(Self::MAX_LENGTH) {
            Some((end, _)) => {
                let hash = short(&hash(text.as_bytes()));
                format!("{}... (sha256 {hash})", &text[..end])
            }
            None => text.to_string(),
        }
    }
}

/// Tells the user about an error, and returns it. If this stops the job, the
/// reason is returned instead.
fn report<T>(ctx: &Context, subject: &Subject, error: ImageError) -> Result<T, ImageError> {
    if let Some(id) = error.event_id() {
        let message = format!("the image {} cannot be shown: {error}", subject.name);
        let mut event = Event::new(id, Severity::Error, message)
            .with_param(subject.parameter, subject.value.as_str());
        if let Some(source) = &subject.source {
            event = event.with_param("src", source.as_str());
        }
        ctx.report(event)?;
    }
    Err(error)
}

/// Decoded images, of which those that were used last are kept
struct RasterCache {
    maximum: usize,
    bytes: usize,
    uses: u64,
    rasters: HashMap<ImageId, (u64, Arc<Raster>)>,
    /// By the number of the last use
    order: BTreeMap<u64, ImageId>,
}

impl RasterCache {
    fn new(maximum: usize) -> Self {
        Self {
            maximum,
            bytes: 0,
            uses: 0,
            rasters: HashMap::new(),
            order: BTreeMap::new(),
        }
    }

    fn get(&mut self, id: ImageId) -> Option<Arc<Raster>> {
        let (last_use, raster) = self.rasters.get_mut(&id)?;
        self.order.remove(last_use);
        self.uses += 1;
        *last_use = self.uses;
        self.order.insert(self.uses, id);
        Some(Arc::clone(raster))
    }

    /// `id` is not in the cache.
    fn insert(&mut self, id: ImageId, raster: &Arc<Raster>) {
        let size = raster.byte_len();
        if size > self.maximum {
            return;
        }
        while self.bytes > self.maximum - size {
            let Some((_, oldest)) = self.order.pop_first() else {
                break;
            };
            if let Some((_, raster)) = self.rasters.remove(&oldest) {
                self.bytes -= raster.byte_len();
            }
        }
        self.uses += 1;
        self.bytes += size;
        self.order.insert(self.uses, id);
        self.rasters.insert(id, (self.uses, Arc::clone(raster)));
    }
}

#[cfg(test)]
mod tests;
