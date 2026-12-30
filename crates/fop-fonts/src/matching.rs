//! Choosing the faces for the families of a request

use crate::events::{
    EMBEDDING_FORBIDDEN, FAMILY_NOT_FOUND, STYLE_SUBSTITUTED, VARIABLE_DEFAULT_ONLY,
};
use crate::fallback::Fallback;
use crate::index::{normalise, Tier};
use crate::request::excerpt;
use crate::{
    FaceId, FaceRecord, FamilyName, FontError, FontKey, FontRequest, FontSet, GenericFamily, Slant,
    Stretch,
};
use fop_context::{Context, Event, Severity};
use fop_types::font_metrics::{is_bold, StandardFont};
use fop_types::StopReason;
use std::sync::Arc;

/// Aliases of aliases are followed this far.
const MAX_ALIASES: usize = 8;

/// What the output allows
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FontPolicy {
    /// The output contains its fonts, so their licences must allow that
    pub need_embedding: bool,
    /// What the names of the standard 14 fonts stand for
    pub standard_fonts: StandardFonts,
}

/// Use of the standard 14 fonts, which the reader of a PDF file supplies
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StandardFonts {
    /// They are used by name and are not in the output.
    ByName,
    /// All fonts have to be in the output, as in PDF/A and PDF/X. Fonts with the
    /// same widths take their place, if any are installed.
    MustEmbed,
}

/// The fonts of a set that an output may use
#[derive(Clone, Debug)]
pub struct FontSetView {
    set: Arc<FontSet>,
    policy: FontPolicy,
}

/// The fonts for a request, before its characters are known
#[derive(Debug)]
pub struct ChosenFonts {
    request: FontRequest,
    /// One per family that exists, in the order of the request; never empty
    fonts: Vec<FontKey>,
    pub(crate) fallback: Fallback,
}

impl ChosenFonts {
    /// What was asked for
    #[must_use = "the result should be used"]
    pub fn request(&self) -> &FontRequest {
        &self.request
    }

    /// The font whose sizes determine lines
    #[must_use = "the result should be used"]
    pub fn primary(&self) -> FontKey {
        self.fonts
            .first()
            .copied()
            .unwrap_or(FontKey::Standard(StandardFont::Helvetica))
    }

    /// The font of each family that exists, in the order of the request
    #[must_use = "the result should be used"]
    pub fn fonts(&self) -> &[FontKey] {
        &self.fonts
    }
}

/// What is wanted of a face, apart from its name
#[derive(Clone, Copy, Debug)]
pub(crate) struct Style {
    pub(crate) weight: u16,
    pub(crate) slant: Slant,
    pub(crate) stretch: Stretch,
}

impl Style {
    pub(crate) fn of(request: &FontRequest) -> Self {
        Self {
            weight: request.weight,
            slant: request.slant,
            stretch: request.stretch,
        }
    }

    fn of_standard(font: StandardFont) -> Self {
        let name = font.name();
        Self {
            weight: if name.contains("Bold") { 700 } else { 400 },
            slant: if name.contains("Oblique") {
                Slant::Oblique
            } else if name.contains("Italic") {
                Slant::Italic
            } else {
                Slant::Normal
            },
            stretch: Stretch::Normal,
        }
    }

    /// How badly a face fits, smaller being better: by width, then slant, then
    /// weight (CSS Fonts Level 3, 5.2).
    pub(crate) fn distance(&self, face: &FaceRecord) -> impl Ord {
        (
            self.stretch_distance(face.stretch),
            self.slant_distance(face.slant),
            self.weight_distance(face.weight),
        )
    }

    /// Up to the normal width, narrower faces come first, above it wider ones.
    fn stretch_distance(&self, have: Stretch) -> (bool, u16) {
        let (have, want) = (have.width_class(), self.stretch.width_class());
        let other_side = if want <= Stretch::Normal.width_class() {
            have > want
        } else {
            have < want
        };
        (other_side, have.abs_diff(want))
    }

    fn slant_distance(&self, have: Slant) -> usize {
        use Slant::{Backslant, Italic, Normal, Oblique};
        let order = match self.slant {
            Normal => [Normal, Oblique, Italic, Backslant],
            Oblique => [Oblique, Italic, Normal, Backslant],
            Italic => [Italic, Oblique, Normal, Backslant],
            Backslant => [Backslant, Normal, Oblique, Italic],
        };
        order.iter().position(|&slant| slant == have).unwrap_or(4)
    }

    /// 400 and 500 look at each other first, then below, then above. Lighter
    /// weights go down first, bolder ones up.
    fn weight_distance(&self, have: u16) -> (u8, u16) {
        let want = self.weight;
        let rank = match want {
            400..=500 if (want..=500).contains(&have) => 0,
            400..=500 if have < want => 1,
            400..=500 => 2,
            ..400 => u8::from(have > want),
            _ => u8::from(have < want),
        };
        (rank, have.abs_diff(want))
    }
}

/// A match, and the faces that would have been better but may not be embedded
struct Match {
    face: FaceId,
    /// Found by the name of the family, so its style may differ from the request
    by_family: bool,
}

impl FontSetView {
    /// The fonts of `set` for an output with this policy
    #[must_use = "the result should be used"]
    pub fn new(set: Arc<FontSet>, policy: FontPolicy) -> Self {
        Self { set, policy }
    }

    /// All fonts
    #[must_use = "the result should be used"]
    pub fn set(&self) -> &Arc<FontSet> {
        &self.set
    }

    /// What the output allows
    #[must_use = "the result should be used"]
    pub fn policy(&self) -> FontPolicy {
        self.policy
    }

    /// Chooses a face for each family of a request.
    ///
    /// A family is looked for among the fonts that the caller added, then among
    /// the standard 14 with their usual aliases such as Arial, then among those of
    /// the system; only the first group that has it counts. So a font of the
    /// system never replaces Helvetica. A name can also be the full name of a face.
    ///
    /// If none of the families exists, a standard font like it is used, and
    /// `fonts.family-not-found` is reported.
    ///
    /// # Errors
    ///
    /// Fails if the job is stopped, or if the output must contain its fonts and
    /// there is neither one of the families nor a substitute for it.
    pub fn choose(&self, ctx: &Context, request: &FontRequest) -> Result<ChosenFonts, FontError> {
        let style = Style::of(request);
        let mut fonts = Vec::new();
        for family in request.families.iter() {
            ctx.checkpoint()?;
            let font = match family {
                FamilyName::Named(name) => self.named(ctx, name, style)?,
                FamilyName::Generic(family) => self.generic(ctx, *family, style)?,
            };
            fonts.extend(font.filter(|font| !fonts.contains(font)));
        }
        if fonts.is_empty() {
            fonts.push(self.last_resort(ctx, request)?);
        }
        Ok(ChosenFonts {
            request: request.clone(),
            fonts,
            fallback: Fallback::default(),
        })
    }

    fn generic(
        &self,
        ctx: &Context,
        family: GenericFamily,
        style: Style,
    ) -> Result<Option<FontKey>, StopReason> {
        for name in self.set.generic(family) {
            if let Some(font) = self.named(ctx, name, style)? {
                return Ok(Some(font));
            }
        }
        match family {
            GenericFamily::Serif | GenericFamily::SansSerif | GenericFamily::Monospace => {
                self.standard(ctx, family.keyword(), style)
            }
            GenericFamily::Cursive | GenericFamily::Fantasy => Ok(None),
        }
    }

    fn named(
        &self,
        ctx: &Context,
        name: &str,
        style: Style,
    ) -> Result<Option<FontKey>, StopReason> {
        let mut target = name;
        for _ in 0..MAX_ALIASES {
            match self.set.alias(&normalise(target)) {
                Some(next) => target = next,
                None => break,
            }
        }
        if target != name {
            if let Some(font) = self.named_exactly(ctx, target, style)? {
                return Ok(Some(font));
            }
        }
        self.named_exactly(ctx, name, style)
    }

    fn named_exactly(
        &self,
        ctx: &Context,
        name: &str,
        style: Style,
    ) -> Result<Option<FontKey>, StopReason> {
        if let Some(face) = self.in_tier(ctx, Tier::Own, name, style)? {
            return Ok(Some(face));
        }
        if let Some(font) = self.standard(ctx, name, style)? {
            return Ok(Some(font));
        }
        self.in_tier(ctx, Tier::System, name, style)
    }

    fn in_tier(
        &self,
        ctx: &Context,
        tier: Tier,
        name: &str,
        style: Style,
    ) -> Result<Option<FontKey>, StopReason> {
        let key = normalise(name);
        let found = self.set.best(tier, &key, style, |_| true);
        let Some(wanted) = found else {
            return Ok(None);
        };
        let allowed = self.set.best(tier, &key, style, |face| self.may_use(face));
        let name = &*excerpt(name);
        if allowed.as_ref().map(|allowed| allowed.face) != Some(wanted.face) {
            let message = format!(
                "the font \"{name}\" is not used, because it cannot be embedded: its licence \
                 forbids it, or its outlines are of a kind that PDF does not have"
            );
            let event = Event::new(EMBEDDING_FORBIDDEN, Severity::Warning, message);
            ctx.report(event.with_param("family", name))?;
        }
        let Some(Match { face, by_family }) = allowed else {
            return Ok(None);
        };
        if let Some(record) = self.set.record(face) {
            if by_family {
                check_style(ctx, name, style, record.weight, record.slant)?;
            }
            if record.variable {
                let message = format!(
                    "\"{name}\" is a variable font; only its default instance is used, with \
                     weight {}",
                    record.weight
                );
                let event = Event::new(VARIABLE_DEFAULT_ONLY, Severity::Warning, message);
                ctx.report(event.with_param("family", name))?;
            }
        }
        Ok(Some(FontKey::Face(face)))
    }

    /// Whether the output may contain the font, if it has to.
    pub(crate) fn may_use(&self, face: &FaceRecord) -> bool {
        face.embeddable || !self.policy.need_embedding
    }

    /// The best face of a family in all fonts, without any event.
    pub(crate) fn quietly(&self, name: &str, style: Style) -> Option<FaceId> {
        self.set.quietly(name, style, |face| self.may_use(face))
    }

    /// The standard font that `name` stands for, or its substitute
    fn standard(
        &self,
        ctx: &Context,
        name: &str,
        style: Style,
    ) -> Result<Option<FontKey>, StopReason> {
        let named = StandardFont::named(name, is_bold(style.weight), style.slant.is_slanted());
        let Some(font) = named else {
            return Ok(None);
        };
        match self.policy.standard_fonts {
            StandardFonts::ByName => {
                if !font.is_symbolic() {
                    let have = Style::of_standard(font);
                    check_style(ctx, name, style, have.weight, have.slant)?;
                }
                Ok(Some(FontKey::Standard(font)))
            }
            // Under its own name, a font of the system is better than one that
            // only has the same widths.
            StandardFonts::MustEmbed => {
                if let Some(exact) = self.in_tier(ctx, Tier::System, name, style)? {
                    return Ok(Some(exact));
                }
                let Some(id) = self.compatible(font) else {
                    return Ok(None);
                };
                self.check_substitute(ctx, name, font, style, id)?;
                Ok(Some(FontKey::Face(id)))
            }
        }
    }

    /// A font with the widths of a standard font that the output may use
    #[must_use = "the result should be used"]
    pub fn compatible(&self, font: StandardFont) -> Option<FaceId> {
        self.set.compatible(font, |face| self.may_use(face))
    }

    /// Reports a substitute in another style: a family can be installed without its
    /// bold or slanted faces.
    fn check_substitute(
        &self,
        ctx: &Context,
        name: &str,
        font: StandardFont,
        style: Style,
        id: FaceId,
    ) -> Result<(), StopReason> {
        match self.set.record(id) {
            Some(face) if !font.is_symbolic() => {
                check_style(ctx, name, style, face.weight, face.slant)
            }
            _ => Ok(()),
        }
    }

    fn last_resort(&self, ctx: &Context, request: &FontRequest) -> Result<FontKey, FontError> {
        let families = request.family_list();
        let bold = is_bold(request.weight);
        let slanted = request.slant.is_slanted();
        let font = StandardFont::resolve(Some(&families), Some(request.weight), slanted);
        let families = excerpt(&families).into_owned();
        let key = match self.policy.standard_fonts {
            StandardFonts::ByName => FontKey::Standard(font),
            StandardFonts::MustEmbed => {
                let names = compatible_families(font).join(", ");
                let id = self.compatible(font).ok_or_else(|| {
                    FontError::MustEmbed(format!(
                        "the output must contain its fonts, but there is no font for \
                         \"{families}\"{}; install one of these: {names}",
                        if bold { " in bold" } else { "" }
                    ))
                })?;
                self.check_substitute(ctx, &families, font, Style::of(request), id)?;
                FontKey::Face(id)
            }
        };
        if !request.families.is_empty() {
            let used = self.name_of(key);
            let message = format!("there is no font \"{families}\"; {used} is used");
            let event = Event::new(FAMILY_NOT_FOUND, Severity::Warning, message);
            let event = event.with_param("families", families);
            ctx.report(event.with_param("used", used))?;
        }
        Ok(key)
    }

    /// The name of a font for messages
    fn name_of(&self, key: FontKey) -> String {
        match key {
            FontKey::Standard(font) => font.name().to_owned(),
            FontKey::Face(id) => self
                .set
                .record(id)
                .and_then(|face| face.families.first())
                .map_or_else(|| "a font without name".to_owned(), ToString::to_string),
        }
    }
}

impl FontSet {
    /// The best face with this normalised name. Among equal ones the first wins.
    fn best(
        &self,
        tier: Tier,
        name: &str,
        style: Style,
        allowed: impl Fn(&FaceRecord) -> bool,
    ) -> Option<Match> {
        let (ids, by_family) = self.find(tier, name)?;
        let faces = ids.iter().filter_map(|&id| Some((id, self.record(id)?)));
        faces
            .filter(|(_, face)| allowed(face))
            .min_by_key(|(_, face)| style.distance(face))
            .map(|(face, _)| Match { face, by_family })
    }

    /// The best face of a family that is `allowed`; fonts that the caller added
    /// come first.
    fn quietly(
        &self,
        name: &str,
        style: Style,
        allowed: impl Fn(&FaceRecord) -> bool,
    ) -> Option<FaceId> {
        let key = normalise(name);
        [Tier::Own, Tier::System].into_iter().find_map(|tier| {
            let found = self.best(tier, &key, style, &allowed);
            found.map(|found| found.face)
        })
    }

    /// A font with the widths of a standard font that is `allowed`: a free one, or else that of
    /// Windows and macOS. Fonts that the caller added come first.
    ///
    /// An output of pixels may use any font, others go through
    /// [`FontSetView::compatible`].
    pub(crate) fn compatible(
        &self,
        font: StandardFont,
        allowed: impl Fn(&FaceRecord) -> bool,
    ) -> Option<FaceId> {
        let style = Style::of_standard(font);
        let free = compatible_families(font).iter().copied();
        let names: Vec<_> = free.chain(usual_family(font)).map(normalise).collect();
        let found = [Tier::Own, Tier::System].into_iter().find_map(|tier| {
            let mut names = names.iter();
            names.find_map(|name| self.best(tier, name, style, &allowed))
        });
        found.map(|found| found.face)
    }
}

/// Reports a face that looks different from what was asked for: upright instead
/// of slanted or the reverse, or with a weight that differs by 300 or more.
fn check_style(
    ctx: &Context,
    name: &str,
    wanted: Style,
    weight: u16,
    slant: Slant,
) -> Result<(), StopReason> {
    let same_slant = wanted.slant == slant || wanted.slant.is_slanted() && slant.is_slanted();
    if same_slant && wanted.weight.abs_diff(weight) < 300 {
        return Ok(());
    }
    let name = excerpt(name);
    let asked = format!("{name}, weight {}, {:?}", wanted.weight, wanted.slant);
    let used = format!("weight {weight}, {slant:?}");
    let message = format!("there is no font \"{asked}\"; the family has {used}");
    let event = Event::new(STYLE_SUBSTITUTED, Severity::Warning, message);
    ctx.report(event.with_param("font", asked).with_param("used", used))
}

/// Free fonts with the same widths, which their makers designed for that purpose
fn compatible_families(font: StandardFont) -> &'static [&'static str] {
    match font {
        StandardFont::Helvetica
        | StandardFont::HelveticaBold
        | StandardFont::HelveticaOblique
        | StandardFont::HelveticaBoldOblique => &[
            "Liberation Sans",
            "Nimbus Sans",
            "Nimbus Sans L",
            "TeX Gyre Heros",
            "Arimo",
        ],
        StandardFont::TimesRoman
        | StandardFont::TimesBold
        | StandardFont::TimesItalic
        | StandardFont::TimesBoldItalic => &[
            "Liberation Serif",
            "Nimbus Roman",
            "Nimbus Roman No9 L",
            "TeX Gyre Termes",
            "Tinos",
        ],
        StandardFont::Courier
        | StandardFont::CourierBold
        | StandardFont::CourierOblique
        | StandardFont::CourierBoldOblique => &[
            "Liberation Mono",
            "Nimbus Mono PS",
            "Nimbus Mono L",
            "TeX Gyre Cursor",
            "Cousine",
        ],
        StandardFont::Symbol => &["Standard Symbols PS", "Standard Symbols L"],
        StandardFont::ZapfDingbats => &["D050000L", "Dingbats"],
    }
}

/// The font of Windows and macOS that was made to take the place of a standard font for text
///
/// All letters, digits and punctuation marks have the same widths, but not `¯`, `±`, `µ`, `·` and
/// `÷`.
fn usual_family(font: StandardFont) -> Option<&'static str> {
    match font {
        _ if font.is_symbolic() => None,
        _ if font.is_fixed_pitch() => Some("Courier New"),
        _ if font.is_serif() => Some("Times New Roman"),
        _ => Some("Arial"),
    }
}
