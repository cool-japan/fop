//! What every formatting object and every property of XSL-FO 1.1 does
//!
//! The documents beside this file contain every formatting object. Each property is set on each
//! object that it applies to. If the PDF file changes, the property has an effect; if not, an
//! event has to say so, or [`NO_EFFECT_MEANT`] why there is none. The names come from `oxixml-fo`,
//! which has them from the specification, so that none is left out.
//!
//! `FOP_UPDATE_DOCS=1 cargo test --test properties` writes the results into docs/LIMITATIONS.md.

use fop_context::{CollectSink, Context};
use fop_core::FoTreeBuilder;
use fop_fonts::{FontPolicy, FontSetBuilder, StandardFonts};
use fop_render::{Engine, PdfRenderer};
use oxixml_fo::{FoElement, PropertyId};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

#[allow(dead_code)]
#[path = "../../crates/fop-fonts/tests/support/build_font.rs"]
mod build_font;
mod probes;

use build_font::FontBuilder;
use probes::{NO_EFFECT_MEANT, PROBES, VALUES_OF};

const DOCUMENTS: [&str; 5] = [
    include_str!("inline.fo"),
    include_str!("blocks.fo"),
    include_str!("tables.fo"),
    include_str!("pages.fo"),
    include_str!("other.fo"),
];

/// Names, initial values and others, from the specification
const VALUES: &str = include_str!("../../crates/fop-core/src/style/xsl11-properties.tsv");

const POLICY: FontPolicy = FontPolicy {
    need_embedding: false,
    standard_fonts: StandardFonts::ByName,
};

/// A start tag of a formatting object in one of the documents
#[derive(Clone, Copy)]
struct Place {
    document: usize,
    object: FoElement,
    /// After the name
    at: usize,
}

fn places() -> Vec<Place> {
    let mut places = Vec::new();
    for (document, text) in DOCUMENTS.iter().enumerate() {
        for (start, open) in text.match_indices("<fo:") {
            let name = &text[start + open.len()..];
            let end = name.find([' ', '>', '/']).expect("test: end of a name");
            let object = FoElement::parse(&name[..end]).expect("test: an object");
            places.push(Place {
                document,
                object,
                at: start + open.len() + end,
            });
        }
    }
    places
}

/// The document with a value for an attribute of the object at a place
fn with(place: Place, name: &str, value: &str) -> String {
    let text = DOCUMENTS[place.document];
    let (before, rest) = text.split_at(place.at);
    let end = rest.find('>').expect("test: end of a tag");
    let (tag, rest) = rest.split_at(end);
    let given = format!(" {name}=\"");
    let tag = match tag.split_once(&given) {
        None => tag.to_owned(),
        Some((left, right)) => {
            let (_, right) = right.split_once('"').expect("test: end of a value");
            format!("{left}{right}")
        }
    };
    let value = value.replace('&', "&amp;").replace('"', "&quot;");
    format!("{before}{given}{value}\"{tag}{rest}")
}

/// The document without the object at a place
fn without(place: Place) -> String {
    let text = DOCUMENTS[place.document];
    let name = place.object.qualified_name();
    let start = place.at - name.len() - 1;
    let (mut at, mut depth) = (start, 0);
    loop {
        let rest = &text[at..];
        let next = rest.find('<').expect("test: end of an object");
        let tag = &rest[next..];
        let end = tag.find('>').expect("test: end of a tag") + 1;
        let is_ours = |tag: &str, open: &str| {
            let rest = tag.strip_prefix(open).and_then(|t| t.strip_prefix(&*name));
            rest.is_some_and(|rest| rest.starts_with([' ', '>', '/']))
        };
        if is_ours(tag, "</") {
            depth -= 1;
        } else if is_ours(tag, "<") && !tag[..end].ends_with("/>") {
            depth += 1;
        }
        at += next + end;
        if depth == 0 {
            return format!("{}{}", &text[..start], &text[at..]);
        }
    }
}

/// A file, and the kinds and texts of the events without their places
struct Run {
    output: Result<Vec<u8>, String>,
    events: BTreeSet<(String, String)>,
}

fn run(engine: &Engine, document: &str) -> Run {
    let sink = Arc::new(CollectSink::default());
    let mut events = BTreeSet::new();
    let output = FoTreeBuilder::new()
        .parse_str(document)
        .map_err(|error| error.to_string())
        .and_then(|tree| {
            let found = tree.diagnostics.iter();
            events.extend(found.map(|d| (d.code.event_id().to_string(), d.message.clone())));
            let ctx = Context::builder().sink(sink.clone()).build();
            let ctx = ctx.expect("test: a context");
            let conversion = engine.conversion(ctx, POLICY);
            let renderer = PdfRenderer::for_conversion(&conversion);
            let mut settings = renderer.document(&tree);
            settings.accessible = true;
            settings.compress = false;
            // Nothing else may differ between two runs.
            settings.info.creation_date = Some("D:20260101000000Z".into());
            settings.file_id = Some(vec![0; 16]);
            let pdf = renderer.convert_with(settings, &tree);
            pdf.map_err(|error| error.to_string())
        });
    let found = sink.take().into_iter();
    events.extend(found.map(|event| (event.id.to_string(), event.message)));
    Run { output, events }
}

/// The standard fonts, and a family with a condensed face
fn engine() -> Engine {
    let letters: String = (' '..='~').collect();
    let face = |class, width| {
        FontBuilder::new("Probe")
            .width_class(class)
            .chars(&letters, width)
    };
    let fonts = FontSetBuilder::new()
        .add_bytes(face(5, 600).build().into())
        .add_bytes(face(3, 400).build().into());
    Engine::new(fonts.build(&Context::default()).expect("test: fonts"))
}

/// Calls `job` with every item, on all processors.
fn on_all<T: Sync, R: Send>(items: &[T], job: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let results = Mutex::new(BTreeMap::new());
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                let Some(item) = items.get(index) else { break };
                let result = job(item);
                results.lock().expect("test: lock").insert(index, result);
            });
        }
    });
    let results = results.into_inner().expect("test: lock");
    results.into_values().collect()
}

/// What a property or an object does
enum State {
    Effect,
    /// An event says that it has none.
    Warning,
    /// It belongs to objects that have no effect.
    OfOthers,
    /// See [`NO_EFFECT_MEANT`]
    Meant(&'static str),
}

/// The document of a probe with and without the property
fn probe(content: &str, attribute: &str) -> String {
    let content = content.replace(" @", attribute);
    if content.starts_with("<fo:layout-master-set>") {
        return format!(
            r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">{content}</fo:root>"#
        );
    }
    format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><fo:layout-master-set><fo:simple-page-master master-name="p" page-width="200pt" page-height="100pt"><fo:region-body/></fo:simple-page-master></fo:layout-master-set><fo:page-sequence master-reference="p"><fo:flow flow-name="xsl-region-body">{content}</fo:flow></fo:page-sequence></fo:root>"#
    )
}

struct Laboratory {
    engine: Engine,
    places: Vec<Place>,
    /// The documents as they are
    plain: Vec<Run>,
    /// The objects that events call unsupported
    without_effect: BTreeSet<FoElement>,
}

impl Laboratory {
    fn new() -> Self {
        let engine = engine();
        let plain: Vec<Run> = DOCUMENTS.iter().map(|text| run(&engine, text)).collect();
        for run in &plain {
            assert!(run.output.is_ok(), "{:?}", run.output);
        }
        let events = plain.iter().flat_map(|run| &run.events);
        let unsupported = events.filter(|(id, _)| id == "fo.unsupported-element");
        let texts: Vec<&str> = unsupported.map(|(_, text)| text.as_str()).collect();
        let without_effect = FoElement::all().iter().copied().filter(|object| {
            let start = format!("{}: ", object.qualified_name());
            texts.iter().any(|text| text.starts_with(&start))
        });
        Self {
            places: places(),
            without_effect: without_effect.collect(),
            plain,
            engine,
        }
    }

    fn object(&self, object: FoElement) -> Result<State, String> {
        if self.without_effect.contains(&object) {
            return Ok(State::Warning);
        }
        let name = object.qualified_name();
        let mut places = self.places.iter().filter(|place| place.object == object);
        let has_effect = places.any(|place| {
            let run = run(&self.engine, &without(*place));
            run.output != self.plain[place.document].output
        });
        match (has_effect, meant(&name)) {
            // Without the object, the text around it is in one piece, which is another file.
            (_, Some(reason)) => Ok(State::Meant(reason)),
            (true, None) => Ok(State::Effect),
            (false, None) => Err(format!("{name} has no effect, and nothing says so")),
        }
    }

    fn property(&self, id: PropertyId) -> Result<State, String> {
        let name = id.name();
        let values = values_of(name)?;
        let mut is_reported = false;
        let mut found = BTreeSet::new();
        let mut look = |with: &Run, without: &Run| {
            let events = with.events.difference(&without.events);
            for (id, text) in events {
                let is_ours = id == "fo.unsupported-property-value" || id.starts_with("render.");
                is_reported |= is_ours && text.contains(name);
                found.insert(text.clone());
            }
            // That the document can no longer be converted does not show that the property works.
            with.output.is_ok() && with.output != without.output
        };
        let places = self.places.iter();
        let places = places.filter(|place| place.object.accepts_property(id));
        let mut has_effect = PROBES.iter().filter(|probe| probe.0 == name).any(|entry| {
            let (_, value, content) = entry;
            let with = run(
                &self.engine,
                &probe(content, &format!(" {name}=\"{value}\"")),
            );
            look(&with, &run(&self.engine, &probe(content, "")))
        });
        has_effect = has_effect
            || places.clone().any(|place| {
                values.iter().any(|value| {
                    let run = run(&self.engine, &with(*place, name, value));
                    look(&run, &self.plain[place.document])
                })
            });
        let mut of = FoElement::all().iter();
        let of_others = of.all(|object| {
            !object.specific_properties().contains(&id) || self.without_effect.contains(object)
        });
        match (has_effect, is_reported, of_others, meant(name)) {
            (true, _, _, None) => Ok(State::Effect),
            (false, true, _, None) => Ok(State::Warning),
            (false, false, true, None) => Ok(State::OfOthers),
            (false, false, false, Some(reason)) => Ok(State::Meant(reason)),
            (_, _, _, Some(_)) => Err(format!("{name} does not need its reason")),
            _ => Err(format!(
                "{name} has no effect, and nothing says so: {found:?}"
            )),
        }
    }

    /// The values that an event calls unsupported and that change nothing
    fn unsupported_values(&self, id: PropertyId) -> Vec<&'static str> {
        let mut seen = BTreeSet::new();
        // The text of a vertical container stays horizontal, but its width and height count as
        // those of a vertical one, so that the file changes all the same.
        let is_direction = id == PropertyId::WritingMode;
        let places = self.places.iter().filter(|place| {
            let is_asked = !is_direction || place.object == FoElement::BlockContainer;
            let is_specific = place.object.specific_properties().contains(&id);
            is_asked && is_specific && seen.insert(place.object)
        });
        let places: Vec<_> = places.collect();
        let keywords = id.spec().keywords.iter().copied();
        // A value that works for one object is not called unsupported because of another.
        let is_unsupported = |value: &&str| {
            let mut is_reported = false;
            let mut places = places.iter();
            let has_effect = places.any(|place| {
                let plain = &self.plain[place.document];
                let run = run(&self.engine, &with(**place, id.name(), value));
                let mut events = run.events.difference(&plain.events);
                is_reported |= events.any(|(kind, text)| {
                    kind == "fo.unsupported-property-value" && text.contains(id.name())
                });
                run.output.is_ok() && run.output != plain.output
            });
            is_reported && (is_direction || !has_effect)
        };
        keywords.filter(is_unsupported).collect()
    }
}

fn meant(name: &str) -> Option<&'static str> {
    let mut reasons = NO_EFFECT_MEANT.iter();
    let (_, reason) = reasons.find(|(names, _)| names.contains(&name))?;
    Some(reason)
}

/// Values to try, which are not the initial one
fn values_of(name: &str) -> Result<Vec<&'static str>, String> {
    if let Some((_, values)) = VALUES_OF.iter().find(|(given, _)| *given == name) {
        return Ok(values.to_vec());
    }
    let mut rows = VALUES
        .lines()
        .map(|line| line.split('\t').collect::<Vec<_>>());
    let row = rows.find(|row| row[0] == name);
    match row.as_deref() {
        Some([_, _, _, _, value]) if *value != "-" => Ok(vec![value]),
        _ => Err(format!("{name} needs a value")),
    }
}

fn table() -> String {
    let laboratory = Laboratory::new();
    let mut table = String::from("| Object | Effect |\n|---|---|\n");
    let mut problems = Vec::new();
    let objects = on_all(FoElement::all(), |object| laboratory.object(*object));
    for (object, state) in FoElement::all().iter().zip(objects) {
        let effect = match state {
            Ok(State::Effect | State::OfOthers) => "yes",
            Ok(State::Warning) => "none (warning)",
            Ok(State::Meant(reason)) => reason,
            Err(problem) => {
                problems.push(problem);
                continue;
            }
        };
        writeln!(table, "| `{}` | {effect} |", object.qualified_name()).expect("test: write");
    }
    table += "\n| Property | Effect | Values without an effect (warning) |\n|---|---|---|\n";
    let properties = on_all(PropertyId::all(), |id| {
        let state = laboratory.property(*id)?;
        let values = match state {
            State::Effect => laboratory.unsupported_values(*id),
            _ => Vec::new(),
        };
        Ok::<_, String>((state, values))
    });
    for (id, result) in PropertyId::all().iter().zip(properties) {
        let (state, values) = match result {
            Ok(result) => result,
            Err(problem) => {
                problems.push(problem);
                continue;
            }
        };
        let effect = match state {
            State::Effect => "yes",
            State::Warning => "none (warning)",
            State::OfOthers => "none, like the objects that it belongs to",
            State::Meant(reason) => reason,
        };
        let values: Vec<_> = values.iter().map(|value| format!("`{value}`")).collect();
        let values = values.join(", ");
        writeln!(table, "| `{}` | {effect} | {values} |", id.name()).expect("test: write");
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    table
}

/// Nothing of XSL-FO is without an effect unless a warning or the documentation says so.
#[test]
fn table_of_objects_and_properties_is_current() {
    const BEGIN: &str = "<!-- objects and properties: generated, do not edit -->\n";
    const END: &str = "<!-- end of objects and properties -->";
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/LIMITATIONS.md");
    let expected = table();
    let text = std::fs::read_to_string(&path).expect("test: read docs/LIMITATIONS.md");
    let begin = text.find(BEGIN).expect("test: begin mark") + BEGIN.len();
    let end = text.find(END).expect("test: end mark");
    if std::env::var_os("FOP_UPDATE_DOCS").is_some() {
        let updated = format!("{}{expected}{}", &text[..begin], &text[end..]);
        std::fs::write(&path, updated).expect("test: write docs/LIMITATIONS.md");
    } else {
        assert!(
            text[begin..end] == expected,
            "what objects and properties do has changed; update docs/LIMITATIONS.md with\n\
             FOP_UPDATE_DOCS=1 cargo test --test properties"
        );
    }
}
