use super::*;
use crate::image::decode::tests::{robustness::claiming_60000, samples};
use crate::image::ImageFormat;
use crate::resolver::ResourceData;
use crate::{events, AccessPolicy, MemoryResolver, PolicyResolver};
use fop_context::{CancelToken, CollectSink, EventPolicy, Limits};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Counts how often it is asked
struct Counting {
    inner: MemoryResolver,
    calls: AtomicUsize,
}

impl ResourceResolver for Counting {
    fn resolve(&self, request: &ResourceRequest<'_>) -> Result<ResourceData, ResourceError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        self.inner.resolve(request)
    }
}

struct Job {
    ctx: Context,
    events: Arc<CollectSink>,
    resolver: Arc<Counting>,
    images: ImageStore,
}

const BASE: &str = "http://example.org/doc/";

fn uri(text: &str) -> Uri {
    Uri::parse(text).expect("test: URI")
}

/// A job with these files below [`BASE`]
fn job_with(limits: Limits, options: ImageStoreOptions, files: &[(&str, Vec<u8>)]) -> Job {
    let mut inner = MemoryResolver::new();
    for (name, data) in files {
        let uri = uri(BASE).join(name).expect("test: URI");
        inner.insert(&uri, data.clone());
    }
    let resolver = Arc::new(Counting {
        inner,
        calls: AtomicUsize::new(0),
    });
    let events = Arc::new(CollectSink::default());
    let ctx = Context::builder()
        .limits(limits)
        .sink(Arc::clone(&events) as _)
        .build()
        .expect("test: context");
    Job {
        ctx,
        events,
        images: ImageStore::new(Arc::clone(&resolver) as _, options),
        resolver,
    }
}

fn job(files: &[(&str, Vec<u8>)]) -> Job {
    job_with(Limits::default(), ImageStoreOptions::default(), files)
}

impl Job {
    fn load(&self, src: &str) -> Result<ImageId, ImageError> {
        self.images.load(&self.ctx, Some(&uri(BASE)), src)
    }

    fn calls(&self) -> usize {
        self.resolver.calls.load(Ordering::Relaxed)
    }

    /// Name, first parameter and message of the only event
    fn only_event(&self) -> (EventIdText, String, String) {
        let mut events = self.events.take();
        assert_eq!(events.len(), 1, "{events:?}");
        let event = events.remove(0);
        assert_eq!(event.severity, Severity::Error);
        let (name, value) = event.params.first().expect("test: parameter");
        (event.id.as_str(), format!("{name}={value}"), event.message)
    }
}

type EventIdText = &'static str;

fn sample(name: &str) -> Vec<u8> {
    let found = samples().into_iter().find(|(n, _)| *n == name);
    found.expect("test: name of a sample").1
}

#[test]
fn one_id_for_the_same_picture() {
    let png = sample("RGBA PNG");
    let files = [
        ("a.png", png.clone()),
        ("b.png", png.clone()),
        ("c", sample("BMP")),
    ];
    let job = job(&files);
    let a = job.load("a.png").expect("test: load");
    assert_eq!(job.load("url('a.png')"), Ok(a));
    assert_eq!(job.load("x/../a.png#top"), Ok(a));
    assert_eq!(job.calls(), 1, "the same URI is loaded once");
    assert_eq!(job.load("b.png"), Ok(a), "the same content");
    assert_eq!(job.calls(), 2);
    assert_eq!(job.images.insert(&job.ctx, png.clone().into()), Ok(a));

    let c = job.load("c").expect("test: load");
    assert_ne!(a, c);
    assert_eq!(job.images.source(a).as_deref(), Some(&png[..]));
    let info = job.images.info(c).expect("test: info");
    assert_eq!((info.format, info.width), (ImageFormat::Bmp, 3));
    assert!(job.events.take().is_empty());
}

#[test]
fn a_missing_file_is_one_lookup_and_one_event() {
    let job = job(&[]);
    for _ in 0..1000 {
        assert_eq!(job.load("logo.png"), Err(ResourceError::NotFound.into()));
    }
    assert_eq!(job.calls(), 1);
    assert_eq!(job.ctx.summary().count(Severity::Error), 1);
    let (id, parameter, message) = job.only_event();
    assert_eq!(id, "resources.not-found");
    assert_eq!(parameter, "uri=http://example.org/doc/logo.png");
    assert_eq!(
        message,
        "the image http://example.org/doc/logo.png cannot be shown: the resource does not exist"
    );
    // Another file is another event.
    assert!(job.load("other.png").is_err());
    assert_eq!(job.events.take().len(), 1);
}

#[test]
fn formats_that_are_not_supported_have_an_event() {
    let webp = b"RIFF\x1a\0\0\0WEBPVP8L\x0d\0\0\0\x2f\0\0\0".to_vec();
    let text = b"this is no picture".to_vec();
    let cases = [
        ("a.webp", webp, "WebP images are not supported"),
        ("c.png", text, "the format of the image is not known"),
    ];
    for (name, data, reason) in cases {
        let job = job(&[(name, data)]);
        assert!(matches!(
            job.load(name),
            Err(ImageError::UnsupportedFormat(_))
        ));
        let (id, _, message) = job.only_event();
        assert_eq!(id, events::IMAGE_UNSUPPORTED_FORMAT.as_str());
        assert!(message.ends_with(&format!("cannot be shown: {reason}")));
    }
}

/// Renderers paint SVG images themselves, so the store has their text but no pixels.
#[test]
fn svg_images_have_a_size_and_a_text() {
    let svg = b"<svg xmlns='http://www.w3.org/2000/svg' width='40' height='20'/>".to_vec();
    let packed = oxiarc_deflate::gzip_compress(&svg, 6).expect("test: compress");
    let job = job(&[("a.svg", svg.clone()), ("sub/b.svgz", packed)]);
    let id = job.load("a.svg").expect("test: load");
    let info = job.images.info(id).expect("test: info");
    assert_eq!((info.format, info.pixels()), (ImageFormat::Svg, 0));
    assert_eq!(job.images.source(id).as_deref(), Some(&*svg));
    let base = |id| job.images.base(id).map(|base| base.as_str().to_owned());
    assert_eq!(base(id).as_deref(), Some("http://example.org/doc/a.svg"));
    // The same text in another directory can have other pictures in it.
    let other = job.load("sub/b.svgz").expect("test: load");
    assert_ne!(other, id);
    assert_eq!(job.images.source(other).as_deref(), Some(&*svg));
    let within = job
        .images
        .insert_at(&job.ctx, svg.clone().into(), Some(&uri(BASE)));
    assert_eq!(base(within.expect("test: insert")).as_deref(), Some(BASE));
    let without = job.images.insert(&job.ctx, svg.into());
    assert_eq!(base(without.expect("test: insert")), None);
    assert!(job.events.take().is_empty());

    assert!(job.images.decode(&job.ctx, id).is_err());
    assert_eq!(
        job.only_event().0,
        events::IMAGE_UNSUPPORTED_FORMAT.as_str()
    );
}

#[test]
fn damage_is_reported_once() {
    // The header is intact, so the damage shows only when the picture is needed.
    let mut png = sample("RGBA PNG");
    let at = png.len() - 21;
    png[at] ^= 1;
    let job = job(&[("a.png", png)]);
    let id = job.load("a.png").expect("test: load");
    assert!(job.events.take().is_empty());
    for _ in 0..3 {
        let error = job.images.decode(&job.ctx, id).expect_err("test: damage");
        assert!(matches!(error, ImageError::Damaged { .. }));
    }
    let (id, parameter, _) = job.only_event();
    assert_eq!(id, events::IMAGE_DAMAGED.as_str());
    assert_eq!(parameter, "uri=http://example.org/doc/a.png");
}

#[test]
fn too_many_pixels_are_refused_before_decoding() {
    let files = claiming_60000();
    assert!(files.len() >= 4);
    for (name, file) in files {
        let job = job(&[("a", file)]);
        let id = job.load("a").expect(name);
        let error = job.images.decode(&job.ctx, id).expect_err(name);
        let expected = ImageError::TooLarge {
            width: 60_000,
            height: 60_000,
            maximum: 100_000_000,
        };
        assert_eq!(error, expected, "{name}");
        assert_eq!(job.only_event().0, events::IMAGE_TOO_LARGE.as_str());
        assert_eq!(job.ctx.checkpoint(), Ok(()), "the job goes on");
    }

    // 12 pixels
    let png = [("a", sample("RGBA PNG"))];
    let decode = |maximum| {
        let limits = Limits::default().with_max_image_pixels(maximum);
        let job = job_with(limits, ImageStoreOptions::default(), &png);
        let id = job.load("a").expect("test: load");
        job.images.decode(&job.ctx, id).is_ok()
    };
    assert_eq!([Some(11), Some(12), None].map(decode), [false, true, true]);
}

/// Layout asks before it gives an image its room, also for a JPEG file, which the limit holds
/// for in a PDF file, too.
#[test]
fn too_many_pixels_are_known_before_decoding() {
    for (name, file) in claiming_60000() {
        let job = job(&[("a", file)]);
        let id = job.load("a").expect(name);
        for _ in 0..2 {
            let refused = job.images.admit(&job.ctx, id);
            assert!(
                matches!(refused, Err(ImageError::TooLarge { .. })),
                "{name}"
            );
        }
        assert!(job.images.decode(&job.ctx, id).is_err());
        // It is said once.
        assert_eq!(job.only_event().0, events::IMAGE_TOO_LARGE.as_str());
    }
    let job = job(&[("a", sample("RGBA PNG"))]);
    let id = job.load("a").expect("test: load");
    assert_eq!(job.images.admit(&job.ctx, id), Ok(()));
}

/// The limit is for each picture, not for the way it goes into a document: a PDF contains the
/// JPEG file as it is, and its reader has to decode it.
#[test]
fn too_many_pixels_are_refused_in_a_jpeg_stream() {
    let file = sample("progressive JPEG");
    let jpeg = [("a", file)];
    let run = |maximum| {
        let limits = Limits::default().with_max_image_pixels(maximum);
        let job = job_with(limits, ImageStoreOptions::default(), &jpeg);
        let id = job.load("a").expect("test: load");
        let info = job.images.info(id).expect("test: info");
        let stream = job.images.jpeg_stream(&job.ctx, id);
        (job, id, info, stream)
    };
    let (_, _, info, stream) = run(None);
    assert!(matches!(stream, Ok(Some(_))));
    let pixels = u64::from(info.width) * u64::from(info.height);
    assert!(matches!(run(Some(pixels)).3, Ok(Some(_))));

    let (job, id, info, stream) = run(Some(pixels - 1));
    let expected = ImageError::TooLarge {
        width: info.width,
        height: info.height,
        maximum: pixels - 1,
    };
    assert_eq!(stream, Err(expected.clone()));
    assert_eq!(job.images.jpeg_stream(&job.ctx, id), Err(expected.clone()));
    assert_eq!(job.images.decode(&job.ctx, id).map(|_| ()), Err(expected));
    assert_eq!(job.only_event().0, events::IMAGE_TOO_LARGE.as_str());
}

/// Ignores the limit in the request
struct Careless(Vec<u8>);

impl ResourceResolver for Careless {
    fn resolve(&self, _: &ResourceRequest<'_>) -> Result<ResourceData, ResourceError> {
        Ok(ResourceData {
            bytes: self.0.clone().into(),
            media_type: None,
        })
    }
}

#[test]
fn files_with_too_many_bytes() {
    let bmp = sample("BMP");
    let maximum = bmp.len() as u64 - 1;
    let limits = Limits::default().with_max_resource_bytes(Some(maximum));
    let job = job_with(limits, ImageStoreOptions::default(), &[("a", bmp.clone())]);
    let expected = Err(ResourceError::TooLarge { maximum }.into());
    assert_eq!(job.load("a"), expected);
    assert_eq!(job.only_event().0, "resources.too-large");

    let options = ImageStoreOptions::default();
    let careless = ImageStore::new(Arc::new(Careless(bmp.clone())), options);
    assert_eq!(careless.load(&job.ctx, Some(&uri(BASE)), "b"), expected);
    assert_eq!(careless.insert(&job.ctx, bmp.into()), expected);
    assert_eq!(job.ctx.checkpoint(), Ok(()), "the job goes on");
}

#[test]
fn a_stopped_job_says_nothing_about_the_image() {
    let token = CancelToken::default();
    let events = Arc::new(CollectSink::default());
    let ctx = Context::builder()
        .cancel_token(token.clone())
        .sink(Arc::clone(&events) as _)
        .build()
        .expect("test: context");
    let job = job(&[("a", sample("BMP"))]);
    token.cancel();
    let stopped = ImageError::Stopped(StopReason::Cancelled);
    let base = uri(BASE);
    let load = |ctx| job.images.load(ctx, Some(&base), "a");
    assert_eq!(load(&ctx), Err(stopped.clone()));
    let id = load(&job.ctx).expect("test: load");
    assert_eq!(job.images.decode(&ctx, id), Err(stopped));
    assert!(job.images.decode(&job.ctx, id).is_ok());
    assert!(events.take().is_empty());
}

#[test]
fn a_policy_can_stop_the_job_at_a_missing_image() {
    let ctx = Context::builder()
        .policy(EventPolicy::default().abort_from(Severity::Error))
        .sink(Arc::new(CollectSink::default()))
        .build()
        .expect("test: context");
    let reason = StopReason::AbortedByEvent(events::NOT_FOUND);
    let result = job(&[]).images.load(&ctx, Some(&uri(BASE)), "a");
    assert_eq!(result, Err(ImageError::Stopped(reason)));
}

#[test]
fn messages_contain_no_path() {
    let resolver = PolicyResolver::new(&AccessPolicy::deny_all(), []).expect("test: policy");
    let images = ImageStore::new(Arc::new(resolver), ImageStoreOptions::default());
    let base = uri("file:///home/someone/doc.fo");
    let cases = [
        (
            Some(&base),
            "pictures/a.png",
            "/home/someone/pictures/a.png",
        ),
        (None, "file:///secret/a.png", "/secret/a.png"),
        (None, "/secret/a.png", "/secret/a.png"),
    ];
    for (base, src, path) in cases {
        let job = job(&[]);
        assert!(images.load(&job.ctx, base, src).is_err());
        let (_, parameter, message) = job.only_event();
        assert_eq!(parameter, format!("path={path}"));
        assert!(message.starts_with("the image a.png cannot be shown: "));
        assert!(!message.contains('/'), "{message}");
    }
    // Without a base, the message says what is missing.
    let job = job(&[]);
    assert!(images.load(&job.ctx, None, "b.png").is_err());
    let (id, parameter, message) = job.only_event();
    assert_eq!((id, &parameter[..]), ("resources.not-found", "uri=b.png"));
    assert!(message.contains("there is no base URI"), "{message}");
}

#[test]
fn data_uris_are_not_repeated_in_events() {
    let resolver = PolicyResolver::new(&AccessPolicy::deny_all(), []).expect("test: policy");
    let images = ImageStore::new(Arc::new(resolver), ImageStoreOptions::default());
    let job = job(&[]);
    let src = |byte: &str| format!("data:image/png;base64,{}", byte.repeat(4000));
    assert!(images.load(&job.ctx, None, &src("A")).is_err());
    assert!(images.load(&job.ctx, None, &src("B")).is_err());
    let events = job.events.take();
    assert_eq!(events.len(), 2, "two pictures of the same length");
    for event in events {
        let value = event.param("uri").expect("test: parameter");
        assert!(value.starts_with("data:image/png, 4022 characters, sha256 "));
        assert!(event.message.len() < 200);
    }
}

#[test]
fn long_uris_are_shortened() {
    let job = job(&[]);
    let long = |end: &str| format!("{}{end}", "\u{fc}".repeat(5000));
    assert!(job.load(&long("1")).is_err());
    assert!(job.load(&long("2")).is_err());
    let events = job.events.take();
    assert_eq!(events.len(), 2, "the ends of the URIs differ");
    assert!(events.iter().all(|event| event.message.len() < 700));
    let sources = events.iter().filter_map(|event| event.param("src"));
    assert!(sources.clone().all(|src| src.chars().count() < 600));
    assert_eq!(sources.count(), 2);
}

#[test]
fn decoded_pixels_are_kept_as_long_as_there_is_room() {
    let picture = |seed: u8| {
        let mut bmp = sample("BMP");
        let at = bmp.len() - 12;
        bmp[at] = seed;
        bmp
    };
    let files = [("a", picture(1)), ("b", picture(2)), ("c", picture(3))];
    let probe = job(&files);
    let id = probe.load("a").expect("test: load");
    let raster = probe.images.decode(&probe.ctx, id).expect("test: decode");

    let options = ImageStoreOptions::default().with_cache_bytes(raster.byte_len() * 2);
    let job = job_with(Limits::default(), options, &files);
    let [a, b, c] = ["a", "b", "c"].map(|name| job.load(name).expect("test: load"));
    let decode = |id| job.images.decode(&job.ctx, id).expect("test: decode");
    let first = [decode(a), decode(b)];
    assert!(Arc::ptr_eq(&decode(a), &first[0]));
    // There is room for two, and b was not used for longest.
    let _ = decode(c);
    assert!(Arc::ptr_eq(&decode(a), &first[0]));
    let again = decode(b);
    assert!(!Arc::ptr_eq(&again, &first[1]));
    assert_eq!(again, first[1]);
    assert_eq!(lock(&job.images.rasters).bytes, raster.byte_len() * 2);

    let options = ImageStoreOptions::default().with_cache_bytes(raster.byte_len() - 1);
    let job = job_with(Limits::default(), options, &files);
    let a = job.load("a").expect("test: load");
    assert!(job.images.decode(&job.ctx, a).is_ok());
    assert_eq!(lock(&job.images.rasters).bytes, 0);
}

#[test]
fn jpeg_data_stays_available_for_a_pdf() {
    let (cmyk, progressive) = (sample("CMYK JPEG"), sample("progressive JPEG"));
    let files = [
        ("a", cmyk.clone()),
        ("b", progressive.clone()),
        ("c", sample("arithmetic JPEG")),
        ("d", sample("RGBA PNG")),
    ];
    let job = job(&files);
    let stream = |name| {
        let id = job.load(name).expect("test: load");
        let stream = job.images.jpeg_stream(&job.ctx, id);
        stream.expect("test: not too large")
    };
    let a = stream("a").expect("test: CMYK");
    assert_eq!((&a.data[..], a.color), (&cmyk[..], ColorModel::Cmyk));
    assert!(a.inverted);
    let b = stream("b").expect("test: progressive");
    assert_eq!((&b.data[..], b.color), (&progressive[..], ColorModel::Rgb));
    assert!(!b.inverted);
    assert_eq!((stream("c"), stream("d")), (None, None));
}

#[test]
fn an_id_of_another_store_is_an_error() {
    let id = job(&[("a", sample("BMP"))]).load("a").expect("test: load");
    let other = job(&[]);
    assert_eq!(
        other.images.decode(&other.ctx, id),
        Err(ImageError::UnknownId)
    );
    assert!(other.images.info(id).is_none() && other.images.source(id).is_none());
    assert!(other.events.take().is_empty());
}

#[test]
fn threads_share_the_work() {
    let job = job(&[("a", sample("BMP"))]);
    let rasters: Vec<Arc<Raster>> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..8)
            .map(|_| {
                scope.spawn(|| {
                    assert!(job.load("missing").is_err());
                    let id = job.load("a").expect("test: load");
                    job.images.decode(&job.ctx, id).expect("test: decode")
                })
            })
            .collect();
        threads
            .into_iter()
            .map(|thread| thread.join().expect("test: thread"))
            .collect()
    });
    assert!(rasters
        .iter()
        .all(|raster| Arc::ptr_eq(raster, &rasters[0])));
    assert_eq!(job.calls(), 2);
    assert_eq!(job.events.take().len(), 1);
    assert!(format!("{:?}", job.images).starts_with("ImageStore { images: 1, "));
}
