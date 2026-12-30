//! Computes the style of each element while a document is read

use super::convert::{self, computed_style, percent_of_line_height};
use super::groups::{CornerRadii, CornerRadius};
use super::normalize::{check, explain, normalize, targets, Rejection, MAX_COUNT};
use super::table_grid::TableGrid;
use super::{ComputedStyle, LengthPercent, PercentBase, StylePool};
use fop_types::Length;
use oxixml_fo::property::{
    refine_element, Conditionality, Extensions, Measure, Precedence, PropertyId as P, PropertyKey,
    RefineOptions, StyleScope, Unit, Value,
};
use oxixml_fo::{FoElement, FoError, ResolvedProperties};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// The name of an attribute as it is written, and its value
pub(crate) type Attribute = (String, String);

/// Receives what is wrong with the attributes of an element
///
/// The attribute is always named as it is written in the document.
pub(crate) trait Problems {
    /// The value is ignored.
    fn invalid(&mut self, attribute: &str, value: &str, reason: &str);
    /// The value is legal, but ignored because it is not implemented.
    fn unsupported(&mut self, attribute: &str, value: &str);
    /// A length has no unit and is taken as this number of pixels.
    fn unitless(&mut self, attribute: &str, number: &str);
    /// A value is not computed exactly.
    fn approximated(&mut self, attribute: &str, reason: &str);
    /// The attribute is not a property of XSL-FO.
    fn unknown(&mut self, attribute: &str);
    /// The property has no meaning for the element.
    fn inapplicable(&mut self, attribute: &str);
    /// The property is about speech, which no output format has.
    fn aural(&mut self, attribute: &str);
}

/// Ignores all problems, for elements that are resolved a second time
impl Problems for () {
    fn invalid(&mut self, _: &str, _: &str, _: &str) {}
    fn unsupported(&mut self, _: &str, _: &str) {}
    fn unitless(&mut self, _: &str, _: &str) {}
    fn approximated(&mut self, _: &str, _: &str) {}
    fn unknown(&mut self, _: &str) {}
    fn inapplicable(&mut self, _: &str) {}
    fn aural(&mut self, _: &str) {}
}

/// What the children of an element inherit from
#[derive(Debug, Clone)]
pub(crate) struct Context {
    properties: Arc<ResolvedProperties>,
    style: Arc<ComputedStyle>,
}

impl Context {
    pub(crate) fn style(&self) -> &Arc<ComputedStyle> {
        &self.style
    }
}

/// Computes styles from the start and end tags of a document
pub(crate) struct StyleResolver {
    options: RefineOptions,
    open: Vec<Frame>,
    masters: HashMap<String, Master>,
    pool: StylePool,
    cache: HashMap<CacheKey, Context>,
}

/// An open element
struct Frame {
    /// `None` for an element that is not a formatting object. It hands on the
    /// style of its parent.
    element: Option<FoElement>,
    context: Option<Context>,
    /// The properties on the start tag
    specified: Vec<P>,
    /// `master-reference` of a page sequence, `flow-name` of a flow,
    /// `master-name` of a master
    name: Option<String>,
    /// The rows of a table body, header or footer
    grid: TableGrid,
    /// The columns of a table
    columns: Vec<Column>,
    /// The `fo:multi-property-set` children
    property_sets: Vec<(Vec<P>, Arc<ResolvedProperties>)>,
}

/// An `fo:table-column`
struct Column {
    first: u32,
    repeated: u32,
    spanned: u32,
    properties: Arc<ResolvedProperties>,
}

/// A page master
enum Master {
    /// The regions of an `fo:simple-page-master`, with their names
    Page {
        regions: Vec<(String, Arc<ResolvedProperties>)>,
        /// Which of them is the first `fo:region-body`
        body: Option<usize>,
    },
    /// The first master that an `fo:page-sequence-master` refers to
    Sequence(Option<String>),
}

/// Everything that the style of an element depends on, except for the few
/// functions that [`is_shareable`] excludes
#[derive(PartialEq, Eq, Hash)]
struct CacheKey {
    parent: Option<ByAddress>,
    element: FoElement,
    column: u32,
    specified: Vec<(PropertyKey, String)>,
    extensions: Vec<Attribute>,
}

/// Compares the address, which stays taken for as long as this exists.
///
/// The style of the parent is unique to its chain of ancestors, because it comes
/// from the cache itself.
#[derive(Clone)]
struct ByAddress(Arc<ResolvedProperties>);

impl PartialEq for ByAddress {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for ByAddress {}

impl Hash for ByAddress {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

/// The surroundings of an element, for the property engine
struct Scope<'a> {
    open: &'a [Frame],
    masters: &'a HashMap<String, Master>,
    /// The `master-reference` of the element, if it is an `fo:page-sequence`
    master: Option<&'a str>,
    /// The column of the table that the element is in, and how many it spans
    column: u32,
    span: u32,
    is_cell: bool,
}

impl Scope<'_> {
    fn nearest(&self, element: FoElement) -> Option<&Frame> {
        let mut open = self.open.iter().rev();
        open.find(|frame| frame.element == Some(element))
    }
}

impl StyleScope for Scope<'_> {
    fn parent(&self) -> Option<&ResolvedProperties> {
        self.open
            .last()?
            .properties()
            .map(|properties| &**properties)
    }

    fn nearest_specified(&self, property: P) -> Option<&Value> {
        let is_specified = |frame: &&Frame| {
            frame
                .specified
                .iter()
                .any(|id| targets(id).contains(&property))
        };
        let frame = self.open.iter().rev().find(is_specified)?;
        frame.properties()?.get(property)
    }

    fn list_block(&self) -> Option<&ResolvedProperties> {
        let list = self.nearest(FoElement::ListBlock)?;
        list.properties().map(|properties| &**properties)
    }

    fn region(&self) -> Option<&ResolvedProperties> {
        let name = match self.master {
            Some(name) => name,
            None => self.nearest(FoElement::PageSequence)?.name.as_deref()?,
        };
        let mut master = self.masters.get(name)?;
        if let Master::Sequence(first) = master {
            master = self.masters.get(first.as_ref()?)?;
        }
        let Master::Page { regions, body } = master else {
            return None;
        };
        let region = if self.master.is_some() {
            // The page sequence itself has the region for its flow.
            regions.get((*body)?)
        } else {
            let flow = self
                .nearest(FoElement::Flow)
                .or_else(|| self.nearest(FoElement::StaticContent))?;
            let flow_name = flow.name.as_ref()?;
            regions.iter().find(|(name, _)| name == flow_name)
        };
        region.map(|(_, properties)| &**properties)
    }

    /// XSL-FO 1.1 section 5.10.4: the column with the number and the span of the
    /// cell, or else the one with the number that spans a single column
    fn table_column(&self) -> Option<&ResolvedProperties> {
        let table = self.nearest(FoElement::Table)?;
        let (column, span) = if self.is_cell {
            (self.column, self.span)
        } else {
            let cell = self.nearest(FoElement::TableCell)?;
            let cell = &cell.context.as_ref()?.style.table;
            (cell.column_number, cell.number_columns_spanned)
        };
        let find = |span: u32| {
            table.columns.iter().find(|c| {
                c.spanned == span && (c.first..c.first.saturating_add(c.repeated)).contains(&column)
            })
        };
        find(span).or_else(|| find(1)).map(|c| &*c.properties)
    }

    fn merged(&self, property: P) -> Option<&Value> {
        let sets = &self.open.last()?.property_sets;
        let is_specified = |(specified, _): &&(Vec<P>, _)| {
            specified.iter().any(|id| targets(id).contains(&property))
        };
        sets.iter().rev().find(is_specified)?.1.get(property)
    }

    fn implied_column_number(&self) -> i64 {
        i64::from(self.column)
    }
}

/// The scope of a value on an element whose own style is known
struct Own<'a>(&'a ResolvedProperties);

impl StyleScope for Own<'_> {
    fn parent(&self) -> Option<&ResolvedProperties> {
        Some(self.0)
    }
}

impl Frame {
    fn new(element: Option<FoElement>, context: Option<Context>) -> Self {
        Self {
            element,
            context,
            specified: Vec::new(),
            name: None,
            grid: TableGrid::default(),
            columns: Vec::new(),
            property_sets: Vec::new(),
        }
    }

    fn properties(&self) -> Option<&Arc<ResolvedProperties>> {
        self.context.as_ref().map(|context| &context.properties)
    }
}

/// The attributes of an element, sorted by what evaluates them
#[derive(Default)]
struct Specified<'a> {
    /// For the property engine, with rewritten values
    properties: Vec<(PropertyKey, String)>,
    /// Names and values as they are written, in the same order
    written: Vec<&'a Attribute>,
    /// Properties that are not in XSL-FO
    extensions: Vec<&'a Attribute>,
    /// Whether there has been nothing to report
    is_clean: bool,
}

impl StyleResolver {
    /// How many styles are remembered. Each takes about ten kilobytes in the
    /// form that the property engine has.
    const CACHE_SIZE: usize = 1024;

    pub(crate) fn new() -> Self {
        let mut extensions = Extensions::default();
        // `xml:lang="zh-Hant-TW"` chooses the fonts for the script, too.
        extensions.script_from_xml_lang = true;
        let mm = |value| oxixml_fo::property::Length::from_unit(value, Unit::Mm);
        Self {
            options: RefineOptions {
                // As CSS and Apache FOP have it: 1px is 0.75pt.
                pixels_per_inch: 96.0,
                validate_applicability: false,
                // A4, which layout takes for a page without a size
                sheet_width: mm(210.0),
                sheet_height: mm(297.0),
                extensions,
                ..RefineOptions::default()
            },
            open: Vec::new(),
            masters: HashMap::new(),
            pool: StylePool::default(),
            cache: HashMap::new(),
        }
    }

    /// Computes styles for a subtree whose root inherits from `context`.
    pub(crate) fn within(context: Context) -> Self {
        let mut resolver = Self::new();
        resolver.open.push(Frame::new(None, Some(context)));
        resolver
    }

    /// What children of the innermost open element inherit from.
    pub(crate) fn context(&self) -> Option<Context> {
        self.open.last()?.context.clone()
    }

    /// Leaves the innermost open element.
    pub(crate) fn end(&mut self) {
        self.open.pop();
    }

    /// Enters an element, `None` for one that is not a formatting object, and
    /// computes its style.
    pub(crate) fn start(
        &mut self,
        element: Option<FoElement>,
        attributes: &[Attribute],
        problems: &mut dyn Problems,
    ) -> Arc<ComputedStyle> {
        let parent = self.context();
        let Some(element) = element else {
            let style = parent.as_ref().map(|context| Arc::clone(&context.style));
            self.open.push(Frame::new(None, parent));
            return style.unwrap_or_else(|| Arc::clone(ComputedStyle::initial()));
        };
        let attribute = |name: &str| {
            let (_, value) = attributes.iter().find(|(key, _)| key == name)?;
            Some(value.trim())
        };

        if element == FoElement::TableRow {
            if let Some(body) = self.open.last_mut() {
                body.grid.start_row();
            }
        }
        let starts_row = attribute("starts-row") == Some("true");
        // A number that is too large is rejected later, and counts as absent.
        let number = |name| {
            let number = attribute(name)?.parse::<u32>().ok()?;
            (number <= MAX_COUNT).then_some(number)
        };
        let implied = match element {
            FoElement::TableColumn => self.open.last().and_then(|table| {
                let previous = table.columns.last()?;
                Some(previous.first.saturating_add(previous.repeated))
            }),
            FoElement::TableCell => self.grid().map(|grid| grid.implied_column(starts_row)),
            _ => None,
        };
        let scope = Scope {
            open: &self.open,
            masters: &self.masters,
            master: attribute("master-reference").filter(|_| element == FoElement::PageSequence),
            column: number("column-number")
                .or(implied)
                .unwrap_or(1)
                .clamp(1, MAX_COUNT),
            span: number("number-columns-spanned").unwrap_or(1).max(1),
            is_cell: element == FoElement::TableCell,
        };

        let specified = sort_attributes(element, attributes, parent.as_ref(), problems);
        let Specified {
            mut properties,
            written,
            extensions,
            is_clean,
        } = specified;
        if element == FoElement::PageSequence {
            keep_orientations(&mut properties);
        }
        let keys: Vec<PropertyKey> = properties.iter().map(|(key, _)| *key).collect();
        let mut rejected = Vec::new();
        let key = (is_clean && properties.iter().all(is_shareable)).then(|| CacheKey {
            parent: parent
                .as_ref()
                .map(|p| ByAddress(Arc::clone(&p.properties))),
            element,
            column: if implied.is_some() { scope.column } else { 0 },
            specified: properties.clone(),
            extensions: extensions.iter().map(|&e| e.clone()).collect(),
        });
        let known = key.as_ref().and_then(|key| self.cache.get(key)).cloned();
        let context = known.unwrap_or_else(|| {
            let mut refinement = Refinement {
                options: &self.options,
                scope: &scope,
                problems,
                is_clean: true,
                rejected: Vec::new(),
            };
            let context = refinement.run(
                element,
                properties,
                written,
                &extensions,
                parent.as_ref(),
                &mut self.pool,
            );
            rejected = std::mem::take(&mut refinement.rejected);
            // Problems have to be reported at each place.
            if let Some(key) = key.filter(|_| refinement.is_clean) {
                if self.cache.len() >= Self::CACHE_SIZE {
                    self.cache.clear();
                }
                self.cache.insert(key, context.clone());
            }
            context
        });

        let mut ids = Vec::with_capacity(keys.len());
        ids.extend(
            keys.iter()
                .filter(|key| !rejected.contains(key))
                .map(|key| key.id),
        );
        self.enter(element, &context, &ids, starts_row);
        self.remember_master(element, &context, &attribute);
        let mut frame = Frame::new(Some(element), Some(context.clone()));
        frame.specified = ids;
        frame.name = match element {
            FoElement::PageSequence => attribute("master-reference"),
            FoElement::Flow | FoElement::StaticContent => attribute("flow-name"),
            FoElement::SimplePageMaster | FoElement::PageSequenceMaster => attribute("master-name"),
            _ => None,
        }
        .map(str::to_string);
        self.open.push(frame);
        context.style
    }

    /// The rows that a new cell is in.
    fn grid(&mut self) -> Option<&mut TableGrid> {
        let mut open = self.open.iter_mut().rev();
        let mut frame = open.next()?;
        if frame.element == Some(FoElement::TableRow) {
            frame = open.next()?;
        }
        Some(&mut frame.grid)
    }

    /// Tells the parent about its new child.
    fn enter(&mut self, element: FoElement, context: &Context, ids: &[P], starts_row: bool) {
        let table = &context.style.table;
        match element {
            FoElement::TableCell => {
                if let Some(grid) = self.grid() {
                    grid.place(
                        table.column_number,
                        table.number_columns_spanned,
                        table.number_rows_spanned,
                        starts_row,
                        table.ends_row,
                    );
                }
            }
            FoElement::TableColumn => {
                if let Some(parent) = self.open.last_mut() {
                    parent.columns.push(Column {
                        first: table.column_number,
                        repeated: table.number_columns_repeated,
                        spanned: table.number_columns_spanned,
                        properties: Arc::clone(&context.properties),
                    });
                }
            }
            FoElement::MultiPropertySet => {
                if let Some(parent) = self.open.last_mut() {
                    let set = (ids.to_vec(), Arc::clone(&context.properties));
                    parent.property_sets.push(set);
                }
            }
            _ => {}
        }
    }

    /// Keeps what `from-page-master-region()` looks up.
    fn remember_master<'a>(
        &mut self,
        element: FoElement,
        context: &Context,
        attribute: &dyn Fn(&str) -> Option<&'a str>,
    ) {
        let default_name = match element {
            FoElement::SimplePageMaster | FoElement::PageSequenceMaster => {
                if let Some(name) = attribute("master-name") {
                    let master = if element == FoElement::SimplePageMaster {
                        Master::Page {
                            regions: Vec::new(),
                            body: None,
                        }
                    } else {
                        Master::Sequence(None)
                    };
                    self.masters.entry(name.to_string()).or_insert(master);
                }
                return;
            }
            FoElement::SinglePageMasterReference
            | FoElement::RepeatablePageMasterReference
            | FoElement::ConditionalPageMasterReference => {
                if let Some(Master::Sequence(first @ None)) = self.open_master() {
                    *first = attribute("master-reference").map(str::to_string);
                }
                return;
            }
            FoElement::RegionBody => "xsl-region-body",
            FoElement::RegionBefore => "xsl-region-before",
            FoElement::RegionAfter => "xsl-region-after",
            FoElement::RegionStart => "xsl-region-start",
            FoElement::RegionEnd => "xsl-region-end",
            _ => return,
        };
        let name = attribute("region-name").unwrap_or(default_name).to_string();
        if let Some(Master::Page { regions, body }) = self.open_master() {
            if element == FoElement::RegionBody && body.is_none() {
                *body = Some(regions.len());
            }
            regions.push((name, Arc::clone(&context.properties)));
        }
    }

    /// The page master that is being read.
    fn open_master(&mut self) -> Option<&mut Master> {
        let is_master = |frame: &&Frame| {
            matches!(
                frame.element,
                Some(FoElement::SimplePageMaster | FoElement::PageSequenceMaster)
            )
        };
        let frame = self.open.iter().rev().find(is_master)?;
        self.masters.get_mut(frame.name.as_ref()?)
    }
}

/// `reference-orientation="from-page-master-region()"` on an `fo:page-sequence` gives each
/// region its own orientation (6.4.5), which can be another one on every page. The value 0
/// stands for this.
fn keep_orientations(properties: &mut [(PropertyKey, String)]) {
    for (key, value) in properties {
        if key.id == P::ReferenceOrientation && value.starts_with("from-page-master-region(") {
            *value = "0".into();
        }
    }
}

/// Whether a value depends on nothing but the parent.
///
/// The other functions look at ancestors, which are the same if the parent is.
fn is_shareable((_, value): &(PropertyKey, String)) -> bool {
    !["from-page-master", "from-table", "merge-"]
        .iter()
        .any(|function| value.contains(function))
}

/// Whether an attribute identifies something or belongs to the element itself.
/// Such attributes are kept in the tree, not in the style.
fn is_element_specific(id: P) -> bool {
    matches!(
        id,
        P::Id
            | P::ActiveState
            | P::BlankOrNotBlank
            | P::CaseName
            | P::CaseTitle
            | P::ChangeBarClass
            | P::Character
            | P::ColorProfileName
            | P::ExternalDestination
            | P::FlowMapName
            | P::FlowMapReference
            | P::FlowName
            | P::FlowNameReference
            | P::IndexClass
            | P::IndexKey
            | P::InternalDestination
            | P::MarkerClassName
            | P::MasterName
            | P::MasterReference
            | P::MaximumRepeats
            | P::OddOrEven
            | P::PagePosition
            | P::RefId
            | P::RefIndexKey
            | P::RegionName
            | P::RegionNameReference
            | P::RetrieveBoundary
            | P::RetrieveBoundaryWithinTable
            | P::RetrieveClassName
            | P::RetrievePosition
            | P::RetrievePositionWithinTable
            | P::Src
            | P::StartingState
            | P::SwitchTo
    )
}

/// Whether a property is one of the aural ones (XSL-FO 1.1 section 7.7).
fn is_aural(id: P) -> bool {
    matches!(
        id,
        P::Azimuth
            | P::Cue
            | P::CueAfter
            | P::CueBefore
            | P::Elevation
            | P::Pause
            | P::PauseAfter
            | P::PauseBefore
            | P::Pitch
            | P::PitchRange
            | P::PlayDuring
            | P::Richness
            | P::Speak
            | P::SpeakHeader
            | P::SpeakNumeral
            | P::SpeakPunctuation
            | P::SpeechRate
            | P::Stress
            | P::VoiceFamily
            | P::Volume
    )
}

/// Whether an attribute is one of the extensions that [`StyleResolver`] evaluates.
fn is_extension(name: &str) -> bool {
    name == "opacity" || corner_radius(name).is_some()
}

/// The name of a property for rounded corners without what marks it as an extension: `fox:`
/// as in Apache FOP, or `x-`
pub(crate) fn corner_radius(name: &str) -> Option<&str> {
    let name = name
        .strip_prefix("fox:")
        .or_else(|| name.strip_prefix("x-"))?;
    let is_known = matches!(
        name,
        "border-radius"
            | "border-before-start-radius"
            | "border-before-end-radius"
            | "border-after-start-radius"
            | "border-after-end-radius"
    );
    is_known.then_some(name)
}

/// The parts of a value that white space outside of parentheses separates
fn split_value(value: &str) -> Vec<&str> {
    let mut depth = 0_u32;
    let parts = value.split(|c: char| {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        depth == 0 && matches!(c, ' ' | '\t' | '\n' | '\r')
    });
    parts.filter(|part| !part.is_empty()).collect()
}

fn sort_attributes<'a>(
    element: FoElement,
    attributes: &'a [Attribute],
    parent: Option<&Context>,
    problems: &mut dyn Problems,
) -> Specified<'a> {
    let mut specified = Specified {
        is_clean: true,
        ..Specified::default()
    };
    let parent_stretch = parent.map_or_else(Default::default, |p| p.style.font.stretch);
    for attribute in attributes {
        let (name, value) = attribute;
        let is_language = matches!(name.as_str(), "xml:lang" | "xml-lang");
        let key = if is_language {
            Some(PropertyKey::whole(P::XmlLang))
        } else {
            PropertyKey::parse(name)
        };
        let Some(key) = key else {
            if is_extension(name) {
                specified.extensions.push(attribute);
            } else if !name.starts_with("xml:") {
                problems.unknown(name);
            }
            continue;
        };
        // An `id` is useful on every element, for example as the target of a
        // link.
        if key.id == P::Id {
            continue;
        }
        // XSL-FO 1.1 leaves out many objects where Apache FOP and stylesheets
        // have a decoration, and the wrapper, which has a role in Apache FOP.
        let is_extra =
            key.id == P::TextDecoration || key.id == P::Role && element == FoElement::Wrapper;
        if !element.accepts_property(key.id) && !is_extra {
            problems.inapplicable(name);
            continue;
        }
        if is_aural(key.id) {
            problems.aural(name);
            continue;
        }
        if is_element_specific(key.id) || specified.properties.iter().any(|(k, _)| *k == key) {
            continue;
        }
        // XML 1.0, 2.12: an empty one takes back that of the elements around it.
        let is_no_language = is_language && value.trim().is_empty();
        let value = if is_no_language { "none" } else { value };
        match normalize(key, value, parent_stretch) {
            Ok(normalized) => {
                for number in normalized.unitless {
                    problems.unitless(name, number);
                    specified.is_clean = false;
                }
                let value = normalized.value.into_owned();
                specified.properties.push((key, value));
                specified.written.push(attribute);
            }
            Err(rejection) => {
                match rejection {
                    Rejection::Invalid(reason) => problems.invalid(name, value, &reason),
                    Rejection::Unsupported => problems.unsupported(name, value),
                }
                specified.is_clean = false;
            }
        }
    }
    specified
}

/// The evaluation of the properties of one element
struct Refinement<'a> {
    options: &'a RefineOptions,
    scope: &'a dyn StyleScope,
    problems: &'a mut dyn Problems,
    /// Whether there has been nothing to report
    is_clean: bool,
    /// What has an invalid value, and counts as not specified
    rejected: Vec<PropertyKey>,
}

impl Refinement<'_> {
    fn run(
        &mut self,
        element: FoElement,
        mut properties: Vec<(PropertyKey, String)>,
        mut written: Vec<&Attribute>,
        extensions: &[&Attribute],
        parent: Option<&Context>,
        pool: &mut StylePool,
    ) -> Context {
        // What the element has although XSL-FO 1.1 does not say so
        let mut extra = Vec::new();
        for id in [P::TextDecoration, P::Role] {
            let place = properties.iter().position(|(key, _)| key.id == id);
            if let Some(index) = place.filter(|_| !element.accepts_property(id)) {
                extra.push((id, properties.remove(index), written.remove(index)));
            }
        }

        let shift = properties
            .iter()
            .find(|(key, value)| key.id == P::BaselineShift && value.contains('%'))
            .map(|(_, value)| value.clone());
        const HYPHEN: PropertyKey = PropertyKey::whole(P::HyphenationCharacter);
        let has_hyphen = properties.iter().any(|(key, _)| *key == HYPHEN);
        let is_named = |id| properties.iter().position(|(key, _)| key.id == id);
        let tag = is_named(P::XmlLang).map(|index| Arc::<str>::from(written[index].1.trim()));
        let has_parts = [P::Language, P::Country, P::Script].map(|id| is_named(id).is_some());
        let mut computed = self.refine(element, properties, written);
        let is_valid = !self.rejected.iter().any(|key| key.id == P::XmlLang);
        let language_tag = if has_parts.contains(&true) {
            None
        } else {
            let inherited = || parent.and_then(|parent| parent.style.language.tag.clone());
            let tag = tag.filter(|tag| is_valid && &**tag != "inherit");
            let tag = tag.or_else(inherited);
            tag.filter(|tag| !tag.is_empty() && !tag.eq_ignore_ascii_case("none"))
        };
        if parent.is_none() && (!has_hyphen || self.rejected.contains(&HYPHEN)) {
            // All others inherit it, so that a U+2010 is always one that is specified.
            computed.set(P::HyphenationCharacter, Value::Absent);
        }
        if let Some(shift) = shift {
            self.complete_baseline_shift(shift, parent, &mut computed);
        }
        for (id, property, written) in extra {
            // An element for which the property is defined evaluates it.
            let inline = self.refine(FoElement::Inline, vec![property], vec![written]);
            computed.set(id, inline.value(id).clone());
        }
        let extensions = convert::Extensions {
            language_tag,
            ..self.extensions(extensions, &computed)
        };
        let parent = parent.map(|context| &context.style);
        let parts = computed_style(
            element,
            &computed,
            parent.map(|style| &**style),
            &extensions,
        );
        Context {
            style: pool.share(parts, parent),
            properties: Arc::new(computed),
        }
    }

    /// Percentages in `baseline-shift` refer to the line height of the parent
    /// (XSL-FO 1.1 section 7.14.3). The engine evaluates them before it knows any
    /// line height, and takes 1.2 times the font size of the element itself.
    fn complete_baseline_shift(
        &mut self,
        shift: String,
        parent: Option<&Context>,
        computed: &mut ResolvedProperties,
    ) {
        if computed.value(P::BaselineShift).as_length().is_none() {
            // It is not valid, which has been reported.
            return;
        }
        // The same expression where percentages stay as they are
        const SYMBOLIC: PropertyKey = PropertyKey::whole(P::AlignmentAdjust);
        let attribute = (SYMBOLIC.to_string(), shift);
        let property = (SYMBOLIC, attribute.1.clone());
        let mut evaluation = Refinement {
            options: self.options,
            scope: self.scope,
            problems: &mut (),
            is_clean: true,
            rejected: Vec::new(),
        };
        let evaluated = evaluation.refine(FoElement::Inline, vec![property], vec![&attribute]);
        let (length, percent) = match evaluated.value(SYMBOLIC.id).as_measure() {
            Some(Measure::Percent(percent)) => (Length::ZERO, percent as f32),
            Some(Measure::Linear(sum)) => (Length::from_pt(sum.length.points()), sum.percent),
            _ => return,
        };
        let shift = LengthPercent::new(length, percent, PercentBase::LineHeight);
        let parent = parent.map_or(ComputedStyle::initial(), |parent| &parent.style);
        let shift = percent_of_line_height(shift, parent.text.line_height, parent.font.size);
        let value = match shift.as_length() {
            Some(length) => Value::Length(oxixml_fo::property::Length::from_points(length.to_pt())),
            None => evaluated.value(SYMBOLIC.id).clone(),
        };
        computed.set(P::BaselineShift, value);
    }

    /// Evaluates properties as if those with invalid values were not there.
    fn refine(
        &mut self,
        element: FoElement,
        mut properties: Vec<(PropertyKey, String)>,
        mut written: Vec<&Attribute>,
    ) -> ResolvedProperties {
        loop {
            let mut failed = Vec::new();
            let mut on_error = |error: FoError| {
                let (name, message) = match &error {
                    FoError::Expression { property, message }
                    | FoError::InvalidPropertyValue {
                        property, message, ..
                    } => (property, message),
                    FoError::MixedPercentages { property, .. } => {
                        // An indent comes from a margin, or the other way round.
                        // The latter has no effect.
                        let Some(name) = origin(property, &properties, &written) else {
                            return Ok(());
                        };
                        let reason = "it adds up percentages of different things, \
                                      which are taken to be the same";
                        self.problems.approximated(name, reason);
                        self.is_clean = false;
                        return Ok(());
                    }
                    // Those of all regions have to be zero (sections 6.4.14 to 6.4.18).
                    FoError::RegionBorderOrPadding { property, .. } => {
                        let is_culprit =
                            |(key, _): &(PropertyKey, String)| key.to_string() == *property;
                        if let Some(index) = properties.iter().position(is_culprit) {
                            let (name, value) = written[index];
                            let reason = "it has to be 0 on a region";
                            self.problems.invalid(name, value, reason);
                            self.is_clean = false;
                        }
                        return Ok(());
                    }
                    // Nothing else can go wrong with an attribute.
                    _ => return Ok(()),
                };
                let is_culprit = |(key, _): &(PropertyKey, String)| key.to_string() == *name;
                if let Some(index) = properties.iter().position(is_culprit) {
                    let (name, value) = written[index];
                    let reason = explain(properties[index].0.id, message);
                    self.problems.invalid(name, value, &reason);
                    self.is_clean = false;
                    failed.push(index);
                }
                Ok(())
            };
            let computed = refine_element(
                element,
                &properties,
                self.scope,
                self.options,
                &mut on_error,
            );
            let mut computed = computed.unwrap_or_default();

            // What the engine accepts is not always a value of the property.
            for (index, (key, _)) in properties.iter().enumerate() {
                if failed.contains(&index) {
                    continue;
                }
                let targets = targets(&key.id).iter();
                let violation = targets
                    .filter_map(|id| check(*id, computed.get(*id)?))
                    .next();
                if let Some(reason) = violation {
                    let (name, value) = written[index];
                    self.problems.invalid(name, value, reason);
                    self.is_clean = false;
                    failed.push(index);
                    break;
                }
            }
            if failed.is_empty() {
                self.complete_line_height(&properties, &mut computed);
                return computed;
            }
            failed.sort_unstable();
            for index in failed.into_iter().rev() {
                self.rejected.push(properties.remove(index).0);
                written.remove(index);
            }
        }
    }

    /// The initial `.precedence` of `line-height` is `force` and the initial
    /// `.conditionality` is `retain` (XSL-FO 1.1 section 7.16.4), unlike those
    /// of other spaces.
    fn complete_line_height(
        &self,
        properties: &[(PropertyKey, String)],
        computed: &mut ResolvedProperties,
    ) {
        let Value::Space(mut space) = *computed.value(P::LineHeight) else {
            return;
        };
        let has = |component| {
            let is_set = |(key, _): &(PropertyKey, String)| {
                key.id == P::LineHeight && key.component == Some(component)
            };
            properties.iter().any(is_set)
        };
        let short_form = properties
            .iter()
            .find(|(key, _)| key.component.is_none() && targets(&key.id).contains(&P::LineHeight));
        let is_inherited = match short_form {
            Some((_, value)) => is_line_height_of_ancestor(value),
            None => {
                let parent = self.scope.parent().map(|p| p.value(P::LineHeight));
                matches!(parent, Some(Value::Space(_)))
            }
        };
        if is_inherited {
            return;
        }
        if !has("precedence") {
            space.precedence = Precedence::Force;
        }
        if !has("conditionality") {
            space.conditionality = Conditionality::Retain;
        }
        computed.set(P::LineHeight, Value::Space(space));
    }

    /// Evaluates the properties that are not in XSL-FO.
    fn extensions(
        &mut self,
        attributes: &[&Attribute],
        computed: &ResolvedProperties,
    ) -> convert::Extensions {
        let mut extensions = convert::Extensions::default();
        // The shorthand first, so that the others override it
        for is_shorthand in [true, false] {
            for attribute in attributes {
                let (name, value) = *attribute;
                let corner = corner_radius(name);
                if (corner == Some("border-radius")) != is_shorthand {
                    continue;
                }
                if name == "opacity" {
                    extensions.opacity = parse_opacity(value);
                    if extensions.opacity.is_none() {
                        let reason = "use a number from 0 to 1";
                        self.problems.invalid(name, value, reason);
                        self.is_clean = false;
                    }
                } else if let Some(radius) = self.radius(attribute, computed) {
                    let radii = &mut extensions.radii;
                    match corner.unwrap_or_default() {
                        "border-before-start-radius" => radii.before_start = radius,
                        "border-before-end-radius" => radii.before_end = radius,
                        "border-after-start-radius" => radii.after_start = radius,
                        "border-after-end-radius" => radii.after_end = radius,
                        _ => {
                            *radii = CornerRadii {
                                before_start: radius,
                                before_end: radius,
                                after_end: radius,
                                after_start: radius,
                            }
                        }
                    }
                }
            }
        }
        extensions
    }

    /// One length, or two: along the lines and across them. An expression such as `1pt + 2pt`
    /// is one.
    fn radius(
        &mut self,
        attribute: &Attribute,
        computed: &ResolvedProperties,
    ) -> Option<CornerRadius> {
        let (name, value) = attribute;
        if let [inline, block] = split_value(value)[..] {
            let mut one =
                |value: &str| self.radius_length(&(name.clone(), value.to_string()), computed);
            let (inline, block) = (one(inline), one(block));
            return Some(CornerRadius {
                inline: inline?,
                block: block?,
            });
        }
        self.radius_length(attribute, computed).map(Into::into)
    }

    fn radius_length(
        &mut self,
        attribute: &Attribute,
        computed: &ResolvedProperties,
    ) -> Option<Length> {
        // Any property that takes a single length can evaluate the expression.
        const LENGTH: PropertyKey = PropertyKey::whole(P::RuleThickness);
        let (name, value) = attribute;
        let normalized = match normalize(LENGTH, value, Default::default()) {
            Ok(normalized) => normalized,
            Err(rejection) => {
                match rejection {
                    Rejection::Invalid(reason) => self.problems.invalid(name, value, &reason),
                    Rejection::Unsupported => self.problems.unsupported(name, value),
                }
                self.is_clean = false;
                return None;
            }
        };
        for number in normalized.unitless {
            self.problems.unitless(name, number);
            self.is_clean = false;
        }
        let property = (LENGTH, normalized.value.into_owned());
        let mut evaluation = Refinement {
            options: self.options,
            scope: &Own(computed),
            problems: &mut *self.problems,
            is_clean: true,
            rejected: Vec::new(),
        };
        let evaluated = evaluation.refine(FoElement::Leader, vec![property], vec![attribute]);
        let is_valid = evaluation.is_clean;
        self.is_clean &= is_valid;
        let length = evaluated.value(LENGTH.id).as_length();
        length
            .filter(|_| is_valid)
            .map(|length| Length::from_pt(length.points()))
    }
}

/// The attribute that gives a value to the property with this name, or to the
/// margin that an indent is computed from
fn origin<'a>(
    property: &str,
    properties: &[(PropertyKey, String)],
    written: &[&'a Attribute],
) -> Option<&'a str> {
    let property = P::parse(property)?;
    let position = |is_origin: &dyn Fn(P) -> bool| {
        let sets =
            |(key, _): &(PropertyKey, String)| targets(&key.id).iter().any(|id| is_origin(*id));
        properties.iter().rposition(sets)
    };
    let is_margin = |id| {
        matches!(
            id,
            P::MarginTop | P::MarginRight | P::MarginBottom | P::MarginLeft
        )
    };
    let is_indent = matches!(property, P::StartIndent | P::EndIndent);
    let index =
        position(&|id| id == property).or_else(|| position(&is_margin).filter(|_| is_indent))?;
    written.get(index).map(|(name, _)| name.as_str())
}

/// Whether a value of `line-height` is that of an ancestor as a whole, and not
/// computed from something else.
fn is_line_height_of_ancestor(value: &str) -> bool {
    const FUNCTIONS: [&str; 6] = [
        "from-parent",
        "from-nearest-specified-value",
        "from-table-column",
        "from-page-master-region",
        "inherited-property-value",
        "merge-property-values",
    ];
    if value == "inherit" {
        return true;
    }
    let call = value.strip_suffix(')').and_then(|v| v.split_once('('));
    call.is_some_and(|(function, argument)| {
        let argument = argument.trim().trim_matches(['"', '\'']);
        FUNCTIONS.contains(&function.trim_end()) && matches!(argument, "" | "line-height")
    })
}

fn parse_opacity(value: &str) -> Option<f32> {
    let value = value.trim();
    let opacity = match value.strip_suffix('%') {
        Some(percent) => percent.parse::<f32>().ok()? / 100.0,
        None => value.parse::<f32>().ok()?,
    };
    opacity.is_finite().then(|| opacity.clamp(0.0, 1.0))
}
